//! Variable controls chrome.
//!
//! `presets` holds daterange preset names, each checked against the preset grammar
//! (`parse_daterange_preset`) as it is read.

use crate::primitives::BorderStyle;
use crate::string_enum;
use crate::style::font::FontStyle;
use crate::style::page::InputStyle;
use model_core::{Cx, FromNode, Leaf, Merge, Node, ReadScalar, Scalar, Spell, TypeExpr};
use model_derive::Model;

string_enum!(
    /// Variables strip placement: `inline` shares the title's line, `block` is a band of its own, `float` a chip.
    VariablesPosition { Block = "block", Inline = "inline", Float = "float" }
);

string_enum!(
    /// How a daterange offers its presets.
    PresetsDisplay { Buttons = "buttons", Menu = "menu" }
);

string_enum!(
    /// Where a control's label sits in an inline or block strip: `above` its field or `beside` it.
    LabelPlacement { Beside = "beside", Above = "above" }
);

string_enum!(
    /// What a button row does when it is wider than its slot.
    ButtonsOverflow { Menu = "menu", Wrap = "wrap" }
);

/// Per-label font substyle for variable controls.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct VariablesLabelStyle {
    /// Variable label font style overrides.
    #[model(inherit_slot = "Style.variables.font")]
    pub font: FontStyle,
}

/// Per-value font substyle for variable controls.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct VariablesValueStyle {
    /// Variable value font style overrides.
    #[model(inherit_slot = "Style.variables.font")]
    pub font: FontStyle,
}

/// Unselected or hint text in variable inputs, lighter than the selected value.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct VariablesPlaceholderStyle {
    /// Variable placeholder-text font style overrides.
    #[model(inherit_slot = "Style.variables.font")]
    pub font: FontStyle,
}

/// Daterange preset names, at least one. Python's renderer states a variadic tuple as its minimum
/// length alone, with no `type` or `items`.
#[derive(Debug, Clone, PartialEq)]
pub struct Presets(pub Vec<String>);

impl ReadScalar for Presets {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        let items = <Vec<String> as FromNode>::whole(node, cx)?;
        if items.is_empty() {
            cx.invalid(
                node.span,
                "Tuple should have at least 1 item after validation, not 0",
            );
            return None;
        }
        if let Some(why) = items.iter().find_map(|name| crate::preset::refusal(name)) {
            cx.invalid(node.span, format!("Value error, {why}"));
            return None;
        }
        Some(Self(items))
    }
}

impl Spell for Presets {
    fn spell(&self) -> serde_json::Value {
        self.0.spell()
    }
}

impl FromNode for Presets {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for Presets {
    type Whole = Presets;
    type Patch = Option<Presets>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Keyed(
        &model_core::Keywords::at_least_items(1),
        &TypeExpr::Scalar(Scalar::Json),
    );
}
model_core::build_leaf!(Presets);

/// Variable controls chrome. `input.background` styles the inputs only: the
/// strip itself is transparent and sits on the board canvas.
#[derive(Debug, Clone, PartialEq, Model)]
#[model(constraint(range(compact_height, gt = 0)))]
pub struct VariablesStyle {
    /// Variables strip placement: on one horizontal band with the board title
    /// (inline), in a band of its own below the title and the board text and
    /// above the charts (block), or a chip at the window's top right that
    /// opens the filters on click or hover (float).
    pub position: VariablesPosition,
    /// Whether the filters start folded: an inline or block strip to a caret and a read-out of the set
    /// filters, a float bar to its chip (`false` opens the menu when the page loads). Readers can always
    /// fold and unfold a strip, and open and close the menu.
    #[model(absent = "open for an inline or block strip, closed for a float bar")]
    pub collapsed: Option<bool>,
    /// Bottom padding in pixels added below the inline band.
    pub title_inline_band_bottom_pad: f64,
    /// Gap between variable controls in pixels.
    pub gap: f64,
    /// Where a control's label sits in an inline or block strip: `above` its
    /// field or `beside` it. Only the label moves; both use the same grid.
    pub label_placement: LabelPlacement,
    /// When position is inline: max title column width in px. 0 means no cap.
    pub title_inline_title_max_width: f64,
    /// Variables panel base font style overrides.
    #[model(inherit_slot = "Style.font")]
    pub font: FontStyle,
    /// Variable label typography.
    pub label: VariablesLabelStyle,
    /// Variable value typography.
    pub value: VariablesValueStyle,
    /// Style for unselected/hint text in variable inputs.
    pub placeholder: VariablesPlaceholderStyle,
    /// Height of the variables panel container in pixels.
    pub container_height: f64,
    /// Height in pixels of every control, and of each row of controls, in a
    /// nested board's variable band; a board's own band keeps `input.height`
    /// and `container_height`.
    pub compact_height: f64,
    /// Variables panel border style.
    pub border: BorderStyle,
    /// Gap between label and input within a single control in pixels.
    pub control_gap: f64,
    /// Input control style.
    pub input: InputStyle,
    /// The preset menu every daterange picker offers, in order; a variable's
    /// own `presets:` replaces it.
    pub presets: Presets,
    /// How a daterange offers its presets: `menu` keeps them in the picker's
    /// rail behind the field; `buttons` draws them inline as a row of compact
    /// buttons, so every preset is visible without opening anything.
    pub presets_display: PresetsDisplay,
    /// What a button row does when it is wider than its slot: `menu` draws the
    /// dropdown form instead and reports a render warning; `wrap` flows the
    /// buttons onto further rows.
    pub overflow: ButtonsOverflow,
}
