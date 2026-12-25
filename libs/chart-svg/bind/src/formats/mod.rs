//! The formats law: an authored format (a name or the `FormatConfig` mapping, over the
//! board's `style.formats` aliases) to a [`ResolvedFormat`] (d3 spec, affix,
//! notation, and the authored `raw` the house rules key on), the one merge rule that
//! picks a slot's format from its tiers, and the one painter that prints a value
//! through it under the board's number locale ([`locale`]): `resolve_format`, `resolve_format_parts`,
//! the tier merge and `column_format`, and the painter, over plain inputs.
//!
//! A format is **house** when its authored name is one of the engine's predefined
//! number names, and **literal** otherwise (a d3 spec, or a name the board
//! redefined): house formats take the engine's rules (narrative register,
//! sub-unit votes, alignment), a literal spec prints its own characters.
//!
//! `paint.rs` is the bind painter, `locale.rs` the number locale and `lanes.rs` the cut of a
//! KPI headline into lanes. See `docs/laws-shared.md` § Number formatting.

pub mod locale;
mod lanes;
mod paint;
pub use paint::hover_share;
pub mod ruler;
mod wire;

pub use lanes::{
    check_percent_range, format_kpi_parts, py_lstrip, py_rstrip, suffix_at_register, ColumnScale, FormatParts, KpiParts,
    PartsOptions, ScaledColumn,
};
pub use paint::{sign_on_digits, split_si_suffix, DigitRun};

use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use serde::Deserialize;
use std::fmt;

pub use d3rs::format_spec::{is_engine_name, is_time_name, GRAIN_NAMES, TEXT_NAMES};
/// The names that bake the analytic register into themselves.
const ANALYTIC_NAMES: [&str; 2] = ["compact", "currency_compact"];

/// The register an SI letter is spelled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Notation {
    Analytic,
    Narrative,
}

/// The register a hover card spells its magnitudes in, from how many numbers the card prints: one reads as prose
/// (narrative `$33.2k`), several read down as a column (analytic `$33.2K`).
pub fn hover_register(numbers: usize) -> Notation {
    if numbers > 1 { Notation::Analytic } else { Notation::Narrative }
}

/// Where a leading sign sits against the prefix: `−US$500` or `US$−500`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignPlacement {
    AfterPrefix,
    #[default]
    BeforePrefix,
}

/// How a ladder (axis, column, strip) repeats the affix; a per-value painter ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    Anchor,
    Every,
}

impl Notation {
    pub fn as_str(self) -> &'static str {
        match self {
            Notation::Analytic => "analytic",
            Notation::Narrative => "narrative",
        }
    }
}

impl fmt::Display for Notation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for SignPlacement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SignPlacement::AfterPrefix => "after_prefix",
            SignPlacement::BeforePrefix => "before_prefix",
        })
    }
}

impl Repeat {
    pub fn as_str(self) -> &'static str {
        match self {
            Repeat::Anchor => "anchor",
            Repeat::Every => "every",
        }
    }
}

impl fmt::Display for Repeat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A format as the author wrote it: a bare name or spec ([`AuthoredFormat::named`]), or
/// the `FormatConfig` mapping. An empty spec is unset.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredFormat {
    #[serde(default, deserialize_with = "non_empty")]
    pub spec: Option<String>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub notation: Option<Notation>,
    pub sign_placement: Option<SignPlacement>,
    pub repeat: Option<Repeat>,
}

fn non_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|spec| !spec.is_empty()))
}

impl AuthoredFormat {
    /// A format that is only a name or spec.
    pub fn named(spec: &str) -> Self {
        Self { spec: Some(spec.to_string()).filter(|spec| !spec.is_empty()), ..Self::default() }
    }
}

/// One leaf of a block format as one layer states it. A block merges field by field over the blocks
/// below it (nested models merge the same way); a name or a `null` ends every leaf, since a block
/// laid over a bare name replaces it whole and a name over a block replaces the block.
pub fn block_leaf<'a, F: board_model::primitives::FormatUnion, T>(format: model_core::Tri<&'a F>, select: impl FnOnce(&'a Whole) -> &'a model_core::Tri<T>) -> model_core::Tri<&'a T> {
    match format {
        model_core::Tri::Value(spec) => spec.block().map_or(model_core::Tri::Null, |block| select(block).as_ref()),
        model_core::Tri::Null => model_core::Tri::Null,
        model_core::Tri::Unset => model_core::Tri::Unset,
    }
}

/// A family's format slot read over the board tiers that state it, strongest first (a donut's patch,
/// then the pie's): the strongest layer that sets it decides. A name is the whole format, a block
/// merges leaf by leaf over the blocks below it ([`block_leaf`]) and a `null` leaf clears one. The
/// board's family tiers are overlays rebuilt without their nulls, so a `null` format inherits.
pub fn authored_over<F: board_model::primitives::FormatUnion>(layers: &[model_core::Tri<&F>]) -> Option<AuthoredFormat> {
    use model_core::Tri;
    fn walk<'a, F: board_model::primitives::FormatUnion, T>(layers: &[Tri<&'a F>], select: impl Fn(&'a Whole) -> &'a Tri<T>) -> Option<&'a T> {
        layers.iter().find_map(|layer| match block_leaf(layer.clone(), &select) {
            Tri::Value(leaf) => Some(Some(leaf)),
            Tri::Null => Some(None),
            Tri::Unset => None,
        })?
    }
    let at = layers.iter().position(|layer| matches!(layer, Tri::Value(_)))?;
    let layers = &layers[at..];
    if let Some(name) = match layers[0] { Tri::Value(spec) => spec.name(), _ => None } {
        return Some(AuthoredFormat::named(name));
    }
    Some(AuthoredFormat {
        spec: walk(layers, |block| &block.spec).filter(|spec| !spec.is_empty()).cloned(),
        prefix: walk(layers, |block| &block.prefix).cloned(),
        suffix: walk(layers, |block| &block.suffix).cloned(),
        notation: walk(layers, |block| &block.notation).copied().map(notation_of),
        sign_placement: walk(layers, |block| &block.sign_placement).copied().map(sign_placement_of),
        repeat: walk(layers, |block| &block.repeat).copied().map(repeat_of),
    })
}

/// What a `style.formats` alias names: another name or spec, or a mapping.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Alias {
    Spec(String),
    Config(AuthoredFormat),
}

impl Alias {
    fn spec(&self) -> Option<&str> {
        match self {
            Alias::Spec(spec) => Some(spec),
            Alias::Config(config) => config.spec.as_deref(),
        }
    }
}

fn notation_of(notation: board_model::primitives::Notation) -> Notation {
    match notation {
        board_model::primitives::Notation::Analytic => Notation::Analytic,
        board_model::primitives::Notation::Narrative => Notation::Narrative,
    }
}

fn sign_placement_of(placement: board_model::primitives::SignPlacement) -> SignPlacement {
    match placement {
        board_model::primitives::SignPlacement::AfterPrefix => SignPlacement::AfterPrefix,
        board_model::primitives::SignPlacement::BeforePrefix => SignPlacement::BeforePrefix,
    }
}

fn repeat_of(repeat: board_model::primitives::AffixRepeat) -> Repeat {
    match repeat {
        board_model::primitives::AffixRepeat::Anchor => Repeat::Anchor,
        board_model::primitives::AffixRepeat::Every => Repeat::Every,
    }
}

/// A `FormatConfig` mapping as the formats law takes it. An empty spec is unset.
pub fn authored_config(config: &board_model::primitives::FormatConfig) -> AuthoredFormat {
    AuthoredFormat {
        spec: config.spec.clone().filter(|spec| !spec.is_empty()),
        prefix: config.prefix.clone(),
        suffix: config.suffix.clone(),
        notation: config.notation.map(notation_of),
        sign_placement: config.sign_placement.map(sign_placement_of),
        repeat: config.repeat.map(repeat_of),
    }
}

type Patch = model_core::Patch<board_model::primitives::FormatConfig>;
type Whole = <board_model::primitives::FormatConfig as model_core::Leaf>::Whole;

fn leaf<T: Clone>(field: &model_core::Tri<T>) -> Option<T> {
    match field {
        model_core::Tri::Value(value) => Some(value.clone()),
        model_core::Tri::Unset | model_core::Tri::Null => None,
    }
}

/// A `format:` block as the layers merge it: only the leaves it sets. An empty spec is unset.
/// `Patch` and `Whole` carry the same leaves; the macro reads both.
macro_rules! authored_block {
    ($block:expr) => {{
        let block = $block;
        AuthoredFormat {
            spec: leaf(&block.spec).filter(|spec| !spec.is_empty()),
            prefix: leaf(&block.prefix),
            suffix: leaf(&block.suffix),
            notation: leaf(&block.notation).map(notation_of),
            sign_placement: leaf(&block.sign_placement).map(sign_placement_of),
            repeat: leaf(&block.repeat).map(repeat_of),
        }
    }};
}

pub fn authored_patch(block: &Patch) -> AuthoredFormat {
    authored_block!(block)
}

pub fn authored_whole(block: &Whole) -> AuthoredFormat {
    authored_block!(block)
}

/// The aliases of a board's merged `style.formats` patch (`aliases` reads the resolved one).
pub fn aliases_patch(formats: &model_core::Tri<IndexMap<String, Patch>>) -> IndexMap<String, Alias> {
    match formats {
        model_core::Tri::Value(formats) => formats.iter().map(|(name, block)| (name.clone(), Alias::Config(authored_patch(block)))).collect(),
        model_core::Tri::Unset | model_core::Tri::Null => IndexMap::new(),
    }
}

/// The aliases of a board's `style.formats`, as the formats law reads them: each a mapping, which
/// is what Python's `FormatConfig` makes of a bare name too.
pub fn aliases(formats: &Option<IndexMap<String, board_model::primitives::FormatConfig>>) -> IndexMap<String, Alias> {
    formats.iter().flatten().map(|(name, config)| (name.clone(), Alias::Config(authored_config(config)))).collect()
}

/// The board's `style.formats` aliases (none when the board has no table).
#[derive(Clone, Copy)]
pub struct Formats<'a> {
    aliases: Option<&'a IndexMap<String, Alias>>,
    /// The board's number locale, which every number the table paints speaks (its currency has no minor unit
    /// when `whole_currency`: `FormatTable.currency`).
    pub locale: &'a locale::NumberLocale,
}

impl<'a> Formats<'a> {
    /// The table of the board being drawn: its `style.formats` aliases and the currency `locale` carries.
    pub fn new(locale: &'a locale::NumberLocale, aliases: Option<&'a IndexMap<String, Alias>>) -> Self {
        Self { aliases, locale }
    }

    /// The spec the board redefined `name` to, if it did.
    pub fn alias_spec(&self, name: &str) -> Option<String> {
        self.get(name)?.spec().map(str::to_string)
    }

    /// The aliases themselves, for a caller whose closure must own them.
    pub fn aliases(&self) -> Option<&'a IndexMap<String, Alias>> {
        self.aliases
    }

    fn get(&self, name: &str) -> Option<&'a Alias> {
        self.aliases?.get(name)
    }

    /// Whether the board's `style.formats` defines `name`.
    pub fn defines(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// The notation the alias `name` sets, when it is a mapping that sets one.
    pub fn alias_notation(&self, name: &str) -> Option<Notation> {
        self.config(Some(name))?.notation
    }

    /// The mapping `spec` names, if its target is one.
    fn config(&self, spec: Option<&str>) -> Option<&'a AuthoredFormat> {
        match self.get(spec?)? {
            Alias::Config(config) => Some(config),
            Alias::Spec(_) => None,
        }
    }
}

/// A resolved d3 spec plus the affix and notation it cannot carry, and the authored
/// spec (`raw`) house rules key on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedFormat {
    pub spec: String,
    pub prefix: String,
    pub suffix: String,
    pub notation: Option<Notation>,
    /// The register the format's surface spells its magnitude letters in when `notation` names none, decided at bind
    /// from the shape of the set the surface prints (an isolated value reads narrative, a column of numbers analytic).
    /// Kept apart from the authored `notation`, which `has_affix`, `trimmed_house_percent`, `carried` and `digits`
    /// read as "the author asked for this". Set only by [`column_format`], never authored.
    pub register: Option<Notation>,
    pub sign_placement: Option<SignPlacement>,
    pub repeat: Option<Repeat>,
    pub raw: Option<String>,
    /// Set by resolve on a run of value labels that joins its value axis's unit ([`Self::paint_bare`]). Never authored.
    pub bare: Option<BareRun>,
    /// Set by resolve on a run of value labels that each carry their own SI letter ([`Self::paint_house`]). Never authored.
    pub suffixed: Option<d3rs::numeral_scale::SuffixedRun>,
    /// Set by resolve on a line's end values ([`Self::end_values`]): a label outside the run still keeps its integer digits.
    /// Never authored.
    pub keeps_integers: bool,
    /// Set by resolve on value labels whose places their set shares (`shared_places`): the fewest places a label prints,
    /// each printing more only where its raw value has them (`at_value`). Never authored.
    pub places_shared: Option<u32>,
    /// Set by the sub-unit vote on a money set with only a stray value under 1: a value label prints it as a bound
    /// ([`Self::floored`]). Never authored.
    pub floors_under_one: bool,
    /// Set by resolve on the formats of a measure read from a `DECIMAL` column: the decimal places it records
    /// (`rows::recorded_places`). Value labels, hovers and table cells keep them as digits of the number. Never authored.
    pub written: u32,
}

/// A run of value labels printing bare digits in `10^exponent` units (`-2` for percent), no symbol and no letter. The
/// run's ordinary labels (those with `ordinary_digits` integer digits) print at `pad` places, zeros included where they
/// are digits of the raw number (`real_places`); any other label trims its zeros, up to the `decimals` ceiling. Every
/// percent label prints `pad` places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BareRun {
    pub exponent: i32,
    pub decimals: u32,
    pub ordinary_digits: u32,
    pub pad: u32,
}

/// Whether a format takes the engine's rules or prints its own spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatLook {
    House,
    Literal,
}

impl ResolvedFormat {
    /// The format printing a `DECIMAL` column's recorded places, where it is a house number or no format at all: a
    /// percent and an author's own format keep their own.
    pub fn recorded(&self, written: u32) -> ResolvedFormat {
        let unformatted = self.raw.is_none() && self.spec.is_empty();
        let written = if (self.is_house() || unformatted) && !self.spec.ends_with('%') { written } else { 0 };
        ResolvedFormat { written, ..self.clone() }
    }

    /// `raw` names a predefined number format (house rules apply).
    pub fn is_house(&self) -> bool {
        self.raw.as_deref().is_some_and(d3rs::format_spec::is_number_name)
    }

    pub fn look(&self) -> FormatLook {
        if self.is_house() {
            FormatLook::House
        } else {
            FormatLook::Literal
        }
    }

    /// A predefined SI money name (`currency`, `currency_compact`).
    fn is_house_money(&self) -> bool {
        self.raw.as_deref().and_then(d3rs::format::predefined_spec).is_some_and(|house| house.d3.starts_with("$.") && house.d3.ends_with('s'))
    }

    /// A predefined fixed-decimal money name (`currency_whole`, `currency_full`).
    pub fn is_house_fixed_money(&self) -> bool {
        self.is_house() && d3rs::format::parse_parts(&self.spec).is_ok_and(|parts| parts.symbol && parts.type_ == 'f')
    }

    /// `BakedAxis.is_house`: whether axis labels inheriting this format take house
    /// rules, a predefined member whose own spec is SI. Every house raw resolves to
    /// the engine's spec, so `d3rs` parses it.
    pub fn is_house_si(&self) -> bool {
        self.is_house() && d3rs::format::parse_parts(&self.spec).is_ok_and(|parts| parts.type_ == 's')
    }
}

pub use d3rs::format_spec::is_time_format;

/// The predefined name an alias targets, if its target is one.
fn alias_preset<'a>(name: Option<&str>, formats: Formats<'a>) -> Option<&'a str> {
    let target = formats.get(name?)?.spec()?;
    is_engine_name(target).then_some(target)
}

/// A format to its d3 spec ("" for none), through the board's
/// `style.formats` ([`d3rs::format_spec::resolve_spec`]). A grain name the board did not redefine
/// has no spec: refused.
pub fn resolve_format(input: &AuthoredFormat, formats: Formats<'_>) -> Result<String, Diagnostic> {
    let Some(name) = input.spec.as_deref() else {
        return Ok(String::new());
    };
    // `_engine_spec`: `currency_full` under a currency with no minor unit is the engine's own `currency_whole` spec, whatever
    // the board made of that name.
    let whole = |n: &str| {
        let whole = d3rs::format::predefined_spec("currency_whole").map(|spec| spec.d3);
        (formats.locale.whole_currency && n == "currency_full" && !formats.defines(n)).then_some(whole)
    };
    d3rs::format_spec::resolve_spec(name, &|n| whole(n).or_else(|| formats.get(n).map(Alias::spec))).map_err(|_| {
        diag::err_format_grain_name_not_redefined(name, d3rs::format_spec::UNPLACED_SLOT, d3rs::format_spec::grain_strftime(name))
    })
}

/// `get_format_prefix_suffix`: an explicit affix wins over its alias's.
fn prefix_suffix(input: &AuthoredFormat, formats: Formats<'_>) -> (String, String) {
    let (prefix, suffix) = (input.prefix.clone().unwrap_or_default(), input.suffix.clone().unwrap_or_default());
    if !prefix.is_empty() || !suffix.is_empty() {
        return (prefix, suffix);
    }
    match formats.config(input.spec.as_deref()) {
        Some(aliased) => {
            (aliased.prefix.clone().unwrap_or_default(), aliased.suffix.clone().unwrap_or_default())
        }
        None => (String::new(), String::new()),
    }
}

/// `_named_options`: the option the format named `name` carries: its own, else what
/// the name it targets carries in turn, down to the engine's own definition of an
/// engine name. A board's entry wins over the engine's; a name aliased to itself
/// fills what it leaves unset from the engine's definition.
fn named_option<T: Copy>(
    name: &str,
    formats: Formats<'_>,
    own: impl Fn(&AuthoredFormat) -> Option<T>,
    engine: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    let mut seen: Vec<&str> = Vec::new();
    let mut current = name;
    loop {
        if seen.contains(&current) {
            return None;
        }
        let target = formats.get(current);
        if let Some(Alias::Config(config)) = target {
            if let Some(value) = own(config) {
                return Some(value);
            }
        }
        let inner = target.and_then(Alias::spec);
        if target.is_none() || inner == Some(current) {
            return engine(current);
        }
        seen.push(current);
        current = inner?;
    }
}

/// `_resolved_raw`: the identity downstream rules key on. The preset a name resolves
/// to (an alias of a name the board redefined follows the redefinition; a name aliased
/// to itself is the engine's own), the author's literal spec when a board redefined an
/// engine name (so the engine's rules for that name stop applying), else the name itself.
fn resolved_raw(raw: Option<&str>, formats: Formats<'_>) -> Option<String> {
    if let Some(preset) = alias_preset(raw, formats) {
        return if Some(preset) == raw {
            Some(preset.to_string())
        } else {
            resolved_raw(Some(preset), formats)
        };
    }
    let name = raw?;
    match formats.get(name).filter(|_| is_engine_name(name)) {
        None => Some(name.to_string()),
        Some(target) => target.spec().filter(|spec| !spec.is_empty()).map(str::to_string),
    }
}

/// `resolve_format_parts`: the authored spec, prefix, suffix and options resolved; a
/// slot with no spec of its own stays empty ([`column_format`] fills it).
pub fn resolve_format_parts(input: &AuthoredFormat, formats: Formats<'_>) -> Result<ResolvedFormat, Diagnostic> {
    let (prefix, mut suffix) = prefix_suffix(input, formats);
    let raw = resolved_raw(input.spec.as_deref(), formats);
    if prefix.is_empty() && suffix.is_empty() {
        // An authored affix replaces the engine's own unit (`°`).
        if let Some(spec) = raw.as_deref().and_then(d3rs::format::predefined_spec) {
            suffix = spec.suffix.to_string();
        }
    }
    // An unset option follows the name the spec names.
    fn option<T: Copy>(
        authored: Option<T>,
        input: &AuthoredFormat,
        formats: Formats<'_>,
        own: impl Fn(&AuthoredFormat) -> Option<T>,
        engine: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        authored.or_else(|| named_option(input.spec.as_deref()?, formats, own, engine))
    }
    Ok(ResolvedFormat {
        spec: resolve_format(input, formats)?,
        prefix,
        suffix,
        notation: option(input.notation, input, formats, |c| c.notation, |name| {
            ANALYTIC_NAMES.contains(&name).then_some(Notation::Analytic)
        }),
        register: None,
        sign_placement: option(input.sign_placement, input, formats, |c| c.sign_placement, |_| None),
        repeat: option(input.repeat, input, formats, |c| c.repeat, |_| None),
        raw,
        bare: None,
        suffixed: None,
        keeps_integers: false,
        places_shared: None,
        floors_under_one: false,
        written: 0,
    })
}

/// `predefined_formats.is_money_format`: a spec carrying a literal `$`, or an affix
/// naming a currency (a small explicit set; what it cannot identify is not money).
fn is_money_format(format: &ResolvedFormat) -> bool {
    const MONEY_SYMBOLS: &[&str] = &["$", "£", "€", "¥", "₹", "₩", "₽"];
    const MONEY_CODES: &[&str] = &["USD", "GBP", "EUR", "JPY", "CAD", "AUD", "CHF", "CNY", "INR"];
    let affix_is_money = |affix: &str| {
        let stripped = affix.trim();
        !stripped.is_empty()
            && (MONEY_SYMBOLS.iter().any(|symbol| stripped.contains(symbol))
                || MONEY_CODES.contains(&stripped.to_uppercase().as_str()))
    };
    format.spec.contains('$') || affix_is_money(&format.prefix) || affix_is_money(&format.suffix)
}

fn in_sub_unit_band(value: f64) -> bool {
    (d3rs::format::SUB_UNIT_FLOOR..1.0).contains(&value.abs())
}

/// `sub_unit_spec`: the `_full` sibling of an engine SI member, as the board
/// redefined it if it did.
fn sub_unit_spec(raw: &str, formats: Formats<'_>) -> Result<String, Diagnostic> {
    let fallback = d3rs::format::sub_unit_fallback(raw).expect("a member with a sub-unit sibling");
    if formats.get(fallback).is_some() {
        resolve_format(&AuthoredFormat::named(fallback), formats)
    } else {
        Ok(d3rs::format::sub_unit_engine_spec(fallback).to_string())
    }
}

/// `board_sub_unit_specs` (`render/engine.py`): each adaptive format's plain-digit sibling, resolved against
/// the board's formats.
pub fn board_sub_unit_specs(formats: Formats<'_>) -> Result<std::collections::BTreeMap<String, String>, Diagnostic> {
    d3rs::predefined_formats::PREDEFINED_SUB_UNIT_FALLBACK
        .iter()
        .map(|(raw, _)| Ok((raw.to_string(), sub_unit_spec(raw, formats)?)))
        .collect()
}

/// `sub_unit_spec_for_value`: the spec a per-value surface paints `value` with. An
/// engine SI member never prints an SI prefix below 1: in the sub-unit band it prints
/// its `_full` sibling, below that its significant digits, and past the scientific
/// floor its exponential register; zero and everything from 1 up keep `spec`.
pub fn sub_unit_spec_for_value(
    raw: Option<&str>,
    spec: &str,
    value: f64,
    formats: Formats<'_>,
) -> Result<String, Diagnostic> {
    let Some(raw) = raw.filter(|raw| d3rs::format::sub_unit_fallback(raw).is_some()) else {
        return Ok(spec.to_string());
    };
    let sibling = in_sub_unit_band(value) || (spec.contains('$') && d3rs::format::money_prints_cents(value));
    let full = if sibling { sub_unit_spec(raw, formats)? } else { String::new() };
    d3rs::format::sub_unit_spec_for_value(spec, &full, value).map_err(Diagnostic::refused)
}

/// The stray vote ([`d3rs::numeral_scale::has_strays`]) over a money slot: strays keep the slot compact and its value
/// labels bound them (`<$1`); else a value its `_full` sibling shows (half a cent and up) prints that sibling slot-wide. A plain `number` slot keeps its spec and paints its sub-1 values per value
/// ([`sub_unit_spec_for_value`]).
fn vote_sub_unit(format: &mut ResolvedFormat, formats: Formats<'_>, values: &[f64]) -> Result<(), Diagnostic> {
    let raw = format.raw.clone();
    if let Some(raw) = raw.as_deref().filter(|raw| d3rs::format::sub_unit_fallback(raw).is_some()) {
        if is_money_format(format) {
            if d3rs::numeral_scale::has_strays(values) {
                format.floors_under_one = true;
            } else if values.iter().any(|value| in_sub_unit_band(*value)) {
                format.spec = sub_unit_spec(raw, formats)?;
            }
        }
    }
    Ok(())
}

/// Which half of the engine's vocabulary a slot takes by default (`_DEFAULT_NAME`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number,
    Time,
}

impl Kind {
    fn default_name(self) -> &'static str {
        match self {
            Kind::Number => "number",
            Kind::Time => "date_short",
        }
    }
}

/// The formats one slot can take from, strongest first: the chart's own slot, the
/// format a query's `formats:` declares for the column (a name), and the board- or
/// theme-level slot. `None` is a tier that sets nothing; callers pass each tier as its
/// own input and never pre-merge them.
#[derive(Clone, Copy, Default)]
pub struct Tiers<'a> {
    pub own: Option<&'a AuthoredFormat>,
    pub column: Option<&'a AuthoredFormat>,
    pub board: Option<&'a AuthoredFormat>,
    /// The column's type-default name ([`inferred_number_format`]): it replaces the kind's default as the
    /// weakest tier, unless the board redefined that default.
    pub inferred: Option<&'static str>,
}

/// `inferred_number_format`: `year` for a column named for one whose cells are all
/// whole numbers in 1000-2999, `integer` for any column of whole numbers, else no type to speak of.
pub fn inferred_number_format(name: &str, cells: &[Option<&serde_json::Number>]) -> Option<&'static str> {
    let mut whole = Vec::new();
    for cell in cells.iter().flatten() {
        if !(cell.is_i64() || cell.is_u64()) {
            return None;
        }
        whole.push(cell.as_i64());
    }
    if whole.is_empty() {
        return None;
    }
    let year = name.to_lowercase().contains("year") && whole.iter().all(|cell| cell.is_some_and(|whole| (1000..=2999).contains(&whole)));
    Some(if year { "year" } else { "integer" })
}

/// A tier that spells a look of the other kind has nothing to say about this slot's
/// values. A text name belongs to neither kind.
fn is_other_kind(fields: &ResolvedFormat, kind: Kind) -> bool {
    !fields.spec.is_empty()
        && !TEXT_NAMES.contains(&fields.spec.as_str())
        && is_time_format(&fields.spec) != (kind == Kind::Time)
}

fn fill(own: &str, lower: &str) -> String {
    if own.is_empty() { lower } else { own }.to_string()
}

/// The tiers `_merge_tiers` keeps, strongest first, each resolved: the first is the slot's own
/// whatever its kind, a later one that spells the other kind is dropped.
pub fn tier_fields(kind: Kind, tiers: Tiers<'_>, formats: Formats<'_>) -> Result<Vec<ResolvedFormat>, Diagnostic> {
    let mut resolved = Vec::new();
    for (position, tier) in [tiers.own, tiers.column, tiers.board].into_iter().enumerate() {
        let Some(tier) = tier else { continue };
        let fields = resolve_format_parts(tier, formats)?;
        if position == 0 || !is_other_kind(&fields, kind) {
            resolved.push(fields);
        }
    }
    Ok(resolved)
}

/// `_merge_tiers`: each field comes from the strongest tier that sets it. The first tier
/// is the slot's own and keeps whatever kind it is; the later ones are defaults for a
/// column with none of its own, and one that spells the other kind contributes nothing,
/// affix included. The default for the kind joins as the weakest tier only when no tier
/// sets a spec, so a tier that names its own spec never inherits the default's affix.
fn merge_tiers(
    kind: Kind,
    tiers: Tiers<'_>,
    formats: Formats<'_>,
    engine_default: Option<&str>,
) -> Result<ResolvedFormat, Diagnostic> {
    let mut resolved = tier_fields(kind, tiers, formats)?;
    if resolved.iter().all(|tier| tier.spec.is_empty()) {
        let name = kind.default_name();
        // A board that redefined the default prints it as written, whatever the type.
        let inferred = tiers.inferred.filter(|_| !formats.defines(name));
        let mut default = resolve_format_parts(&AuthoredFormat::named(inferred.unwrap_or(name)), formats)?;
        if let Some(instead) = engine_default.filter(|_| inferred.is_none() && default.raw.as_deref() == Some(name)) {
            // The destination's name resolves through the board like any other, so a
            // board that redefined it (affix included) prints it whole.
            let instead = resolve_format_parts(&AuthoredFormat::named(instead), formats)?;
            default = ResolvedFormat {
                raw: instead.raw.clone().filter(|raw| !raw.is_empty()),
                prefix: fill(&instead.prefix, &default.prefix),
                suffix: fill(&instead.suffix, &default.suffix),
                notation: instead.notation.or(default.notation),
                sign_placement: instead.sign_placement.or(default.sign_placement),
                repeat: instead.repeat.or(default.repeat),
                spec: instead.spec,
                ..ResolvedFormat::default()
            };
        }
        resolved.push(default);
    }
    let weakest = resolved.last().expect("a default joins when no tier is set");
    let spec_tier = resolved.iter().find(|tier| !tier.spec.is_empty()).unwrap_or(weakest);
    let text = |field: fn(&ResolvedFormat) -> &String| {
        resolved.iter().map(field).find(|value| !value.is_empty()).cloned().unwrap_or_default()
    };
    Ok(ResolvedFormat {
        spec: spec_tier.spec.clone(),
        raw: spec_tier.raw.clone(),
        prefix: text(|f| &f.prefix),
        suffix: text(|f| &f.suffix),
        notation: resolved.iter().find_map(|f| f.notation),
        register: None,
        sign_placement: resolved.iter().find_map(|f| f.sign_placement),
        repeat: resolved.iter().find_map(|f| f.repeat),
        bare: None,
        suffixed: None,
        keeps_integers: false,
        places_shared: None,
        floors_under_one: false,
        written: 0,
    })
}

/// `column_format`: the format a value of `kind` gets in one slot, `tiers` over the
/// board's default for the kind (`number` or `date_short` through `formats`, so a name
/// the board redefined supplies spec, affix and notation together). `engine_default` is
/// a destination's policy for the engine's own default (a donut total says `integer`);
/// it never replaces a board's redefinition of the default. `register` is the destination's register when the format
/// sets no `notation`. The spec is then voted over `values`.
pub fn column_format(
    kind: Kind,
    tiers: Tiers<'_>,
    formats: Formats<'_>,
    engine_default: Option<&str>,
    register: Option<Notation>,
    values: &[f64],
) -> Result<ResolvedFormat, Diagnostic> {
    let mut format = merge_tiers(kind, tiers, formats, engine_default)?;
    format.register = register;
    vote_sub_unit(&mut format, formats, values)?;
    Ok(format)
}

/// `ALL_PREDEFINED_NAMES` less the natives, sorted: what a slot that cannot carry a native may name.
pub fn non_native_names() -> Vec<String> {
    use d3rs::predefined_formats::{PREDEFINED_NATIVE, PREDEFINED_SPECS, PREDEFINED_TIME_SPECS};
    let mut names: Vec<String> = PREDEFINED_SPECS.iter().map(|spec| spec.name).chain(PREDEFINED_TIME_SPECS.iter().map(|(name, _)| *name)).chain(TEXT_NAMES.iter().copied()).filter(|name| !PREDEFINED_NATIVE.contains(name)).map(str::to_string).collect();
    names.sort();
    names.dedup();
    names
}

/// `ALL_PREDEFINED_NAMES`: the engine's number, time and text format names.
pub fn is_predefined_name(name: &str) -> bool {
    use d3rs::predefined_formats::{PREDEFINED_NATIVE, PREDEFINED_SPECS, PREDEFINED_TIME_SPECS};
    PREDEFINED_SPECS.iter().any(|spec| spec.name == name)
        || PREDEFINED_NATIVE.contains(&name)
        || PREDEFINED_TIME_SPECS.iter().any(|(spec, _)| *spec == name)
        || TEXT_NAMES.contains(&name)
}

/// `_check_percent_range`'s threshold: a positive share or rate past it is a forgotten ÷100; a negative one is a real loss.
const PERCENT_RANGE_THRESHOLD: f64 = 10.0;

/// `format_value`: one number through `format` over the board's default for a
/// number: an engine native as its own digits and unit, else the d3 spec the value
/// takes (its sub-unit sibling below 1), in the format's register (a house format always has one). A non-delta percent of 10 or more is
/// `ERR-PERCENT-RANGE`.
pub fn format_value(
    value: f64,
    format: &AuthoredFormat,
    formats: Formats<'_>,
    locale: &locale::NumberLocale,
) -> Result<String, Diagnostic> {
    let parts = column_format(Kind::Number, Tiers { own: Some(format), ..Tiers::default() }, formats, None, Some(Notation::Analytic), &[])?;
    paint_parts(value, &parts, formats, locale)
}

/// [`format_value`] over a format already resolved: an axis' own, which `format_value` takes back as authored.
pub fn paint_parts(
    value: f64,
    parts: &ResolvedFormat,
    formats: Formats<'_>,
    locale: &locale::NumberLocale,
) -> Result<String, Diagnostic> {
    if let Some((number, unit)) = d3rs::native::predefined_native(&parts.spec, value).map_err(Diagnostic::refused)? {
        return Ok(format!("{}{number}{unit}{}", parts.prefix, parts.suffix));
    }
    let spec = sub_unit_spec_for_value(parts.raw.as_deref(), &parts.spec, value, formats)?;
    if spec.ends_with('%') && !spec.starts_with('+') && value >= PERCENT_RANGE_THRESHOLD {
        return Err(diag::err_percent_range(value, spec));
    }
    let notation = if parts.is_house() { Some(parts.registered()?) } else { parts.notation };
    parts.paint_as(locale, &spec, notation, value)
}
