"""Strict font measurement for text layout."""

from __future__ import annotations

import contextlib

from dbt_charts.core.fonts import (
    SOURCE_CODE_PRO_FONT_FAMILY,
    get_face,
    get_font_path,
    registry_family,
)
from mdsvg import Style as MdsvgStyle
from mdsvg.fonts import FontFace, FontFaces, FontMeasurer

_font_measurers: dict[str, FontMeasurer] = {}

# The full CSS font-weight keyword vocabulary (CSS Fonts Module Level 4 §
# font-weight-prop): normal/bold are absolute, bolder/lighter are declared
# *relative* to the inherited weight -- which resolve does not track here.
# Treated as a fixed approximation (700/300) for measurement purposes only
# (which weight instance to measure a variable font against); this never
# feeds the painted weight, only how wide the measured glyphs are assumed
# to be. Every other legal value is numeric (100-900) and reaches the
# float() fallback below unchanged.
_CSS_WEIGHT_KEYWORDS = {
    "normal": 400.0,
    "bold": 700.0,
    "bolder": 700.0,
    "lighter": 300.0,
}


def _load_measurer(font_path: str) -> FontMeasurer:
    """Load and cache a FontMeasurer for the given font file."""
    cached = _font_measurers.get(font_path)
    if cached is not None:
        return cached

    try:
        measurer = FontMeasurer(font_path)
        measurer.measure("A", 14.0)  # Probe for real availability.
    except RuntimeError as exc:
        raise RuntimeError(
            f"Precise font measurer unavailable for render-time wrapping ({font_path})"
        ) from exc

    _font_measurers[font_path] = measurer
    return measurer


_face_measurers: dict[str, FontMeasurer] = {}


def get_font_measurer(
    font_family: str | None = None,
    *,
    numeric: bool = False,
) -> FontMeasurer:
    """Return the strict FontMeasurer matching the rendered font family."""
    return _load_measurer(get_font_path(font_family, numeric=numeric))


def get_weighted_font_measurer(
    font_family: str | None,
    css_weight: str | float,
    *,
    italic: bool = False,
    numeric: bool = False,
) -> FontMeasurer:
    """Return the measurer for ``font_family`` instanced at ``css_weight``.

    ``italic`` measures the family's vendored italic, else its upright face (the
    browser synthesizes an oblique of the same advances). ``numeric`` measures
    tabular figures, as :func:`get_font_measurer` does.

    A variable file measured at two weights gives different advances, so a run
    painted at 600 must be measured at 600 or whatever is positioned against it
    will overlap. Keyed on path *and* weight for the same reason
    :func:`measurer_for_face` is — :func:`_load_measurer` keys on path alone.

    A font's ``weight`` is an unvalidated authored string (no ``Literal``,
    no schema enum — tightening that is a separate, migration-gated change).
    A value that is neither a CSS weight keyword nor numeric (``"semibold"``,
    not a legal CSS font-weight at all) cannot resolve to a ``wght`` axis
    value, but Vega itself does not reject it at paint time either — an
    unparseable ``labelFontWeight``/``titleFontWeight``/``fontWeight``
    simply paints at the browser's default weight. Falling back to the
    unweighted default measurer here matches that paint behavior instead of
    raising on a board that already renders today (repo precedent:
    the KPI and table renderers both ignore a weight outside
    ``VALID_FONT_WEIGHTS`` the same way; this module cannot import that
    frozenset — compile/ layer — without a tach cycle, so the check here is
    structural: keyword-or-numeric, not the same fixed keyword set).
    """
    path = get_font_path(font_family, numeric=numeric)
    if italic and font_family:
        with contextlib.suppress(KeyError):
            path = str(get_face(registry_family(font_family), "italic").measure_path)
    try:
        weight = int(css_weight_to_axis(css_weight))
    except ValueError:
        return _load_measurer(path)
    key = f"{path}|{weight}"
    cached = _face_measurers.get(key)
    if cached is not None:
        return cached
    measurer = FontMeasurer(path, weight=weight)
    measurer.measure("A", 14.0)  # Probe for real availability, as _load_measurer does.
    _face_measurers[key] = measurer
    return measurer


def css_weight_to_axis(weight: str | float) -> float:
    """Convert a CSS ``font-weight`` value to a variable-font ``wght`` axis value."""
    if isinstance(weight, (int, float)):
        return float(weight)
    keyword = _CSS_WEIGHT_KEYWORDS.get(weight.strip().lower())
    if keyword is not None:
        return keyword
    return float(weight)


def _face_for(family: str, style: str, weight: float) -> FontFace | None:
    """Build an mdsvg face for a registry row, instanced at *weight* if variable.

    Returns ``None`` when the family ships no such style — mdsvg then estimates that
    run from the regular face. That is a real loss of precision, but better than
    measuring against a file we do not have.
    """
    try:
        face = get_face(family, style)
    except KeyError:
        return None
    # Only variable faces carry a weight range, and asking a static file to instance
    # a wght axis it does not have is a caller error mdsvg raises on.
    return FontFace(
        path=str(face.measure_path),
        weight=weight if face.weight_range is not None else None,
    )


def markdown_font_faces(font_family: str, style: MdsvgStyle) -> FontFaces:
    """Build the set of faces mdsvg should measure for a render in *style*.

    Takes the whole style rather than loose weights so the measured faces cannot
    drift from the weights that style will paint with.

    Each run is measured against the file it will be painted from rather than scaled
    off the regular face by a constant. That matters more than it sounds: mdsvg's
    fallback ratios assume bold is ~21% wider and italic ~8% wider, while the real
    faces measure bold at ~3% wider and Source Serif italic at ~14% *narrower*.
    """
    primary = registry_family(font_family)
    # mdsvg spells "no explicit weight" as None, which leaves the browser on its
    # default of 400 — so that is the weight we measure.
    text_weight = style.font_weight
    text_axis = css_weight_to_axis(400.0 if text_weight is None else text_weight)
    bold_axis = css_weight_to_axis(style.bold_font_weight)

    regular = _face_for(primary, "normal", text_axis)
    if regular is None:
        # Family is not vendored, so the browser will paint it from a system font we
        # cannot read. get_font_path resolves the same stand-in measurement has always
        # used; there is no better answer available.
        regular = FontFace(path=get_font_path(font_family))

    # Empty heading_font_family means the heading rule inherits font_family (mdsvg's
    # own contract on the field), so the heading face is the same font file as
    # `regular` — but still instanced at its own heading_axis (heading_font_weight),
    # not text_axis, so it is not simply `regular` again. Passing it through anyway
    # keeps this branch symmetric with the family-override case rather than
    # special-casing "no override" as `heading=None`.
    heading_family = style.heading_font_family or font_family
    heading_axis = css_weight_to_axis(style.heading_font_weight)
    heading_primary = registry_family(heading_family)
    heading = _face_for(heading_primary, "normal", heading_axis)
    if heading is None:
        heading = FontFace(path=get_font_path(heading_family))

    return FontFaces(
        regular=regular,
        bold=_face_for(primary, "normal", bold_axis),
        italic=_face_for(primary, "italic", text_axis),
        bold_italic=_face_for(primary, "italic", bold_axis),
        mono=FontFace(path=str(get_face(SOURCE_CODE_PRO_FONT_FAMILY).measure_path)),
        heading=heading,
    )
