//! The outline an octagonal pad is written and tested with, on boards and
//! in library footprints alike (#42): a box with its four corners cut at
//! 45 degrees, each leg a quarter of the shorter side. The cut is not read
//! from the file (`docs/FORMAT_NOTES.md`, "Pad shapes").

use altium_format::pcb::PadShape as APadShape;
use signex_types::pcb::{PadShape, PcbBoard, Point};
use signex_types::pcb_pad_mask::{MaskKind, MaskValue, resolve};

use crate::board_areas::PlacedPads;
use crate::report::Report;

/// How deep each corner is cut, on both legs, as a share of the shorter
/// side.
pub(crate) const CUT: f64 = 0.25;

/// The eight corners of an octagon centred on the origin with half sides
/// `hw` and `hh`, each corner cut by [`CUT`] of the shorter side
/// (`2 * min(hw, hh)`). From the bottom edge's left end, counter-clockwise
/// in a Y-up frame. A box grown or shrunk by a value is cut again from its
/// own sides: pass the grown half sides, not the copper's corners moved.
pub(crate) fn octagon_corners(hw: f64, hh: f64) -> [(f64, f64); 8] {
    let c = CUT * hw.min(hh) * 2.0;
    [
        (-hw + c, -hh),
        (hw - c, -hh),
        (hw, -hh + c),
        (hw, hh - c),
        (hw - c, hh),
        (-hw + c, hh),
        (-hw, hh - c),
        (-hw, -hh + c),
    ]
}

/// The custom outline of a board pad of copper `size` (mm) that is an
/// octagon, in the pad's own frame, rounded as a library outline is.
pub(crate) fn board_outline(size: Point) -> Vec<Point> {
    let r = |v: f64| (v * 1e5).round() / 1e5;
    octagon_corners(size.x / 2.0, size.y / 2.0)
        .map(|(x, y)| Point::new(r(x), r(y)))
        .to_vec()
}

/// Whether board pad `pad` is still the octagon [`board_outline`] gave it:
/// no linked region has given it another outline.
pub(crate) fn is_board_octagon(pad: &signex_types::pcb::Pad) -> bool {
    pad.shape == PadShape::Custom && pad.custom_outline == board_outline(pad.size)
}

/// Whether an expansion leaves an opening the size of the copper.
fn is_zero(value: MaskValue) -> bool {
    match value {
        MaskValue::Length { mm } => mm == 0.0,
        MaskValue::Percent { pct } => pct == 0.0,
    }
}

/// Report, for every board pad that is still the octagon its source shape
/// gave it (a linked region may have given it another outline), what the
/// board cannot hold exactly. A custom pad's openings are its copper
/// outline: an opening its resolved expansion grows or shrinks (but keeps)
/// is reported, once per pad and kind. A drilled pad with per-layer sizes
/// has the top size's octagon on every layer, also reported.
pub(crate) fn report_board_octagons(
    placed: &PlacedPads<'_>,
    board: &PcbBoard,
    report: &mut Report,
) {
    let pads = &placed.doc.primitives.pads;
    for (src, at) in pads.iter().zip(&placed.at) {
        let Some((slot, k)) = *at else { continue };
        let pad = &board.footprints[slot].pads[k];
        let octagonal = [src.shape_top, src.shape_bottom].contains(&APadShape::Octagonal);
        if !octagonal || !is_board_octagon(pad) {
            continue;
        }
        let drilled = src.hole > 0.0;
        let lists = |what: &str| pad.layers.iter().any(|l| l.ends_with(what));
        for (kind, name, open) in [
            (
                MaskKind::Solder,
                "solder mask",
                drilled || lists("SolderMask"),
            ),
            (MaskKind::Paste, "paste", !drilled && lists("Paste")),
        ] {
            let value = resolve(&board.options.mask_expansion, &pad.mask, kind);
            if open && !is_zero(value) {
                report.warn_detail(
                    "pcb.pad_octagon_opening",
                    format!(
                        "octagonal pad {}: its {name} opening is its copper outline; the expansion that grows or shrinks it is not carried",
                        src.name
                    ),
                    serde_json::json!({ "pad": src.name, "opening": name }),
                );
            }
        }
        if pad.layer_sizes.is_some() {
            report.warn_detail(
                "pcb.pad_octagon_layer_shape",
                format!(
                    "octagonal pad {}: its copper is the top size's octagon on every layer; its per-layer sizes are kept but do not reshape the outline",
                    src.name
                ),
                serde_json::json!({ "pad": src.name }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twice the signed area of `ring` (shoelace).
    fn area(ring: &[(f64, f64)]) -> f64 {
        let n = ring.len();
        (0..n)
            .map(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum::<f64>()
            / 2.0
    }

    /// A square is cut by a quarter of its side on both legs of each
    /// corner.
    #[test]
    fn a_square_is_cut_by_a_quarter_of_its_side() {
        let got = octagon_corners(5.0, 5.0);
        assert_eq!(
            got,
            [
                (-2.5, -5.0),
                (2.5, -5.0),
                (5.0, -2.5),
                (5.0, 2.5),
                (2.5, 5.0),
                (-2.5, 5.0),
                (-5.0, 2.5),
                (-5.0, -2.5),
            ]
        );
    }

    /// A long box is cut by its shorter side: 20 x 4 cuts 1 on each leg.
    #[test]
    fn a_long_box_is_cut_by_its_shorter_side() {
        let got = octagon_corners(10.0, 2.0);
        assert_eq!(
            got,
            [
                (-9.0, -2.0),
                (9.0, -2.0),
                (10.0, -1.0),
                (10.0, 1.0),
                (9.0, 2.0),
                (-9.0, 2.0),
                (-10.0, 1.0),
                (-10.0, -1.0),
            ]
        );
    }

    /// Its area is short * long - short^2 / 8, the identity the paste
    /// share of an octagon follows.
    #[test]
    fn its_area_is_the_box_less_its_four_cuts() {
        for (w, h) in [(10.0, 10.0), (20.0, 4.0), (3.0, 7.5)] {
            let (short, long): (f64, f64) = (f64::min(w, h), f64::max(w, h));
            let want = short * long - short * short / 8.0;
            let got = area(&octagon_corners(w / 2.0, h / 2.0));
            assert!((got - want).abs() < 1e-9, "{w} x {h}: {got} against {want}");
        }
    }

    use altium_format::pcb::{self as apcb, Layer, PcbDoc};
    use altium_format::sch::Pt;
    use signex_types::pcb::PadShape;
    use signex_types::pcb_pad_shape::pad_shape_fault;

    use crate::pcb::convert;
    use crate::pcb::tests::{l_around, linked_region, one_pad_board};
    use crate::units::mm;

    /// [`one_pad_board`] with its pad `w` x `h` mil and `shape` on both
    /// faces.
    fn shaped_board(shape: APadShape, w: f64, h: f64) -> PcbDoc {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let pad = &mut doc.primitives.pads[0];
        (pad.shape_top, pad.shape_bottom) = (shape, shape);
        (pad.size_top, pad.size_bottom) = (Pt::new(w, h), Pt::new(w, h));
        doc
    }

    fn converted(doc: &PcbDoc) -> (signex_types::pcb::Pad, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board.footprints[0].pads[0].clone(), report)
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    fn outline(points: &[(f64, f64)]) -> Vec<Point> {
        points.iter().map(|&(x, y)| Point::new(x, y)).collect()
    }

    /// A square board octagon (40 mil = 1.016 mm) is a custom outline cut
    /// by a quarter of its side, 0.254 mm, and makes a pad.
    #[test]
    fn a_square_board_octagon_is_its_outline() {
        let (pad, report) = converted(&shaped_board(APadShape::Octagonal, 40.0, 40.0));
        assert_eq!(pad.shape, PadShape::Custom);
        assert_eq!(
            pad.custom_outline,
            outline(&[
                (-0.254, -0.508),
                (0.254, -0.508),
                (0.508, -0.254),
                (0.508, 0.254),
                (0.254, 0.508),
                (-0.254, 0.508),
                (-0.508, 0.254),
                (-0.508, -0.254),
            ])
        );
        assert!(pad_shape_fault(&pad).is_none());
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(
            messages
                .iter()
                .any(|m| m.starts_with("octagonal pad written"))
        );
        assert!(!codes(&report).contains(&"pcb.pad_octagon_opening"));
    }

    /// A long board octagon (20 x 40 mil) is cut by its shorter side:
    /// 0.127 mm on each leg.
    #[test]
    fn a_long_board_octagon_is_cut_by_its_shorter_side() {
        let (pad, _) = converted(&shaped_board(APadShape::Octagonal, 20.0, 40.0));
        assert_eq!(
            pad.custom_outline,
            outline(&[
                (-0.127, -0.508),
                (0.127, -0.508),
                (0.254, -0.381),
                (0.254, 0.381),
                (0.127, 0.508),
                (-0.127, 0.508),
                (-0.254, 0.381),
                (-0.254, -0.381),
            ])
        );
        assert_eq!(pad.size, Point::new(mm(20.0), mm(40.0)));
    }

    /// The board cannot grow a custom outline: a nonzero mask expansion
    /// that keeps the opening is reported; one that closes it goes the
    /// removed-layer way, and says nothing here.
    #[test]
    fn an_octagon_opening_the_expansion_grows_is_reported() {
        let mut doc = shaped_board(APadShape::Octagonal, 20.0, 40.0);
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].mask_expansion = Some(2.0);
        let (pad, report) = converted(&doc);
        assert!(pad.layers.iter().any(|l| l == "TopSolderMask"));
        let got: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_opening")
            .map(|i| i.detail["opening"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(got, ["solder mask"]);

        // -12 mil closes the 20 mil side (20 - 24 < 0).
        doc.primitives.pads[0].mask_expansion = Some(-12.0);
        let (pad, report) = converted(&doc);
        assert!(!pad.layers.iter().any(|l| l == "TopSolderMask"));
        assert!(codes(&report).contains(&"pcb.pad_mask_removed"));
        assert!(!codes(&report).contains(&"pcb.pad_octagon_opening"));
    }

    /// A drilled octagon with another bottom size keeps its per-layer
    /// sizes; its outline is the top size's, reported.
    #[test]
    fn a_drilled_octagon_with_layer_sizes_is_the_top_outline_everywhere() {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        doc.board.copper_stack = [Layer::TOP, Layer::BOTTOM]
            .into_iter()
            .map(|l| (l, String::new()))
            .collect();
        let pad = &mut doc.primitives.pads[0];
        pad.hole = 10.0;
        pad.plated = true;
        (pad.shape_top, pad.shape_bottom) = (APadShape::Octagonal, APadShape::Octagonal);
        pad.size_mid = pad.size_top;
        pad.size_bottom = Pt::new(40.0, 60.0);
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: vec![pad.size_top; 29],
            ..Default::default()
        });
        let (pad, report) = converted(&doc);
        assert!(pad.layer_sizes.is_some());
        assert_eq!(pad.size, Point::new(mm(20.0), mm(40.0)));
        assert_eq!(pad.custom_outline, board_outline(pad.size));
        assert!(codes(&report).contains(&"pcb.pad_octagon_layer_shape"));
    }

    /// Rectangles, round and rounded pads convert as before.
    #[test]
    fn other_pad_shapes_are_unchanged() {
        for (shape, want) in [
            (APadShape::Rect, PadShape::Rect),
            (APadShape::Round, PadShape::Oval),
            (APadShape::RoundedRect, PadShape::RoundRect),
        ] {
            let (pad, report) = converted(&shaped_board(shape, 20.0, 40.0));
            assert_eq!(pad.shape, want);
            assert!(pad.custom_outline.is_empty());
            assert!(
                !codes(&report)
                    .iter()
                    .any(|c| c.starts_with("pcb.pad_octagon"))
            );
        }
        let (pad, _) = converted(&shaped_board(APadShape::Round, 40.0, 40.0));
        assert_eq!(pad.shape, PadShape::Circle);
    }

    /// A region linked to an octagon gives it the region's outline, and
    /// the octagon's reports no longer apply.
    #[test]
    fn a_region_replaces_an_octagon_outline() {
        let mut doc = shaped_board(APadShape::Octagonal, 1.0, 1.0);
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].mask_expansion = Some(2.0);
        let outline = l_around(doc.primitives.pads[0].position);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline));
        let (pad, report) = converted(&doc);
        assert_eq!(pad.custom_outline.len(), 6);
        assert!(!codes(&report).contains(&"pcb.pad_octagon_opening"));
        assert!(!codes(&report).contains(&"pcb.region_pad_not_shaped"));
    }

    /// A box grown by e on each side is cut again from its own sides,
    /// a quarter of min(w + 2e, h + 2e), not by the copper's cut moved
    /// outward.
    #[test]
    fn a_grown_box_is_cut_again_from_its_sides() {
        let (hw, hh, e) = (10.0, 2.0, 1.0);
        let grown = octagon_corners(hw + e, hh + e);
        // min(22, 6) / 4 = 1.5.
        assert_eq!(grown[0], (-11.0 + 1.5, -3.0));
        // The copper cut (1) moved out by e would leave 1 on each leg.
        let copper = octagon_corners(hw, hh);
        assert_ne!(grown[0].0, copper[0].0 - e);
    }
}
