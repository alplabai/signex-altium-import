//! Copper arcs (#76): a copper arc, free or of a placed footprint, is a
//! Signex board arc (`TrackArc`, in `PcbBoard::free.arcs`) of its net and
//! width. A `TrackArc` is three points on the circle, so a full circle is
//! two half arcs. Where no arc can be written (no radius, no sweep, or a
//! layer Signex does not have) the arc is cut into straight segments, as
//! before, and reported with the reason.

use altium_format::pcb as apcb;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb::{PcbBoard, Point};
use signex_types::pcb_arc::TrackArc;
use uuid::Uuid;

use super::geometry::{arc_polyline, is_full, on_arc};
use super::{Frame, net_number, segment};
use crate::report::Report;
use crate::units::mm;

const COPPER_ARC_FLATTENED: &str = "copper arc imported as straight track segments";

/// Add copper arc `a`, on Signex layer `layer`, to `board`: as board arcs,
/// or as segments with a report when it cannot be one.
pub(super) fn add_copper_arc(
    board: &mut PcbBoard,
    frame: &Frame,
    a: &apcb::Arc,
    layer: String,
    report: &mut Report,
) {
    match track_arcs(frame, a, &layer) {
        Ok(arcs) => board.free.arcs.extend(arcs),
        Err(reason) => {
            let detail = serde_json::json!({ "reason": reason });
            report.warn_detail("pcb.copper_arc_flattened", COPPER_ARC_FLATTENED, detail);
            let pts = arc_polyline(a.center, a.radius, a.start, a.end);
            for w in pts.windows(2) {
                let s = segment(frame, w[0], w[1], a.width, layer.clone(), a.common.net);
                board.segments.push(s);
            }
        }
    }
}

/// The board arcs for `a`, or why it has none: `zero_radius`,
/// `unmapped_layer` or `zero_sweep` (its points meet in the board file).
fn track_arcs(frame: &Frame, a: &apcb::Arc, layer: &str) -> Result<Vec<TrackArc>, &'static str> {
    let has_radius = a.radius.is_finite() && a.radius > 0.0;
    if !has_radius {
        return Err("zero_radius");
    }
    if parse_pcb_layer(layer).is_none() {
        return Err("unmapped_layer");
    }
    // A full circle: two halves, from the start round to the far side and
    // back. Otherwise one arc along the source's sweep.
    let turns: Vec<(f64, f64)> = if is_full(a.start, a.end) {
        vec![
            (a.start, a.start + 180.0),
            (a.start + 180.0, a.start + 360.0),
        ]
    } else {
        let sweep = (a.end - a.start).rem_euclid(360.0);
        vec![(a.start, a.start + sweep)]
    };
    let at = |angle: f64| frame.world(on_arc(a.center, a.radius, angle));
    let arcs: Vec<TrackArc> = turns
        .iter()
        .map(|&(from, to)| TrackArc {
            uuid: Uuid::new_v4(),
            start: at(from),
            mid: at((from + to) / 2.0),
            end: at(to),
            width: mm(a.width),
            layer: layer.to_string(),
            net: net_number(a.common.net),
            locked: false,
            end_cap: Default::default(),
        })
        .collect();
    // The board file keeps whole nanometres: points closer than one would
    // meet there, and the arc would have no circle.
    let meet = |p: Point, q: Point| (p.x - q.x).hypot(p.y - q.y) < 1e-6;
    let flat = |t: &TrackArc| meet(t.start, t.mid) || meet(t.mid, t.end) || meet(t.start, t.end);
    if arcs.iter().any(|arc| flat(arc) || arc.sweep().is_none()) {
        return Err("zero_sweep");
    }
    Ok(arcs)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use altium_format::pcb::{self as apcb, Layer, PcbDoc};
    use altium_format::sch::Pt;
    use signex_types::format::SnxPcb;
    use signex_types::pcb::{PcbBoard, Point};

    use super::super::geometry::on_arc;
    use crate::pcb::convert;
    use crate::pcb::tests::{one_pad_board, world_of};
    use crate::report::Report;

    fn two_layer() -> PcbDoc {
        let mut doc = PcbDoc::default();
        let stack = [Layer::TOP, Layer::BOTTOM];
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        doc
    }

    fn arc(layer: Layer, radius: f64, start: f64, end: f64) -> apcb::Arc {
        apcb::Arc {
            common: apcb::Common {
                layer,
                net: Some(0),
                ..Default::default()
            },
            center: Pt::new(500.0, 500.0),
            radius,
            start,
            end,
            width: 10.0,
        }
    }

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    /// The reasons of the flattened reports.
    fn flattened(report: &Report) -> Vec<String> {
        let items = report.items().iter();
        let items = items.filter(|i| i.code == "pcb.copper_arc_flattened");
        items
            .map(|i| i.detail["reason"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn near(a: Point, b: Point) -> bool {
        (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6
    }

    /// #76: a quarter arc on top copper is one board arc of its net and
    /// width through the source arc's start, middle and end, and no
    /// segments; it survives a write and a read.
    #[test]
    fn a_quarter_copper_arc_is_one_board_arc() {
        let mut doc = two_layer();
        doc.nets = vec!["N1".into()];
        doc.primitives.arcs.push(arc(Layer::TOP, 100.0, 0.0, 90.0));
        let (board, report) = converted(&doc);
        assert!(board.segments.is_empty());
        assert!(flattened(&report).is_empty());
        let [a] = board.free.arcs.as_slice() else {
            panic!("{:?}", board.free.arcs)
        };
        let at = |deg: f64| world_of(&doc, on_arc(Pt::new(500.0, 500.0), 100.0, deg));
        assert!(near(a.start, at(0.0)) && near(a.mid, at(45.0)) && near(a.end, at(90.0)));
        assert_eq!((a.layer.as_str(), a.net), ("TopCopper", 1));
        assert!((a.width - 0.254).abs() < 1e-9);
        let sweep = a.sweep().expect("a circle");
        assert!((sweep.sweep.abs() - PI / 2.0).abs() < 1e-9);
        assert!((sweep.radius - 2.54).abs() < 1e-9);

        let text = SnxPcb::new(board).write_string().unwrap();
        let back = SnxPcb::parse(&text).unwrap().board;
        let [b] = back.free.arcs.as_slice() else {
            panic!("{:?}", back.free.arcs)
        };
        let sweep = b.sweep().expect("a circle");
        assert!((sweep.sweep.abs() - PI / 2.0).abs() < 1e-6);
        assert_eq!((b.layer.as_str(), b.net), ("TopCopper", 1));
    }

    /// A full circle is two half arcs, each turning half way round, the
    /// one ending where the other starts.
    #[test]
    fn a_full_copper_circle_is_two_half_arcs() {
        let mut doc = two_layer();
        doc.primitives.arcs.push(arc(Layer::TOP, 100.0, 30.0, 30.0));
        let (board, report) = converted(&doc);
        assert!(board.segments.is_empty());
        assert!(flattened(&report).is_empty());
        let [a, b] = board.free.arcs.as_slice() else {
            panic!("{:?}", board.free.arcs)
        };
        for half in [a, b] {
            let sweep = half.sweep().expect("a circle");
            assert!((sweep.sweep.abs() - PI).abs() < 1e-9);
        }
        assert!(near(a.end, b.start) && near(b.end, a.start));
        let at = |deg: f64| world_of(&doc, on_arc(Pt::new(500.0, 500.0), 100.0, deg));
        assert!(near(a.start, at(30.0)) && near(a.end, at(210.0)));
    }

    /// A bottom-side part's copper arc on bottom copper is a board arc on
    /// BottomCopper at the source's place: board arcs are not mirrored with
    /// the part.
    #[test]
    fn a_bottom_parts_copper_arc_is_a_board_arc_on_bottom_copper() {
        let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
        let mut a = arc(Layer::BOTTOM, 50.0, 0.0, 90.0);
        a.common.component = Some(0);
        a.center = Pt::new(1000.0, 2000.0);
        doc.primitives.arcs.push(a);
        let (board, report) = converted(&doc);
        assert!(flattened(&report).is_empty());
        let [a] = board.free.arcs.as_slice() else {
            panic!("{:?}", board.free.arcs)
        };
        assert_eq!(a.layer, "BottomCopper");
        let at = |deg: f64| world_of(&doc, on_arc(Pt::new(1000.0, 2000.0), 50.0, deg));
        assert!(near(a.start, at(0.0)) && near(a.end, at(90.0)));
    }

    /// Where no board arc can be written, the arc is cut into segments as
    /// before and the report names why: a layer Signex does not have, no
    /// radius, or a sweep so small that its points meet in whole
    /// nanometres (1e-5° of a 100 mil radius is under 1 nm).
    #[test]
    fn arcs_with_no_board_arc_are_segments_with_the_reason() {
        let mut doc = PcbDoc::default();
        let stack = [Layer::TOP, Layer(3), Layer::BOTTOM];
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        doc.primitives.arcs.push(arc(Layer(2), 100.0, 0.0, 90.0));
        doc.primitives.arcs.push(arc(Layer::TOP, 0.0, 0.0, 90.0));
        doc.primitives.arcs.push(arc(Layer::TOP, 100.0, 0.0, 1e-5));
        let (board, report) = converted(&doc);
        assert!(board.free.arcs.is_empty(), "{:?}", board.free.arcs);
        let reasons = flattened(&report);
        assert_eq!(reasons, ["unmapped_layer", "zero_radius", "zero_sweep"]);
        // The unmapped arc keeps its 10° chords on its unmapped layer.
        let unmapped = board.segments.iter().filter(|s| s.layer == "Unmapped2");
        assert_eq!(unmapped.count(), 9);
    }

    /// The board's end check counts an arc's ends as track ends: an arc
    /// ending on its net's pad is an end on its own pad, and a track that
    /// starts where the arc ends meets it there.
    #[test]
    fn arc_ends_meet_pads_and_tracks() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.nets = vec!["N1".into()];
        doc.primitives.pads[0].common.net = Some(0);
        // From the pad (1100, 2050) a quarter turn up to (1000, 2150).
        let mut a = arc(Layer::TOP, 100.0, 0.0, 90.0);
        a.center = Pt::new(1000.0, 2050.0);
        doc.primitives.arcs.push(a);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer::TOP,
                net: Some(0),
                ..Default::default()
            },
            a: Pt::new(1000.0, 2150.0),
            b: Pt::new(800.0, 2150.0),
            width: 10.0,
        });
        let (board, _) = converted(&doc);
        let [a] = board.free.arcs.as_slice() else {
            panic!("{:?}", board.free.arcs)
        };
        assert!(near(a.end, board.segments[0].start));
        let check = crate::check::track_ends(&board);
        assert_eq!(
            (check.ends, check.on_own_net_pad, check.on_other_net_pad),
            (4, 1, 0)
        );
    }
}
