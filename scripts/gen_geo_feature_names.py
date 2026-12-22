"""Write the `name` of each bundled state and country from the standard code tables.

The maps are `src/dbt_charts/core/render/geo/`'s.

`us-10m.json` names its states by FIPS code from the Census Bureau's state table.
`world-110m.json` and `world-50m.json` name their countries by ISO 3166-1 numeric code
with Unicode CLDR 49's English territory names: CLDR's numeric-to-region code mapping
picks the region, and its name is CLDR's short form (`<code>-alt-short`, e.g. "UK",
"Bosnia") where CLDR has one, else CLDR's standard name ("Congo - Kinshasa"). CLDR's
`-alt-variant` forms are not used: they mix former and endonym names ("Swaziland",
"Naoero") with everyday ones. A feature with no code (Natural Earth's -99) stays
unnamed; any other code a table lacks is an error. Everything else in each file is
left byte for byte as it was.

Run: ``uv run python dbt-charts/scripts/gen_geo_feature_names.py``
"""

from __future__ import annotations

import json
import urllib.request
from pathlib import Path

GEO = Path(__file__).parent.parent / "src/dbt_charts/core/render/geo"
CENSUS_STATES = "https://www2.census.gov/geo/docs/reference/state.txt"
CLDR = "https://raw.githubusercontent.com/unicode-org/cldr-json/49.0.0/cldr-json"
CLDR_TERRITORIES = f"{CLDR}/cldr-localenames-full/main/en/territories.json"
CLDR_CODES = f"{CLDR}/cldr-core/supplemental/codeMappings.json"
NO_CODE = -99


def _fetch(url: str) -> str:
    with urllib.request.urlopen(url, timeout=30) as response:
        return response.read().decode("utf-8")


def state_names() -> dict[int, str]:
    rows = [line.split("|") for line in _fetch(CENSUS_STATES).splitlines()[1:] if line]
    return {int(row[0]): row[2] for row in rows}


def country_names() -> dict[int, str]:
    names = json.loads(_fetch(CLDR_TERRITORIES))["main"]["en"]["localeDisplayNames"]
    territories = names["territories"]
    codes = json.loads(_fetch(CLDR_CODES))["supplemental"]["codeMappings"]
    return {
        int(mapping["_numeric"]): territories.get(
            f"{region}-alt-short", territories[region]
        )
        for region, mapping in codes.items()
        if "_numeric" in mapping and region in territories
    }


def name_features(file: str, obj: str, names: dict[int, str]) -> None:
    path = GEO / file
    raw = path.read_text(encoding="utf-8")
    topology = json.loads(raw)
    for feature in topology["objects"][obj]["geometries"]:
        code = feature["id"]
        if code == NO_CODE:
            continue
        if code not in names:
            raise SystemExit(
                f"{file}: {obj} feature {code} has no name in its code table"
            )
        feature["properties"] = {**feature.get("properties", {}), "name": names[code]}
    text = json.dumps(topology, separators=(",", ":"), ensure_ascii=False)
    path.write_text(text + ("\n" if raw.endswith("\n") else ""), encoding="utf-8")


if __name__ == "__main__":
    name_features("us-10m.json", "states", state_names())
    countries = country_names()
    name_features("world-110m.json", "countries", countries)
    name_features("world-50m.json", "countries", countries)
