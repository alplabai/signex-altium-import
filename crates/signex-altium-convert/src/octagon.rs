//! The outline an octagonal pad is written and tested with, on boards and
//! in library footprints alike (#42): a box with its four corners cut at
//! 45 degrees, each leg a quarter of the shorter side. The cut is not read
//! from the file (`docs/FORMAT_NOTES.md`, "Pad shapes").

use altium_format::pcb::{self as apcb, Layer, PadShape as APadShape};
use signex_types::pcb::{Pad, PadShape, PcbBoard, Point};
use signex_types::pcb_pad_mask::{MaskKind, MaskValue};
use signex_types::pcb_pad_shape::outline_fault;

use crate::board_areas::PlacedPads;
use crate::board_mask::drilled_faces;
use crate::board_tenting::surface_tented;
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

/// The shape and custom outline of a board octagon `name` of copper `size`
/// (mm), reported once regions are placed ([`report_board_octagons`]). A
/// size that gives no outline the board can hold stays a rectangle, which
/// the board saves, reported here.
pub(crate) fn board_shape(size: Point, name: &str, report: &mut Report) -> (PadShape, Vec<Point>) {
    let outline = board_outline(size);
    if outline_fault(&outline).is_none() {
        return (PadShape::Custom, outline);
    }
    report.warn_detail(
        "pcb.pad_octagon_rect",
        format!(
            "octagonal pad {name} imported as a rectangle: its size gives no octagon outline the board can hold"
        ),
        serde_json::json!({ "pad": name }),
    );
    (PadShape::Rect, Vec::new())
}

/// Whether board pad `pad` is still the octagon [`board_outline`] gave it:
/// no linked region has given it another outline.
pub(crate) fn is_board_octagon(pad: &Pad) -> bool {
    pad.shape == PadShape::Custom && pad.custom_outline == board_outline(pad.size)
}

/// Whether an expansion leaves an opening the size of the copper.
fn is_zero(value: MaskValue) -> bool {
    match value {
        MaskValue::Length { mm } => mm == 0.0,
        MaskValue::Percent { pct } => pct == 0.0,
    }
}

/// The faces on which pad `pad` (from `src`) keeps its `kind` opening: a
/// surface pad's face when it lists that layer; each face of a drilled
/// pad (solder mask only) whose own value does not close it on that
/// face's copper ([`drilled_faces`]). A tented face keeps its solder mask
/// opening only because the board cannot close it, already reported as
/// `pcb.pad_tenting_lost`, so it is left out.
fn open_faces(src: &apcb::Pad, pad: &Pad, kind: MaskKind) -> Vec<&'static str> {
    let face = || {
        if src.common.layer == Layer::BOTTOM {
            "bottom"
        } else {
            "top"
        }
    };
    let lists = |what: &str| pad.layers.iter().any(|l| l.ends_with(what));
    match (src.hole > 0.0, kind) {
        (false, MaskKind::Solder) => (lists("SolderMask") && !surface_tented(src))
            .then(face)
            .into_iter()
            .collect(),
        (false, MaskKind::Paste) => lists("Paste").then(face).into_iter().collect(),
        (true, MaskKind::Paste) => Vec::new(),
        (true, MaskKind::Solder) => drilled_faces(src, pad)
            .into_iter()
            .filter(|f| f.open.mask && !f.tented)
            .map(|f| f.face)
            .collect(),
    }
}

/// Report, for every board pad that is still the octagon its source shape
/// gave it (a linked region may have given it another outline), that it
/// is one, and what the board cannot hold exactly. A custom pad's openings
/// are its copper outline: an opening its resolved expansion grows or
/// shrinks (but keeps) is reported, once per pad, kind and face. A drilled
/// pad with per-layer sizes has the top size's octagon on every layer,
/// also reported.
pub(crate) fn report_board_octagons(
    placed: &PlacedPads<'_>,
    board: &PcbBoard,
    report: &mut Report,
) {
    let pads = &placed.doc.primitives.pads;
    for (i, (src, at)) in pads.iter().zip(&placed.at).enumerate() {
        let Some((slot, k)) = *at else { continue };
        let pad = &board.footprints[slot].pads[k];
        // A face whose opening is drawn (#45) is said by `board_drawn`.
        let drawn = placed.drawn.get(i).copied().unwrap_or_default();
        let octagonal = [src.shape_top, src.shape_bottom].contains(&APadShape::Octagonal);
        if !octagonal || !is_board_octagon(pad) {
            continue;
        }
        report.warn_detail(
            "pcb.pad_octagon_custom",
            format!(
                "octagonal pad {} written as a custom outline with each corner cut by a quarter of its shorter side",
                src.name
            ),
            serde_json::json!({ "pad": src.name }),
        );
        for (kind, name) in [
            (MaskKind::Solder, "solder mask"),
            (MaskKind::Paste, "paste"),
        ] {
            if is_zero(board.pad_mask_value(pad, kind)) {
                continue;
            }
            let owned = |face: &&str| {
                let bottom = *face == "bottom";
                match kind {
                    MaskKind::Solder => drawn.owns_mask(bottom),
                    MaskKind::Paste => drawn.owns_paste(bottom),
                }
            };
            for face in open_faces(src, pad, kind).into_iter().filter(|f| !owned(f)) {
                report.warn_detail(
                    "pcb.pad_octagon_opening",
                    format!(
                        "octagonal pad {}: its {name} opening on its {face} face is its copper outline; the expansion that grows or shrinks it is not carried",
                        src.name
                    ),
                    serde_json::json!({ "pad": src.name, "opening": name, "face": face }),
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
        let custom: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_custom")
            .collect();
        assert_eq!(custom.len(), 1, "{:?}", codes(&report));
        assert_eq!(custom[0].detail["pad"], "1");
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

        // A drilled octagon judges each face on its copper: -12 mil closes
        // both 20 x 40 mil faces, so nothing is kept to report.
        let mut doc = shaped_board(APadShape::Octagonal, 20.0, 40.0);
        doc.primitives.pads[0].common.layer = Layer::MULTI_LAYER;
        doc.primitives.pads[0].hole = 10.0;
        doc.primitives.pads[0].plated = true;
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].mask_expansion = Some(-12.0);
        let (_, report) = converted(&doc);
        let removed: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_mask_removed")
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(removed, ["top", "bottom"]);
        assert!(!codes(&report).contains(&"pcb.pad_octagon_opening"));
        // +2 mil keeps both faces open: each is reported.
        doc.primitives.pads[0].mask_expansion = Some(2.0);
        let (_, report) = converted(&doc);
        let kept: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_opening")
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(kept, ["top", "bottom"]);
    }

    /// A size that gives no outline the board can hold (here no width)
    /// stays a rectangle, reported, so the board still saves.
    #[test]
    fn an_octagon_with_no_outline_stays_a_rectangle() {
        let (pad, report) = converted(&shaped_board(APadShape::Octagonal, 0.0, 40.0));
        assert_eq!(pad.shape, PadShape::Rect);
        assert!(pad.custom_outline.is_empty());
        let rect: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_rect")
            .collect();
        assert_eq!(rect.len(), 1, "{:?}", codes(&report));
        assert_eq!(rect[0].detail["pad"], "1");
        assert!(!codes(&report).contains(&"pcb.pad_octagon_custom"));
    }

    /// A surface octagon whose own paste value removes its paste but whose
    /// mask stays open with a nonzero value: only the mask opening is one
    /// the board cannot grow.
    #[test]
    fn an_octagon_without_paste_reports_its_mask_opening_only() {
        let mut doc = shaped_board(APadShape::Octagonal, 20.0, 40.0);
        let pad = &mut doc.primitives.pads[0];
        (pad.mask_mode, pad.mask_expansion) = (Some(2), Some(2.0));
        // -10 mil takes the 20 mil side's paste away.
        (pad.paste_mode, pad.paste_expansion) = (Some(2), Some(-10.0));
        let (pad, report) = converted(&doc);
        assert!(!pad.layers.iter().any(|l| l.ends_with("Paste")));
        let got: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_opening")
            .map(|i| i.detail["opening"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(got, ["solder mask"]);
    }

    /// The faces of `code` items in `report`.
    fn faces<'r>(report: &'r Report, code: &str) -> Vec<&'r str> {
        (report.items().iter())
            .filter(|i| i.code == code)
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect()
    }

    /// A drilled octagon tented on top keeps that face's opening only
    /// because the board cannot close it: that is said as lost tenting,
    /// not as an opening the expansion would grow. Its bottom face is
    /// still reported.
    #[test]
    fn a_tented_drilled_octagon_face_says_only_its_tenting_is_lost() {
        let mut doc = shaped_board(APadShape::Octagonal, 20.0, 40.0);
        let pad = &mut doc.primitives.pads[0];
        pad.common.layer = Layer::MULTI_LAYER;
        (pad.hole, pad.plated) = (10.0, true);
        (pad.mask_mode, pad.mask_expansion) = (Some(2), Some(2.0));
        (pad.common.tent_top, pad.common.tent_bottom) = (true, false);
        let (_, report) = converted(&doc);
        assert_eq!(faces(&report, "pcb.pad_tenting_lost"), ["top"]);
        assert_eq!(faces(&report, "pcb.pad_octagon_opening"), ["bottom"]);
    }

    /// A surface octagon whose paste is removed and that is tented keeps
    /// its mask opening only because the board cannot close it: said as
    /// lost tenting, not as an octagon opening.
    #[test]
    fn a_tented_surface_octagon_without_paste_says_only_its_tenting_is_lost() {
        let mut doc = shaped_board(APadShape::Octagonal, 20.0, 40.0);
        let pad = &mut doc.primitives.pads[0];
        (pad.mask_mode, pad.mask_expansion) = (Some(2), Some(2.0));
        // -10 mil takes the 20 mil side's paste away.
        (pad.paste_mode, pad.paste_expansion) = (Some(2), Some(-10.0));
        pad.common.tent_top = true;
        let (pad, report) = converted(&doc);
        assert!(pad.layers.iter().any(|l| l == "TopSolderMask"));
        assert_eq!(faces(&report, "pcb.pad_tenting_lost"), ["top"]);
        assert!(faces(&report, "pcb.pad_octagon_opening").is_empty());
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
        pad.stack_mode = apcb::PadStackMode::TopMiddleBottom;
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
        assert!(!codes(&report).contains(&"pcb.pad_octagon_custom"));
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
        assert_eq!(grown[0], (-9.5, -3.0));
        assert_eq!(grown[2], (11.0, -1.5));
        // The copper's own leg is min(20, 4) / 4 = 1: the grown outline's
        // 1.5 is cut again from the grown box.
        let copper = octagon_corners(hw, hh);
        assert_eq!(copper[0], (-9.0, -2.0));
        assert_eq!(copper[2], (10.0, -1.0));
    }
}
