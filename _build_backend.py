"""PEP 517 backend: maturin plus the things it cannot do.

maturin has no VCS version source and cannot reach packages outside the project
root, so this wraps its hooks to stamp the git-tag version and to ship the
vendored `mdsvg` and `d3_format` peer packages. Editable installs also share
`_engine` builds across checkouts through a cache keyed by source content.
"""

from __future__ import annotations

import base64
import hashlib
import importlib
import importlib.metadata
import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import zipfile
from pathlib import Path
from typing import Any

# Build-environment-only dependencies, absent from the dev venv, so imported
# dynamically to keep the module type-clean.
maturin: Any = importlib.import_module("maturin")
setuptools_scm: Any = importlib.import_module("setuptools_scm")


ROOT = Path(__file__).resolve().parent
REPO_ROOT = ROOT
NEVER_SHIPPED = frozenset({".DS_Store", ".git", "__pycache__"})
VENDORED = {
    "mdsvg": REPO_ROOT / "libs/markdown-svg/src/mdsvg",
    "d3_format": REPO_ROOT / "libs/d3-format/src/d3_format",
}
# Every repo path the `_engine` build reads (the build scripts embed the
# dbt-charts ones). `_check_engine_inputs` fails a build that read any other.
# dbt-charts paths derive from ROOT: the OSS export makes `dbt-charts/` the root.
ENGINE_INPUTS = (
    "libs/chart-svg",
    *(
        (ROOT / "src/dbt_charts" / path).relative_to(REPO_ROOT).as_posix()
        for path in (
            "core/defaults/palettes",
            "core/defaults/themes",
            "data/schemas/yaml",
        )
    ),
    ".cargo/config.toml",
)
ENGINE_CACHE_ENTRIES = 10
# A store older than this was abandoned by a build that died mid-copy.
STAGED_TTL_SECONDS = 3600

os.environ.setdefault("MATURIN_NO_MISSING_BUILD_BACKEND_WARNING", "1")

get_requires_for_build_wheel = maturin.get_requires_for_build_wheel
get_requires_for_build_editable = maturin.get_requires_for_build_editable


def _record_line(path: str, data: bytes) -> str:
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=")
    return f"{path},sha256={digest.decode()},{len(data)}"


def _require_vendored_sources() -> None:
    missing = [str(src) for src in VENDORED.values() if not src.is_dir()]
    if missing:
        raise FileNotFoundError(f"vendored package sources not found: {missing}")


def _stamp_version(text: str, old_version: str, version: str) -> str:
    old, new = f"\nVersion: {old_version}\n", f"\nVersion: {version}\n"
    if text.count(old) != 1:
        raise ValueError(f"expected exactly one {old.strip()!r} line in METADATA")
    return text.replace(old, new)


def _version() -> str:
    # Only `dbt-charts-vX.Y.Z` tags count: sibling packages tag this repo too.
    # `dist_name` scopes the override to SETUPTOOLS_SCM_PRETEND_VERSION_FOR_DBT_CHARTS,
    # which a build with no git history (a container image) uses to pin the version.
    version: str = setuptools_scm.get_version(
        root=str(REPO_ROOT),
        dist_name="dbt-charts",
        git_describe_command=[
            "git",
            "describe",
            "--dirty",
            "--tags",
            "--long",
            "--match",
            "dbt-charts-v[0-9]*.[0-9]*.[0-9]*",
        ],
        local_scheme="no-local-version",
        fallback_version="0.0.0",
    )
    return version


def _restamp(dist_info: str, version: str) -> tuple[str, str]:
    """Return (old version, dist-info name carrying `version`)."""
    old_version = dist_info.removesuffix(".dist-info").split("-", 1)[1]
    return old_version, dist_info.replace(old_version, version)


def _finalize(wheel: Path, *, editable: bool) -> str:
    """Rewrite the built wheel to carry the tag version and the vendored packages."""
    _require_vendored_sources()
    version = _version()
    with zipfile.ZipFile(wheel) as zin:
        infos = {info.filename: info for info in zin.infolist()}
        entries = {name: zin.read(info) for name, info in infos.items()}
    old_dist_info = next(n for n in entries if n.endswith(".dist-info/WHEEL")).split(
        "/"
    )[0]
    old_version, new_dist_info = _restamp(old_dist_info, version)

    files: dict[str, bytes] = {}
    for name, data in entries.items():
        if name == f"{old_dist_info}/RECORD":
            continue
        original = name
        name = name.replace(old_dist_info, new_dist_info, 1)
        # Keep maturin's mode bits and fixed timestamps (reproducible builds).
        infos[original].filename = name
        if name == f"{new_dist_info}/METADATA":
            data = _stamp_version(data.decode(), old_version, version).encode()
        files[name] = data

    if editable:
        pth = next(n for n in files if n.endswith(".pth"))
        paths = [
            files[pth].decode().strip(),
            *(str(src.parent) for src in VENDORED.values()),
        ]
        files[pth] = ("\n".join(paths) + "\n").encode()
    else:
        for package, src in VENDORED.items():
            for path in sorted(p for p in src.rglob("*") if p.is_file()):
                relative = path.relative_to(src)
                if NEVER_SHIPPED.intersection(relative.parts):
                    continue
                files[f"{package}/{relative.as_posix()}"] = path.read_bytes()

    record = [_record_line(name, data) for name, data in files.items()]
    record.append(f"{new_dist_info}/RECORD,,")
    files[f"{new_dist_info}/RECORD"] = ("\n".join(record) + "\n").encode()

    target = wheel.with_name(wheel.name.replace(old_version, version, 1))
    wheel.unlink()
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as zout:
        by_name = {info.filename: info for info in infos.values()}
        for name, data in files.items():
            zout.writestr(by_name.get(name, name), data)
    return target.name


def _is_rust_test_path(name: str) -> bool:
    """Rust test fixtures: no build reads them, and per-item fixture names can
    exceed the tar writer's 100-byte limit. maturin's `exclude` cannot reach
    crates outside this directory, so the sdist is filtered here."""
    parts = name.split("/")
    return "chart-svg" in parts and "tests" in parts


def build_sdist(
    sdist_directory: str, config_settings: dict[str, str] | None = None
) -> str:
    """Build maturin's sdist, renamed and PKG-INFO-stamped with the tag version."""
    _require_vendored_sources()
    version = _version()
    built = Path(sdist_directory) / maturin.build_sdist(
        sdist_directory, config_settings
    )
    old_prefix = built.name.removesuffix(".tar.gz")
    old_version = old_prefix.split("-", 1)[1]
    new_prefix = old_prefix.replace(old_version, version, 1)
    target = built.with_name(f"{new_prefix}.tar.gz")
    staged = built.with_name(f"{new_prefix}.tar.gz.tmp")
    with tarfile.open(built) as tin, tarfile.open(staged, "w:gz") as tout:
        for member in tin:
            if _is_rust_test_path(member.name):
                continue
            data = tin.extractfile(member) if member.isfile() else None
            member.name = member.name.replace(old_prefix, new_prefix, 1)
            if member.name == f"{new_prefix}/PKG-INFO" and data:
                text = _stamp_version(data.read().decode(), old_version, version)
                data = io.BytesIO(text.encode())
                member.size = len(text.encode())
            tout.addfile(member, data)
    staged.replace(target)
    if built != target:
        built.unlink()
    return target.name


def _prepare_metadata(dist_info: str, metadata_directory: str) -> str:
    """Stamp maturin's metadata-only dist-info so it matches the built wheel."""
    _require_vendored_sources()
    version = _version()
    old_version, new_dist_info = _restamp(dist_info, version)
    source = Path(metadata_directory) / dist_info
    metadata = source / "METADATA"
    metadata.write_text(
        _stamp_version(metadata.read_text(encoding="utf-8"), old_version, version)
    )
    source.rename(source.with_name(new_dist_info))
    return new_dist_info


def prepare_metadata_for_build_wheel(
    metadata_directory: str, config_settings: dict[str, str] | None = None
) -> str:
    return _prepare_metadata(
        maturin.prepare_metadata_for_build_wheel(metadata_directory, config_settings),
        metadata_directory,
    )


def prepare_metadata_for_build_editable(
    metadata_directory: str, config_settings: dict[str, str] | None = None
) -> str:
    return _prepare_metadata(
        maturin.prepare_metadata_for_build_editable(
            metadata_directory, config_settings
        ),
        metadata_directory,
    )


def build_wheel(
    wheel_directory: str,
    config_settings: dict[str, str] | None = None,
    metadata_directory: str | None = None,
) -> str:
    name = maturin.build_wheel(wheel_directory, config_settings, None)
    return _finalize(Path(wheel_directory) / name, editable=False)


def _editable_from_prebuilt(
    engine: Path, wheel_directory: Path, config_settings: dict[str, str] | None
) -> str:
    """Install a prebuilt `_engine` where maturin's editable build puts it, then
    build the editable wheel around it: no cargo."""
    if not engine.name.startswith("_engine."):
        raise ValueError(f"DCT_PREBUILT_ENGINE must name an _engine.* file: {engine}")
    if not engine.is_file():
        raise FileNotFoundError(f"DCT_PREBUILT_ENGINE names no file: {engine}")
    destination = ROOT / "src" / "dbt_charts" / engine.name
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as staged:
        pass
    # Not `copy2`: the install's own mtime says when it was made, which the equivalence
    # sweep compares with the engine's sources.
    shutil.copy(engine, staged.name)
    # Swap in a new inode: rewriting a loaded .so in place gets it killed on macOS.
    Path(staged.name).replace(destination)
    return _editable_without_engine(wheel_directory, config_settings)


def _editable_without_engine(
    wheel_directory: Path, config_settings: dict[str, str] | None
) -> str:
    """Wrap maturin's metadata-only dist-info in an editable wheel: no cargo."""
    with tempfile.TemporaryDirectory() as metadata_directory:
        dist_info = maturin.prepare_metadata_for_build_editable(
            metadata_directory, config_settings
        )
        source = Path(metadata_directory) / dist_info
        (tag,) = [
            line.removeprefix("Tag: ")
            for line in (source / "WHEEL").read_text(encoding="utf-8").splitlines()
            if line.startswith("Tag: ")
        ]
        wheel = wheel_directory / f"{dist_info.removesuffix('.dist-info')}-{tag}.whl"
        with zipfile.ZipFile(wheel, "w", zipfile.ZIP_DEFLATED) as zout:
            for path in sorted(p for p in source.rglob("*") if p.is_file()):
                zout.write(path, f"{dist_info}/{path.relative_to(source).as_posix()}")
            zout.writestr("dbt_charts.pth", f"{ROOT / 'src'}\n")
    return wheel.name


def _git(*args: str) -> bytes:
    return subprocess.run(
        ["git", "-C", str(REPO_ROOT), *args], check=True, capture_output=True
    ).stdout


def _toolchain() -> str:
    crate = REPO_ROOT / "libs/chart-svg/python"
    versions = [
        subprocess.run(
            [tool, "-vV"], cwd=crate, check=True, capture_output=True, text=True
        ).stdout
        for tool in ("rustc", "cargo")
    ]
    return "".join(versions) + importlib.metadata.version("maturin")


def _engine_key(config_settings: dict[str, str] | None) -> str:
    """Hash of everything the `_engine` build depends on: the content of
    `ENGINE_INPUTS` (index blobs, plus the working-tree bytes of any modified or
    untracked file), the build settings, the toolchain and the platform."""
    digest = hashlib.sha256(Path(__file__).read_bytes())
    digest.update(_git("ls-files", "--stage", "-z", "--", *ENGINE_INPUTS))
    status = _git(
        "status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames",
        "--", *ENGINE_INPUTS,
    )  # fmt: skip
    for entry in filter(None, status.split(b"\0")):
        path = REPO_ROOT / os.fsdecode(entry[3:])
        content = path.read_bytes() if path.is_file() else None
        digest.update(entry + b"\0")
        digest.update(b"-" if content is None else hashlib.sha256(content).digest())
    env = {
        k: v
        for k, v in os.environ.items()
        if k.startswith(("CARGO_", "RUST", "MATURIN_", "PYO3_"))
    }
    maturin_config = tomllib.loads(
        (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    )["tool"]
    settings = [
        maturin_config["maturin"],
        config_settings,
        env,
        _toolchain(),
        [sys.platform, platform.machine(), *sys.version_info[:2]],
    ]
    digest.update(json.dumps(settings, sort_keys=True).encode())
    return digest.hexdigest()


def _check_engine_inputs() -> None:
    """Fail the build if cargo read a repo file outside `ENGINE_INPUTS`: the
    cache key would miss it and serve a stale engine."""
    target = Path(
        os.environ.get("CARGO_TARGET_DIR", REPO_ROOT / "libs/chart-svg/python/target")
    )
    (depinfo,) = (target / "release").glob("*_engine.d")
    first_line = depinfo.read_text(encoding="utf-8").split("\n", 1)[0]
    deps = re.split(r"(?<!\\) ", first_line.split(": ", 1)[1])
    repo = REPO_ROOT.resolve()
    roots = [repo / path for path in ENGINE_INPUTS]
    resolved = (Path(dep.replace("\\ ", " ")).resolve() for dep in deps if dep)
    unkeyed = sorted(
        str(dep.relative_to(repo))
        for dep in resolved
        if dep.is_relative_to(repo) and not any(dep.is_relative_to(r) for r in roots)
    )
    if unkeyed:
        raise RuntimeError(
            f"the _engine build read files outside ENGINE_INPUTS in "
            f"{Path(__file__).name}; add their paths: {unkeyed}"
        )


def _store_engine(cache: Path, key: str) -> None:
    built = (ROOT / "src" / "dbt_charts").glob("_engine.*")
    engine = max(
        (p for p in built if p.suffix != ".pyi"), key=lambda p: p.stat().st_mtime
    )
    cache.mkdir(parents=True, exist_ok=True)
    staged = Path(tempfile.mkdtemp(prefix=".staged-", dir=cache))
    shutil.copy2(engine, staged / engine.name)
    try:
        staged.rename(cache / key)
    except OSError:  # a concurrent build stored the same key first
        shutil.rmtree(staged)
    entries = sorted(
        (p for p in cache.iterdir() if not p.name.startswith(".")),
        key=lambda p: p.stat().st_mtime,
        reverse=True,
    )
    abandoned = [
        p
        for p in cache.glob(".staged-*")
        if time.time() - p.stat().st_mtime > STAGED_TTL_SECONDS
    ]
    for stale in entries[ENGINE_CACHE_ENTRIES:] + abandoned:
        shutil.rmtree(stale)


def _editable_from_cache(
    wheel_directory: Path, config_settings: dict[str, str] | None
) -> str:
    """Reuse an `_engine` built from identical source by any checkout, else
    build it and store it under its key."""
    cache = Path(
        os.environ.get("DCT_ENGINE_CACHE", Path.home() / ".cache/dbt-charts/engine")
    )
    key = _engine_key(config_settings)
    entry = cache / key
    if hit := sorted(entry.glob("_engine.*")):
        os.utime(entry)
        return _editable_from_prebuilt(hit[0], wheel_directory, config_settings)
    name = maturin.build_editable(str(wheel_directory), config_settings, None)
    _check_engine_inputs()
    # An input edited mid-build makes the engine match neither key.
    if _engine_key(config_settings) == key:
        _store_engine(cache, key)
    return name


def build_editable(
    wheel_directory: str,
    config_settings: dict[str, str] | None = None,
    metadata_directory: str | None = None,
) -> str:
    if os.environ.get("DCT_NO_ENGINE") == "1":
        name = _editable_without_engine(Path(wheel_directory), config_settings)
    elif prebuilt := os.environ.get("DCT_PREBUILT_ENGINE"):
        name = _editable_from_prebuilt(
            Path(prebuilt), Path(wheel_directory), config_settings
        )
    elif (REPO_ROOT / ".git").exists():
        name = _editable_from_cache(Path(wheel_directory), config_settings)
    else:  # an unpacked sdist: no git to key the cache with
        name = maturin.build_editable(wheel_directory, config_settings, None)
    return _finalize(Path(wheel_directory) / name, editable=True)


if __name__ == "__main__":
    # `--version` prints the version a build from this checkout would stamp, for a
    # build that cannot see git to be handed. Otherwise: release CI builds the
    # platform wheels with maturin-action (manylinux containers); this gives them
    # the stamped version and vendored packages build_wheel would have.
    if sys.argv[1:] == ["--version"]:
        print(_version())
    else:
        for built in sys.argv[1:]:
            print(_finalize(Path(built), editable=False))
