"""Which authored bounds reach each variable input kind."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Literal


@dataclass(frozen=True)
class InputTraits:
    """``bounds`` is whether ``min``/``max``/``step`` reach the control: ``slider``
    falls back to the theme's range, ``authored`` reads only what the board sets."""

    bounds: Literal["slider", "authored", "none"]


# Every `input:` the grammar names: `test_every_variable_input_type_is_classified`
# compares these keys against `board_grammar()["variable_input_types"]`, so a new
# input kind cannot ship until someone has decided its bounds.
_INPUT_TRAITS: dict[str, InputTraits] = {
    "auto": InputTraits("none"),
    "select": InputTraits("none"),
    "multiselect": InputTraits("none"),
    "radio": InputTraits("none"),
    "date": InputTraits("none"),
    "datepicker": InputTraits("none"),
    "daterange": InputTraits("none"),
    "input": InputTraits("none"),
    "text": InputTraits("none"),
    "textarea": InputTraits("none"),
    "number": InputTraits("authored"),
    "slider": InputTraits("slider"),
    "checkbox": InputTraits("none"),
}


def traits_of(input_type: str) -> InputTraits:
    """The row for one input kind. Raises rather than guessing at an absent one."""
    return _INPUT_TRAITS[input_type]
