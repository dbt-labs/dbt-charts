"""Compile-time warnings for verbose variable authoring."""

from __future__ import annotations

_INPUT_BOARD = """
variables:
  region:
    input: {input}
    options:
      static: {options}
queries:
  q:
    type: values
    rows:
      - {{x: 1}}
charts:
  c:
    query: q
    type: kpi
    value: x
rows:
  - c
"""
