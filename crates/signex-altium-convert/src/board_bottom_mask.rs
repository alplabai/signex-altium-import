//! A pad's separate bottom solder mask expansion (#44): a pad on its own
//! mask settings may keep a value for its bottom face apart from its top
//! one (`apcb::Pad::mask_expansion_bottom`). A Signex pad has one solder
//! mask value for both faces. A surface pad on the bottom has copper on
//! that face alone, so it takes the bottom value as its own; a drilled pad
//! keeps the top value, its bottom face is judged on the bottom value, and
//! a differing one is reported. The mapping is in `docs/CONVERSION.md`,
//! "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};

use crate::report::Report;
use crate::units::mm;

/// The mask mode byte of a pad on its own mask settings.
const MODE_OWN: u8 = 2;

/// The separate bottom value of pad `p`, mils: only a pad on its own mask
/// settings keeps one; under the rule it is ignored.
fn separate_bottom(p: &apcb::Pad) -> Option<f64> {
    p.mask_expansion_bottom
        .filter(|_| p.mask_mode == Some(MODE_OWN))
}

/// Pad `p` as its solder mask is judged on its bottom face when `bottom`,
/// else on its top: its separate bottom value, where it keeps one, as its
/// own value for the bottom face.
pub(crate) fn on_face(p: &apcb::Pad, bottom: bool) -> Cow<'_, apcb::Pad> {
    match separate_bottom(p) {
        Some(value) if bottom && p.mask_expansion != Some(value) => Cow::Owned(apcb::Pad {
            mask_expansion: Some(value),
            ..p.clone()
        }),
        _ => Cow::Borrowed(p),
    }
}

/// Give each surface pad on the bottom that keeps a separate bottom value
/// that value as its own solder mask expansion: its copper is on that face
/// alone. A surface pad on top keeps its top value. The pads are copied
/// only when one changes.
pub(crate) fn take_bottom_values(doc: &mut Cow<'_, PcbDoc>) {
    let takes = |p: &apcb::Pad| {
        p.hole <= 0.0
            && p.common.layer == Layer::BOTTOM
            && separate_bottom(p).is_some_and(|v| p.mask_expansion != Some(v))
    };
    if !doc.primitives.pads.iter().any(takes) {
        return;
    }
    for p in doc.to_mut().primitives.pads.iter_mut().filter(|p| takes(p)) {
        p.mask_expansion = separate_bottom(p);
    }
}

/// Report a drilled pad whose separate bottom value differs from its top
/// one: the board pad keeps the top value on both faces.
pub(crate) fn report_bottom_unheld(p: &apcb::Pad, report: &mut Report) {
    let (Some(top), Some(bottom)) = (p.mask_expansion, separate_bottom(p)) else {
        return;
    };
    if top == bottom {
        return;
    }
    report.warn_detail(
        "pcb.pad_mask_bottom_unheld",
        format!(
            "drilled pad {}: its bottom solder mask expansion ({} mm) differs from its top one ({} mm); the board pad has one value, so its bottom opening is grown by the top one",
            p.name,
            mm(bottom),
            mm(top)
        ),
        serde_json::json!({ "pad": p.name, "top": mm(top), "bottom": mm(bottom) }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use signex_types::pcb::Pad;
    use signex_types::pcb_pad_mask::MaskValue;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    /// A 20 x 40 mil pad on `layer` in mask mode `mode`, top value `top`
    /// and separate bottom value `bottom` (mils); drilled when `drilled`.
    fn board(layer: Layer, drilled: bool, mode: u8, top: f64, bottom: f64) -> PcbDoc {
        let mut doc = one_pad_board(layer, 0.0);
        let pad = &mut doc.primitives.pads[0];
        if drilled {
            pad.common.layer = Layer::MULTI_LAYER;
            pad.hole = 10.0;
            pad.plated = true;
        }
        pad.mask_mode = Some(mode);
        pad.mask_expansion = (mode == MODE_OWN).then_some(top);
        pad.mask_expansion_bottom = Some(bottom);
        doc
    }

    fn converted(doc: &PcbDoc) -> (Pad, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board.footprints[0].pads[0].clone(), report)
    }

    /// The `face` details of `report`'s items of `code`.
    fn faces<'a>(report: &'a Report, code: &str) -> Vec<&'a str> {
        (report.items().iter())
            .filter(|i| i.code == code)
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect()
    }

    fn unheld(report: &Report) -> Vec<&crate::report::Item> {
        (report.items().iter())
            .filter(|i| i.code == "pcb.pad_mask_bottom_unheld")
            .collect()
    }

    /// A drilled pad's bottom value of -12 mil closes its bottom opening
    /// only; the board pad keeps the top value, so its bottom stays open
    /// there (no netlist line), and the difference is reported.
    #[test]
    fn a_closing_bottom_value_removes_the_bottom_opening_only() {
        let (pad, report) = converted(&board(Layer::TOP, true, 2, 1.0, -12.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: 0.0254 }));
        assert_eq!(faces(&report, "pcb.pad_mask_removed"), ["bottom"]);
        assert!(faces(&report, "pcb.pad_netlist_mask_open").is_empty());
        let items = unheld(&report);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["top"], 0.0254);
        assert_eq!(items[0].detail["bottom"], -0.3048);
    }

    /// A growing bottom value on a drilled pad: nothing closes, the
    /// difference is reported.
    #[test]
    fn a_differing_bottom_value_on_a_drilled_pad_is_reported() {
        let (pad, report) = converted(&board(Layer::TOP, true, 2, 1.0, 3.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: 0.0254 }));
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
        let items = unheld(&report);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["bottom"], 0.0762);
    }

    /// A surface pad on the bottom takes its bottom value, which closes
    /// it here; one on top keeps its top value. Neither is reported.
    #[test]
    fn a_surface_pad_takes_the_value_of_its_own_face() {
        let (pad, report) = converted(&board(Layer::BOTTOM, false, 2, 1.0, -12.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: -0.3048 }));
        assert!(!pad.layers.iter().any(|l| l == "BottomSolderMask"));
        assert!(unheld(&report).is_empty());
        let (pad, report) = converted(&board(Layer::TOP, false, 2, 1.0, -12.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: 0.0254 }));
        assert!(pad.layers.iter().any(|l| l == "TopSolderMask"));
        assert!(unheld(&report).is_empty());
    }

    /// Under the rule a bottom value is ignored; an equal one says nothing.
    #[test]
    fn a_rule_pad_or_an_equal_value_changes_nothing() {
        let (pad, report) = converted(&board(Layer::TOP, true, 1, 0.0, -12.0));
        assert_eq!(pad.mask.solder, None);
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
        assert!(unheld(&report).is_empty());
        let (_, report) = converted(&board(Layer::TOP, true, 2, 1.0, 1.0));
        assert!(unheld(&report).is_empty());
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
    }
}
