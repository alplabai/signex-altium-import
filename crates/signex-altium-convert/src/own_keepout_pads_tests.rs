//! #151: a part whose own keepout keeps out its own pads is said once, with
//! those pads; a keepout that keeps out another kind, or lies clear of the
//! pads, says nothing. No sample board is used.

use altium_format::pcb::{self as apcb, ALL_RESTRICTIONS, Layer, PcbDoc};
use altium_format::sch::Pt;

use super::*;
use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;

/// The one-pad board (an SMD pad at 1100, 2050 mil on the top) with a
/// keepout of its part on the top copper, `mask` its restrictions, as a
/// square 100 mil wide centred on `centre`.
fn with_keepout(mask: u32, centre: Pt) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.board.copper_stack = [Layer::TOP, Layer::BOTTOM]
        .map(|l| (l, String::new()))
        .to_vec();
    let (x, y) = (centre.x, centre.y);
    doc.primitives.regions.push(apcb::Region {
        common: apcb::Common {
            layer: Layer::TOP,
            keepout: true,
            restrictions: mask,
            component: Some(0),
            ..Default::default()
        },
        outline: vec![
            Pt::new(x - 50.0, y - 50.0),
            Pt::new(x + 50.0, y - 50.0),
            Pt::new(x + 50.0, y + 50.0),
            Pt::new(x - 50.0, y + 50.0),
        ],
        ..Default::default()
    });
    doc
}

fn own_pads(doc: &PcbDoc) -> Vec<serde_json::Value> {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    assert_eq!(board.footprints[0].keepouts.len(), 1, "{report}");
    let items = report.items().iter();
    let said = items.filter(|i| i.code == "pcb.footprint_keepout_own_pads");
    said.map(|i| i.detail.clone()).collect()
}

#[test]
fn a_keepout_of_its_own_smd_pads_over_one_is_said_with_the_pad() {
    let pad = Pt::new(1100.0, 2050.0);
    for mask in [0x08, ALL_RESTRICTIONS] {
        let said = own_pads(&with_keepout(mask, pad));
        assert_eq!(said.len(), 1, "{mask:#x}");
        assert_eq!(said[0]["pads"], serde_json::json!(["1"]), "{mask:#x}");
    }
}

#[test]
fn a_keepout_of_another_kind_over_its_pad_says_nothing() {
    let pad = Pt::new(1100.0, 2050.0);
    // Through-hole pads, and tracks and vias: not the SMD pad.
    for mask in [0x10, 0x03] {
        assert!(own_pads(&with_keepout(mask, pad)).is_empty(), "{mask:#x}");
    }
}

#[test]
fn a_keepout_clear_of_its_pads_says_nothing() {
    let away = Pt::new(1500.0, 2500.0);
    assert!(own_pads(&with_keepout(ALL_RESTRICTIONS, away)).is_empty());
}

/// Part 0's keepout over the pad of part 1 is a finding of part 1's pad,
/// not of part 0's own: nothing is said.
#[test]
fn a_keepout_over_another_parts_pad_says_nothing() {
    let theirs = Pt::new(1600.0, 2050.0);
    let mut doc = with_keepout(ALL_RESTRICTIONS, theirs);
    let mut part = doc.components[0].clone();
    part.position = Pt::new(1500.0, 2000.0);
    part.unique_id = "BCDEFGHI".into();
    doc.components.push(part);
    let mut pad = doc.primitives.pads[0].clone();
    pad.position = theirs;
    pad.common.component = Some(1);
    doc.primitives.pads.push(pad);
    assert!(own_pads(&doc).is_empty());
}

/// A through-hole pad under its own keepout: said where the keepout
/// keeps out through-hole pads (0x10), not where it keeps out SMD pads
/// only (0x08).
#[test]
fn a_through_hole_pad_is_said_only_under_a_through_hole_keepout() {
    for (mask, said) in [(0x10, 1), (0x08, 0)] {
        let mut doc = with_keepout(mask, Pt::new(1100.0, 2050.0));
        let pad = &mut doc.primitives.pads[0];
        pad.common.layer = Layer::MULTI_LAYER;
        pad.size_mid = pad.size_top;
        pad.hole = 10.0;
        pad.plated = true;
        let found = own_pads(&doc);
        assert_eq!(found.len(), said, "{mask:#x}");
        if said == 1 {
            assert_eq!(found[0]["pads"], serde_json::json!(["1"]), "{mask:#x}");
        }
    }
}

#[test]
fn a_board_with_no_owned_keepout_says_nothing() {
    let mut report = Report::default();
    let board = convert(&one_pad_board(Layer::TOP, 0.0), &mut report).expect("converts");
    report_own_keepout_pads(&board, &mut report);
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(!codes.contains(&"pcb.footprint_keepout_own_pads"));
}
