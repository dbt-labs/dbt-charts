"""parse — board text → a mapping and its provenance.

`parser` turns YAML text into a mapping, with line-context errors; `markdown_board`
reads a `.md` board through the engine into its board mapping, metadata and chart
fences. `meta` loads the `meta.yml` cascade and `source_map` records
line/column provenance for authored keys.

Modules are imported by path (`core.parse.parser`); nothing is
re-exported here.
"""
