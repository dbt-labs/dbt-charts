//! vega-util's zoom space: the lift a scale's domain is padded and panned in, and the ground back.

use crate::js_math::js_sign;
use crate::scale::Transform;

/// vega-util's lift into a scale's zoom space and the ground back (`zoomLog`,
/// `zoomPow`, `zoomSymlog`, and the identity of `zoomLinear`): d3's transform,
/// a log domain read through the sign of its first end.
pub fn lift_ground(
    transform: Transform,
    domain0: f64,
) -> (impl Fn(f64) -> f64, impl Fn(f64) -> f64) {
    let sign = if matches!(transform, Transform::Log { .. }) {
        js_sign(domain0)
    } else {
        1.0
    };
    (
        move |x| transform.apply(false, sign * x),
        move |x| sign * transform.undo(false, x),
    )
}

/// Vega's `padDomain` (vega-encode, over vega-util's `zoomLinear`, `zoomLog`,
/// `zoomPow` and `zoomSymlog`): the domain widened about its center, in the
/// scale's lifted space, so its ends sit `pad` pixels inside a range `pw` wide.
pub fn pad_domain((lo, hi): (f64, f64), pw: f64, pad: f64, transform: Transform) -> (f64, f64) {
    if pad <= 0.0 {
        return (lo, hi);
    }
    let (lift, ground) = lift_ground(transform, lo);
    let frac = pw / (pw - 2.0 * pad);
    let (d0, d1) = (lift(lo), lift(hi));
    let center = (d0 + d1) / 2.0;
    (ground(center + (d0 - center) * frac), ground(center + (d1 - center) * frac))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// vega-util's `zoomLinear`/`zoomLog`/`zoomPow`/`zoomSymlog` at `frac = 100 / (100 - 2 * 10)`,
    /// run in node.
    #[test]
    fn pad_domain_zooms_in_the_scale_s_lifted_space() {
        let pad = |domain, transform| pad_domain(domain, 100.0, 10.0, transform);
        assert_eq!(pad((0.0, 10.0), Transform::Identity), (-1.25, 11.25));
        assert_eq!(pad((1.0, 100.0), Transform::Log { base: 10.0 }), (0.562341325190349, 177.82794100389242));
        assert_eq!(pad((-100.0, -1.0), Transform::Log { base: 10.0 }), (-177.82794100389242, -0.562341325190349));
        assert_eq!(pad((2.0, 10.0), Transform::Pow(2.0)), (-2.8284271247461903, 10.583005244258363));
        assert_eq!(pad((0.0, 100.0), Transform::Pow(0.5)), (-1.5625, 126.5625));
        assert_eq!(pad((-99.0, 99.0), Transform::Symlog(1.0)), (-315.22776601683825, 315.22776601683825));
        assert_eq!(pad((0.0, 50.0), Transform::Symlog(2.0)), (-1.0053957239293634, 76.14028882216344));
        assert_eq!(pad_domain((0.0, 10.0), 100.0, 0.0, Transform::Log { base: 10.0 }), (0.0, 10.0));
    }
}
