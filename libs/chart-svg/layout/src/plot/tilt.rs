//! The tilt ladder: whether category labels fit flat in their
//! bands, and the shallowest angle off the theme's ladder whose rotated footprint does. Every
//! axis that tilts its labels (band, point, time) decides through these.

/// The widest adjacent-pair mean advance in a sequence of label widths: a lone label
/// is its own width; otherwise only adjacent pairs' means count, never a single wide label alone.
pub fn max_pair(widths: &[f64]) -> f64 {
    if widths.len() == 1 {
        return widths[0];
    }
    widths.windows(2).map(|w| (w[0] + w[1]) / 2.0).fold(0.0, f64::max)
}

/// True when `widths` fit flat against one already-divided `band`.
pub fn fits_flat(widths: &[f64], band: f64) -> bool {
    widths.is_empty() || max_pair(widths) <= band
}

/// A rung off the tilt ladder: its angle and whether its rotated footprint fits one band (the
/// last rung when none does).
pub struct TiltPick {
    pub angle: f64,
    pub fits: bool,
    /// The widest label's rotated bounding-box height at `angle`: what
    /// the tilt costs below the axis.
    pub block_height: f64,
}

/// The rotated bounding-box height of the widest label, read as one line
/// of text.
pub fn label_block_height(max_width: f64, font_size: f64, angle: f64) -> f64 {
    let (sin, cos) = angle.abs().to_radians().sin_cos();
    max_width * sin + font_size * cos
}

/// Each label's width from `measure`, padded by `gap` (the tilt resolver's word space; an authored angle pads none): the one
/// reading of the widths a tilt is picked from and a bottom strip's tilted axis gap clears.
pub fn padded_widths<T: AsRef<str>>(texts: &[T], gap: f64, mut measure: impl FnMut(&str) -> Result<f64, String>) -> Result<Vec<f64>, String> {
    texts.iter().map(|text| measure(text.as_ref()).map(|width| width + gap)).collect()
}

/// The shallowest ladder angle whose rotated footprint `w·cos + font_size·sin` of the widest
/// label fits one `band`, else the last rung, not fitting; flat when
/// the ladder or the labels are empty. `band` is already divided by `widths.len()`.
pub fn pick_tilt(widths: &[f64], band: f64, increments: &[f64], font_size: f64) -> TiltPick {
    if increments.is_empty() || widths.is_empty() {
        return TiltPick { angle: 0.0, fits: true, block_height: font_size };
    }
    let max_width = widths.iter().cloned().fold(0.0, f64::max);
    let fits = |angle: &&f64| {
        let (sin, cos) = angle.abs().to_radians().sin_cos();
        max_width * cos + font_size * sin <= band
    };
    let (angle, fit) = match increments.iter().find(fits) {
        Some(&angle) => (angle, true),
        None => (increments[increments.len() - 1], false),
    };
    TiltPick { angle, fits: fit, block_height: label_block_height(max_width, font_size, angle) }
}

/// The angle and fit of `widths` on the ladder `tilt`, or flat (angle 0, fitting as `flat_fits`) when the axis has none.
pub fn tilt_or_flat(widths: &[f64], band: f64, tilt: Option<&[f64]>, font_size: f64, flat_fits: bool) -> (f64, bool) {
    match tilt {
        Some(angles) => {
            let pick = pick_tilt(widths, band, angles, font_size);
            (pick.angle, pick.fits)
        }
        None => (0.0, flat_fits),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_label_is_its_own_width_and_pairs_average() {
        assert_eq!(max_pair(&[40.0]), 40.0);
        assert_eq!(max_pair(&[10.0, 30.0, 20.0]), 25.0);
        assert!(fits_flat(&[], 1.0));
        assert!(fits_flat(&[10.0, 30.0], 20.0));
        assert!(!fits_flat(&[10.0, 30.0], 19.9));
    }

    #[test]
    fn the_shallowest_rung_whose_footprint_fits_is_picked() {
        let ladder = [-30.0, -45.0, -90.0];
        let shallow = pick_tilt(&[60.0, 60.0], 100.0, &ladder, 10.0);
        assert_eq!((shallow.angle, shallow.fits), (-30.0, true));
        // 60·cos45 + 10·sin45 = 49.5 fits a 50 band; at 30 degrees the footprint is 57.
        let steeper = pick_tilt(&[60.0], 50.0, &ladder, 10.0);
        assert_eq!((steeper.angle, steeper.fits), (-45.0, true));
        let none = pick_tilt(&[60.0], 5.0, &ladder, 10.0);
        assert_eq!((none.angle, none.fits), (-90.0, false));
        assert!((none.block_height - 60.0).abs() < 1e-9);
        let empty = pick_tilt(&[60.0], 5.0, &[], 10.0);
        assert_eq!((empty.angle, empty.fits, empty.block_height), (0.0, true, 10.0));
    }
}
