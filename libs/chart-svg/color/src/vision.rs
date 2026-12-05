//! How alike two colors look, to a typical reader and to a reader with red-green color blindness: CIEDE2000 over
//! CIELAB (D65), after Machado et al.'s full-severity protanopia and deuteranopia matrices, which act on linear sRGB.
//! The arithmetic matches `dbt-charts/scripts/palette_deltae_checker.py`, which gates the house palettes.

use crate::{parse_css_color, srgb_to_linear};

/// The two deficiencies that cover nearly every color-blind reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deficiency {
    Protanopia,
    Deuteranopia,
}

impl Deficiency {
    pub const RED_GREEN: [Deficiency; 2] = [Deficiency::Protanopia, Deficiency::Deuteranopia];

    fn matrix(self) -> [[f64; 3]; 3] {
        match self {
            Deficiency::Protanopia => [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
            Deficiency::Deuteranopia => [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
        }
    }

    /// The reader's name for it, in a warning.
    pub fn reader(self) -> &'static str {
        match self {
            Deficiency::Protanopia => "red-blind (protanopia)",
            Deficiency::Deuteranopia => "green-blind (deuteranopia)",
        }
    }
}

pub type Lab = (f64, f64, f64);

fn linear_to_lab((r, g, b): (f64, f64, f64)) -> Lab {
    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;
    let f = |t: f64| {
        let delta: f64 = 6.0 / 29.0;
        if t > delta.powi(3) {
            t.powf(1.0 / 3.0)
        } else {
            t / (3.0 * delta * delta) + 4.0 / 29.0
        }
    };
    let (fx, fy, fz) = (f(x / 0.95047), f(y), f(z / 1.08883));
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

fn linear_rgb(color: &str) -> Result<(f64, f64, f64), String> {
    let (r, g, b, _) = parse_css_color(color)?;
    Ok((srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)))
}

/// `color` in CIELAB as a reader with `deficiency` sees it; `None` is typical vision.
pub fn lab_seen(color: &str, deficiency: Option<Deficiency>) -> Result<Lab, String> {
    let rgb = linear_rgb(color)?;
    let Some(deficiency) = deficiency else { return Ok(linear_to_lab(rgb)) };
    let m = deficiency.matrix();
    let row = |i: usize| (m[i][0] * rgb.0 + m[i][1] * rgb.1 + m[i][2] * rgb.2).clamp(0.0, 1.0);
    Ok(linear_to_lab((row(0), row(1), row(2))))
}

/// CIEDE2000 color difference (Sharma, Wu and Dalal 2005), with kL = kC = kH = 1.
pub fn ciede2000((l1, a1, b1): Lab, (l2, a2, b2): Lab) -> f64 {
    let c_bar = (a1.hypot(b1) + a2.hypot(b2)) / 2.0;
    let pow25_7 = 25f64.powi(7);
    let g = 0.5 * (1.0 - (c_bar.powi(7) / (c_bar.powi(7) + pow25_7)).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = (a1p.hypot(b1), a2p.hypot(b2));
    let hue = |a: f64, b: f64| if a == 0.0 && b == 0.0 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
    let (h1p, h2p) = (hue(a1p, b1), hue(a2p, b2));
    let chromatic = c1p * c2p != 0.0;
    let dh = if !chromatic {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p - h1p > 180.0 {
        h2p - h1p - 360.0
    } else {
        h2p - h1p + 360.0
    };
    let d_big_h = 2.0 * (c1p * c2p).sqrt() * (dh / 2.0).to_radians().sin();
    let l_bar = (l1 + l2) / 2.0;
    let c_bar_p = (c1p + c2p) / 2.0;
    let h_bar = if !chromatic {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let cos = |deg: f64| deg.to_radians().cos();
    let t = 1.0 - 0.17 * cos(h_bar - 30.0) + 0.24 * cos(2.0 * h_bar) + 0.32 * cos(3.0 * h_bar + 6.0) - 0.20 * cos(4.0 * h_bar - 63.0);
    let d_theta = 30.0 * (-((h_bar - 275.0) / 25.0).powi(2)).exp();
    let r_c = 2.0 * (c_bar_p.powi(7) / (c_bar_p.powi(7) + pow25_7)).sqrt();
    let s_l = 1.0 + 0.015 * (l_bar - 50.0).powi(2) / (20.0 + (l_bar - 50.0).powi(2)).sqrt();
    let s_c = 1.0 + 0.045 * c_bar_p;
    let s_h = 1.0 + 0.015 * c_bar_p * t;
    let r_t = -(2.0 * d_theta).to_radians().sin() * r_c;
    let (dl, dc, dh) = ((l2 - l1) / s_l, (c2p - c1p) / s_c, d_big_h / s_h);
    (dl * dl + dc * dc + dh * dh + r_t * dc * dh).sqrt()
}

/// The red-green deficiency under which `a` and `b` look most alike, and their CIEDE2000 difference there.
pub fn closest_red_green(a: &str, b: &str) -> Result<(Deficiency, f64), String> {
    let mut closest: Option<(Deficiency, f64)> = None;
    for deficiency in Deficiency::RED_GREEN {
        let difference = ciede2000(lab_seen(a, Some(deficiency))?, lab_seen(b, Some(deficiency))?);
        if closest.is_none_or(|(_, least)| difference < least) {
            closest = Some((deficiency, difference));
        }
    }
    closest.ok_or_else(|| "RED_GREEN is not empty".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-4, "{actual} != {expected}");
    }

    // Sharma, Wu and Dalal's published test pairs 1 and 3.
    #[test]
    fn ciede2000_matches_the_published_pairs() {
        close(ciede2000((50.0, 2.6772, -79.7751), (50.0, 0.0, -82.7485)), 2.0425);
        close(ciede2000((50.0, -1.3802, -84.2814), (50.0, 0.0, -82.7485)), 1.0000);
    }

    #[test]
    fn typical_vision_lab_of_red() {
        let (l, a, b) = lab_seen("#ff0000", None).unwrap();
        close(l, 53.2408);
        close(a, 80.0925);
        close(b, 67.2032);
    }

    // Values from `palette_deltae_checker.py`.
    #[test]
    fn red_and_green_collapse_for_a_green_blind_reader() {
        let (deficiency, difference) = closest_red_green("#d62728", "#2ca02c").unwrap();
        assert_eq!(deficiency, Deficiency::Deuteranopia);
        close(difference, 4.6115);
    }

    #[test]
    fn blue_and_orange_stay_apart() {
        let (deficiency, difference) = closest_red_green("#1f77b4", "#ff7f0e").unwrap();
        assert_eq!(deficiency, Deficiency::Protanopia);
        close(difference, 52.2468);
    }
}
