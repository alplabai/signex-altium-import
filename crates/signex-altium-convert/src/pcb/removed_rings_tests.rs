use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::PcbBoard;

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

/// [`one_pad_board`] on a stack of top, `inner` mid layers and bottom, its
/// pad drilled and plated, with the rings at legacy copper `removed`
/// indexes taken off.
fn ring_board(inner: u32, removed: &[usize]) -> PcbDoc {
    let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
    let mut stack = vec![Layer::TOP];
    stack.extend((2..2 + inner).map(Layer));
    stack.push(Layer::BOTTOM);
    doc.board.copper_stack = stack.into_iter().map(|l| (l, String::new())).collect();
    let pad = &mut doc.primitives.pads[0];
    pad.hole = 10.0;
    pad.plated = true;
    for i in removed {
        pad.removed_rings[*i] = true;
    }
    doc
}

/// A via from `start` to `end` with the rings at `removed` taken off.
fn via(start: Layer, end: Layer, removed: &[usize]) -> apcb::Via {
    let mut v = apcb::Via {
        position: Pt::new(500.0, 500.0),
        diameter: 20.0,
        hole: 10.0,
        start_layer: start,
        end_layer: end,
        ..Default::default()
    };
    for i in removed {
        v.removed_rings[*i] = true;
    }
    v
}

fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    (board, report)
}

fn detail(report: &Report, code: &str) -> Option<serde_json::Value> {
    let item = report.items().iter().find(|i| i.code == code);
    item.map(|i| i.detail.clone())
}

/// #125: a via's removed inner rings become its copper tokens, in stack
/// order; the board says once how many rings it carried.
#[test]
fn a_vias_removed_rings_are_carried_as_copper_tokens() {
    let mut doc = ring_board(2, &[]);
    doc.primitives
        .vias
        .push(via(Layer::TOP, Layer::BOTTOM, &[2, 1]));
    doc.primitives
        .vias
        .push(via(Layer::TOP, Layer::BOTTOM, &[1]));
    let (board, report) = converted(&doc);
    assert_eq!(
        board.vias[0].removed_rings,
        ["Inner1Copper", "Inner2Copper"]
    );
    assert_eq!(board.vias[1].removed_rings, ["Inner1Copper"]);
    let line = detail(&report, "pcb.removed_rings").expect("the board's line");
    assert_eq!(
        (line["vias"].as_u64(), line["via_rings"].as_u64()),
        (Some(2), Some(3))
    );
    assert!(detail(&report, "pcb.removed_ring_off_stack").is_none());
}

/// #125: a ring on a mid layer the stack lacks, or outside a blind via's
/// layers, is not carried and is counted.
#[test]
fn rings_off_the_stack_or_the_vias_span_are_said() {
    let mut doc = ring_board(2, &[]);
    // Mid 5 is not in this stack; the blind via spans top to Mid 1 only.
    doc.primitives
        .vias
        .push(via(Layer::TOP, Layer::BOTTOM, &[5]));
    doc.primitives.vias.push(via(Layer::TOP, Layer(2), &[2]));
    let (board, report) = converted(&doc);
    assert!(board.vias.iter().all(|v| v.removed_rings.is_empty()));
    let off = detail(&report, "pcb.removed_ring_off_stack").expect("said");
    assert_eq!(off["rings"].as_u64(), Some(2));
    assert!(detail(&report, "pcb.removed_rings").is_none());
}

/// #125: a top-side through-hole pad carries its inner rings; an outer
/// ring the source removed stays (a Signex pad keeps its outer rings),
/// said.
#[test]
fn a_pads_inner_rings_are_carried_and_outer_ones_said() {
    let (board, report) = converted(&ring_board(2, &[0, 1]));
    let pad = &board.footprints[0].pads[0];
    assert_eq!(pad.removed_rings, ["Inner1Copper"]);
    let outer = detail(&report, "pcb.removed_ring_outer_pad").expect("said");
    assert_eq!(outer["pads"].as_u64(), Some(1));
    let line = detail(&report, "pcb.removed_rings").expect("the board's line");
    assert_eq!(
        (line["pads"].as_u64(), line["pad_rings"].as_u64()),
        (Some(1), Some(1))
    );
}

/// #176: a bottom-side part's pad carries its inner rings as a top-side
/// pad's are; an outer ring the source removed stays, said.
#[test]
fn a_bottom_side_pads_inner_rings_are_carried_and_outer_ones_said() {
    let mut doc = ring_board(2, &[1, 31]);
    doc.components[0].layer = Layer::BOTTOM;
    let (board, report) = converted(&doc);
    assert_eq!(board.footprints[0].pads[0].removed_rings, ["Inner1Copper"]);
    let outer = detail(&report, "pcb.removed_ring_outer_pad").expect("said");
    assert_eq!(outer["pads"].as_u64(), Some(1));
    let line = detail(&report, "pcb.removed_rings").expect("the board's line");
    assert_eq!(
        (line["pads"].as_u64(), line["pad_rings"].as_u64()),
        (Some(1), Some(1))
    );
}

/// #176: a bottom-side pad's inner bytes name absolute board layers, not
/// a reversed order: Mid 1 alone is Inner1, Mid 2 alone is Inner2.
#[test]
fn a_bottom_side_pads_inner_bytes_are_absolute_layers() {
    for (mid, token) in [(1, "Inner1Copper"), (2, "Inner2Copper")] {
        let mut doc = ring_board(2, &[mid]);
        doc.components[0].layer = Layer::BOTTOM;
        let (board, report) = converted(&doc);
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.removed_rings, [token], "Mid {mid}");
        assert!(detail(&report, "pcb.removed_ring_outer_pad").is_none());
    }
}

/// #125: with nothing removed, nothing is written or said.
#[test]
fn nothing_removed_says_nothing() {
    let mut doc = ring_board(2, &[]);
    doc.primitives
        .vias
        .push(via(Layer::TOP, Layer::BOTTOM, &[]));
    let (board, report) = converted(&doc);
    assert!(board.vias[0].removed_rings.is_empty());
    assert!(board.footprints[0].pads[0].removed_rings.is_empty());
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(
        !codes.iter().any(|c| c.starts_with("pcb.removed_ring")),
        "{codes:?}"
    );
}

/// Review of #125: a pad with both inner rings removed carries both, in
/// stack order, and says nothing of outer rings.
#[test]
fn a_pads_two_inner_rings_are_carried_in_stack_order() {
    let (board, report) = converted(&ring_board(2, &[2, 1]));
    let pad = &board.footprints[0].pads[0];
    assert_eq!(pad.removed_rings, ["Inner1Copper", "Inner2Copper"]);
    assert!(detail(&report, "pcb.removed_ring_outer_pad").is_none());
    let line = detail(&report, "pcb.removed_rings").expect("the board's line");
    assert_eq!(line["pad_rings"].as_u64(), Some(2));
}

/// A four-layer board as #181 has it: top, Mid 1, Plane 2 on GND, bottom,
/// over a 2000 mil square, with a plane clearance rule of 8 mil and a plane
/// connect rule of style `style`; its pad drilled and plated, and a GND and
/// a SIG via (10 and 20 mil, 0.254 and 0.508 mm) through the board.
fn plane_board(style: &str) -> PcbDoc {
    use altium_format::Params;
    use altium_format::pcb::Vertex;
    use altium_format::pcb_rules::{Rule, Rules};
    let mut doc = ring_board(1, &[]);
    doc.board.copper_stack = [Layer::TOP, Layer(2), Layer(40), Layer::BOTTOM]
        .into_iter()
        .map(|l| (l, String::new()))
        .collect();
    let corners = [(0.0, 0.0), (2000.0, 0.0), (2000.0, 2000.0), (0.0, 2000.0)];
    doc.board.outline = (corners.iter())
        .map(|&(x, y)| Vertex {
            at: Pt::new(x, y),
            arc: None,
        })
        .collect();
    doc.board.params = Params::parse(b"|PLANE2NETNAME=GND|");
    doc.nets = vec!["GND".into(), "SIG".into()];
    let rule = |text: String| Rule {
        number: 1,
        params: Params::parse(text.as_bytes()),
    };
    let head = "|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All";
    doc.rules = Rules {
        rules: vec![
            rule(format!(
                "|RULEKIND=PlaneConnect|NAME=Connect{head}|PLANECONNECTSTYLE={style}|"
            )),
            rule(format!(
                "|RULEKIND=PlaneClearance|NAME=Clear{head}|CLEARANCE=8mil|"
            )),
        ],
        unread: false,
        error: None,
    };
    for net in [0, 1] {
        let mut v = via(Layer::TOP, Layer::BOTTOM, &[]);
        v.position = Pt::new(500.0 + 200.0 * f64::from(net), 500.0);
        v.common.net = Some(net);
        doc.primitives.vias.push(v);
    }
    doc
}

/// #181: a via or plated pad has no land on an internal plane it passes.
/// Both the GND and the SIG via carry the plane's token, and so does the
/// plated pad; the Mid 1 signal layer keeps its rings. The plane pour is
/// Direct with the 8 mil clearance, which Signex now keeps from the barrel.
#[test]
fn a_via_and_a_pad_through_a_plane_have_no_land_on_it() {
    let (board, report) = converted(&plane_board("Direct"));
    for v in &board.vias {
        assert_eq!(v.removed_rings, ["Inner2Copper"]);
    }
    assert_eq!(board.footprints[0].pads[0].removed_rings, ["Inner2Copper"]);
    let line = detail(&report, "pcb.plane_lands_removed").expect("the board's line");
    assert_eq!(
        (line["vias"].as_u64(), line["pads"].as_u64()),
        (Some(2), Some(1))
    );
    // Rings the source removed are counted apart: there are none.
    assert!(detail(&report, "pcb.removed_rings").is_none());
    let plane = (board.zones.iter())
        .find(|z| z.layer == "Inner2Copper")
        .expect("the plane pour");
    assert!(!plane.thermal_relief);
    assert!((plane.clearance - 0.2032).abs() < 1e-9);
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(
        !codes.contains(&"pcb.plane_clearance_from_land"),
        "{codes:?}"
    );
}

/// #181: on a relief plane the vias lose their land there all the same,
/// and the pour keeps its thermal relief.
#[test]
fn a_relief_plane_keeps_its_thermal_with_no_lands() {
    let (board, _) = converted(&plane_board("Relief"));
    assert!(
        board
            .vias
            .iter()
            .all(|v| v.removed_rings == ["Inner2Copper"])
    );
    let plane = (board.zones.iter())
        .find(|z| z.layer == "Inner2Copper")
        .expect("the plane pour");
    assert!(plane.thermal_relief);
}

/// #181: a blind via that does not reach the plane keeps no plane token; a
/// source-removed ring and the plane's are carried together, in stack
/// order, and counted apart.
#[test]
fn only_a_plane_in_the_vias_span_loses_its_land() {
    let mut doc = plane_board("Direct");
    doc.primitives.vias.clear();
    doc.primitives.vias.push(via(Layer::TOP, Layer(2), &[]));
    doc.primitives
        .vias
        .push(via(Layer::TOP, Layer::BOTTOM, &[1]));
    let (board, report) = converted(&doc);
    assert!(board.vias[0].removed_rings.is_empty());
    assert_eq!(
        board.vias[1].removed_rings,
        ["Inner1Copper", "Inner2Copper"]
    );
    let line = detail(&report, "pcb.removed_rings").expect("the source's rings");
    assert_eq!(line["via_rings"].as_u64(), Some(1));
    let planes = detail(&report, "pcb.plane_lands_removed").expect("the planes' line");
    assert_eq!(planes["vias"].as_u64(), Some(1));
}

/// Review of #125: a surface pad has no ring to remove; a byte set on it
/// is counted with the rings that land nowhere.
#[test]
fn rings_on_a_surface_pad_are_counted_not_carried() {
    let mut doc = ring_board(2, &[1]);
    let pad = &mut doc.primitives.pads[0];
    pad.hole = 0.0;
    pad.plated = false;
    pad.common.layer = Layer::TOP;
    let (board, report) = converted(&doc);
    assert!(board.footprints[0].pads[0].removed_rings.is_empty());
    let off = detail(&report, "pcb.removed_ring_off_stack").expect("said");
    assert_eq!(off["rings"].as_u64(), Some(1));
}
