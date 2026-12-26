//! A pad whose solder mask is measured from its hole edge (#47): on its
//! own mask settings, the opening is a disk of the hole's diameter plus
//! twice its expansion, whatever the copper. A round pad is held exactly:
//! its own value becomes the one that grows its copper to that disk on each
//! face. Any other pad keeps the opening grown from its copper, reported.
//! The mapping is in `docs/CONVERSION.md`, "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, PadShape as APadShape, PcbDoc};
use altium_format::sch::Pt;

use crate::report::Report;
use crate::units::mm;

/// How far apart two values may be and still be one.
const SAME: f64 = 1e-9;

/// Whether copper of `shape` and `size` is a circle.
fn round(shape: APadShape, size: Pt) -> bool {
    shape == APadShape::Round && (size.x - size.y).abs() < SAME
}

/// What measuring pad `p`'s mask from its hole gives it.
pub(crate) enum FromHole {
    /// The flag is not set.
    Not,
    /// A round drilled pad: `p` with the own values that grow its copper
    /// to the disk on each face.
    Held(apcb::Pad),
    /// The flag is set, but the board cannot hold the disk: the pad has
    /// no hole, or its copper is not a circle on both faces. The disk's
    /// diameter in mils.
    Unheld { disk: f64, hole: bool },
}

/// What pad `p`'s mask measured from its hole gives it. The disk is the
/// hole plus twice the face's expansion: the top value, and on the bottom
/// a separate bottom value where the pad keeps one (#44). On a circle of
/// diameter `d` the own value `(hole + 2e - d) / 2` grows it to that disk;
/// a disk of no size closes the opening as any expansion that takes the
/// copper away does.
pub(crate) fn from_hole(p: &apcb::Pad) -> FromHole {
    if !p.mask_from_hole {
        return FromHole::Not;
    }
    let top = p.mask_expansion.unwrap_or(0.0);
    let disk = p.hole + 2.0 * top;
    if p.hole <= 0.0 {
        return FromHole::Unheld { disk, hole: false };
    }
    if !round(p.shape_top, p.size_top) || !round(p.shape_bottom, p.size_bottom) {
        return FromHole::Unheld { disk, hole: true };
    }
    let bottom = p.mask_expansion_bottom.unwrap_or(top);
    let grow = |e: f64, d: f64| (p.hole + 2.0 * e - d) / 2.0;
    let (top_own, bottom_own) = (grow(top, p.size_top.x), grow(bottom, p.size_bottom.x));
    // A bottom that grows otherwise than the top keeps its own value, which
    // the separate bottom pass classifies (`board_bottom_mask`).
    let separate = (bottom_own - top_own).abs() >= SAME || p.mask_expansion_bottom.is_some();
    FromHole::Held(apcb::Pad {
        mask_expansion: Some(top_own),
        mask_expansion_bottom: separate.then_some(bottom_own),
        mask_from_hole: false,
        ..p.clone()
    })
}

/// Report a pad whose mask measured from its hole is not held, under
/// `area` (`pcb` or `footprint`).
fn report_unheld(p: &apcb::Pad, area: &str, disk: f64, hole: bool, report: &mut Report) {
    let why = if hole {
        "its copper is not a circle on both faces, so its opening stays grown from its copper"
    } else {
        "it has no hole, so its opening stays grown from its copper"
    };
    let code = if area == "pcb" {
        "pcb.pad_mask_from_hole"
    } else {
        "footprint.pad_mask_from_hole"
    };
    report.warn_detail(
        code,
        format!(
            "pad {}: its solder mask is measured from its hole edge (a disk of {} mm), but {why}",
            p.name,
            mm(disk)
        ),
        serde_json::json!({ "pad": p.name, "disk_mm": mm(disk), "hole": hole }),
    );
}

/// Give each board pad whose mask is measured from its hole the values
/// that hold it, or report it; the pads are copied only when one changes.
pub(crate) fn take_hole_masks(doc: &mut Cow<'_, PcbDoc>, report: &mut Report) {
    if !doc.primitives.pads.iter().any(|p| p.mask_from_hole) {
        return;
    }
    for p in doc.to_mut().primitives.pads.iter_mut() {
        match from_hole(p) {
            FromHole::Not => {}
            FromHole::Held(held) => *p = held,
            FromHole::Unheld { disk, hole } => report_unheld(p, "pcb", disk, hole, report),
        }
    }
}

/// Library pad `p` with its mask measured from its hole held, or as it is
/// with that reported.
pub(crate) fn library_hole_mask<'a>(p: &'a apcb::Pad, report: &mut Report) -> Cow<'a, apcb::Pad> {
    match from_hole(p) {
        FromHole::Not => Cow::Borrowed(p),
        FromHole::Held(held) => Cow::Owned(held),
        FromHole::Unheld { disk, hole } => {
            report_unheld(p, "footprint", disk, hole, report);
            Cow::Borrowed(p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::pcb::Layer;
    use signex_types::pcb::Pad;
    use signex_types::pcb_pad_mask::MaskValue;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    /// A drilled pad, `w` x `h` mil, hole 30 mil, `shape`, mask mode
    /// `mode` with `e` mil, its mask measured from the hole.
    fn board(shape: APadShape, w: f64, h: f64, mode: u8, e: f64) -> PcbDoc {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        let p = &mut doc.primitives.pads[0];
        (p.hole, p.plated) = (30.0, true);
        (p.shape_top, p.shape_bottom) = (shape, shape);
        (p.size_top, p.size_bottom) = (Pt::new(w, h), Pt::new(w, h));
        p.mask_mode = Some(mode);
        // As the reader gives them: both only on the pad's own settings.
        let own = mode == 2;
        p.mask_expansion = own.then_some(e);
        p.mask_from_hole = own;
        doc
    }

    fn converted(doc: &PcbDoc) -> (Pad, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board.footprints[0].pads[0].clone(), report)
    }

    fn of<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
        (report.items().iter()).filter(|i| i.code == code).collect()
    }

    /// A round 60 mil pad, hole 30 mil, +2 mil: the disk is 34 mil, so its
    /// own value is (30 + 4 - 60) / 2 = -13 mil, and nothing is reported.
    #[test]
    fn a_round_pad_holds_the_disk_exactly() {
        let (pad, report) = converted(&board(APadShape::Round, 60.0, 60.0, 2, 2.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(-13.0) }));
        assert!(of(&report, "pcb.pad_mask_from_hole").is_empty());
        assert!(of(&report, "pcb.pad_mask_removed").is_empty());
    }

    /// A rectangle keeps the opening grown from its copper, reported with
    /// the disk's diameter.
    #[test]
    fn a_rectangular_pad_is_reported() {
        let (pad, report) = converted(&board(APadShape::Rect, 60.0, 60.0, 2, 2.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(2.0) }));
        let items = of(&report, "pcb.pad_mask_from_hole");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["disk_mm"], mm(34.0));
        assert_eq!(items[0].detail["hole"], true);
    }

    /// Under the rule the flag is ignored (the reader gives it only on a
    /// pad's own settings): nothing changes, nothing is said.
    #[test]
    fn a_rule_pad_with_the_flag_is_unchanged() {
        let (pad, report) = converted(&board(APadShape::Round, 60.0, 60.0, 1, 2.0));
        assert_eq!(pad.mask.solder, None);
        assert!(of(&report, "pcb.pad_mask_from_hole").is_empty());
    }

    /// A disk of no size (hole 30 mil, -15 mil) closes the opening, on each
    /// face of the drilled pad.
    #[test]
    fn a_pad_whose_disk_closes_opens_nothing() {
        let (_, report) = converted(&board(APadShape::Round, 60.0, 60.0, 2, -15.0));
        let faces: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_mask_removed")
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(faces, ["top", "bottom"]);
    }

    /// A separate bottom value grows the bottom to its own disk, which the
    /// one board value cannot hold: the bottom pass reports it.
    #[test]
    fn a_separate_bottom_disk_is_classified_as_any_bottom_value() {
        let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
        doc.primitives.pads[0].mask_expansion_bottom = Some(5.0);
        let (pad, report) = converted(&doc);
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(-13.0) }));
        let unheld = of(&report, "pcb.pad_mask_bottom_unheld");
        assert_eq!(unheld.len(), 1);
        assert_eq!(unheld[0].detail["bottom"], mm(-10.0));
    }

    /// A surface pad with the flag has no hole: reported, its opening
    /// grown from its copper.
    #[test]
    fn a_surface_pad_with_the_flag_is_reported() {
        let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
        let p = &mut doc.primitives.pads[0];
        (p.hole, p.common.layer) = (0.0, Layer::TOP);
        let (_, report) = converted(&doc);
        let items = of(&report, "pcb.pad_mask_from_hole");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["hole"], false);
    }
}
