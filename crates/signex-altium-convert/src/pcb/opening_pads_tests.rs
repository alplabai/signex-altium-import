use altium_format::pcb::{Layer, PadShape as APadShape};
use altium_format::sch::Pt;
use signex_types::pcb::Point;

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

/// The top-side test board with its pad on `layer` as `shape`, `size`
/// mils, unturned; converted, with the drawing's points on the board.
fn drawn(layer: Layer, shape: APadShape, size: Pt) -> (Vec<Point>, Report) {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.shape_top, pad.size_top) = (layer, shape, size);
    pad.corner_radius_pct = 50;
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let fp = &board.footprints[0];
    assert!(fp.pads.is_empty());
    assert_eq!(fp.graphics.len(), 1);
    let points = fp.graphics[0]
        .points
        .iter()
        .map(|p| crate::check::signex_world(fp, *p))
        .collect();
    (points, report)
}

/// Distance (mm) from `p` to the segment `a`-`b`.
fn to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let t =
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
    ((p.x - a.x - t * dx).powi(2) + (p.y - a.y - t * dy).powi(2)).sqrt()
}

/// A round opening pad is a circle, a round one longer than wide a slot:
/// every point lies on the curve or just outside it (the outline holds
/// the curve, `area_geom::pad_outline`).
#[test]
fn round_opening_pads_are_a_circle_and_a_slot() {
    let doc = one_pad_board(Layer::TOP, 0.0);
    let centre = world_of(&doc, Pt::new(1100.0, 2050.0));
    let (points, _) = drawn(Layer::TOP_PASTE, APadShape::Round, Pt::new(40.0, 40.0));
    for p in &points {
        let r = to_segment(*p, centre, centre);
        assert!((0.508 - 1e-6..0.511).contains(&r), "point {p:?} at {r} mm");
    }
    // No point repeats its neighbour, the closing pair included.
    for (i, p) in points.iter().enumerate() {
        let next = points[(i + 1) % points.len()];
        assert!(to_segment(*p, next, next) > 1e-6, "point {i} repeated");
    }
    // 40 x 20 mil: a slot of radius 10 mil about a 20 mil long axis.
    let (points, _) = drawn(Layer::TOP_SOLDER, APadShape::Round, Pt::new(40.0, 20.0));
    let (a, b) = (
        world_of(&doc, Pt::new(1090.0, 2050.0)),
        world_of(&doc, Pt::new(1110.0, 2050.0)),
    );
    for p in &points {
        let r = to_segment(*p, a, b);
        assert!((0.254 - 1e-6..0.256).contains(&r), "point {p:?} at {r} mm");
    }
}

/// A rounded-rectangle opening pad keeps its box, corners rounded; an
/// octagonal one has the eight corners every octagon pad has.
#[test]
fn rounded_and_octagonal_opening_pads_keep_their_shape() {
    let (points, _) = drawn(
        Layer::TOP_SOLDER,
        APadShape::RoundedRect,
        Pt::new(40.0, 20.0),
    );
    assert!(points.len() > 8);
    let xs = points.iter().map(|p| p.x);
    let ys = points.iter().map(|p| p.y);
    let w = xs.clone().fold(f64::MIN, f64::max) - xs.fold(f64::MAX, f64::min);
    let h = ys.clone().fold(f64::MIN, f64::max) - ys.fold(f64::MAX, f64::min);
    // 1.016 x 0.508 mm, a corner of half the short half side (0.127 mm).
    assert!(
        (1.016..1.018).contains(&w) && (0.508..0.510).contains(&h),
        "{w} x {h}"
    );
    let doc = one_pad_board(Layer::TOP, 0.0);
    let corner = world_of(&doc, Pt::new(1080.0, 2040.0));
    let nearest = points
        .iter()
        .map(|p| to_segment(*p, corner, corner))
        .fold(f64::MAX, f64::min);
    assert!(nearest > 0.03, "the corner is rounded off: {nearest} mm");

    let (points, _) = drawn(Layer::TOP_PASTE, APadShape::Octagonal, Pt::new(40.0, 20.0));
    let want: Vec<Point> = crate::octagon::octagon_corners(20.0, 10.0)
        .iter()
        .map(|&(x, y)| world_of(&doc, Pt::new(1100.0 + x, 2050.0 + y)))
        .collect();
    assert_eq!(points.len(), 8);
    for (p, w) in points.iter().zip(&want) {
        assert!(to_segment(*p, *w, *w) < 1e-4, "{p:?} against {w:?}");
    }
}

/// A region linked to the pad on its layer draws its opening: no drawing of
/// the pad's own outline is added, and the line says so.
#[test]
fn a_linked_region_draws_an_opening_pad_in_its_place() {
    let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.shape_top, pad.record) = (Layer::BOTTOM_SOLDER, APadShape::Rect, 1);
    let around = [
        (1080.0, 2020.0),
        (1120.0, 2020.0),
        (1120.0, 2080.0),
        (1080.0, 2080.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect();
    doc.primitives
        .regions
        .push(super::super::tests::linked_region(
            Layer::BOTTOM_SOLDER,
            around,
        ));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let fp = &board.footprints[0];
    assert!(fp.pads.is_empty());
    assert_eq!(fp.graphics.len(), 1, "the region's drawing only");
    assert_eq!(fp.graphics[0].points.len(), 4);
    let line = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.pad_opening_drawn")
        .expect("reported");
    assert_eq!(line.detail["pads"], serde_json::json!([]));
    assert_eq!(line.detail["by_region"].as_array().map(Vec::len), Some(1));
    assert!(line.message.contains("drawn by the region linked to them"));
}

/// A custom mask shape on the opening pad's own layer is not carried: the
/// pad's own outline is drawn and the approximation has its own line.
#[test]
fn an_opening_pad_with_a_custom_mask_shape_draws_its_outline_and_says_so() {
    use altium_format::pcb_mask_shapes::{MaskShapeSlot, MaskShapes, PadMaskShapes, SlotShape};
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    // A rectangle, so the pad's own outline is its 4 corners (the helper's
    // pad is round: a 20 x 40 obround).
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.shape_top) = (Layer::TOP_SOLDER, APadShape::Rect);
    doc.mask_shapes = MaskShapes {
        pads: vec![PadMaskShapes {
            pad: 0,
            slots: vec![MaskShapeSlot {
                layer: Layer::TOP_SOLDER,
                shape: SlotShape::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_pct: 50,
                offset_x: 0.0,
                offset_y: 0.0,
            }],
        }],
        unread: 0,
    };
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let fp = &board.footprints[0];
    assert!(fp.pads.is_empty());
    assert_eq!(fp.graphics.len(), 1);
    // The pad's own 20 x 40 corners, which the 10 x 10 slot cannot match.
    let g = &fp.graphics[0];
    assert_eq!(g.points.len(), 4, "the pad's own rectangle");
    for (local, source) in g.points.iter().zip(corners(0.0)) {
        let drawn = crate::check::signex_world(fp, *local);
        let want = world_of(&doc, source);
        assert!(
            (drawn.x - want.x).abs() < 1e-4 && (drawn.y - want.y).abs() < 1e-4,
            "corner at {drawn:?}, pad corner at {want:?}"
        );
    }
    let line = |code: &str| {
        report
            .items()
            .iter()
            .find(|i| i.code == code)
            .unwrap_or_else(|| panic!("{code} reported"))
            .detail
            .clone()
    };
    assert_eq!(
        line("pcb.pad_opening_drawn")["pads"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let unheld = line("pcb.pad_opening_shape_unheld");
    assert_eq!(unheld["items"], 1);
    let named = unheld["pads"][0].as_str().unwrap_or_default();
    assert!(named.ends_with("pad 1 on TopSolderMask"), "{named}");
}

/// An opening pad's per-layer block is still checked: an arc shape code on
/// its face is reported as on any board pad.
#[test]
fn an_opening_pad_with_an_arc_face_is_still_reported() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.shape_codes) = (Layer::TOP_SOLDER, [5, 1, 1]);
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    assert!(report.items().iter().any(|i| i.code == "pcb.pad_shape_arc"));
}

/// A free pad on a solder mask layer is converted as before, as a pad: no
/// drawing, no line.
#[test]
fn a_free_opening_pad_stays_a_pad() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.common.component) = (Layer::BOTTOM_SOLDER, None);
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let pads = board.free.pads.len() + board.footprints.iter().map(|f| f.pads.len()).sum::<usize>();
    assert_eq!(pads, 1);
    assert!(board.footprints.iter().all(|f| f.graphics.is_empty()));
    assert!(
        !report
            .items()
            .iter()
            .any(|i| i.code == "pcb.pad_opening_drawn")
    );
}

/// An opening pad of zero size has no outline: nothing is drawn, and it is
/// reported.
#[test]
fn a_zero_size_opening_pad_draws_nothing_and_says_so() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let pad = &mut doc.primitives.pads[0];
    (pad.common.layer, pad.shape_top) = (Layer::TOP_SOLDER, APadShape::Rect);
    (pad.size_top, pad.size_bottom) = (Pt::new(0.0, 0.0), Pt::new(0.0, 0.0));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let fp = &board.footprints[0];
    assert!(fp.pads.is_empty());
    assert!(fp.graphics.is_empty());
    let line = (report.items().iter())
        .find(|i| i.code == "pcb.pad_opening_no_area")
        .expect("reported");
    assert_eq!(line.detail["items"], 1);
    assert!(
        !report
            .items()
            .iter()
            .any(|i| i.code == "pcb.pad_opening_drawn")
    );
}

/// A pad on copper is still a pad.
#[test]
fn copper_pads_stay_pads() {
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
