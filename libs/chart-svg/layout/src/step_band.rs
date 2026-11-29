//! The drawing law of a literal `curve: step` over a band x (`step_band.py`): each row stands on its band's two
//! edges and a null row breaks the path. One law for the engine's plateau lines and chart-renderer's line.


/// Where a band-step row's two vertices sit across its band: the whole band,
/// or — `connect: false` — each plateau's inset share of it
/// (`step_band.py`'s `offset_range`).
pub fn band_step_edges(plateau_share: f64) -> (f64, f64) {
    let inset = (1.0 - plateau_share) / 2.0;
    (inset, 1.0 - inset)
}

/// Where a band-step row's two vertices stand across a band `bandwidth` wide centered on `center`: `plateau_share` is the
/// share of the band a disconnected plateau spans (1 for a connected step).
pub fn band_step_pair(center: f64, bandwidth: f64, plateau_share: f64) -> [f64; 2] {
    let (lo, hi) = band_step_edges(plateau_share);
    [center - bandwidth / 2.0 + bandwidth * lo, center - bandwidth / 2.0 + bandwidth * hi]
}

/// `fit_dash_to_plateau`: the dashes rescaled so a plateau `span` pixels wide (`bandwidth * disconnected_width`) holds
/// whole periods less the trailing gap ([`crate::dash::fit`], open), ink on both its edges.
/// The `stroke-dasharray` value of a foreground line, fitted to the plateau when `plateau_span` is the pixel width of a
/// disconnected step's plateau.
pub fn dasharray(dashes: &[f64], plateau_span: Option<f64>) -> String {
    // A list with no ink is not rescaled, so its authored lengths cross JSON as they are.
    let computed = plateau_span.is_some() && dashes.iter().step_by(2).sum::<f64>() != 0.0;
    match plateau_span {
        Some(span) => crate::dash::svg_value(&crate::dash::fit(dashes, span, false), computed),
        None => crate::dash::svg_value(dashes, false),
    }
}

/// What a series holds at one band, in the order its path walks them.
pub enum Cell {
    /// No row: the walk skips it and the path goes on.
    Absent,
    /// A row whose y is null: the path breaks here.
    Null,
    /// A row's two vertices, on its band's edges.
    Pair([(f64, f64); 2]),
}

/// The runs of a band-step path. Connected, a run extends through every band until a null; `disconnected`, every
/// band is its own run (production's per-band `detail` split).
pub fn band_step_runs(cells: impl IntoIterator<Item = Cell>, disconnected: bool) -> Vec<Vec<(f64, f64)>> {
    let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut open = false;
    for cell in cells {
        match cell {
            Cell::Absent => {}
            Cell::Null => open = false,
            Cell::Pair(pair) => match runs.last_mut().filter(|_| open && !disconnected) {
                Some(run) => run.extend(pair),
                None => {
                    runs.push(pair.to_vec());
                    open = true;
                }
            },
        }
    }
    runs
}
