"""Jinja templating and SQL parameterization for compile-time rendering.

`jinja.py` finds the variables a template reads and expands query references;
`parameterized.py` renders authored SQL into a parameterized query the execute
adapters can bind safely; `_helpers.py` supplies the lenient undefined and query
namespace it draws on; `variables.py` covers board-variable coercion.
"""
