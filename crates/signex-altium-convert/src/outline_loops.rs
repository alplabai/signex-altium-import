//! A footprint copper outline that is not a simple polygon, as simple
//! loops (#63). Corners closer than [`GRID_MIL`], and corners on the line
//! through their neighbours (a zero-width spike included), are dropped
//! first: that changes the copper by less than the board stores. What
//! still crosses itself is cut at each crossing into loops. Loops that
//! only meet at their crossings (a figure eight) are the same copper under
//! any fill rule, so each becomes copper of its own. Loops that share area
//! would need the source's fill rule, which is not known: the outline is
//! not kept (Open, `docs/CONVERSION.md`).

use altium_format::sch::Pt;
use signex_types::pcb::Point;
use signex_types::pcb_pad_shape::outline_fault;

/// Mils: corners closer than this are one, and a corner this near the line
/// through its neighbours is on it. Far below what the board stores.
const GRID_MIL: f64 = 0.0001;

/// A corner in the source frame and on the board.
pub(crate) type Corner = (Pt, Point);

/// Why an outline is not kept: it does not come apart into simple loops.
pub(crate) const NOT_SIMPLE: &str = "its copper outline is not a simple polygon";

/// Why an outline is not kept: its loops share area.
pub(crate) const OVERLAPS: &str =
    "its copper outline crosses itself over its own area: which part the source fills is not known";

/// The simple loops of the outline `source` (on the board, `world`, point
/// for point), each without its closing corner, and how many corners were
/// dropped as degenerate; `Err` with the reason it is not kept.
pub(crate) fn simple_loops(
    source: &[Pt],
    world: &[Point],
) -> Result<(Vec<Vec<Corner>>, usize), &'static str> {
    let mut corners: Vec<Corner> = source.iter().copied().zip(world.iter().copied()).collect();
    corners.dedup_by(|a, b| same(a.0, b.0));
    while corners.len() > 1 && same(corners[0].0, corners[corners.len() - 1].0) {
        corners.pop();
    }
    if simple(&corners) {
        return Ok((vec![corners], 0));
    }
    let before = corners.len();
    let corners = cleaned(corners);
    let dropped = before - corners.len();
    if simple(&corners) {
        return Ok((vec![corners], dropped));
    }
    let loops = split(&corners)?;
    if !loops.iter().all(|l| simple(l)) {
        return Err(NOT_SIMPLE);
    }
    if overlapping(&loops) {
        return Err(OVERLAPS);
    }
    Ok((loops, dropped))
}

fn same(a: Pt, b: Pt) -> bool {
    (a.x - b.x).hypot(a.y - b.y) < GRID_MIL
}

fn simple(corners: &[Corner]) -> bool {
    let ring: Vec<Point> = corners.iter().map(|c| c.1).collect();
    ring.len() >= 3 && outline_fault(&ring).is_none()
}

/// How far `c` is from the line through `a` and `b` (from `a` when they
/// are one point).
fn off_line(c: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    if len < GRID_MIL {
        return (c.x - a.x).hypot(c.y - a.y);
    }
    ((c.x - a.x) * dy - (c.y - a.y) * dx).abs() / len
}

/// `corners` without repeated corners and corners on the line through
/// their neighbours, until none is left to drop.
fn cleaned(mut corners: Vec<Corner>) -> Vec<Corner> {
    loop {
        let n = corners.len();
        if n < 3 {
            return corners;
        }
        let drop = (0..n).find(|&i| {
            let (prev, next) = (corners[(i + n - 1) % n].0, corners[(i + 1) % n].0);
            same(corners[i].0, next) || off_line(corners[i].0, prev, next) < GRID_MIL
        });
        match drop {
            Some(i) => {
                corners.remove(i);
            }
            None => return corners,
        }
    }
}

/// Where the edges `a`..`b` and `c`..`d` cross inside both: the share of
/// the way along the first.
fn crossing(a: Pt, b: Pt, c: Pt, d: Pt) -> Option<f64> {
    let (rx, ry) = (b.x - a.x, b.y - a.y);
    let (sx, sy) = (d.x - c.x, d.y - c.y);
    let den = rx * sy - ry * sx;
    if den.abs() < f64::EPSILON {
        return None;
    }
    let t = ((c.x - a.x) * sy - (c.y - a.y) * sx) / den;
    let u = ((c.x - a.x) * ry - (c.y - a.y) * rx) / den;
    let inside = |v: f64| v > 1e-9 && v < 1.0 - 1e-9;
    (inside(t) && inside(u)).then_some(t)
}

fn lerp(a: Corner, b: Corner, t: f64) -> Corner {
    let src = Pt::new(a.0.x + (b.0.x - a.0.x) * t, a.0.y + (b.0.y - a.0.y) * t);
    let world = Point::new(a.1.x + (b.1.x - a.1.x) * t, a.1.y + (b.1.y - a.1.y) * t);
    (src, world)
}

/// `corners` cut at each crossing of two of its edges into loops: the
/// ring is walked once, each crossing a corner it passes twice, and the
/// stretch between the two passes is a loop.
fn split(corners: &[Corner]) -> Result<Vec<Vec<Corner>>, &'static str> {
    let n = corners.len();
    let edge = |i: usize| (corners[i], corners[(i + 1) % n]);
    // The crossings on each edge: share along it, and the crossing's place.
    let mut on_edge: Vec<Vec<(f64, usize)>> = vec![Vec::new(); n];
    let mut points: Vec<Corner> = Vec::new();
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let ((a, b), (c, d)) = (edge(i), edge(j));
            let Some(t) = crossing(a.0, b.0, c.0, d.0) else {
                continue;
            };
            let u = crossing(c.0, d.0, a.0, b.0).ok_or(NOT_SIMPLE)?;
            on_edge[i].push((t, points.len()));
            on_edge[j].push((u, points.len()));
            points.push(lerp(a, b, t));
        }
    }
    // The ring with each crossing in its place, crossings by number.
    let mut ring: Vec<(Corner, Option<usize>)> = Vec::new();
    for (i, crossings) in on_edge.iter_mut().enumerate() {
        ring.push((corners[i], None));
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        ring.extend(crossings.iter().map(|&(_, k)| (points[k], Some(k))));
    }
    let mut loops = Vec::new();
    let mut stack: Vec<(Corner, Option<usize>)> = Vec::new();
    for node in ring {
        let again = node
            .1
            .and_then(|k| stack.iter().position(|s| s.1 == Some(k)));
        match again {
            Some(at) => {
                let mut l = vec![stack[at].0];
                l.extend(stack.drain(at + 1..).map(|s| s.0));
                loops.push(l);
            }
            None => stack.push(node),
        }
    }
    loops.push(stack.into_iter().map(|s| s.0).collect());
    Ok(loops)
}

/// Whether `p` lies inside `ring` (source frame), not on its boundary.
fn inside(p: Pt, ring: &[Corner]) -> bool {
    let n = ring.len();
    let mut odd = false;
    for i in 0..n {
        let (a, b) = (ring[i].0, ring[(i + 1) % n].0);
        let within = |v: f64, l: f64, h: f64| v >= l.min(h) - GRID_MIL && v <= l.max(h) + GRID_MIL;
        let on_edge =
            off_line(p, a, b) < GRID_MIL && within(p.x, a.x, b.x) && within(p.y, a.y, b.y);
        if on_edge {
            return false;
        }
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            odd = !odd;
        }
    }
    odd
}

/// Whether two of `loops` share area. Their edges meet only at the
/// crossings they were cut at, so two that share area lie one in the
/// other: a corner or an edge's middle of one is inside the other.
fn overlapping(loops: &[Vec<Corner>]) -> bool {
    let probes = |l: &[Corner]| -> Vec<Pt> {
        let n = l.len();
        let mids = (0..n).map(|i| {
            let (a, b) = (l[i].0, l[(i + 1) % n].0);
            Pt::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
        });
        l.iter().map(|c| c.0).chain(mids).collect()
    };
    loops.iter().enumerate().any(|(i, a)| {
        let points = probes(a);
        let others = loops.iter().enumerate().filter(|(j, _)| *j != i);
        others
            .map(|(_, b)| b)
            .any(|b| points.iter().any(|p| inside(*p, b)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corners(xy: &[(f64, f64)]) -> (Vec<Pt>, Vec<Point>) {
        let src: Vec<Pt> = xy.iter().map(|&(x, y)| Pt::new(x, y)).collect();
        // Any affine board frame will do: here mm, y down.
        let world = src.iter().map(|p| Point::new(p.x * 0.0254, -p.y * 0.0254));
        let world: Vec<Point> = world.collect();
        (src, world)
    }

    fn area(l: &[Corner]) -> f64 {
        let n = l.len();
        let twice: f64 = (0..n)
            .map(|i| l[i].0.x * l[(i + 1) % n].0.y - l[(i + 1) % n].0.x * l[i].0.y)
            .sum();
        twice.abs() / 2.0
    }

    #[test]
    fn a_simple_outline_is_one_loop_as_it_is() {
        let (s, w) = corners(&[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (5.0, 5.0), (0.0, 5.0)]);
        let (loops, dropped) = simple_loops(&s, &w).unwrap();
        assert_eq!((loops.len(), loops[0].len(), dropped), (1, 5, 0));
    }

    #[test]
    fn a_figure_eight_is_two_loops_covering_both_lobes() {
        let (s, w) = corners(&[(0.0, 0.0), (20.0, 20.0), (20.0, 0.0), (0.0, 20.0)]);
        let (loops, _) = simple_loops(&s, &w).unwrap();
        assert_eq!(loops.len(), 2);
        // Both lobes: two triangles of 100 each.
        let areas: Vec<f64> = loops.iter().map(|l| area(l)).collect();
        assert!(areas.iter().all(|a| (a - 100.0).abs() < 1e-9), "{areas:?}");
    }

    #[test]
    fn a_zero_width_spike_and_repeated_corners_are_dropped() {
        let (s, w) = corners(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (10.0, 8.0),
            (10.0, 5.0),
            (0.0, 5.0),
        ]);
        let (loops, dropped) = simple_loops(&s, &w).unwrap();
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
        assert_eq!(dropped, 2);
        assert!((area(&loops[0]) - 50.0).abs() < 1e-9);
    }

    #[test]
    fn loops_that_share_area_are_not_kept() {
        // A curl: the path turns inside itself, a square in the rest.
        let (s, w) = corners(&[
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, 30.0),
            (10.0, 30.0),
            (10.0, 10.0),
            (20.0, 10.0),
            (20.0, 40.0),
            (0.0, 40.0),
        ]);
        assert_eq!(simple_loops(&s, &w).map(|r| r.0.len()), Err(OVERLAPS));
    }
}
