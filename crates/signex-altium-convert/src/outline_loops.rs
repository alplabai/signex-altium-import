//! A footprint copper outline that is not a simple polygon, as simple
//! loops (#63). All geometry is on the board points as stored (whole nm):
//! corners stored as one point are one, and corners on the line through
//! their neighbours, a zero-width spike included, are dropped first, which
//! changes the copper by less than the board stores. What still crosses or
//! touches itself is cut at each crossing and each contact into loops.
//! Where no part of the outline is wound twice the fill rules agree, so
//! each loop becomes copper of its own; where one is (an outline curling
//! over itself), which part the source fills is not known and the outline
//! is not kept (Open, `docs/CONVERSION.md`).

use altium_format::sch::Pt;
use signex_types::format::mm_as_stored_nm;
use signex_types::pcb::Point;
use signex_types::pcb_pad_shape::outline_fault;

/// Nanometres: a corner this near an edge, or an edge this near another,
/// touches it.
const TOUCH_NM: f64 = 0.5;

/// Nanometres: a corner this near the line through its neighbours is on it.
const ON_LINE_NM: f64 = 1.0;

/// Nanometres: how far each side of a loop edge's middle the outline's
/// winding is read.
const PROBE_NM: f64 = 1e-3;

/// A corner in the source frame and on the board.
pub(crate) type Corner = (Pt, Point);

/// Why an outline is not kept: it does not come apart into simple loops,
/// or runs back along itself.
pub(crate) const NOT_SIMPLE: &str = "its copper outline is not a simple polygon";

/// Why an outline is not kept: part of it is wound twice.
pub(crate) const OVERLAPS: &str =
    "its copper outline crosses itself over its own area: which part the source fills is not known";

type Xy = (f64, f64);

/// A corner with its stored board point, and that point in nm from the
/// outline's first corner.
#[derive(Clone, Copy)]
struct Node {
    corner: Corner,
    key: (i64, i64),
    at: Xy,
}

/// The simple loops of the outline `source` (on the board, `world`, point
/// for point), each without its closing corner, and how many corners were
/// dropped (repeated or on a line; not the closing copy of the first);
/// `Err` with the reason it is not kept.
pub(crate) fn simple_loops(
    source: &[Pt],
    world: &[Point],
) -> Result<(Vec<Vec<Corner>>, usize), &'static str> {
    let mut nodes = Vec::with_capacity(source.len());
    for (s, w) in source.iter().zip(world) {
        nodes.push(node((*s, *w))?);
    }
    if nodes.len() > 1 && nodes[0].key == nodes[nodes.len() - 1].key {
        nodes.pop();
    }
    let before = nodes.len();
    nodes.dedup_by(|a, b| a.key == b.key);
    while nodes.len() > 1 && nodes[0].key == nodes[nodes.len() - 1].key {
        nodes.pop();
    }
    let origin = nodes.first().map_or((0, 0), |n| n.key);
    for n in &mut nodes {
        n.at = ((n.key.0 - origin.0) as f64, (n.key.1 - origin.1) as f64);
    }
    if !simple(&nodes) {
        nodes = cleaned(nodes);
    }
    let dropped = before - nodes.len();
    if nodes.len() < 3 {
        return Err(NOT_SIMPLE);
    }
    let loops = if simple(&nodes) {
        vec![nodes]
    } else {
        split(&nodes)?
    };
    let corners = |l: Vec<Node>| -> Vec<Corner> { l.into_iter().map(|n| n.corner).collect() };
    Ok((loops.into_iter().map(corners).collect(), dropped))
}

fn node(corner: Corner) -> Result<Node, &'static str> {
    let w = corner.1;
    match (mm_as_stored_nm(w.x), mm_as_stored_nm(w.y)) {
        (Some(x), Some(y)) => Ok(Node {
            corner,
            key: (x, y),
            at: (0.0, 0.0),
        }),
        _ => Err(NOT_SIMPLE),
    }
}

fn simple(nodes: &[Node]) -> bool {
    let ring: Vec<Point> = nodes.iter().map(|n| n.corner.1).collect();
    ring.len() >= 3 && outline_fault(&ring).is_none()
}

fn sub(a: Xy, b: Xy) -> Xy {
    (a.0 - b.0, a.1 - b.1)
}

fn cross(a: Xy, b: Xy) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn dot(a: Xy, b: Xy) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn length(a: Xy) -> f64 {
    a.0.hypot(a.1)
}

/// How far `c` is from the line through `a` and `b`, two points apart.
fn off_line(c: Xy, a: Xy, b: Xy) -> f64 {
    cross(sub(b, a), sub(c, a)).abs() / length(sub(b, a))
}

/// `nodes` without corners on the line through their neighbours (a spike's
/// tip, whose neighbours are one point, included) and the repeats that
/// leaves, until none is left to drop.
fn cleaned(mut nodes: Vec<Node>) -> Vec<Node> {
    loop {
        let n = nodes.len();
        if n < 3 {
            return nodes;
        }
        let drop = (0..n).find(|&i| {
            let (prev, next) = (nodes[(i + n - 1) % n], nodes[(i + 1) % n]);
            prev.key == next.key
                || nodes[i].key == next.key
                || off_line(nodes[i].at, prev.at, next.at) < ON_LINE_NM
        });
        match drop {
            Some(i) => {
                nodes.remove(i);
            }
            None => return nodes,
        }
    }
}

/// How two edges meet away from their corners.
enum Meeting {
    /// Their middles cross: the share of the way along each.
    At(f64, f64),
    /// They run along each other.
    Along,
    None,
}

/// How the edges `a`..`b` and `c`..`d` meet, from one solve.
fn crossing(a: Xy, b: Xy, c: Xy, d: Xy) -> Meeting {
    let (r, s) = (sub(b, a), sub(d, c));
    let (lr, ls) = (length(r), length(s));
    // Both ends of either on the other's line: they lie along each other.
    if let Some(along) = along(a, b, c, d).or_else(|| along(c, d, a, b)) {
        return if along { Meeting::Along } else { Meeting::None };
    }
    let den = cross(r, s);
    if den.abs() < f64::MIN_POSITIVE {
        return Meeting::None;
    }
    let (t, u) = (cross(sub(c, a), s) / den, cross(sub(c, a), r) / den);
    let middle = |v: f64, len: f64| v * len > TOUCH_NM && (1.0 - v) * len > TOUCH_NM;
    if middle(t, lr) && middle(u, ls) {
        Meeting::At(t, u)
    } else {
        Meeting::None
    }
}

/// When both ends of `c`..`d` lie on the line of `a`..`b`: whether the
/// two edges overlap along it (`None` when they are not on one line).
fn along(a: Xy, b: Xy, c: Xy, d: Xy) -> Option<bool> {
    if off_line(c, a, b) >= TOUCH_NM || off_line(d, a, b) >= TOUCH_NM {
        return None;
    }
    let (r, lr) = (sub(b, a), length(sub(b, a)));
    let (tc, td) = (dot(sub(c, a), r) / lr, dot(sub(d, a), r) / lr);
    let overlap = lr.min(tc.max(td)) - 0.0_f64.max(tc.min(td));
    Some(overlap > TOUCH_NM)
}

/// Where corner `c` lies on the middle of edge `a`..`b`: the share of the
/// way along it.
fn on_middle(c: Xy, a: Xy, b: Xy) -> Option<f64> {
    let r = sub(b, a);
    let len = length(r);
    let t = dot(sub(c, a), r) / (len * len);
    let middle = t * len > TOUCH_NM && (1.0 - t) * len > TOUCH_NM;
    (middle && off_line(c, a, b) < TOUCH_NM).then_some(t)
}

fn lerp(a: Node, b: Node, t: f64) -> Result<Node, &'static str> {
    let ((sa, wa), (sb, wb)) = (a.corner, b.corner);
    let src = Pt::new(sa.x + (sb.x - sa.x) * t, sa.y + (sb.y - sa.y) * t);
    let world = Point::new(wa.x + (wb.x - wa.x) * t, wa.y + (wb.y - wa.y) * t);
    let mut out = node((src, world))?;
    out.at = (
        a.at.0 + (b.at.0 - a.at.0) * t,
        a.at.1 + (b.at.1 - a.at.1) * t,
    );
    Ok(out)
}

/// The ring of `nodes` with every point it passes twice in its place, by
/// number: corners at one point share one; a corner on another edge's
/// middle is on that edge too; two crossing middles get one of their own.
fn ring(nodes: &[Node]) -> Result<Vec<(Node, usize)>, &'static str> {
    let n = nodes.len();
    let id: Vec<usize> = (0..n)
        .map(|k| (0..k).find(|&i| nodes[i].key == nodes[k].key).unwrap_or(k))
        .collect();
    let mut on_edge: Vec<Vec<(f64, Node, usize)>> = vec![Vec::new(); n];
    // Crossings found so far; one within TOUCH_NM of another is that one,
    // so three edges through one point meet at one node.
    let mut crossings: Vec<(Node, usize)> = Vec::new();
    for j in 0..n {
        let (a, b) = (nodes[j], nodes[(j + 1) % n]);
        for (k, c) in nodes.iter().enumerate() {
            if c.key == a.key || c.key == b.key {
                continue;
            }
            if let Some(t) = on_middle(c.at, a.at, b.at) {
                on_edge[j].push((t, *c, id[k]));
            }
        }
        for i in (0..j).filter(|&i| i + 1 != j && !(i == 0 && j == n - 1)) {
            let (c, d) = (nodes[i], nodes[i + 1]);
            match crossing(c.at, d.at, a.at, b.at) {
                Meeting::Along => return Err(NOT_SIMPLE),
                Meeting::At(t, u) => {
                    let x = lerp(c, d, t)?;
                    let same = |p: &&(Node, usize)| length(sub(p.0.at, x.at)) < TOUCH_NM;
                    let (x, k) = match crossings.iter().find(same) {
                        Some(&known) => known,
                        None => {
                            crossings.push((x, n + crossings.len()));
                            (x, n + crossings.len() - 1)
                        }
                    };
                    on_edge[i].push((t, x, k));
                    on_edge[j].push((u, x, k));
                }
                Meeting::None => {}
            }
        }
    }
    let mut out: Vec<(Node, usize)> = Vec::new();
    for (j, mut points) in on_edge.into_iter().enumerate() {
        out.push((nodes[j], id[j]));
        points.sort_by(|p, q| p.0.total_cmp(&q.0));
        out.extend(points.into_iter().map(|(_, x, k)| (x, k)));
    }
    out.dedup_by_key(|p| p.1);
    Ok(out)
}

/// `nodes` cut into loops at every point the ring passes twice; `Err`
/// where part of it is wound twice, or the loops are not simple copper.
fn split(nodes: &[Node]) -> Result<Vec<Vec<Node>>, &'static str> {
    let mut passes = ring(nodes)?;
    // The outline as cut, through every node where it is: a corner put on
    // an edge up to TOUCH_NM off it bends that edge to it, as the loops do.
    let outline: Vec<Xy> = passes.iter().map(|p| p.0.at).collect();
    let twice = |id: usize| passes.iter().filter(|p| p.1 == id).count() > 1;
    // Walk from a point passed once, so no loop is cut at the walk's start.
    let start = (0..passes.len())
        .find(|&i| !twice(passes[i].1))
        .ok_or(NOT_SIMPLE)?;
    passes.rotate_left(start);
    let mut loops: Vec<Vec<Node>> = Vec::new();
    let mut stack: Vec<(Node, usize)> = Vec::new();
    for (node, id) in passes {
        match stack.iter().position(|s| s.1 == id) {
            Some(at) => {
                let mut l = vec![stack[at].0];
                l.extend(stack.drain(at + 1..).map(|s| s.0));
                loops.push(l);
            }
            None => stack.push((node, id)),
        }
    }
    loops.push(stack.into_iter().map(|s| s.0).collect());
    loops_are_copper(&loops, &outline)?;
    Ok(loops)
}

/// How many times `ring` winds around `p`.
fn winding(p: Xy, ring: &[Xy]) -> i32 {
    let n = ring.len();
    let mut w = 0;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let left = cross(sub(b, a), sub(p, a));
        if a.1 <= p.1 && b.1 > p.1 && left > 0.0 {
            w += 1;
        } else if a.1 > p.1 && b.1 <= p.1 && left < 0.0 {
            w -= 1;
        }
    }
    w
}

/// How the outline winds just inside and just outside loop `l` by the
/// middle of each of its edges.
fn edge_sides(l: &[Node], outline: &[Xy]) -> Vec<(i32, i32)> {
    let n = l.len();
    let edges = (0..n).map(|i| (l[i].at, l[(i + 1) % n].at));
    let twice_area: f64 = edges.clone().map(|(a, b)| cross(a, b)).sum();
    let side = |(a, b): (Xy, Xy)| {
        let r = sub(b, a);
        let step = twice_area.signum() * PROBE_NM / length(r).max(f64::MIN_POSITIVE);
        let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (dx, dy) = (-r.1 * step, r.0 * step);
        let inside = winding((mx + dx, my + dy), outline);
        (inside, winding((mx - dx, my - dy), outline))
    };
    edges.map(side).collect()
}

/// Whether `loops` are the outline's copper as they are. Every contact is
/// a node, so each loop edge lies wholly in or out of every other loop:
/// by the middle of every edge the outline must wind once just inside the
/// loop and not at all just outside. A side wound twice is `OVERLAPS`; any
/// other miss, or a loop that is not simple, `NOT_SIMPLE`.
fn loops_are_copper(loops: &[Vec<Node>], outline: &[Xy]) -> Result<(), &'static str> {
    let sides: Vec<Vec<(i32, i32)>> = loops.iter().map(|l| edge_sides(l, outline)).collect();
    let all = sides.iter().flatten();
    if all.clone().any(|&(i, o)| i.abs() > 1 || o.abs() > 1) {
        return Err(OVERLAPS);
    }
    let each = (loops.iter().zip(&sides))
        .all(|(l, s)| l.len() >= 3 && simple(l) && s.iter().all(|&(i, o)| i.abs() == 1 && o == 0));
    if each { Ok(()) } else { Err(NOT_SIMPLE) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn corners(xy: &[(f64, f64)]) -> (Vec<Pt>, Vec<Point>) {
        let src: Vec<Pt> = xy.iter().map(|&(x, y)| Pt::new(x, y)).collect();
        // Any affine board frame will do: here mm, y down.
        let world = src.iter().map(|p| Point::new(p.x * 0.0254, -p.y * 0.0254));
        let world: Vec<Point> = world.collect();
        (src, world)
    }

    /// Two lobes of 100 below a 20 mil base, the corner between them on
    /// the base's middle, turned 30 degrees about the base's start.
    pub(crate) fn turned_t() -> Vec<(f64, f64)> {
        let t = [
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, -20.0),
            (10.0, 0.0),
            (0.0, -20.0),
        ];
        let (s, c) = 30.0_f64.to_radians().sin_cos();
        t.iter()
            .map(|&(x, y)| (x * c - y * s, x * s + y * c))
            .collect()
    }

    fn loops(xy: &[(f64, f64)]) -> Result<(Vec<Vec<Corner>>, usize), &'static str> {
        let (s, w) = corners(xy);
        simple_loops(&s, &w)
    }

    fn area(l: &[Corner]) -> f64 {
        let n = l.len();
        let twice: f64 = (0..n)
            .map(|i| l[i].0.x * l[(i + 1) % n].0.y - l[(i + 1) % n].0.x * l[i].0.y)
            .sum();
        twice.abs() / 2.0
    }

    fn areas(xy: &[(f64, f64)]) -> Vec<f64> {
        let (found, _) = loops(xy).unwrap();
        found.iter().map(|l| area(l)).collect()
    }

    fn near(got: &[f64], want: &[f64]) -> bool {
        let mut got = got.to_vec();
        got.sort_by(f64::total_cmp);
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6)
    }

    #[test]
    fn a_simple_outline_is_one_loop_as_it_is() {
        let found = loops(&[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (5.0, 5.0), (0.0, 5.0)]);
        let (l, dropped) = found.unwrap();
        assert_eq!((l.len(), l[0].len(), dropped), (1, 5, 0));
    }

    #[test]
    fn a_figure_eight_is_two_loops_covering_both_lobes() {
        let eight = [(0.0, 0.0), (20.0, 20.0), (20.0, 0.0), (0.0, 20.0)];
        // Both lobes: two triangles of 100 each.
        assert!(near(&areas(&eight), &[100.0, 100.0]));
    }

    /// The waist of the eight is a corner the outline passes twice.
    #[test]
    fn a_figure_eight_whose_waist_is_a_corner_is_two_loops() {
        let eight = [
            (0.0, 0.0),
            (10.0, 10.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (10.0, 10.0),
            (0.0, 20.0),
        ];
        assert!(near(&areas(&eight), &[100.0, 100.0]));
        // The waist as the outline's first corner too.
        let first = [
            (10.0, 10.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (10.0, 10.0),
            (0.0, 20.0),
            (0.0, 0.0),
        ];
        assert!(near(&areas(&first), &[100.0, 100.0]));
    }

    #[test]
    fn three_lobes_in_a_chain_are_three_loops() {
        let chain = [
            (0.0, 0.0),
            (10.0, 10.0),
            (20.0, 0.0),
            (20.0, 10.0),
            (10.0, 0.0),
            (0.0, 10.0),
        ];
        assert!(near(&areas(&chain), &[25.0, 25.0, 50.0]));
    }

    #[test]
    fn a_spike_along_its_edge_and_a_repeated_corner_are_dropped() {
        let spiked = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (10.0, 8.0),
            (10.0, 5.0),
            (0.0, 5.0),
        ];
        let (found, dropped) = loops(&spiked).unwrap();
        assert_eq!((found.len(), found[0].len(), dropped), (1, 4, 3));
        assert!((area(&found[0]) - 50.0).abs() < 1e-9);
    }

    /// A spike off its edges, at a corner and from an edge's middle.
    #[test]
    fn an_angled_spike_is_dropped() {
        let at_corner = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (14.0, 9.0),
            (10.0, 5.0),
            (0.0, 5.0),
        ];
        let (found, dropped) = loops(&at_corner).unwrap();
        assert_eq!((found.len(), found[0].len(), dropped), (1, 4, 2));
        let mid_edge = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (5.0, 5.0),
            (8.0, 9.0),
            (5.0, 5.0),
            (0.0, 5.0),
        ];
        let (found, dropped) = loops(&mid_edge).unwrap();
        assert_eq!((found.len(), found[0].len(), dropped), (1, 4, 3));
        assert!((area(&found[0]) - 50.0).abs() < 1e-9);
    }

    #[test]
    fn a_curl_over_itself_is_not_kept() {
        let curl = [
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, 30.0),
            (10.0, 30.0),
            (10.0, 10.0),
            (20.0, 10.0),
            (20.0, 40.0),
            (0.0, 40.0),
        ];
        assert_eq!(loops(&curl).map(|r| r.0.len()), Err(OVERLAPS));
    }

    /// A curl whose inner loop meets the crossing at about 20 degrees is
    /// wound twice inside it, however sharp the corner.
    #[test]
    fn a_sharp_curl_over_itself_is_not_kept() {
        let curl = [
            (0.0, 0.0),
            (60.0, 0.0),
            (60.0, 30.0),
            (10.0, 30.0),
            (10.0, 22.0),
            (20.0, 25.0),
            (47.5, 35.0),
            (47.5, 50.0),
            (0.0, 50.0),
        ];
        assert_eq!(loops(&curl).map(|r| r.0.len()), Err(OVERLAPS));
    }

    /// A stroke crossing itself three times in the order 1 2 3 1 2 3, a
    /// lobe turned outside: every face winds -1, 0 or 1, but the walk's two
    /// loops (the top and the bottom, each with the left lens) both hold
    /// the left lens, which winds 0. Neither fill rule fills it, so the
    /// loops are not the copper: not kept.
    #[test]
    fn loops_that_both_hold_an_unwound_face_are_not_kept() {
        let stroke = [
            (0.0, 0.0),
            (-10.0, 10.0),
            (-10.0, 40.0),
            (90.0, 40.0),
            (90.0, 10.0),
            (80.0, 0.0),
            (70.0, -10.0),
            (40.0, 0.0),
            (10.0, 10.0),
            (0.0, 0.0),
            (-10.0, -10.0),
            (-10.0, -40.0),
            (90.0, -40.0),
            (90.0, -10.0),
            (80.0, 0.0),
            (70.0, 10.0),
            (40.0, 0.0),
            (10.0, -10.0),
        ];
        assert_eq!(loops(&stroke).map(|r| r.0.len()), Err(NOT_SIMPLE));
    }

    /// A five-pointed star drawn in one stroke winds its middle twice.
    #[test]
    fn a_pentagram_is_not_kept() {
        let star = [
            (0.0, 100.0),
            (-58.8, -80.9),
            (95.1, 30.9),
            (-95.1, 30.9),
            (58.8, -80.9),
        ];
        assert_eq!(loops(&star).map(|r| r.0.len()), Err(OVERLAPS));
    }

    /// Two lobes below a base, the corner between them on the middle of the
    /// base, the whole turned 30 degrees: stored in whole nm the corner
    /// lands about 0.25 nm across the base, and the loops are still the
    /// two lobes.
    #[test]
    fn a_corner_on_an_edge_off_the_axes_is_cut_there() {
        assert!(near(&areas(&turned_t()), &[100.0, 100.0]));
    }

    /// Three edges through one point: one node, three lobes.
    #[test]
    fn three_edges_through_one_point_are_cut_there_once() {
        let h = 8.660254;
        let propeller = [
            (10.0, 0.0),
            (-10.0, 0.0),
            (-5.0, h),
            (5.0, -h),
            (-5.0, -h),
            (5.0, h),
        ];
        let lobe = 5.0 * h;
        assert!(near(&areas(&propeller), &[lobe, lobe, lobe]));
    }

    /// A short edge within half a nm of a long one's line, at a slight
    /// slope: only the short edge's ends lie on the other's line, and it is
    /// found either way round.
    #[test]
    fn edges_along_each_other_are_found_from_either_edge() {
        let nm = |x: f64, y: f64| (x / 25400.0, y / 25400.0);
        let back = [
            nm(0.0, 0.0),
            nm(100_000.0, 1.0),
            nm(100_000.0, 50_000.0),
            nm(45_000.0, 50_000.0),
            nm(45_000.0, 0.0),
            nm(30_000.0, 0.0),
            nm(30_000.0, 50_000.0),
            nm(0.0, 50_000.0),
        ];
        assert_eq!(loops(&back).map(|r| r.0.len()), Err(NOT_SIMPLE));
        let (mut s, mut w) = corners(&back);
        s.reverse();
        w.reverse();
        assert_eq!(simple_loops(&s, &w).map(|r| r.0.len()), Err(NOT_SIMPLE));
    }

    /// Two edges that run along each other: the outline runs back along
    /// itself.
    #[test]
    fn an_outline_running_back_along_itself_is_not_kept() {
        let back = [
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, 10.0),
            (20.0, 10.0),
            (20.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
        ];
        assert_eq!(loops(&back).map(|r| r.0.len()), Err(NOT_SIMPLE));
    }

    #[test]
    fn too_few_or_collinear_corners_are_not_kept() {
        let cases: [&[(f64, f64)]; 4] = [
            &[],
            &[(1.0, 1.0)],
            &[(0.0, 0.0), (5.0, 0.0)],
            &[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (3.0, 0.0)],
        ];
        for xy in cases {
            assert_eq!(loops(xy).map(|r| r.0.len()), Err(NOT_SIMPLE), "{xy:?}");
        }
    }

    /// Corners one stored nm apart are one corner, and an outline simple
    /// once they are says how many it lost.
    #[test]
    fn corners_stored_as_one_point_are_one() {
        let close = 0.00001; // 0.254 nm
        let xy = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0 + close, 0.0),
            (10.0, 5.0),
            (0.0, 5.0),
        ];
        let (found, dropped) = loops(&xy).unwrap();
        assert_eq!((found.len(), found[0].len(), dropped), (1, 4, 1));
    }
}
