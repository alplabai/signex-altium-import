//! Internal planes, each a pour over the board outline on its net.

use std::collections::BTreeSet;

use altium_format::pcb::PcbDoc;
use signex_sketch::geom::{
    BoolOp, CornerStyle, Point2, Sign, offset_polygon, orient2d, polygon_op, signed_area,
};
use signex_types::pcb::{Footprint, PcbBoard, Point, Zone};

use super::LayerNames;
use super::zones::{POUR_FILL, zone};
use crate::keepouts::plane_void;
use crate::report::Report;
use crate::units::mm;

pub(super) const SPLIT_PLANE_NETS_LOST: &str = "split plane written as one pour on its plane net: \
     the plane areas of its other nets are lost";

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
    split_planes: &BTreeSet<u8>,
    report: &mut Report,
) -> Vec<Zone> {
    let mut pours = Vec::new();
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
        let net_name = doc.board.params.string(&format!("PLANE{n}NETNAME"));
        let net = doc
            .nets
            .iter()
            .position(|name| *name == net_name)
            .and_then(|i| u16::try_from(i).ok());
        if net.is_none() {
            report.warn(
                "pcb.plane_no_net",
                "plane with no net written as a pour without a net",
            );
        }
        let area = pulled_back(outline, pullback, report);
        let mut z = zone(doc, net, token.clone(), area);
        z.fill_type = POUR_FILL.into();
        z.clearance = 0.0;
        pours.push(z);
    }
    pours
}

/// Plane `n`'s pullback from the board edge, mm (`PLANEnPULLBACK`).
fn pullback(doc: &PcbDoc, n: u8) -> f64 {
    let key = format!("PLANE{n}PULLBACK");
    doc.board.params.pcb_mils(&key).map_or(0.0, mm)
}

/// The voids and cutouts of the planes (#3), once the board has them all:
/// each void (a fill or region on a plane, by layer) and each through
/// cutout of a footprint, grown by the plane's pullback, becomes a hole in
/// the plane's pour when it is one there (strictly inside, apart from the
/// other holes: `Zone::usable_holes`). Else it is a keepout zone on the
/// plane, reported.
pub(super) fn cut_planes(
    doc: &PcbDoc,
    names: &LayerNames,
    voids: Vec<(String, Vec<Point>)>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let cutouts = through_cutouts(&board.footprints);
    for (n, token) in &names.planes {
        let pullback = pullback(doc, *n);
        let own = voids
            .iter()
            .filter(|(l, _)| l == token)
            .map(|v| (&v.1, false));
        let grown: Vec<Vec<Point>> = if pullback > 0.0 {
            cutouts
                .iter()
                .filter_map(|c| grown_by(c, pullback))
                .collect()
        } else {
            Vec::new()
        };
        let candidates = own.chain(grown.iter().map(|g| (g, true)));
        let at = board
            .zones
            .iter()
            .position(|z| z.layer == *token && z.fill_type == POUR_FILL);
        let mut kept = Vec::new();
        for (outline, cutout) in candidates {
            let hole = at.is_some_and(|i| try_hole(&mut board.zones[i], outline));
            if !hole {
                kept.push(plane_void(token.clone(), outline.clone()));
                let kind = if cutout { "cutout" } else { "void" };
                let detail = serde_json::json!({ "layer": token, "kind": kind });
                report.warn_detail("pcb.plane_void_keepout", super::PLANE_VOID, detail);
            }
        }
        board.zones.extend(kept);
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
/// that far; `None` when the offset fails.
fn grown_by(ring: &[Point], by: f64) -> Option<Vec<Point>> {
    let ring: Vec<Point2> = ring.iter().map(|p| Point2::new(p.x, p.y)).collect();
    let round = CornerStyle::Round {
        arc_segments: ARC_SEGMENTS,
    };
    let out = offset_polygon(&ring, by, round);
    (out.len() >= 3).then(|| out.into_iter().map(|p| Point::new(p.x, p.y)).collect())
}

/// Chords per round corner of a pullback.
const ARC_SEGMENTS: u32 = 16;

/// `outline` shrunk by `pullback` mm. An offset that collapses or turns
/// the outline inside out is not applied, and reported.
fn pulled_back(outline: &[Point], pullback: f64, report: &mut Report) -> Vec<Point> {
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
    let inner = rounded_inner_corners(inner, &ring, pullback).unwrap_or_else(|beveled| {
        report.warn("pcb.pullback_corner_beveled", PULLBACK_CORNER_BEVELED);
        beveled
    });
    inner.into_iter().map(|p| Point::new(p.x, p.y)).collect()
}

pub(super) const PULLBACK_CORNER_BEVELED: &str = "plane pullback beveled at an inner corner of the board outline: \
     the plane comes a little closer to that corner than the pullback";

/// `inner`, the offset of `ring` by `pullback` with its inner (reflex)
/// corners beveled, with the copper within `pullback` of each such corner
/// cut away, so the pour keeps the pullback there too: a disk about the
/// corner, a little larger than the pullback so the bevel's ends lie inside
/// it. `Err` with `inner` as it was when a cut cannot be made.
fn rounded_inner_corners(
    inner: Vec<Point2>,
    ring: &[Point2],
    pullback: f64,
) -> Result<Vec<Point2>, Vec<Point2>> {
    let ccw = signed_area(ring) > 0.0;
    let n = ring.len();
    let mut out = inner.clone();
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
            _ => return Err(inner),
        }
    }
    Ok(out)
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
        let mut doc = one_pad_board(Layer::TOP, 0.0);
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
}
