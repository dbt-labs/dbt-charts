# Sources

## nps_visits.parquet

Monthly recreation visits to ten national parks, January 2015 through December
2024: 1,200 rows of `month, park, region, visits`.

- **Source:** National Park Service, IRMA visitation statistics,
  <https://irmaservices.nps.gov/v3/rest/stats/visitation?unitCodes=GRSM,GRCA,ZION,YELL,ROMO,YOSE,ACAD,GRTE,OLYM,GLAC&startMonth=1&startYear=2015&endMonth=12&endYear=2024>
- **Retrieved:** 2026-12-07
- **License:** US federal government work, public domain.
- `month` is the first day of the month; `park` is the NPS unit name.
- `visits` is the NPS `RecreationVisitors` count (non-recreation visits are left out).
- `region` is our own broad grouping, not an NPS administrative region:
  East (Acadia, Great Smoky Mountains), Southwest (Grand Canyon, Zion),
  Rocky Mountains (Yellowstone, Grand Teton, Glacier, Rocky Mountain),
  Pacific (Yosemite, Olympic).

Rebuild it from the raw download with `dbt-charts/scripts/build_nps_visits.py`.
