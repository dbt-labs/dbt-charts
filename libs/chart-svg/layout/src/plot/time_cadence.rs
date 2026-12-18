//! The label cadence of a time axis over a calendar grain: which grain the labels are written in,
//! which periods carry one, and how a crowded axis resolves (years thinned, parity, a tilt).
//!
//! Size-free: the verdict depends on the card's usable width, never on the plot the gutters leave.
//!
//! Over daily data the native labels are tried first: the day numbers, then the Mondays'
//! (`submonth_candidate_fits`), and when neither clears and the data holds fewer than two month
//! starts, the Mondays alone, tilted rather than thinned. Weekly data over bucket-aligned marks (a
//! bar's, `Crowding::bucket_aligned`) takes the same rungs, its own weeks standing for the Mondays;
//! over a line's weekly data, with fewer than two month openers, the native day
//! labels are judged as a flat, parity or tilted row (`generic_layout`). Every other case walks the
//! bucketed
//! ladder from the label grain.

use bind::context::Context;
use bind::temporal::TimeUnit;
use bind::time_format::AuthoredTimeFormat;
use board_model::style::font::LetterCase;
use diagnostic::{diag, Diagnostic};
use crate::plot::tilt::{fits_flat, pick_tilt, tilt_or_flat};
use crate::time_labels::{
    self, visibility_fits,
    generic_layout, is_opener, openers_at, pair_reach,
    submonth_candidate_indices, walk_label_cadence_ladder, YEAR_STEPS,
};
use measure::shaped::{Font, FontBook};

/// The spaces a clipped edge period's label
/// needs beyond its text, and a context row's between neighbors.
pub(crate) const LABEL_GAP_SPACES: f64 = 1.0;

/// The pixels a ladder rung's neighboring
/// labels (and their year rows) keep clear of each other, on top of their half widths.
pub(crate) const TEMPORAL_LABEL_GAP_PX: f64 = 8.0;

/// The label spacing past which a rung that fits is only a fallback.
pub(crate) const SPARSE_CEILING_PX: f64 = 90.0;

/// The spaces a day number needs beside its neighbor.
pub(crate) const LABEL_GAP_SPACES_NUMERIC: f64 = 2.0;

/// The width the cadence and tilt verdicts read for `text`: the shaped advance in the painted
/// face ([`FontBook::run`]), the same measure the drawn ink, gutters and positions use.
pub fn decision_width(book: &FontBook, text: &str, font: &Font) -> Result<f64, Diagnostic> {
    book.run(text, font).map(|run| run.advance).map_err(diag::err_internal)
}

pub(crate) type Date = (i32, u8, u8);

/// The rows a label paints: its own text and its context.
pub type Rows = (String, String);

/// What the cadence ladder settled on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cadence {
    /// The vocabulary labels are written in.
    pub format: TimeUnit,
    /// The grain whose period openers carry a label.
    pub visibility: TimeUnit,
    /// At year cadence, only years divisible by this are labeled.
    pub year_step: i32,
    /// Vega's own `labelOverlap: parity` thins what is drawn.
    pub parity: bool,
    pub angle: f64,
    /// The labels measured when every enabled strategy was tried and they still collide.
    pub collision: Option<usize>,
}

impl Cadence {
    /// The labels fit only by hiding some, tilting or colliding: an interval axis never takes it.
    pub fn thinned(&self) -> bool {
        self.year_step > 1 || self.parity || self.angle != 0.0 || self.collision.is_some()
    }
}

/// How the axis resolves crowding, as its style sets it.
#[derive(Debug, Clone, Copy)]
pub struct Crowding<'a> {
    /// `overlap.skip`: the ladder may step to a coarser grain.
    pub skip: bool,
    /// `overlap.tilt` with its angles, shallowest first.
    pub tilt: Option<&'a [f64]>,
    /// The width the crowding is judged against: the card's width times the theme's usable ratio.
    pub usable_width: f64,
    /// `labels.flush`: an edge label within this many pixels of a range end anchors on it, reserving
    /// its full width from it; `None` centers every label.
    pub flush: Option<f64>,
    pub font_size: f64,
    /// The marks span buckets, as a bar's do
    /// (`bar/time_x.rs:468`; a line or area never sets it, `temporal.rs:1442`). A weekly axis then
    /// tries its native week labels as a daily one does (`resolve_vega_label_layout`, `temporal.rs:1486`).
    pub bucket_aligned: bool,
}

/// What prints a label's text: the board language's quarter words, `labels.font.case` and the
/// author's own time format, which replaces every row with one of its own (`label_rows`,
/// `temporal.rs`).
#[derive(Clone, Copy)]
pub struct Words<'a> {
    pub case: LetterCase,
    pub format: Option<AuthoredTimeFormat<'a>>,
}

type Measure<'a> = &'a mut dyn FnMut(&str) -> Result<f64, Diagnostic>;

/// The cadence of labels written in `format` over `span`, every bucket of a `data` grain from the
/// data's first to its last (`resolve_vega_label_layout`, a line or area's continuous scale).
/// `label_auto`: no `labels.time_unit` was authored (or the one authored named no period the data
/// spans), so daily and weekly data try their native labels before the bucketed ladder.
pub fn resolve(context: &Context,
    span: &[Date],
    data: TimeUnit,
    format: TimeUnit,
    label_auto: bool,
    fiscal_start: u8,
    crowding: &Crowding,
    words: &Words,
    measure: Measure,
) -> Result<Cadence, Diagnostic> {
    let ladder = Ladder {
        dates: span,
        data,
        fiscal_start,
        crowding,
        words,
    };
    if span.len() < 2 {
        return Ok(ladder.plain(format));
    }
    // An authored time format skips the native day and week rungs (`resolve_label_visibility`:
    // `authored.is_none()`): its text enters the bucketed ladder at the data's own grain.
    let label_auto = label_auto && words.format.is_none();
    match data {
        TimeUnit::YearMonthDate if label_auto => ladder.submonth(context, measure),
        TimeUnit::YearWeek if label_auto && crowding.bucket_aligned => ladder.submonth(context, measure),
        TimeUnit::YearWeek if label_auto => ladder.weekly(context, format, measure),
        _ => ladder.resolve(context, format, measure),
    }
}

/// The labels `cadence` draws over `span` (`build_temporal_labels`): the dates that open its
/// visibility grain (every `year_step`-th year at year cadence), each with the rows it paints. The
/// first, the span's earliest, carries the axis's context row.
pub fn labeled(context: &Context,
    span: &[Date],
    data: TimeUnit,
    cadence: &Cadence,
    fiscal_start: u8,
    crowding: &Crowding,
    words: &Words,
) -> Result<Vec<(usize, Rows)>, Diagnostic> {
    let ladder = Ladder {
        dates: span,
        data,
        fiscal_start,
        crowding,
        words,
    };
    ladder
        .openers(cadence.visibility, cadence.year_step)
        .into_iter()
        .enumerate()
        .map(|(k, at)| Ok((at, ladder.rows(context, at, cadence.format, k == 0)?)))
        .collect()
}

struct Ladder<'a> {
    dates: &'a [Date],
    data: TimeUnit,
    fiscal_start: u8,
    crowding: &'a Crowding<'a>,
    words: &'a Words<'a>,
}

impl Ladder<'_> {
    fn band(&self) -> f64 {
        self.crowding.usable_width / self.dates.len() as f64
    }

    /// Every label of `format` drawn flat, none thinned.
    fn plain(&self, format: TimeUnit) -> Cadence {
        Cadence {
            format,
            visibility: format,
            year_step: 1,
            parity: false,
            angle: 0.0,
            collision: None,
        }
    }

    /// The rungs a daily or bucket-aligned weekly axis tries before the bucketed ladder: the day
    /// numbers (daily data only), then the weeks'.
    fn native_candidates(&self) -> &'static [TimeUnit] {
        if self.data == TimeUnit::YearMonthDate {
            &[TimeUnit::YearMonthDate, TimeUnit::YearWeek]
        } else {
            &[TimeUnit::YearWeek]
        }
    }

    /// Daily data, or weekly data over bucket-aligned marks, labels unset (`resolve_vega_label_layout`'s
    /// first native branch): the day numbers (daily only), then the weeks' (the Mondays' over daily
    /// data), when each clears; else the month ladder when two month starts are there to promote to;
    /// else the weeks alone, tilted rather than thinned. A span holding no Monday is refused, except on a
    /// fiscal board, whose days stand as they are ([`Self::crowded`]).
    fn submonth(&self, context: &Context, measure: Measure) -> Result<Cadence, Diagnostic> {
        for &candidate in self.native_candidates() {
            if self.candidate_fits(context, candidate, measure)? {
                return Ok(self.plain(candidate));
            }
        }
        if self.openers(TimeUnit::YearMonth, 1).len() >= 2 {
            return self.resolve(context, TimeUnit::YearMonth, measure);
        }
        let mondays = submonth_candidate_indices(self.dates, self.data, TimeUnit::YearWeek);
        if mondays.is_empty() {
            // A fiscal board's first day names its month beside the day, so its days stop clearing on cards a
            // calendar board's still clear on: they stand, crowded as any row is, where a calendar axis is refused.
            if self.fiscal_start != 1 {
                return self.crowded(context, TimeUnit::YearMonthDate, measure);
            }
            return Err(Diagnostic::refused(
                "a continuous daily axis spanning no Monday has no weekly rung",
            ));
        }
        let widths = mondays
            .iter()
            .map(|&i| measure(&self.dates[i].2.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let band = self.crowding.usable_width / widths.len() as f64;
        let (angle, fits) = tilt_or_flat(&widths, band, self.crowding.tilt, self.crowding.font_size, fits_flat(&widths, band));
        Ok(Cadence {
            angle,
            collision: (!fits).then_some(widths.len()),
            ..self.plain(TimeUnit::YearWeek)
        })
    }

    /// Whether `candidate`'s labels over daily dates clear each other (`submonth_candidate_fits`):
    /// the day-number row and the context row (month, year) are each their own clearance, a pair's
    /// [`pair_reach`] plus one gap against the calendar distance between them.
    fn candidate_fits(&self, context: &Context, candidate: TimeUnit, measure: Measure) -> Result<bool, Diagnostic> {
        let indices = submonth_candidate_indices(self.dates, self.data, candidate);
        if indices.is_empty() {
            return Ok(false);
        }
        let space = measure(" ")?;
        let (mut day_row, mut context_row) = (Vec::new(), Vec::new());
        for (position, &index) in indices.iter().enumerate() {
            let (day, context) = label_rows(context,
                self.dates[index],
                candidate,
                position == 0,
                self.fiscal_start,
                self.words,
            )?;
            day_row.push((index, day));
            if !context.is_empty() {
                context_row.push((index, context));
            }
        }
        let band = self.band();
        for (row, gap) in [
            (day_row, LABEL_GAP_SPACES_NUMERIC * space),
            (context_row, LABEL_GAP_SPACES * space),
        ] {
            for pair in row.windows(2) {
                let (&(i, ref left), &(j, ref right)) = (&pair[0], &pair[1]);
                let (wi, wj) = (measure(left)?, measure(right)?);
                if self.reach(i, j, wi, wj, candidate) + gap > (j - i) as f64 * band {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Weekly data, labels unset (the second native branch): with two month openers to promote to,
    /// the month ladder; else the day labels as they stand, each as wide as its widest row plus a
    /// space. (They are also kept when the labels are in the day grain and clear, which
    /// `label_auto` over weekly data never is.)
    fn weekly(&self, context: &Context, format: TimeUnit, measure: Measure) -> Result<Cadence, Diagnostic> {
        if self.openers(TimeUnit::YearMonth, 1).len() >= 2 {
            return self.resolve(context, TimeUnit::YearMonth, measure);
        }
        self.crowded(context, format, measure)
    }

    /// Every label of `format` as it stands, each as wide as its widest row plus a space, thinned or tilted where
    /// they crowd.
    fn crowded(&self, context: &Context, format: TimeUnit, measure: Measure) -> Result<Cadence, Diagnostic> {
        let gap = measure(" ")?;
        let mut gapped = |text: &str| Ok(measure(text)? + gap);
        let widths = (0..self.dates.len())
            .map(|at| Self::token_width(&self.rows(context, at, format, at == 0)?, format, &mut gapped))
            .collect::<Result<Vec<_>, _>>()?;
        self.generic(format, &widths)
    }

    fn generic(&self, format: TimeUnit, widths: &[f64]) -> Result<Cadence, Diagnostic> {
        let Crowding { skip, tilt, usable_width, font_size, .. } = *self.crowding;
        let layout = generic_layout(widths, usable_width, skip, tilt.is_some(), tilt, font_size)
            .map_err(diag::err_internal)?;
        Ok(Cadence {
            parity: layout.parity,
            angle: layout.angle,
            collision: layout.collision,
            ..self.plain(format)
        })
    }

    fn resolve(&self, context: &Context, format: TimeUnit, measure: Measure) -> Result<Cadence, Diagnostic> {
        let Crowding {
            skip,
            tilt,
            usable_width,
            font_size,
            ..
        } = *self.crowding;
        let (visibility, year_step, fits) = self.walk(context, format, measure)?;
        // At year cadence every visible tick is a January: the vocabulary is the bare year.
        let promoted = if visibility == TimeUnit::Year {
            TimeUnit::Year
        } else {
            format
        };
        let cadence = |parity, angle, collision| Cadence {
            format: promoted,
            visibility,
            year_step,
            parity,
            angle,
            collision,
        };
        if fits {
            return Ok(cadence(false, 0.0, None));
        }
        // A year axis too dense for flat labels climbs the year steps tilted before it leaves the
        // thinning to Vega's parity pass, which would keep a tick and a gridline at every year.
        if let (Some(angles), true, TimeUnit::Year) = (tilt, skip, visibility) {
            for step in YEAR_STEPS {
                let stepped = self.openers(visibility, step);
                if stepped.len() < 2 {
                    continue;
                }
                let widths = self.widths(context, &stepped, TimeUnit::Year, measure)?;
                let pick = pick_tilt(
                    &widths,
                    usable_width / widths.len() as f64,
                    angles,
                    font_size,
                );
                if pick.fits {
                    return Ok(Cadence {
                        format: TimeUnit::Year,
                        year_step: step,
                        ..cadence(false, pick.angle, None)
                    });
                }
            }
        }
        // The widths the tilt is measured on are every other opener's at year cadence, a halving
        // that never changes what is drawn: the drawn set stays every opener, thinned by Vega. They
        // are every date that opens the grain, not one per period: a year of daily rows opens on
        // each of its first seven days.
        let mut visible: Vec<usize> = (0..self.dates.len())
            .filter(|&i| self.opens(i, visibility))
            .collect();
        let parity = skip && visibility == TimeUnit::Year;
        if parity {
            visible = visible.into_iter().step_by(2).collect();
        }
        let widths = self.widths(context, &visible, promoted, measure)?;
        let band = usable_width / widths.len().max(1) as f64;
        let (angle, fits) = tilt_or_flat(&widths, band, tilt, font_size, parity && fits_flat(&widths, band));
        Ok(Cadence {
            year_step: 1,
            ..cadence(parity, angle, (!fits).then_some(widths.len()))
        })
    }

    /// The finest rung from `format` coarser whose openers clear, at year cadence measured in the
    /// bare-year vocabulary.
    fn walk(
        &self, context: &Context,
        format: TimeUnit,
        measure: Measure,
    ) -> Result<(TimeUnit, i32, bool), Diagnostic> {
        walk_label_cadence_ladder(
            self.dates,
            self.data,
            format,
            self.band(),
            self.fiscal_start,
            self.crowding.skip,
            &mut |labeled, vocabulary| self.clears(context, labeled, vocabulary, measure),
        )
    }

    fn opens(&self, at: usize, label: TimeUnit) -> bool {
        let (y, m, d) = self.dates[at];
        is_opener(y, m, d, self.data, label, self.fiscal_start)
    }

    fn openers(&self, label: TimeUnit, year_step: i32) -> Vec<usize> {
        openers_at(self.dates, self.data, label, year_step, self.fiscal_start)
    }

    /// The rows one label paints at `dates[at]`, the first label of the axis carrying the year.
    fn rows(
        &self, context: &Context,
        at: usize,
        vocabulary: TimeUnit,
        first: bool,
    ) -> Result<(String, String), Diagnostic> {
        label_rows(context,
            self.dates[at],
            vocabulary,
            first,
            self.fiscal_start,
            self.words,
        )
    }

    /// The width a label of `rows` reserves: row one alone for a month or
    /// quarter, whose year row has its own clearance; the widest row for the others.
    fn token_width(
        rows: &(String, String),
        vocabulary: TimeUnit,
        measure: Measure,
    ) -> Result<f64, Diagnostic> {
        let width = measure(&rows.0)?;
        if matches!(vocabulary, TimeUnit::YearMonth | TimeUnit::YearQuarter) || rows.1.is_empty() {
            return Ok(width);
        }
        Ok(width.max(measure(&rows.1)?))
    }

    fn widths(
        &self, context: &Context,
        labeled: &[usize],
        vocabulary: TimeUnit,
        measure: Measure,
    ) -> Result<Vec<f64>, Diagnostic> {
        labeled
            .iter()
            .enumerate()
            .map(|(k, &at)| {
                Self::token_width(&self.rows(context, at, vocabulary, k == 0)?, vocabulary, measure)
            })
            .collect()
    }

    fn reach(&self, i: usize, j: usize, wi: f64, wj: f64, vocabulary: TimeUnit) -> f64 {
        pair_reach(
            i,
            j,
            wi,
            wj,
            self.dates,
            self.data,
            vocabulary,
            self.crowding.flush.is_some(),
            self.fiscal_start,
        )
    }

    /// Every neighboring pair of `labeled` clears by its reach (`temporal_visibility_fits`).
    fn clears(
        &self, context: &Context,
        labeled: &[usize],
        vocabulary: TimeUnit,
        measure: Measure,
    ) -> Result<bool, Diagnostic> {
        let mut text_width = |text: &str| measure(text).map_err(|error| error.to_string());
        visibility_fits(context,
            labeled,
            self.dates,
            self.data,
            vocabulary,
            self.band(),
            self.crowding.flush.is_some(),
            self.fiscal_start,
            self.words.format,
            &mut text_width,
        )
        .map_err(diag::err_internal)
    }
}

/// The two rows a tick of `grain` paints (`format_label`): the grain's own text and its context,
/// the year for a month or quarter that opens a fiscal year or is the axis's first, the month for
/// a day or week that opens one (with the year when it opens a year too). On a board whose fiscal
/// year does not start in January a day or week names its month in its own text, and its context is
/// the fiscal year alone.
pub fn label_rows(context: &Context,
    date: Date,
    grain: TimeUnit,
    first: bool,
    fiscal_start: u8,
    words: &Words,
) -> Result<Rows, Diagnostic> {
    let (row_one, row_two) = time_labels::label_rows(context, date.0, date.1, date.2, grain, first, fiscal_start, words.format).map_err(diag::err_internal)?;
    Ok((cased(words.case, &row_one)?, cased(words.case, &row_two)?))
}

/// `labels.font.case` over axis text: only `upper` and `lower` change what is painted and
/// measured (`label_case`).
pub(crate) fn cased(case: LetterCase, text: &str) -> Result<String, Diagnostic> {
    match case {
        LetterCase::Upper => display_text::case::apply_case(text, "upper").map_err(diag::err_internal),
        LetterCase::Lower => display_text::case::apply_case(text, "lower").map_err(diag::err_internal),
        _ => Ok(text.to_string()),
    }
}
