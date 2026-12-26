//! Percent paste sizing (#43): a paste rule with a percent `p` gives each
//! pad an opening whose area is its copper's times `k = 1 + p / 100`. The
//! opening is the copper's shape grown by `x` on each axis (`x / 2` on each
//! side), `x` the root of `a·x² + b·x + c = 0` for the shape, with `s` the
//! shorter side, `l` the longer and `q = 1 - k`. Layout and what is proven:
//! `docs/FORMAT_NOTES.md`, "Design rules".

use std::f64::consts::PI;

/// A pad's copper as the percent sizing reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Land {
    Rect,
    /// An oval or a circle: a rectangle with half-round ends.
    Round,
    /// Corners cut by a quarter of the shorter side (`octagon`, #42).
    Octagon,
    /// Corners rounded by `f` of the shorter half side.
    Rounded(f64),
}

impl Land {
    /// `(a, b, c / q)` of the growth equation for sides `s <= l`.
    fn coefficients(self, s: f64, l: f64) -> (f64, f64, f64) {
        let cut = 4.0 - PI;
        match self {
            Land::Rect => (1.0, s + l, s * l),
            Land::Round => (PI / 4.0, s + l - s * cut / 2.0, s * l - s * s * cut / 4.0),
            Land::Octagon => (0.875, 0.75 * s + l, s * l - s * s / 8.0),
            Land::Rounded(f) => {
                let f2 = f * f;
                (
                    1.0 - f2 * cut / 4.0,
                    s + l - s * cut / 2.0 * f2,
                    s * l - s * s * cut / 4.0 * f2,
                )
            }
        }
    }

    /// The copper's area for sides `s <= l`: the equation's constant. The
    /// area tests' measure.
    #[cfg(test)]
    pub(crate) fn area(self, s: f64, l: f64) -> f64 {
        self.coefficients(s, l).2
    }
}

/// The growth on each axis that gives copper `land` of sides `w` and `h`
/// an opening of `1 + p / 100` times its area, in the unit of `w` and `h`;
/// `None` when `p <= -100`, which closes the opening.
pub(crate) fn axis_growth(land: Land, w: f64, h: f64, p: f64) -> Option<f64> {
    let k = 1.0 + p / 100.0;
    if k <= 0.0 {
        return None;
    }
    let (s, l) = (w.min(h), w.max(h));
    let (a, b, area) = land.coefficients(s, l);
    let c = area * (1.0 - k);
    let root = (b * b - 4.0 * a * c).max(0.0).sqrt();
    Some((-b + root) / (2.0 * a))
}

/// The diameter of the disk of area `area`. A pad of its own outline was
/// to be sized as one; Signex keeps such a pad's opening as its outline,
/// so the conversion does not size it (`board_paste`), and only the area
/// tests read this.
#[cfg(test)]
pub(crate) fn disk_diameter(area: f64) -> f64 {
    (4.0 * area / PI).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The opening's area (the shape grown by the root on each axis) is
    /// `k` times the copper's, for growth and shrink alike.
    #[test]
    fn each_shape_opens_k_times_its_area() {
        for land in [Land::Rect, Land::Round, Land::Octagon, Land::Rounded(0.5)] {
            for (w, h) in [(20.0, 40.0), (30.0, 30.0), (7.0, 52.0)] {
                for p in [25.0, -30.0, -90.0, 0.0] {
                    let x = axis_growth(land, w, h, p).expect("opens");
                    let (s, l) = (f64::min(w, h), f64::max(w, h));
                    let got = land.area(s + x, l + x);
                    let want = land.area(s, l) * (1.0 + p / 100.0);
                    assert!(
                        (got - want).abs() < 1e-9 * want.max(1.0),
                        "{land:?} {w} x {h} at {p}%: {got} against {want}"
                    );
                }
            }
        }
    }

    /// The areas are those of the shapes: a circle, an octagon cut by a
    /// quarter of its side (#42), a rectangle with rounded corners.
    #[test]
    fn the_areas_are_the_shapes() {
        let circle = Land::Round.area(10.0, 10.0);
        assert!((circle - PI * 25.0).abs() < 1e-12);
        let octagon = Land::Octagon.area(8.0, 8.0);
        assert!((octagon - (64.0 - 4.0 * 2.0)).abs() < 1e-12);
        // Corner radius f · s/2 = 2.5 on a 10 x 20 box.
        let rounded = Land::Rounded(0.5).area(10.0, 20.0);
        assert!((rounded - (200.0 - (4.0 - PI) * 6.25)).abs() < 1e-12);
        // A full-round rectangle is the oval.
        let full = Land::Rounded(1.0).area(10.0, 20.0);
        assert!((full - Land::Round.area(10.0, 20.0)).abs() < 1e-12);
    }

    /// Growth for a positive percent, shrink for a negative one, none at 0,
    /// and a closed opening at -100 or below.
    #[test]
    fn the_sign_follows_the_percent_and_minus_100_closes() {
        assert!(axis_growth(Land::Rect, 20.0, 40.0, 10.0).unwrap() > 0.0);
        assert!(axis_growth(Land::Rect, 20.0, 40.0, -10.0).unwrap() < 0.0);
        assert_eq!(axis_growth(Land::Rect, 20.0, 40.0, 0.0), Some(0.0));
        assert_eq!(axis_growth(Land::Rect, 20.0, 40.0, -100.0), None);
        assert_eq!(axis_growth(Land::Rect, 20.0, 40.0, -150.0), None);
    }

    /// A disk of a shape's area has that area.
    #[test]
    fn a_disk_holds_the_area_it_is_given() {
        let d = disk_diameter(200.0);
        assert!((Land::Round.area(d, d) - 200.0).abs() < 1e-9);
    }
}
