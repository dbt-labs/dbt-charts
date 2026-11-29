//! A table's natural width: what a board with no authored width hugs. The one copy of the laws under it, which the
//! engine's table and `chart-renderer table-width` both ask: the auto columns' natural widths, the hug solve over px
//! and percent pins, the pager band, and the width they compose to. Callers read their own style and measure their
//! own text; what reaches here is numbers and an advance function.

use d3rs::py_float::py_float_sum;

use bind::bound::ColumnWidth;

use super::pager::window;
use super::COMPACT_DEMAND_CEILING;

/// An authored column `width:`: a px number, or a fraction of the final budget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pin {
    Px(f64),
    Percent(f64),
}

impl Pin {
    /// A bound column's `width`: a percent is the fraction it names.
    pub fn of(width: ColumnWidth) -> Pin {
        match width {
            ColumnWidth::Pixels(px) => Pin::Px(px),
            ColumnWidth::Percent(percent) => Pin::Percent(percent / 100.0),
        }
    }

    /// layout.rs:`parse_column_width`: the pixels the pin takes of a `budget`, a percent as that share of it.
    pub fn resolve(self, budget: f64) -> f64 {
        match self {
            Pin::Px(px) => px,
            Pin::Percent(fraction) => budget * fraction,
        }
    }
}

/// One column's inputs to the natural width.
#[derive(Clone, Copy, Debug)]
pub struct NaturalColumn {
    pub pin: Option<Pin>,
    /// A px `max_width`; a percentage one is relative to the final width, unknown while hugging, so the caller
    /// passes none.
    pub max_width: Option<f64>,
    pub spark: bool,
    pub demand: f64,
    pub header_demand: f64,
    pub word_floor: f64,
}

/// An auto column's demand raised to its word floor, folded in because a column narrower than its widest token
/// splits that word mid-glyph. A declared `max_width` is the hard bound; a floor never overrides it.
pub fn auto_column_demand(demand: f64, floor: f64, cap: Option<f64>) -> f64 {
    let floor_bounded = cap.map_or(floor, |m| floor.min(m));
    demand.max(floor_bounded).max(1.0)
}

/// Compact when the demand fits the ceiling or the column owns a spark config, which owns its width whatever its
/// text demands.
pub fn is_compact_column(demand: f64, spark: bool) -> bool {
    spark || demand <= COMPACT_DEMAND_CEILING
}

/// The least width that shows an auto column in full: its demand raised to the word floor, compact columns inflated
/// by `content_headroom` when text columns exist, at least the one-line header plus both cell paddings. Only a text
/// column is capped by `max_width`: the allocator pins a compact column at its demand regardless of it.
pub fn natural_auto_width(demand: f64, is_text: bool, text_columns_exist: bool, header_demand: f64, cap: Option<f64>, content_headroom: f64, cell_pad: f64) -> f64 {
    let factor = if text_columns_exist { 1.0 + content_headroom } else { 1.0 };
    let width = if is_text { demand } else { demand * factor };
    let width = width.max(header_demand + 2.0 * cell_pad);
    match cap {
        Some(cap) if is_text => width.min(cap),
        _ => width,
    }
}

/// One auto column's widths: its demand raised to its word floor (`base`, what the allocator starts from when the
/// budget is short), its natural width, and whether it is a text column (past the compact ceiling).
pub struct Natural {
    pub base: f64,
    pub width: f64,
    pub text: bool,
}

/// Each auto column's [`Natural`], in order.
pub fn natural_auto_widths<'c>(auto: impl IntoIterator<Item = &'c NaturalColumn>, content_headroom: f64, cell_pad: f64) -> Vec<Natural> {
    let auto: Vec<&NaturalColumn> = auto.into_iter().collect();
    let base: Vec<f64> = auto.iter().map(|c| auto_column_demand(c.demand, c.word_floor, c.max_width)).collect();
    let is_text: Vec<bool> = auto.iter().zip(&base).map(|(c, &d)| !is_compact_column(d, c.spark)).collect();
    let text_columns_exist = is_text.iter().any(|&t| t);
    auto.iter()
        .zip(base.iter().zip(&is_text))
        .map(|(c, (&base, &text))| Natural { base, width: natural_auto_width(base, text, text_columns_exist, c.header_demand, c.max_width, content_headroom, cell_pad), text })
        .collect()
}

/// The data-column budget at which the allocator never overflows. Px pins as written, each auto column at its
/// natural width, `%` pins solving against the rest (`S / (1 - p)`). `None` when there is nothing to hug: `%` pins
/// total 100% or more, or no column carries a width of its own.
pub fn natural_content_width(columns: &[NaturalColumn], content_headroom: f64, cell_pad: f64) -> Option<f64> {
    hug_width(columns, |auto| natural_auto_widths(auto.iter().copied(), content_headroom, cell_pad).into_iter().map(|natural| natural.width).collect())
}

/// Each auto column's natural width and whether it is compact, in column order; `None` for a pinned column.
pub fn natural_auto_layout(columns: &[NaturalColumn], content_headroom: f64, cell_pad: f64) -> Vec<Option<(f64, bool)>> {
    let mut widths = natural_auto_widths(columns.iter().filter(|c| c.pin.is_none()), content_headroom, cell_pad).into_iter();
    columns.iter().map(|c| if c.pin.is_none() { widths.next().map(|natural| (natural.width, !natural.text)) } else { None }).collect()
}

/// The data-column budget below which a column would have to break a word: px pins as written, each auto column at
/// its word floor (capped by its `max_width`; a spark column at its demand), `%` pins solving against the rest.
/// `None` where [`natural_content_width`] has nothing to hug.
pub fn minimum_content_width(columns: &[NaturalColumn]) -> Option<f64> {
    hug_width(columns, |auto| {
        auto.iter()
            .map(|c| {
                // The same 1px floor `auto_column_demand` gives the preferred width, so a minimum exists wherever a preferred width does.
                if c.spark {
                    c.demand.max(1.0)
                } else {
                    auto_column_demand(0.0, c.word_floor, c.max_width)
                }
            })
            .collect()
    })
}

/// The one hug solve: px pins as written, the auto columns at the widths `auto_widths` gives them, `%` pins solving
/// against the rest (`S / (1 - p)`).
fn hug_width(columns: &[NaturalColumn], auto_widths: impl FnOnce(&[&NaturalColumn]) -> Vec<f64>) -> Option<f64> {
    let mut pinned_px = 0.0_f64;
    let mut percent = 0.0_f64;
    let mut auto: Vec<&NaturalColumn> = Vec::new();
    for column in columns {
        match column.pin {
            Some(Pin::Px(width)) => pinned_px += width,
            Some(Pin::Percent(fraction)) => percent += fraction,
            None => auto.push(column),
        }
    }
    if percent >= 1.0 {
        return None;
    }
    let rest = pinned_px + py_float_sum(&auto_widths(&auto));
    (rest > 0.0).then(|| rest / (1.0 - percent))
}

/// layout.rs:`grow_toward_header_width`. Covers each column's header gap first (proportionally when the surplus cannot
/// cover them all), then spreads any residual over 0.1 proportionally to width. Production sums its columns in the order
/// of their source names, and a float sum depends on its order, so `names` order the columns here too.
pub fn grow_toward_header(widths: &mut [f64], names: &[&str], header_demands: &[f64], surplus: f64) {
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&i| names[i]);
    let gaps: Vec<f64> = order.iter().map(|&i| if header_demands[i] > widths[i] { header_demands[i] - widths[i] } else { 0.0 }).collect();
    let total_gap = py_float_sum(&gaps.iter().copied().filter(|&g| g > 0.0).collect::<Vec<_>>());
    if total_gap > surplus {
        for (&i, gap) in order.iter().zip(&gaps) {
            if *gap > 0.0 {
                widths[i] += surplus * (gap / total_gap);
            }
        }
        return;
    }
    for (&i, gap) in order.iter().zip(&gaps) {
        widths[i] += gap;
    }
    let residual = surplus - total_gap;
    if residual <= 0.1 {
        return;
    }
    let total = py_float_sum(&order.iter().map(|&i| widths[i]).collect::<Vec<_>>());
    for &i in &order {
        widths[i] += residual * (widths[i] / total);
    }
}

/// layout.rs:`scale_to_budget_holding_floors`. `demands` shrunk to `budget` by one common factor, a wrapping text column
/// (`held` holds its word floor) keeping that floor when the held floors fit the budget and the other columns sharing the
/// rest: a text column squeezed under its widest word breaks it mid-glyph, where a numeric one just narrows. Floors that
/// do not all fit leave every column on the common factor. Sums run in `names` order, as production's `BTreeMap` does.
pub fn scale_holding_floors(demands: &[f64], held: &[Option<f64>], names: &[&str], budget: f64) -> Vec<f64> {
    let mut order: Vec<usize> = (0..demands.len()).collect();
    order.sort_by_key(|&i| names[i]);
    let total = |active: &[usize]| py_float_sum(&order.iter().filter(|i| active.contains(i)).map(|&i| demands[i]).collect::<Vec<_>>());
    let held_total = py_float_sum(&order.iter().filter_map(|&i| held[i]).collect::<Vec<_>>());
    if held_total > budget {
        let scale = budget / total(&order);
        return demands.iter().map(|d| d * scale).collect();
    }
    let mut out = vec![0.0; demands.len()];
    let mut active = order.clone();
    let mut room = budget;
    loop {
        let scale = room / total(&active);
        let squeezed: Vec<usize> = active.iter().copied().filter(|&i| held[i].is_some_and(|floor| demands[i] * scale < floor)).collect();
        if squeezed.is_empty() {
            for &i in &active {
                out[i] = demands[i] * scale;
            }
            return out;
        }
        for i in squeezed {
            let floor = held[i].expect("a squeezed column is held");
            active.retain(|&seen| seen != i);
            room -= floor;
            out[i] = floor;
        }
        if active.is_empty() {
            return out;
        }
    }
}

/// What [`scroll_plan`] decides: the budget the columns are allocated in, and each compact auto column's index with the
/// width it is pinned at.
#[derive(Debug, PartialEq)]
pub struct ScrollPlan {
    pub budget: f64,
    pub compact: Vec<(usize, f64)>,
}

/// layout.rs:`scroll_plan`. Under `column_layout.overflow: scroll` a slot narrower than the columns allocates them the width
/// they need instead, and the table scrolls inside its slot. `None` when the columns fit, or when none is compact (the
/// slot then allocates as usual). Otherwise the compact auto columns pin at their natural width, a long header on two
/// lines (`wrap_headers` shortens the header demands), and a wrapping text column (`wrap`) stays elastic down to the
/// compact ceiling or its longest word, so the budget grows past the slot only once those floors are reached. Wrapped
/// headers that leave the slot room to spare get it back through [`grow_toward_header`] (`names` are the columns' source names), unless a text
/// column is there to take it; a `%` pin takes its share of the slot, so the compact columns grow by the rest.
pub fn scroll_plan<E>(
    columns: &mut [NaturalColumn],
    slot: f64,
    content_headroom: f64,
    cell_pad: f64,
    wrap: bool,
    names: &[&str],
    wrap_headers: impl FnOnce(&mut [NaturalColumn]) -> Result<(), E>,
) -> Result<Option<ScrollPlan>, E> {
    if natural_content_width(columns, content_headroom, cell_pad).is_none_or(|needed| needed <= slot) {
        return Ok(None);
    }
    let one_line: Vec<f64> = columns.iter().map(|c| c.header_demand + 2.0 * cell_pad).collect();
    wrap_headers(columns)?;
    let mut compact = Vec::new();
    let mut elastic = false;
    for (index, layout) in natural_auto_layout(columns, content_headroom, cell_pad).into_iter().enumerate() {
        match layout {
            Some((width, true)) => compact.push((index, width)),
            Some((_, false)) => elastic = true,
            None => {}
        }
    }
    if wrap {
        for column in columns.iter_mut().filter(|c| c.pin.is_none()) {
            let demand = auto_column_demand(column.demand, column.word_floor, column.max_width);
            if !is_compact_column(demand, column.spark) {
                let ceiling = COMPACT_DEMAND_CEILING.max(column.word_floor);
                column.max_width = Some(column.max_width.map_or(ceiling, |cap| cap.min(ceiling)));
            }
        }
    }
    let needed = natural_content_width(columns, content_headroom, cell_pad);
    if let Some(spare) = needed.map(|n| slot - n).filter(|&s| s > 0.0 && !elastic) {
        let percent: f64 = columns.iter().filter_map(|c| match c.pin {
            Some(Pin::Percent(share)) => Some(share),
            _ => None,
        }).sum();
        let mut widths: Vec<f64> = compact.iter().map(|&(_, width)| width).collect();
        let compact_names: Vec<&str> = compact.iter().map(|&(i, _)| names[i]).collect();
        let targets: Vec<f64> = compact.iter().map(|&(i, _)| one_line[i]).collect();
        grow_toward_header(&mut widths, &compact_names, &targets, spare * (1.0 - percent));
        compact.iter_mut().zip(widths).for_each(|(pinned, width)| pinned.1 = width);
    }
    Ok((!compact.is_empty()).then(|| ScrollPlan { budget: needed.map_or(slot, |n| n.max(slot)), compact }))
}

/// The prev/next and ellipsis slots of a pager, a share of its item width.
pub const PAGINATOR_AUX_SLOT_RATIO: f64 = 0.66;

/// The table width at which the row label and the pager both fit on every page: the widest label (the widest page
/// window) plus the padding the label sits in. The renderer drops the label when it would touch the right-anchored
/// pager. `advance` measures a string in the pager's face.
pub fn paginator_band_width(advance: impl Fn(&str) -> Result<f64, String>, item_width: f64, total_rows: usize, page_rows: usize, padding: f64) -> Result<f64, String> {
    if page_rows == 0 {
        return Err("table: pagination.page_rows must be at least 1".into());
    }
    let total_pages = total_rows.div_ceil(page_rows) as i64;
    let label_w = advance(&format!("{total_rows}\u{2013}{total_rows} / {total_rows}"))?;
    let aux_slot_w = item_width * PAGINATOR_AUX_SLOT_RATIO;
    let two_digit_w = advance("00")?;
    // Windows differ in their ellipses and in the digit width of their page labels, and the widest is not always at
    // either end, so every page's window is measured.
    let mut slot_widths = std::collections::HashMap::new();
    let mut pager_w = 0.0_f64;
    for page in 1..=total_pages {
        let mut slots = vec![aux_slot_w];
        for item in window(page, total_pages) {
            slots.push(match item {
                Some(p) => match slot_widths.get(&p) {
                    Some(w) => *w,
                    None => {
                        let w = item_width + (advance(&p.to_string())? - two_digit_w).max(0.0);
                        slot_widths.insert(p, w);
                        w
                    }
                },
                None => aux_slot_w,
            });
        }
        slots.push(aux_slot_w);
        pager_w = pager_w.max(py_float_sum(&slots));
    }
    Ok(padding + label_w + pager_w)
}

/// What a board can hug a table to: the narrowest it breaks no word at, and the width at which every column shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hug {
    pub min: f64,
    pub preferred: f64,
}

/// The width a table hugs to: its columns' [`natural_content_width`] and [`minimum_content_width`] plus `extra`
/// (the row-number column, the outer padding and the scrollbar's band), the preferred one no narrower than the
/// pager's `band`. `None` with nothing to hug.
pub fn hug(columns: &[NaturalColumn], content_headroom: f64, cell_pad: f64, extra: f64, band: Option<f64>) -> Result<Option<Hug>, String> {
    let Some(content) = natural_content_width(columns, content_headroom, cell_pad) else { return Ok(None) };
    let minimum = minimum_content_width(columns).ok_or("table: a width to hug has no minimum width")?;
    let columns_width = content + extra;
    Ok(Some(Hug { min: minimum + extra, preferred: band.map_or(columns_width, |band| columns_width.max(band)) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(demand: f64, word_floor: f64, max_width: Option<f64>, spark: bool) -> NaturalColumn {
        NaturalColumn { pin: None, max_width, spark, demand, header_demand: 0.0, word_floor }
    }

    fn pinned(pin: Pin) -> NaturalColumn {
        NaturalColumn { pin: Some(pin), ..auto(0.0, 0.0, None, false) }
    }

    #[test]
    fn a_px_pin_counts_as_written() {
        assert_eq!(minimum_content_width(&[pinned(Pin::Px(100.0))]), Some(100.0));
    }

    #[test]
    fn a_percent_pin_solves_against_the_rest() {
        let columns = [pinned(Pin::Px(100.0)), pinned(Pin::Percent(0.5))];
        assert_eq!(minimum_content_width(&columns), Some(200.0));
    }

    #[test]
    fn an_auto_column_counts_at_its_word_floor_not_its_demand() {
        assert_eq!(minimum_content_width(&[auto(200.0, 80.0, None, false)]), Some(80.0));
    }

    #[test]
    fn a_max_width_caps_the_word_floor() {
        assert_eq!(minimum_content_width(&[auto(200.0, 80.0, Some(50.0), false)]), Some(50.0));
    }

    #[test]
    fn a_spark_column_counts_at_its_demand() {
        assert_eq!(minimum_content_width(&[auto(60.0, 20.0, None, true)]), Some(60.0));
    }

    #[test]
    fn the_columns_add_up() {
        let columns = [pinned(Pin::Px(100.0)), auto(200.0, 80.0, Some(50.0), false), auto(200.0, 80.0, None, false), auto(60.0, 20.0, None, true)];
        assert_eq!(minimum_content_width(&columns), Some(290.0));
    }

    /// Whatever `natural_content_width` can hug, the minimum can too: an auto column with no word floor still takes
    /// the 1px `auto_column_demand` floors it at.
    #[test]
    fn a_floorless_auto_column_still_has_a_minimum() {
        let columns = [auto(0.0, 0.0, None, false)];
        assert!(natural_content_width(&columns, 0.0, 0.0).is_some());
        assert_eq!(minimum_content_width(&columns), Some(1.0));
    }

    #[test]
    fn the_pager_band_widens_the_hug_and_the_edges_add_to_both() {
        let columns = [pinned(Pin::Px(100.0))];
        assert_eq!(hug(&columns, 0.0, 0.0, 10.0, None).unwrap(), Some(Hug { min: 110.0, preferred: 110.0 }));
        assert_eq!(hug(&columns, 0.0, 0.0, 10.0, Some(300.0)).unwrap(), Some(Hug { min: 110.0, preferred: 300.0 }));
    }

    #[test]
    fn percent_pins_past_the_whole_leave_nothing_to_hug() {
        assert_eq!(hug(&[pinned(Pin::Percent(1.0))], 0.0, 0.0, 0.0, None).unwrap(), None);
    }

    /// Three pages show whole in every window, each in an item-width slot (one digit is narrower than the two the slot
    /// holds), between the prev and next slots, after the label and the padding.
    #[test]
    fn the_band_is_the_padding_the_label_and_the_widest_windows_slots() {
        let ten_a_char = |text: &str| -> Result<f64, String> { Ok(text.chars().count() as f64 * 10.0) };
        let band = paginator_band_width(ten_a_char, 20.0, 30, 10, 8.0).unwrap();
        assert_eq!(band, 8.0 + 100.0 + 2.0 * 20.0 * PAGINATOR_AUX_SLOT_RATIO + 3.0 * 20.0);
    }

    #[test]
    fn a_page_size_of_zero_is_refused() {
        assert!(paginator_band_width(|_| Ok(1.0), 20.0, 10, 0, 0.0).is_err());
    }
}
