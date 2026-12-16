"""Build the recipes' `nps_visits` table from an IRMA visitation download.

The input is the JSON the NPS IRMA stats service returns for the ten parks below,
January 2015 through December 2024 (the URL is in SOURCES.md beside the output).
Run with `python -I` so nothing beside the download can shadow an import:

    uv run python -I dbt-charts/scripts/build_nps_visits.py visitation.json \
        dbt-charts/src/dbt_charts/ai/examples/recipes/nps_visits.parquet
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
from pathlib import Path
from typing import Any

import duckdb

# Our own broad grouping, not an NPS administrative region.
REGIONS = {
    "ACAD": "East",
    "GRSM": "East",
    "GRCA": "Southwest",
    "ZION": "Southwest",
    "YELL": "Rocky Mountains",
    "GRTE": "Rocky Mountains",
    "GLAC": "Rocky Mountains",
    "ROMO": "Rocky Mountains",
    "YOSE": "Pacific",
    "OLYM": "Pacific",
}
YEARS = range(2015, 2025)

Row = tuple[dt.date, str, str, int]


def build_rows(
    raw: list[dict[str, Any]],  # type-state: explicit_any — untrusted JSON records
) -> list[Row]:
    """`(month, park, region, visits)` rows, one per park-month, or raise."""
    rows: dict[tuple[str, dt.date], Row] = {}
    for record in raw:
        code = record["UnitCode"]
        year = record["Year"]
        month = record["Month"]
        visits = record["RecreationVisitors"]
        name = record["UnitName"]
        if code not in REGIONS:
            raise ValueError(f"unexpected unit code {code!r}")
        if not (isinstance(year, int) and isinstance(month, int)):
            raise ValueError(f"{code}: non-integer year/month {year!r}/{month!r}")
        if not (isinstance(visits, int) and visits >= 0):
            raise ValueError(f"{code} {year}-{month}: bad visits {visits!r}")
        if not (isinstance(name, str) and name.endswith(" NP")):
            raise ValueError(f"{code}: unexpected unit name {name!r}")
        first = dt.date(year, month, 1)
        if (code, first) in rows:
            raise ValueError(f"{code} {first}: duplicate row")
        rows[(code, first)] = (first, name, REGIONS[code], visits)
    expected = len(REGIONS) * len(YEARS) * 12
    if len(rows) != expected or {d.year for _, d in rows} != set(YEARS):
        raise ValueError(f"expected {expected} park-months 2015-2024, got {len(rows)}")
    return sorted(rows.values(), key=lambda row: (row[1], row[0]))


def main() -> None:
    parser = argparse.ArgumentParser(description="Build nps_visits.parquet.")
    parser.add_argument("raw_json", type=Path)
    parser.add_argument("out_parquet", type=Path)
    args = parser.parse_args()
    rows = build_rows(json.loads(args.raw_json.read_text(encoding="utf-8")))
    conn = duckdb.connect(":memory:")
    conn.execute(
        "CREATE TABLE nps_visits "
        "(month DATE, park VARCHAR, region VARCHAR, visits INTEGER)"
    )
    conn.executemany("INSERT INTO nps_visits VALUES (?, ?, ?, ?)", rows)
    conn.execute(
        f"COPY (SELECT * FROM nps_visits ORDER BY park, month) "
        f"TO '{args.out_parquet}' (FORMAT parquet)"
    )
    print(f"wrote {len(rows)} rows to {args.out_parquet}")


if __name__ == "__main__":
    main()
