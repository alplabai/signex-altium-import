use altium_format::pcb::{Layer, PadShape as APadShape};
use altium_format::sch::Pt;

use super::super::convert;
use super::super::tests::{one_pad_board, world_of};
use crate::report::Report;

/// The corners (mils, source frame) of the 20 x 40 mil test pad at
/// (1100, 2050), counter-clockwise from the lower left, at 0 and 90
/// degrees.
fn corners(rotation: f64) -> Vec<Pt> {
    let at = if rotation == 0.0 {
        [
            (1090.0, 2030.0),
            (1110.0, 2030.0),
            (1110.0, 2070.0),
            (1090.0, 2070.0),
        ]
    } else {
        [
            (1120.0, 2040.0),
            (1120.0, 2060.0),
            (1080.0, 2060.0),
            (1080.0, 2040.0),
        ]
    };
    at.iter().map(|&(x, y)| Pt::new(x, y)).collect()
}

/// A pad on a solder mask or paste layer with no hole is a filled drawing
/// of its footprint on that layer, its corners where the source puts them,
/// on either side and turned; the footprint keeps no pad for it.
#[test]
fn an_opening_pad_is_a_filled_drawing_on_its_layer() {
    for (side, layer, token) in [
        (Layer::TOP, Layer::TOP_SOLDER, "TopSolderMask"),
        (Layer::BOTTOM, Layer::BOTTOM_SOLDER, "BottomSolderMask"),
        (Layer::BOTTOM, Layer::BOTTOM_PASTE, "BottomPaste"),
    ] {
        for rotation in [0.0, 90.0] {
            let mut doc = one_pad_board(side, rotation);
            let pad = &mut doc.primitives.pads[0];
            (pad.common.layer, pad.shape_top) = (layer, APadShape::Rect);
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            let fp = &board.footprints[0];
            let what = format!("{token} at {rotation}");
            assert!(fp.pads.is_empty(), "{what}: no pad");
            assert_eq!(fp.graphics.len(), 1, "{what}");
            let g = &fp.graphics[0];
            assert_eq!(
                (g.graphic_type.as_str(), g.fill.as_str()),
                ("poly", "solid")
            );
            assert_eq!(g.layer, token, "{what}");
            assert_eq!(g.points.len(), 4, "{what}");
            for (local, source) in g.points.iter().zip(corners(rotation)) {
                let drawn = crate::check::signex_world(fp, *local);
                let want = world_of(&doc, source);
                assert!(
                    (drawn.x - want.x).abs() < 1e-4 && (drawn.y - want.y).abs() < 1e-4,
                    "{what}: corner at {drawn:?}, pad corner at {want:?}"
                );
            }
            let line = report
                .items()
                .iter()
                .find(|i| i.code == "pcb.pad_opening_drawn")
                .expect("reported");
            let pads = line.detail["pads"].as_array().expect("pads");
            assert_eq!(pads.len(), 1, "{what}");
            let named = pads[0].as_str().unwrap_or_default();
            assert!(named.ends_with(&format!("pad 1 on {token}")), "{named}");
            assert!(line.message.contains(token), "{}", line.message);
        }
    }
}

/// A round opening pad is drawn as a circle of points at its radius, and
/// a pad on copper is still a pad.
#[test]
fn a_round_opening_pad_is_a_circle_and_copper_pads_stay_pads() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.shape_top) = (Layer::TOP_PASTE, APadShape::Round);
    pad.size_top = Pt::new(40.0, 40.0);
    let board = convert(&doc, &mut Report::default()).expect("converts");
    let fp = &board.footprints[0];
    let g = &fp.graphics[0];
    assert!(g.points.len() > 64, "{}", g.points.len());
    let centre = world_of(&doc, Pt::new(1100.0, 2050.0));
    for local in &g.points {
        let p = crate::check::signex_world(fp, *local);
        let r = ((p.x - centre.x).powi(2) + (p.y - centre.y).powi(2)).sqrt();
        assert!((r - 0.508).abs() < 1e-4, "point {p:?} at {r} mm");
    }

    let mut report = Report::default();
    let board = convert(&one_pad_board(Layer::TOP, 0.0), &mut report).expect("converts");
    assert_eq!(board.footprints[0].pads.len(), 1);
    assert!(board.footprints[0].graphics.is_empty());
    assert!(
        !report
            .items()
            .iter()
            .any(|i| i.code == "pcb.pad_opening_drawn")
    );
}
