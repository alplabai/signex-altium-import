//! Internal planes, each a pour over the board outline on its net.

use std::collections::BTreeSet;

use altium_format::pcb::PcbDoc;
use signex_sketch::geom::{
    BoolOp, CornerStyle, Point2, Sign, offset_polygon, orient2d, polygon_op, signed_area,
};
use signex_types::pcb::{Footprint, PcbBoard, Point, Zone};
use uuid::Uuid;

use super::LayerNames;
use super::plane_islands::{PlaneVoid, island_pours, report_all_dropped};
use super::plane_rules::PlaneRules;
use super::zones::{POUR_FILL, zone};
use crate::keepouts::plane_void;
use crate::report::Report;
use crate::units::mm;

pub(super) const SPLIT_PLANE_NETS_LOST: &str = "split plane written as one pour on its plane net: \
     the plane areas of its other nets are lost";

pub(super) const PLANE_CUTOUT: &str = "footprint cutout grown by the plane pullback imported as \
     a void (keepout) in the plane's pour, not a hole in it";

pub(super) const PULLBACK_NOT_APPLIED: &str =
    "plane pullback could not be applied to the board outline; the plane pours to the board edge";

/// Each internal plane as a pour over the board outline, pulled back from
/// the edge by `PLANEnPULLBACK`, on the plane's net (`PLANEnNETNAME`), so
/// Signex fills it; a plane with no net is written without one and
/// reported. A split plane keeps only its plane net (reported).
pub(super) fn plane_pours(
    doc: &PcbDoc,
    names: &LayerNames,
    outline: &[Point],
    split_planes: &BTreeSet<u16>,
    report: &mut Report,
) -> Vec<Zone> {
    let mut pours = Vec::new();
    let mut rules = PlaneRules::read(doc);
    for (n, token) in &names.planes {
        if outline.len() < 3 {
            report.warn(
                "pcb.plane_no_outline",
                "plane not written: the board has no outline to pour it over",
            );
            continue;
        }
        if split_planes.contains(n) {
            report.warn("pcb.split_plane_nets_lost", SPLIT_PLANE_NETS_LOST);
        }
        let pullback = pullback(doc, *n);
        let net = plane_net(doc, *n);
        if net.is_none() {
            report.warn(
                "pcb.plane_no_net",
                "plane with no net written as a pour without a net",
            );
        }
        let area = pulled_back(outline, pullback, token, report);
        let mut z = zone(doc, net, token.clone(), area);
        z.fill_type = POUR_FILL.into();
        z.clearance = 0.0;
        // Plane connect and plane clearance rules (#157).
        rules.apply(&mut z);
        pours.push(z);
    }
    rules.report(report);
    pours
}

/// Plane `n`'s net (`PLANEnNETNAME`), by its index in the board's nets;
/// `None` when it names none of them.
pub(super) fn plane_net(doc: &PcbDoc, n: u16) -> Option<u16> {
    let net_name = doc.board.params.string(&format!("PLANE{n}NETNAME"));
    (doc.nets.iter())
        .position(|name| *name == net_name)
        .and_then(|i| u16::try_from(i).ok())
}

/// Plane `n`'s pullback from the board edge, mm (`PLANEnPULLBACK`).
fn pullback(doc: &PcbDoc, n: u16) -> f64 {
    let key = format!("PLANE{n}PULLBACK");
    // A plane past 16 has no such key: its stack row's
    // `PULLBACKDISTANCE` gives it (#86).
    let row = || {
        (doc.board.stack.rows.iter())
            .find(|r| r.layer.and_then(|l| l.plane_number()) == Some(n))
            .and_then(|r| r.pullback_mils)
    };
    doc.board.params.pcb_mils(&key).or_else(row).map_or(0.0, mm)
}

/// The voids and cutouts of the planes (#3), once the board has them all:
/// each void (a fill or region on a plane, by layer) and each through
/// cutout of a footprint, grown by the plane's pullback, becomes a hole in
/// the plane's pour when it is one there (strictly inside, apart from the
/// other holes: `Zone::usable_holes`). Else it is a keepout zone on the
/// plane, reported. `plane_ids` are the plane pours' own zones: a polygon
/// pour on the plane layer is not the plane and gets no hole. A void that
/// is a hole keeps plane copper in its own holes (#185).
pub(super) fn cut_planes(
    doc: &PcbDoc,
    names: &LayerNames,
    voids: Vec<PlaneVoid>,
    plane_ids: &[Uuid],
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let cutouts = through_cutouts(&board.footprints);
    for (n, token) in &names.planes {
        let pullback = pullback(doc, *n);
        let own = voids
            .iter()
            .filter(|v| v.layer == *token)
            .map(|v| (v, false));
        let grown: Vec<PlaneVoid> = if pullback > 0.0 {
            (cutouts.iter())
                .filter_map(|c| grown_by(c, pullback))
                .map(|outline| PlaneVoid {
                    layer: token.clone(),
                    outline,
                    islands: Vec::new(),
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut candidates: Vec<(&PlaneVoid, bool)> =
            own.chain(grown.iter().map(|g| (g, true))).collect();
        candidates.sort_by(|a, b| cut_first(a.0, b.0));
        let at = board
            .zones
            .iter()
            .position(|z| z.layer == *token && plane_ids.contains(&z.uuid));
        let mut kept = Vec::new();
        for (void, cutout) in candidates {
            let outline = &void.outline;
            let hole = at.is_some_and(|i| try_hole(&mut board.zones[i], outline));
            if let Some(i) = at.filter(|_| hole) {
                kept.extend(island_pours(&board.zones[i], void, report));
            } else {
                report_all_dropped(void, "void_kept_out", report);
                kept.push(plane_void(token.clone(), outline.clone()));
                let (kind, message) = if cutout {
                    ("cutout", PLANE_CUTOUT)
                } else {
                    ("void", super::PLANE_VOID)
                };
                let detail = serde_json::json!({ "layer": token, "kind": kind });
                report.warn_detail("pcb.plane_void_keepout", message, detail);
            }
        }
        board.zones.extend(kept);
    }
    // A void on a plane outside the stack (`Unmapped<n>`) has no pour:
    // a keepout there, as before.
    let planes: Vec<&String> = names.planes.iter().map(|(_, t)| t).collect();
    for void in voids.into_iter().filter(|v| !planes.contains(&&v.layer)) {
        report_all_dropped(&void, "no_plane", report);
        let detail = serde_json::json!({ "layer": void.layer, "kind": "void" });
        report.warn_detail("pcb.plane_void_keepout", super::PLANE_VOID, detail);
        board.zones.push(plane_void(void.layer, void.outline));
    }
}

/// The order the voids of a plane are cut in (#185): those with islands
/// first, the larger of them first, so no island hangs on the file's
/// order. A void inside another's hole, cut first, would make that one a
/// keepout and drop its islands; cut second, it is a keepout inside the
/// island. Voids without islands keep the file's order, the board's own
/// voids before the grown cutouts.
fn cut_first(a: &PlaneVoid, b: &PlaneVoid) -> std::cmp::Ordering {
    let area = |v: &PlaneVoid| {
        let ring: Vec<Point2> = v.outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
        signed_area(&ring).abs()
    };
    match (a.islands.is_empty(), b.islands.is_empty()) {
        (false, false) => area(b).total_cmp(&area(a)),
        (a_bare, b_bare) => a_bare.cmp(&b_bare),
    }
}

/// Whether `outline` is a hole of pour `z` as it stands; if so it is one.
fn try_hole(z: &mut Zone, outline: &[Point]) -> bool {
    z.holes.push(outline.to_vec());
    if z.usable_holes().len() == z.holes.len() {
        return true;
    }
    z.holes.pop();
    false
}

/// The boundaries, on the board, of every footprint's through cutouts.
fn through_cutouts(footprints: &[Footprint]) -> Vec<Vec<Point>> {
    let placed = footprints.iter().flat_map(Footprint::placed_cutouts);
    placed.filter(|c| c.through).map(|c| c.boundary).collect()
}

/// `ring` grown by `by` mm with round corners, so a pour around it keeps
/// that far: grown to the corners' chords, which lie inside the true arc;
/// `None` when the offset fails.
fn grown_by(ring: &[Point], by: f64) -> Option<Vec<Point>> {
    let ring: Vec<Point2> = ring.iter().map(|p| Point2::new(p.x, p.y)).collect();
    let round = CornerStyle::Round {
        arc_segments: ARC_SEGMENTS,
    };
    // A corner's arc turns at most 180 degrees in ARC_SEGMENTS chords. The
    // straight edges move out by the same factor, about 0.5% past the
    // pullback: on the safe side.
    let half_step = std::f64::consts::PI / f64::from(2 * ARC_SEGMENTS);
    let out = offset_polygon(&ring, by / half_step.cos(), round);
    (out.len() >= 3).then(|| out.into_iter().map(|p| Point::new(p.x, p.y)).collect())
}

/// Chords per round corner of a pullback.
const ARC_SEGMENTS: u32 = 16;

/// `outline` shrunk by `pullback` mm for plane `layer`. An offset that
/// collapses or turns the outline inside out is not applied, and reported;
/// an inner corner left beveled is reported where it is.
fn pulled_back(outline: &[Point], pullback: f64, layer: &str, report: &mut Report) -> Vec<Point> {
    if pullback <= 0.0 {
        return outline.to_vec();
    }
    let mut ring: Vec<Point2> = outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
    // The offset needs every edge to have a length: drop a closing repeat.
    if let (Some(first), Some(last)) = (ring.first(), ring.last())
        && ring.len() > 1
        && first.distance(*last) < 1e-9
    {
        ring.pop();
    }
    let inner = offset_polygon(&ring, -pullback, CornerStyle::Miter { miter_limit: 4.0 });
    let (before, after) = (signed_area(&ring), signed_area(&inner));
    if inner.len() < 3 || before * after <= 0.0 || after.abs() >= before.abs() {
        report.warn("pcb.pullback_not_applied", PULLBACK_NOT_APPLIED);
        return outline.to_vec();
    }
    let (inner, beveled) = rounded_inner_corners(inner, &ring, pullback);
    for at in beveled {
        let detail = serde_json::json!({ "layer": layer, "x": at.x, "y": at.y });
        report.warn_detail(
            "pcb.pullback_corner_beveled",
            PULLBACK_CORNER_BEVELED,
            detail,
        );
    }
    inner.into_iter().map(|p| Point::new(p.x, p.y)).collect()
}

pub(super) const PULLBACK_CORNER_BEVELED: &str = "plane pullback beveled at an inner corner of the board outline: \
     the plane comes a little closer to that corner than the pullback";

/// `inner`, the offset of `ring` by `pullback` with its inner (reflex)
/// corners beveled, with the copper within `pullback` of each such corner
/// cut away, so the pour keeps the pullback there too: a disk about the
/// corner, a little larger than the pullback so the bevel's ends lie inside
/// it. A corner where the cut cannot be made (the cut would split the
/// pour, or the offset crosses itself where the outline is narrower than
/// twice the pullback) stays beveled; those corners are returned too.
fn rounded_inner_corners(
    inner: Vec<Point2>,
    ring: &[Point2],
    pullback: f64,
) -> (Vec<Point2>, Vec<Point2>) {
    let ccw = signed_area(ring) > 0.0;
    let n = ring.len();
    let (mut out, mut beveled) = (inner, Vec::new());
    for i in 0..n {
        let (prev, curr, next) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        let reflex = match orient2d(prev, curr, next) {
            Sign::Positive => !ccw,
            Sign::Negative => ccw,
            Sign::Zero => false,
        };
        if !reflex {
            continue;
        }
        let disk = disk_about(curr, pullback);
        match polygon_op(&out, &disk, BoolOp::Difference) {
            Ok(mut rings) if rings.len() == 1 => out = rings.remove(0),
            _ => beveled.push(curr),
        }
    }
    (out, beveled)
}

/// A polygon about `centre` whose every edge lies a little more than
/// `radius` from it.
fn disk_about(centre: Point2, radius: f64) -> Vec<Point2> {
    let steps = 4 * ARC_SEGMENTS;
    let step = std::f64::consts::TAU / f64::from(steps);
    let r = radius * (1.0 + 1e-6) / (step / 2.0).cos();
    let at = |k: u32| {
        let t = step * f64::from(k);
        Point2::new(centre.x + r * t.cos(), centre.y + r * t.sin())
    };
    (0..steps).map(at).collect()
}

#[cfg(test)]
mod tests {
    use altium_format::pcb::{self as apcb, Layer, Vertex};
    use altium_format::sch::Pt;
    use signex_sketch::geom::{point_in_polygon, point_to_segment_distance};

    use super::*;
    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    const MM: f64 = 0.0254;

    /// The one-pad board with plane 1 (net GND) between top and bottom,
    /// its outline `corners` (mils), and board `params`.
    fn plane_board(corners: &[(f64, f64)], params: &str) -> PcbDoc {
        plane_board_on(Layer::TOP, corners, params)
    }

    /// As [`plane_board`], the part on `side`.
    fn plane_board_on(side: Layer, corners: &[(f64, f64)], params: &str) -> PcbDoc {
        let mut doc = one_pad_board(side, 0.0);
        let stack = [Layer::TOP, Layer(39), Layer::BOTTOM];
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        let vertex = |&(x, y): &(f64, f64)| Vertex {
            at: Pt::new(x, y),
            arc: None,
        };
        doc.board.outline = corners.iter().map(vertex).collect();
        let params = format!("|PLANE1NETNAME=GND{params}|");
        doc.board.params = altium_format::Params::parse(params.as_bytes());
        doc.nets = vec!["GND".into()];
        doc
    }

    const SQUARE: [(f64, f64); 4] = [(0.0, 0.0), (3000.0, 0.0), (3000.0, 3000.0), (0.0, 3000.0)];

    /// Board space (mils) on the Signex board of a 3000 mil high outline.
    fn world(x: f64, y: f64) -> Point2 {
        Point2::new(x * MM, (3000.0 - y) * MM)
    }

    fn plane_fill(doc: &mut PcbDoc, a: (f64, f64), b: (f64, f64)) {
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer(39),
                ..Default::default()
            },
            a: Pt::new(a.0, a.1),
            b: Pt::new(b.0, b.1),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
    }

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    fn pour(board: &PcbBoard) -> &Zone {
        let on = |z: &&Zone| z.layer == "Inner1Copper" && z.fill_type == POUR_FILL;
        board.zones.iter().find(on).expect("the plane pour")
    }

    fn plane_keepouts(board: &PcbBoard) -> usize {
        let on = |z: &&Zone| z.layer == "Inner1Copper" && z.fill_type == "keepout";
        board.zones.iter().filter(on).count()
    }

    fn void_kinds(report: &Report) -> Vec<String> {
        let items = report.items().iter();
        let voids = items.filter(|i| i.code == "pcb.plane_void_keepout");
        voids
            .map(|i| i.detail["kind"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// #3: a void reaching past the plane's edge is no hole: a keepout on
    /// the plane, reported.
    #[test]
    fn a_void_over_the_planes_edge_stays_a_keepout() {
        let mut doc = plane_board(&SQUARE, "");
        plane_fill(&mut doc, (2900.0, 100.0), (3100.0, 200.0));
        let (board, report) = converted(&doc);
        assert!(pour(&board).holes.is_empty());
        assert_eq!(plane_keepouts(&board), 1);
        assert_eq!(void_kinds(&report), ["void"]);
    }

    /// #3: of two voids that overlap, the first is a hole, the second
    /// (it would cross the first) a keepout.
    #[test]
    fn of_two_overlapping_voids_one_is_a_hole() {
        let mut doc = plane_board(&SQUARE, "");
        plane_fill(&mut doc, (100.0, 100.0), (300.0, 300.0));
        plane_fill(&mut doc, (200.0, 200.0), (400.0, 400.0));
        let (board, report) = converted(&doc);
        assert_eq!(pour(&board).holes.len(), 1);
        assert_eq!(plane_keepouts(&board), 1);
        assert_eq!(void_kinds(&report), ["void"]);
    }

    /// #3: on an L-shaped board the plane keeps its pullback everywhere,
    /// the inner corner of the L included, where a bevel would come closer.
    #[test]
    fn a_plane_keeps_its_pullback_at_an_inner_corner() {
        let l = [
            (0.0, 0.0),
            (3000.0, 0.0),
            (3000.0, 1500.0),
            (1500.0, 1500.0),
            (1500.0, 3000.0),
            (0.0, 3000.0),
        ];
        let doc = plane_board(&l, "|PLANE1PULLBACK=50mil");
        let (board, report) = converted(&doc);
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(!codes.contains(&"pcb.pullback_corner_beveled"), "{codes:?}");
        assert!(!codes.contains(&"pcb.pullback_not_applied"), "{codes:?}");
        let edge: Vec<Point2> = l.iter().map(|&(x, y)| world(x, y)).collect();
        let to_edge = |p: Point2| {
            let n = edge.len();
            (0..n)
                .map(|i| point_to_segment_distance(p, edge[i], edge[(i + 1) % n]))
                .fold(f64::INFINITY, f64::min)
        };
        let outline = &pour(&board).outline;
        let n = outline.len();
        let near = (0..n).flat_map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % n]);
            (0..=10).map(move |k| {
                let t = f64::from(k) / 10.0;
                Point2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
            })
        });
        let closest = near.map(to_edge).fold(f64::INFINITY, f64::min);
        assert!(closest >= 50.0 * MM * (1.0 - 1e-6), "{closest}");
        // The disk takes only what is within the pullback: 1.05 pullbacks
        // from the inner corner, on its diagonal, is plane.
        let d = 1.05 * 50.0 / std::f64::consts::SQRT_2;
        let ring: Vec<Point2> = outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
        assert!(point_in_polygon(world(1500.0 - d, 1500.0 - d), &ring));
    }

    /// #3: where the outline is narrower than twice the pullback beside an
    /// inner corner, cutting the corner would split the pour: the corner
    /// stays beveled, reported where it is.
    #[test]
    fn an_inner_corner_that_cannot_be_cut_stays_beveled() {
        // A 200 mil notch down to 400.1 mil above the bottom edge.
        let notched = [
            (0.0, 0.0),
            (2000.0, 0.0),
            (2000.0, 2000.0),
            (1100.0, 2000.0),
            (1100.0, 400.1),
            (900.0, 400.1),
            (900.0, 2000.0),
            (0.0, 2000.0),
        ];
        let doc = plane_board(&notched, "|PLANE1PULLBACK=200mil");
        let (board, report) = converted(&doc);
        let items = report.items().iter();
        let beveled: Vec<_> = items
            .filter(|i| i.code == "pcb.pullback_corner_beveled")
            .collect();
        // Both corners of the notch, where they are on the board.
        assert_eq!(beveled.len(), 2);
        assert!(beveled.iter().all(|i| i.detail["layer"] == "Inner1Copper"));
        let at = |i: &&crate::report::Item| {
            let v = |k: &str| i.detail[k].as_f64().unwrap_or(f64::NAN);
            (v("x"), v("y"))
        };
        let mut corners: Vec<(f64, f64)> = beveled.iter().map(at).collect();
        corners.sort_by(|a, b| a.0.total_cmp(&b.0));
        for ((x, y), want) in corners.into_iter().zip([900.0, 1100.0]) {
            assert!((x - want * MM).abs() < 1e-9, "{x}");
            assert!((y - (2000.0 - 400.1) * MM).abs() < 1e-9, "{y}");
        }
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(!codes.contains(&"pcb.pullback_not_applied"));
        // Still pulled back: 100 mil in from the bottom edge is no plane.
        let outline = &pour(&board).outline;
        let ring: Vec<Point2> = outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
        let near_edge = Point2::new(500.0 * MM, (2000.0 - 100.0) * MM);
        assert!(!point_in_polygon(near_edge, &ring));
    }

    /// A footprint board cutout (60 mil square at (1000, 2000) mil).
    fn add_cutout(doc: &mut PcbDoc, at: (f64, f64)) {
        let (x, y) = at;
        let corners = [
            (x - 30.0, y - 30.0),
            (x + 30.0, y - 30.0),
            (x + 30.0, y + 30.0),
            (x - 30.0, y + 30.0),
        ];
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::MULTI_LAYER,
                component: Some(0),
                ..Default::default()
            },
            outline: corners.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
            params: altium_format::Params::parse(b"|KIND=1|ISBOARDCUTOUT=TRUE|"),
            ..Default::default()
        });
    }

    fn holds(hole: &[Point], p: Point2) -> bool {
        let ring: Vec<Point2> = hole.iter().map(|q| Point2::new(q.x, q.y)).collect();
        point_in_polygon(p, &ring)
    }

    /// #3: a grown cutout reaching the pour's edge, or meeting a void
    /// already a hole, is a keepout on the plane (kind cutout).
    #[test]
    fn a_grown_cutout_that_is_no_hole_is_a_keepout() {
        let mut at_edge = plane_board(&SQUARE, "|PLANE1PULLBACK=50mil");
        add_cutout(&mut at_edge, (2960.0, 1000.0));
        let mut by_void = plane_board(&SQUARE, "|PLANE1PULLBACK=50mil");
        add_cutout(&mut by_void, (1000.0, 2000.0));
        plane_fill(&mut by_void, (1060.0, 1990.0), (1100.0, 2010.0));
        for (doc, holes) in [(at_edge, 0), (by_void, 1)] {
            let (board, report) = converted(&doc);
            assert_eq!(pour(&board).holes.len(), holes);
            assert_eq!(plane_keepouts(&board), 1);
            assert_eq!(void_kinds(&report), ["cutout"]);
            // Its own message: a summary grouped by message keeps it
            // apart from the voids.
            let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
            assert!(messages.contains(&PLANE_CUTOUT), "{messages:?}");
            assert!(!messages.contains(&crate::pcb::PLANE_VOID), "{messages:?}");
        }
    }

    /// Review of #3: a polygon pour on the plane layer comes before the
    /// plane in the zones; a void under it is a hole in the plane pour,
    /// not in the polygon.
    #[test]
    fn a_void_under_a_polygon_on_the_plane_is_a_hole_in_the_plane() {
        let mut doc = plane_board(&SQUARE, "");
        let corners = [
            (50.0, 50.0),
            (1500.0, 50.0),
            (1500.0, 1500.0),
            (50.0, 1500.0),
        ];
        doc.polygons.push(apcb::Polygon {
            layer: Layer(39),
            vertices: corners
                .iter()
                .map(|&(x, y)| Vertex {
                    at: Pt::new(x, y),
                    arc: None,
                })
                .collect(),
            params: altium_format::Params::parse(b"|KIND=0|"),
            ..Default::default()
        });
        plane_fill(&mut doc, (100.0, 100.0), (300.0, 300.0));
        let (board, report) = converted(&doc);
        let on = |z: &&Zone| z.layer == "Inner1Copper" && z.fill_type == POUR_FILL;
        let pours: Vec<&Zone> = board.zones.iter().filter(on).collect();
        let [polygon, plane] = pours.as_slice() else {
            panic!("{pours:?}")
        };
        assert!(polygon.holes.is_empty());
        assert_eq!(plane.holes.len(), 1);
        assert!(void_kinds(&report).is_empty());
    }

    /// #3: with no pullback a cutout makes no hole in the plane.
    #[test]
    fn with_no_pullback_a_cutout_is_no_plane_hole() {
        let mut doc = plane_board(&SQUARE, "");
        add_cutout(&mut doc, (1000.0, 2000.0));
        let (board, report) = converted(&doc);
        assert!(pour(&board).holes.is_empty());
        assert_eq!(plane_keepouts(&board), 0);
        assert!(void_kinds(&report).is_empty());
    }

    /// #3: a bottom-side part's cutout is a hole where the board has it.
    #[test]
    fn a_bottom_side_cutout_is_a_plane_hole_where_it_is() {
        let mut doc = plane_board_on(Layer::BOTTOM, &SQUARE, "|PLANE1PULLBACK=50mil");
        add_cutout(&mut doc, (1000.0, 2000.0));
        let (board, _) = converted(&doc);
        let holes = &pour(&board).holes;
        assert_eq!(holes.len(), 1);
        assert!(holds(&holes[0], world(1000.0, 2000.0)));
        assert!(holds(&holes[0], world(945.0, 2000.0)));
        assert!(!holds(&holes[0], world(895.0, 2000.0)));
    }

    /// #3: a void on a plane with no pour (the board has no outline), or
    /// on a plane outside the stack, is a keepout, as before.
    #[test]
    fn a_void_with_no_pour_to_cut_is_a_keepout() {
        let mut no_outline = plane_board(&[], "");
        plane_fill(&mut no_outline, (100.0, 100.0), (200.0, 200.0));
        let (board, report) = converted(&no_outline);
        assert_eq!(plane_keepouts(&board), 1);
        assert_eq!(void_kinds(&report), ["void"]);
        let mut unmapped = plane_board(&SQUARE, "");
        unmapped.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer(40),
                ..Default::default()
            },
            a: Pt::new(100.0, 100.0),
            b: Pt::new(200.0, 200.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        let (board, report) = converted(&unmapped);
        let off_stack = |z: &&Zone| z.layer.starts_with("Unmapped") && z.fill_type == "keepout";
        assert_eq!(board.zones.iter().filter(off_stack).count(), 1);
        assert_eq!(void_kinds(&report), ["void"]);
    }

    /// #3: a footprint's through cutout inside the plane, with a pullback,
    /// is a hole in the plane's pour grown by the pullback.
    #[test]
    fn a_cutout_is_a_plane_hole_grown_by_the_pullback() {
        let mut doc = plane_board(&SQUARE, "|PLANE1PULLBACK=50mil");
        let corners = [
            (970.0, 1970.0),
            (1030.0, 1970.0),
            (1030.0, 2030.0),
            (970.0, 2030.0),
        ];
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::MULTI_LAYER,
                component: Some(0),
                ..Default::default()
            },
            outline: corners.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
            params: altium_format::Params::parse(b"|KIND=1|ISBOARDCUTOUT=TRUE|"),
            ..Default::default()
        });
        let (board, report) = converted(&doc);
        assert_eq!(board.footprints[0].cutouts.len(), 1);
        let holes = &pour(&board).holes;
        assert_eq!(holes.len(), 1);
        let hole: Vec<Point2> = holes[0].iter().map(|p| Point2::new(p.x, p.y)).collect();
        // 25 mil past the cutout's edge is still clear; 75 mil is plane.
        assert!(point_in_polygon(world(1055.0, 2000.0), &hole));
        assert!(!point_in_polygon(world(1105.0, 2000.0), &hole));
        assert!(void_kinds(&report).is_empty());
    }

    /// The square from `a` to `b` (mils), in the file's frame.
    fn square_mils(a: (f64, f64), b: (f64, f64)) -> Vec<Pt> {
        [(a.0, a.1), (b.0, a.1), (b.0, b.1), (a.0, b.1)]
            .iter()
            .map(|&(x, y)| Pt::new(x, y))
            .collect()
    }

    /// A free void region on plane 1 over 1000..2000 mil, with `holes`.
    fn plane_void_region(doc: &mut PcbDoc, holes: Vec<Vec<Pt>>) {
        let outline = square_mils((1000.0, 1000.0), (2000.0, 2000.0));
        doc.primitives.regions.push(plane_region(outline, holes));
    }

    /// A free void region on plane 1 over `outline`, with `holes`.
    fn plane_region(outline: Vec<Pt>, holes: Vec<Vec<Pt>>) -> apcb::Region {
        apcb::Region {
            common: apcb::Common {
                layer: Layer(39),
                ..Default::default()
            },
            outline,
            outline_lossy: !holes.is_empty(),
            holes,
            params: altium_format::Params::parse(b"|KIND=0|"),
            ..Default::default()
        }
    }

    /// The pours on the plane other than the plane's own.
    fn islands(board: &PcbBoard) -> Vec<&Zone> {
        let plane = pour(board).uuid;
        let on =
            |z: &&Zone| z.layer == "Inner1Copper" && z.fill_type == POUR_FILL && z.uuid != plane;
        board.zones.iter().filter(on).collect()
    }

    fn ring(z: &Zone) -> Vec<Point2> {
        z.outline.iter().map(|p| Point2::new(p.x, p.y)).collect()
    }

    fn islands_dropped(report: &Report) -> Option<&serde_json::Value> {
        let item = (report.items().iter()).find(|i| i.code == "pcb.plane_void_islands_dropped");
        item.map(|i| &i.detail)
    }

    /// #185: each hole of a plane void keeps plane copper: a pour on the
    /// plane over the hole, on the plane's net, with the plane pour's
    /// clearance and relief; the void itself is a hole in the plane.
    #[test]
    fn each_hole_of_a_plane_void_is_an_island_of_plane() {
        let first = square_mils((1200.0, 1200.0), (1400.0, 1400.0));
        let second = square_mils((1600.0, 1600.0), (1800.0, 1800.0));
        for (holes, count) in [(vec![first.clone()], 1), (vec![first, second], 2)] {
            let mut doc = plane_board(&SQUARE, "");
            plane_void_region(&mut doc, holes);
            let (board, report) = converted(&doc);
            let plane = pour(&board);
            assert_eq!(plane.holes.len(), 1, "the void");
            let found = islands(&board);
            assert_eq!(found.len(), count);
            for island in &found {
                assert_eq!(island.net_name, "GND");
                assert_eq!(island.clearance, plane.clearance);
                assert_eq!(island.thermal_relief, plane.thermal_relief);
                assert!(island.holes.is_empty());
            }
            assert!(point_in_polygon(world(1300.0, 1300.0), &ring(found[0])));
            assert!(!point_in_polygon(world(1500.0, 1500.0), &ring(found[0])));
            if count == 2 {
                assert!(point_in_polygon(world(1700.0, 1700.0), &ring(found[1])));
            }
            assert!(islands_dropped(&report).is_none(), "{count}");
        }
    }

    /// #185: a hole crossing the void's outline is reported and not
    /// drawn; the others are carried. A void without holes is a hole in
    /// the plane alone, as before.
    #[test]
    fn a_hole_crossing_the_void_is_reported_not_drawn() {
        let inside = square_mils((1200.0, 1200.0), (1400.0, 1400.0));
        let crossing = square_mils((1900.0, 1500.0), (2100.0, 1700.0));
        let mut doc = plane_board(&SQUARE, "");
        plane_void_region(&mut doc, vec![inside, crossing]);
        let (board, report) = converted(&doc);
        assert_eq!(islands(&board).len(), 1);
        let line = islands_dropped(&report).expect("reported");
        assert_eq!(line["holes"], 2);
        assert_eq!(line["not_carried"], 1);
        assert_eq!(line["reasons"], serde_json::json!(["crosses_outline"]));

        let mut doc = plane_board(&SQUARE, "");
        plane_void_region(&mut doc, Vec::new());
        let (board, report) = converted(&doc);
        assert_eq!(pour(&board).holes.len(), 1);
        assert!(islands(&board).is_empty());
        assert!(islands_dropped(&report).is_none());
        assert!(void_kinds(&report).is_empty());
    }

    /// #185: a void that is no hole in the plane (here past its edge) is
    /// a keepout; its islands are reported, not drawn.
    #[test]
    fn the_islands_of_a_void_kept_out_are_reported() {
        let mut doc = plane_board(&SQUARE, "");
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer(39),
                ..Default::default()
            },
            outline: square_mils((2900.0, 1000.0), (3100.0, 2000.0)),
            outline_lossy: true,
            holes: vec![square_mils((2950.0, 1200.0), (2980.0, 1400.0))],
            params: altium_format::Params::parse(b"|KIND=0|"),
            ..Default::default()
        });
        let (board, report) = converted(&doc);
        assert!(islands(&board).is_empty());
        assert_eq!(plane_keepouts(&board), 1);
        let line = islands_dropped(&report).expect("reported");
        assert_eq!(line["reasons"], serde_json::json!(["void_kept_out"]));
    }

    /// #185: a void inside the hole of a void with islands gives the same
    /// board read either way round: the holed void is the plane's hole and
    /// keeps its island, the inner void a keepout on the plane inside it.
    #[test]
    fn a_void_inside_a_holed_void_is_cut_after_it_either_way() {
        let hole = square_mils((1200.0, 1200.0), (1400.0, 1400.0));
        let outer = plane_region(square_mils((1000.0, 1000.0), (2000.0, 2000.0)), vec![hole]);
        let inner = plane_region(square_mils((1250.0, 1250.0), (1350.0, 1350.0)), Vec::new());
        for regions in [vec![inner.clone(), outer.clone()], vec![outer, inner]] {
            let mut doc = plane_board(&SQUARE, "");
            doc.primitives.regions.extend(regions);
            let (board, report) = converted(&doc);
            let plane = pour(&board);
            assert_eq!(plane.holes.len(), 1, "the holed void");
            assert!(holds(&plane.holes[0], world(1100.0, 1100.0)));
            let found = islands(&board);
            assert_eq!(found.len(), 1);
            assert!(point_in_polygon(world(1300.0, 1300.0), &ring(found[0])));
            assert_eq!(plane_keepouts(&board), 1, "the inner void");
            assert_eq!(void_kinds(&report), ["void"]);
            assert!(islands_dropped(&report).is_none());
        }
    }

    /// #185: a void whose holes did not read is a hole in the plane, with
    /// no islands; the line says why and gives no counts, as the number of
    /// holes is not known.
    #[test]
    fn a_void_whose_holes_did_not_read_says_so_without_counts() {
        let mut doc = plane_board(&SQUARE, "");
        let mut void = plane_region(square_mils((1000.0, 1000.0), (2000.0, 2000.0)), Vec::new());
        void.holes_unread = true;
        void.outline_lossy = true;
        doc.primitives.regions.push(void);
        let (board, report) = converted(&doc);
        assert_eq!(pour(&board).holes.len(), 1);
        assert!(islands(&board).is_empty());
        let lines = (report.items().iter())
            .filter(|i| i.code == "pcb.plane_void_islands_dropped")
            .count();
        assert_eq!(lines, 1);
        let line = islands_dropped(&report).expect("reported");
        assert_eq!(
            *line,
            serde_json::json!({ "layer": "Inner1Copper", "reasons": ["unread"] })
        );
    }
}
