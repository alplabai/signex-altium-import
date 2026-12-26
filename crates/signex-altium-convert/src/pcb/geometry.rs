//! Board geometry in the source frame: outlines with arc edges, arcs and
//! rotated rectangles.

use altium_format::pcb::Vertex;
use altium_format::sch::Pt;

/// Arcs flattened to chords of at most this many degrees.
pub(crate) const ARC_STEP_DEG: f64 = 10.0;

/// Text-record outline -> points, with arc edges flattened.
pub(super) fn outline(vertices: &[Vertex]) -> Vec<Pt> {
    let mut out = Vec::new();
    for v in vertices {
        match v.arc {
            Some(a) if a.radius > 0.0 => {
                // Walk the arc from whichever end the vertex sits on.
                let mut pts = arc_polyline(a.center, a.radius, a.start, a.end);
                let d = |p: &Pt| (p.x - v.at.x).hypot(p.y - v.at.y);
                if let (Some(first), Some(last)) = (pts.first(), pts.last())
                    && d(last) < d(first)
                {
                    pts.reverse();
                }
                out.extend(pts);
            }
            _ => out.push(v.at),
        }
    }
    out.dedup_by(|a, b| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
    out
}

pub(crate) fn is_full(start: f64, end: f64) -> bool {
    let s = (end - start).rem_euclid(360.0);
    s < 1e-6 || (s - 360.0).abs() < 1e-6
}

fn sweep(start: f64, end: f64) -> f64 {
    let s = (end - start).rem_euclid(360.0);
    if s < 1e-9 { 360.0 } else { s }
}

pub(super) fn on_arc(c: Pt, r: f64, a: f64) -> Pt {
    let t = a.to_radians();
    Pt::new(c.x + r * t.cos(), c.y + r * t.sin())
}

pub(super) fn arc_points(c: Pt, r: f64, start: f64, end: f64) -> (Pt, Pt, Pt) {
    let s = sweep(start, end);
    (
        on_arc(c, r, start),
        on_arc(c, r, start + s / 2.0),
        on_arc(c, r, start + s),
    )
}

pub(crate) fn arc_polyline(c: Pt, r: f64, start: f64, end: f64) -> Vec<Pt> {
    let s = sweep(start, end);
    let n = (s / ARC_STEP_DEG).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| on_arc(c, r, start + s * i as f64 / n as f64))
        .collect()
}

pub(crate) fn rect_corners(a: Pt, b: Pt, rotation: f64) -> Vec<Pt> {
    let c = Pt::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let (hw, hh) = ((b.x - a.x).abs() / 2.0, (b.y - a.y).abs() / 2.0);
    let (s, co) = rotation.to_radians().sin_cos();
    [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)]
        .iter()
        .map(|(x, y)| Pt::new(c.x + x * co - y * s, c.y + x * s + y * co))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_polyline_covers_the_sweep() {
        let pts = arc_polyline(Pt::new(0.0, 0.0), 10.0, 350.0, 10.0);
        assert_eq!(pts.len(), 3);
        assert!((pts[1].x - 10.0).abs() < 1e-9 && pts[1].y.abs() < 1e-9);
    }
}
