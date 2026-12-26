//! A pad's separate bottom solder mask expansion (#44): a pad on its own
//! mask settings may keep a value for its bottom face apart from its top
//! one (`apcb::Pad::mask_expansion_bottom`, which the reader sets only for
//! such a pad). A Signex pad has one solder mask value for both faces. A
//! surface pad on the bottom has copper on that face alone, so it takes
//! the bottom value as its own. A drilled pad keeps the top value: every
//! report of what the board opens is judged on that value, and the source's
//! bottom value only classifies what is lost on the bottom face. The
//! mapping is in `docs/CONVERSION.md`, "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::Pad;
use signex_types::pcb_layer::CopperLayer;

use crate::octagon::is_board_octagon;
use crate::pad_openings::{decide, takes_rule};
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

/// Give each surface pad on the bottom that keeps a separate bottom value
/// that value as its own solder mask expansion: its copper is on that face
/// alone. A surface pad on top keeps its top value. The pads are copied
/// only when one changes.
pub(crate) fn take_bottom_values(doc: &mut Cow<'_, PcbDoc>) {
    let takes = |p: &apcb::Pad| {
        p.hole <= 0.0
            && p.common.layer == Layer::BOTTOM
            && p.mask_expansion_bottom
                .is_some_and(|v| p.mask_expansion != Some(v))
    };
    if !doc.primitives.pads.iter().any(takes) {
        return;
    }
    for p in doc.to_mut().primitives.pads.iter_mut().filter(|p| takes(p)) {
        p.mask_expansion = p.mask_expansion_bottom;
    }
}

/// Report once that the board-wide solder mask rule keeps a separate bottom
/// value that differs from its top one, which is not applied: the pads of
/// `doc` that follow the rule take its top value on both faces. Nothing
/// when no pad follows the rule.
pub(crate) fn report_rule_bottom_unheld(doc: &PcbDoc, report: &mut Report) {
    let count = (doc.primitives.pads.iter())
        .filter(|p| takes_rule(p.mask_mode))
        .count();
    if count == 0 {
        return;
    }
    report.warn_detail(
        "pcb.mask_rule_bottom_unheld",
        format!(
            "the board-wide solder mask rule keeps a separate bottom value; it is not applied, so the {count} pad(s) that follow the rule take its top value on their bottom face too"
        ),
        serde_json::json!({ "count": count }),
    );
}

/// Report, for drilled pad `src` that became board pad `out`, what its
/// separate bottom value would have done on the bottom face that the
/// board's one value (its top value) does not: the source closes the
/// bottom and the board opens it, or the other way round
/// (`pcb.pad_mask_bottom_lost`); both open but grown by different values
/// (`pcb.pad_mask_bottom_unheld`). Nothing when the values are equal or
/// both close it.
pub(crate) fn report_drilled_bottom(src: &apcb::Pad, out: &Pad, report: &mut Report) {
    let (Some(top), Some(bottom)) = (src.mask_expansion, src.mask_expansion_bottom) else {
        return;
    };
    if top == bottom {
        return;
    }
    let copper = out.size_on(CopperLayer::Bottom);
    let size = Pt::new(copper.x / MM_PER_MIL, copper.y / MM_PER_MIL);
    let source = apcb::Pad {
        mask_expansion: Some(bottom),
        ..src.clone()
    };
    let source_open = decide(&source, size, false).mask;
    let board_open = decide(src, size, false).mask;
    let (code, outcome, said) = match (source_open, board_open) {
        (false, true) => (
            "pcb.pad_mask_bottom_lost",
            "opened",
            "the source closes its bottom solder mask; the board opens it".to_string(),
        ),
        (true, false) => (
            "pcb.pad_mask_bottom_lost",
            "closed",
            "the source opens its bottom solder mask; the board closes it".to_string(),
        ),
        (true, true) if is_board_octagon(out) => (
            "pcb.pad_mask_bottom_unheld",
            "grown",
            "its bottom value is not carried (its opening is its outline, pcb.pad_octagon_opening)"
                .to_string(),
        ),
        (true, true) => (
            "pcb.pad_mask_bottom_unheld",
            "grown",
            "its bottom opening is grown by the top value".to_string(),
        ),
        (false, false) => return,
    };
    report.warn_detail(
        code,
        format!(
            "drilled pad {}: its bottom solder mask expansion ({} mm) differs from its top one ({} mm); {said}",
            src.name,
            mm(bottom),
            mm(top)
        ),
        serde_json::json!({
            "pad": src.name,
            "top": mm(top),
            "bottom": mm(bottom),
            "outcome": outcome,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use signex_types::pcb::Pad;
    use signex_types::pcb_pad_mask::MaskValue;

    use crate::pad_openings::MODE_OWN;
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
        // As the reader gives them: both values only on a pad's own
        // mask settings.
        let own = mode == MODE_OWN;
        pad.mask_mode = Some(mode);
        pad.mask_expansion = own.then_some(top);
        pad.mask_expansion_bottom = own.then_some(bottom);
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
        of(report, "pcb.pad_mask_bottom_unheld")
    }

    fn of<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
        (report.items().iter()).filter(|i| i.code == code).collect()
    }

    /// A drilled pad's bottom value of -12 mil closes the source's bottom
    /// opening; the board keeps the top value (+1) and opens it. Every
    /// report of what the board opens follows the board: nothing removed,
    /// no netlist line; the bottom closure is reported as lost.
    #[test]
    fn a_closing_bottom_value_the_board_opens_is_reported_lost() {
        let (pad, report) = converted(&board(Layer::TOP, true, 2, 1.0, -12.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: 0.0254 }));
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
        assert!(faces(&report, "pcb.pad_netlist_mask_open").is_empty());
        let lost = of(&report, "pcb.pad_mask_bottom_lost");
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].detail["outcome"], "opened");
        assert_eq!(lost[0].detail["top"], 0.0254);
        assert_eq!(lost[0].detail["bottom"], -0.3048);
        assert!(unheld(&report).is_empty());
    }

    /// The other way round: the top value (-12) closes both board faces,
    /// reported as removed on each; the source's bottom (+3) is open, so
    /// the bottom is reported lost.
    #[test]
    fn an_open_bottom_the_board_closes_is_reported_lost() {
        let (_, report) = converted(&board(Layer::TOP, true, 2, -12.0, 3.0));
        assert_eq!(faces(&report, "pcb.pad_mask_removed"), ["top", "bottom"]);
        let lost = of(&report, "pcb.pad_mask_bottom_lost");
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].detail["outcome"], "closed");
    }

    /// Both open, grown by different values: approximated.
    #[test]
    fn a_differing_bottom_value_on_a_drilled_pad_is_reported() {
        let (pad, report) = converted(&board(Layer::TOP, true, 2, 1.0, 3.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: 0.0254 }));
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
        let items = unheld(&report);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["bottom"], 0.0762);
        assert_eq!(items[0].detail["outcome"], "grown");
        assert!(of(&report, "pcb.pad_mask_bottom_lost").is_empty());
    }

    /// A drilled pad of a flipped (bottom-side) component is judged the
    /// same way: its bottom value is the board's bottom face's.
    #[test]
    fn a_flipped_components_drilled_pad_is_judged_the_same() {
        let (_, report) = converted(&board(Layer::BOTTOM, true, 2, 1.0, -12.0));
        let lost = of(&report, "pcb.pad_mask_bottom_lost");
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].detail["outcome"], "opened");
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

    /// A board-wide solder mask rule with a separate bottom value that
    /// differs from its top one is reported once, with the following pads;
    /// an equal bottom value or none says nothing.
    #[test]
    fn a_rule_bottom_value_is_reported_not_applied() {
        use altium_format::Params;
        use altium_format::pcb_rules::{Rule, Rules};
        let with_rule = |more: &str| {
            let mut doc = board(Layer::TOP, false, 1, 0.0, 0.0);
            doc.rules = Rules {
                rules: vec![Rule {
                    number: 13,
                    params: Params::parse(
                        format!(
                            "|RULEKIND=SolderMaskExpansion|ENABLED=TRUE|SCOPE1EXPRESSION=All\
                             |PRIORITY=1|EXPANSION=4mil{more}"
                        )
                        .as_bytes(),
                    ),
                }],
                unread: false,
                error: None,
            };
            converted(&doc).1
        };
        let report = with_rule("|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil");
        let items = of(&report, "pcb.mask_rule_bottom_unheld");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["count"], 1);
        let same = with_rule("|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=4mil");
        assert!(of(&same, "pcb.mask_rule_bottom_unheld").is_empty());
        let off = with_rule("|USESEPARATEEXPANSIONS=FALSE|EXPANSIONBOTTOM=2mil");
        assert!(of(&off, "pcb.mask_rule_bottom_unheld").is_empty());
    }

    /// A rule pad has no bottom value (the reader gives none); an equal one
    /// says nothing.
    #[test]
    fn a_rule_pad_or_an_equal_value_changes_nothing() {
        let (pad, report) = converted(&board(Layer::TOP, true, 1, 0.0, -12.0));
        assert_eq!(pad.mask.solder, None);
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
        assert!(unheld(&report).is_empty());
        assert!(of(&report, "pcb.pad_mask_bottom_lost").is_empty());
        let (_, report) = converted(&board(Layer::TOP, true, 2, 1.0, 1.0));
        assert!(unheld(&report).is_empty());
        assert!(of(&report, "pcb.pad_mask_bottom_lost").is_empty());
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
    }
}
