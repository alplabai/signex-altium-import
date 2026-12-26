//! Polygon tests for footprint regions and pads, in the source frame (mils,
//! Y up): which copper touches which, and whether a region covers a pad.

use std::f64::consts::PI;

use altium_format::pcb::{self as apcb, Layer, PadShape};
use altium_format::sch::Pt;

use crate::octagon::octagon_corners;
use crate::pcb::rect_corners;

/// How far (mils) two outlines may be apart and still count as touching,
/// and how far a pad is shrunk to test that a region covers it: a region
/// drawn on a pad's own edges covers it.
pub(crate) const EDGE_MILS: f64 = 0.01;

/// Corners per quarter of a round end or corner. The corners lie outside
/// the true curve (the polygon holds it), so a touch is never missed.
const STEPS: usize = 8;

/// The outline of `pad`'s copper on `layer`, grown by `grow` on every side
/// (shrunk when negative): its own shape, round ends and corners as
/// polygons that hold the curve.
pub(crate) fn pad_outline(pad: &apcb::Pad, layer: Layer, grow: f64) -> Vec<Pt> {
    let (size, shape) = if layer == Layer::BOTTOM {
        (pad.size_bottom, pad.shape_bottom)
    } else {
        (pad.size_top, pad.shape_top)
    };
    let (hw, hh) = (size.x.abs() / 2.0, size.y.abs() / 2.0);
    let short = hw.min(hh);
    let local: Vec<(f64, f64)> = match shape {
        PadShape::Rect => rounded(hw + grow, hh + grow, 0.0),
        PadShape::Round => rounded(hw + grow, hh + grow, short + grow),
        PadShape::RoundedRect => {
            let pct = pad.corner_pct(layer == Layer::BOTTOM);
            let r = short * f64::from(pct.min(100)) / 100.0;
            rounded(hw + grow, hh + grow, r + grow)
        }
        // Cut again from the grown box, as every octagon is written.
        PadShape::Octagonal => octagon_corners(hw + grow, hh + grow).to_vec(),
    };
    let (s, c) = pad.rotation.to_radians().sin_cos();
    local
        .into_iter()
        .map(|(x, y)| {
            Pt::new(
                pad.position.x + x * c - y * s,
                pad.position.y + x * s + y * c,
            )
        })
        .collect()
}

/// A rectangle of half sides `hw`, `hh` with corners rounded by `r`
/// (clamped to the shorter half side), as a polygon holding the curve.
fn rounded(hw: f64, hh: f64, r: f64) -> Vec<(f64, f64)> {
    let r = r.clamp(0.0, hw.min(hh).max(0.0));
    if r <= 0.0 {
        return vec![(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
    }
    // Corners on a circle of radius r / cos(step / 2): the chords then hold
    // the arc.
    let step = PI / 2.0 / STEPS as f64;
    let reach = r / (step / 2.0).cos();
    let centres = [
        (hw - r, hh - r, 0.0),
        (-hw + r, hh - r, PI / 2.0),
        (-hw + r, -hh + r, PI),
        (hw - r, -hh + r, 1.5 * PI),
    ];
    let mut out = Vec::with_capacity(4 * (STEPS + 1));
    for (cx, cy, start) in centres {
        for i in 0..=STEPS {
            let a = start + step * i as f64;
            out.push((cx + reach * a.cos(), cy + reach * a.sin()));
        }
    }
    out
}

/// The corners of a footprint fill: its rectangle turned about its middle.
pub(crate) fn fill_outline(f: &apcb::Fill) -> Vec<Pt> {
    rect_corners(f.a, f.b, f.rotation)
}

/// Whether `region` covers `inner`: every corner of `inner` inside
/// `region`, no corner of `region` inside `inner`, and no edge of one
/// crossing an edge of the other (a U whose slot runs through `inner`).
pub(crate) fn covers(region: &[Pt], inner: &[Pt]) -> bool {
    inner.iter().all(|p| inside(*p, region))
        && !region.iter().any(|p| inside(*p, inner))
        && !edges(region).any(|e| edges(inner).any(|f| segments_cross(e, f)))
}

/// Whether a region of outline `region` on `layer` is the shape of `pad`:
/// a surface pad on that layer, wholly covered by the region. Library
/// footprints and placed board footprints both decide it here.
pub(crate) fn shapes_pad(region: &[Pt], pad: &apcb::Pad, layer: Layer) -> bool {
    pad.hole <= 0.0
        && pad.common.layer == layer
        && covers(region, &pad_outline(pad, layer, -EDGE_MILS))
}

/// Whether the outlines `a` and `b` overlap, or come within
/// [`EDGE_MILS`] of each other (copper drawn edge to edge is joined).
pub(crate) fn meet(a: &[Pt], b: &[Pt]) -> bool {
    a.iter().any(|p| inside(*p, b))
        || b.iter().any(|p| inside(*p, a))
        || edges(a).any(|e| edges(b).any(|f| segments_cross(e, f) || gap(e, f) <= EDGE_MILS))
}

fn edges(poly: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()]))
}

/// Even-odd point in polygon.
fn inside(p: Pt, poly: &[Pt]) -> bool {
    let mut odd = false;
    for (a, b) in edges(poly) {
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
    }
    odd
}

fn segments_cross((a, b): (Pt, Pt), (c, d): (Pt, Pt)) -> bool {
    let side = |p: Pt, q: Pt, r: Pt| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

/// The least distance between two segments that do not cross.
fn gap((a, b): (Pt, Pt), (c, d): (Pt, Pt)) -> f64 {
    point_to_segment(a, (c, d))
        .min(point_to_segment(b, (c, d)))
        .min(point_to_segment(c, (a, b)))
        .min(point_to_segment(d, (a, b)))
}

fn point_to_segment(p: Pt, (a, b): (Pt, Pt)) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - (a.x + t * dx)).hypot(p.y - (a.y + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #42: an octagonal pad's outline grown by 2 mil is the grown box cut
    /// again: 24 x 44 mil, each leg a quarter of 24.
    #[test]
    fn a_grown_octagon_outline_is_cut_from_the_grown_box() {
        let pad = apcb::Pad {
            position: Pt::new(100.0, 50.0),
            size_top: Pt::new(20.0, 40.0),
            shape_top: PadShape::Octagonal,
            ..Default::default()
        };
        let got: Vec<(f64, f64)> = pad_outline(&pad, Layer::TOP, 2.0)
            .iter()
            .map(|p| (p.x - 100.0, p.y - 50.0))
            .collect();
        assert_eq!(
            got,
            [
                (-6.0, -22.0),
                (6.0, -22.0),
                (12.0, -16.0),
                (12.0, 16.0),
                (6.0, 22.0),
                (-6.0, 22.0),
                (-12.0, 16.0),
                (-12.0, -16.0),
            ]
        );
    }

    fn square(x: f64, y: f64, half: f64) -> Vec<Pt> {
        vec![
            Pt::new(x - half, y - half),
            Pt::new(x + half, y - half),
            Pt::new(x + half, y + half),
            Pt::new(x - half, y + half),
        ]
    }

    #[test]
    fn edge_to_edge_copper_meets_and_a_gap_does_not() {
        assert!(meet(&square(0.0, 0.0, 5.0), &square(10.0, 0.0, 5.0)));
        assert!(!meet(&square(0.0, 0.0, 5.0), &square(10.1, 0.0, 5.0)));
    }

    #[test]
    fn a_u_whose_slot_runs_through_the_pad_does_not_cover_it() {
        // A U open at the top; the pad sits across the slot.
        let u = vec![
            Pt::new(-30.0, -30.0),
            Pt::new(30.0, -30.0),
            Pt::new(30.0, 30.0),
            Pt::new(2.0, 30.0),
            Pt::new(2.0, -20.0),
            Pt::new(-2.0, -20.0),
            Pt::new(-2.0, 30.0),
            Pt::new(-30.0, 30.0),
        ];
        assert!(!covers(&u, &square(0.0, 0.0, 10.0)));
        assert!(covers(&square(0.0, 0.0, 30.0), &square(0.0, 0.0, 10.0)));
    }

    #[test]
    fn a_round_pad_is_not_its_box() {
        let pad = apcb::Pad {
            size_top: Pt::new(40.0, 40.0),
            shape_top: PadShape::Round,
            ..Default::default()
        };
        let round = pad_outline(&pad, Layer::TOP, 0.0);
        // Copper in the box's corner but off the circle.
        assert!(!meet(&round, &square(19.0, 19.0, 1.0)));
        let rect = apcb::Pad {
            shape_top: PadShape::Rect,
            ..pad
        };
        assert!(meet(
            &pad_outline(&rect, Layer::TOP, 0.0),
            &square(19.0, 19.0, 1.0)
        ));
    }
}
