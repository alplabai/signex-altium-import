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
    if !doc.primitives.pads.iter().any(takes_bottom) {
        return;
    }
    let pads = &mut doc.to_mut().primitives.pads;
    for p in pads.iter_mut().filter(|p| takes_bottom(p)) {
        p.mask_expansion = p.mask_expansion_bottom;
    }
}

/// Whether pad `p` is a surface pad on the bottom with a separate bottom
/// value other than its top one, which it takes as its own.
fn takes_bottom(p: &apcb::Pad) -> bool {
    p.hole <= 0.0
        && p.common.layer == Layer::BOTTOM
        && p.mask_expansion_bottom
            .is_some_and(|v| p.mask_expansion != Some(v))
}

/// Pad `p` with its bottom value as its own when it is a surface pad on the
/// bottom ([`take_bottom_values`] for a library pad).
pub(crate) fn with_bottom_value(p: &apcb::Pad) -> Cow<'_, apcb::Pad> {
    if !takes_bottom(p) {
        return Cow::Borrowed(p);
    }
    Cow::Owned(apcb::Pad {
        mask_expansion: p.mask_expansion_bottom,
        ..p.clone()
    })
}

/// Report once that the board-wide solder mask rule keeps a separate bottom
/// value that differs from its top one, which is not applied: the pads of
/// `doc` that follow the rule and have bottom copper (drilled, or surface
/// pads on the bottom) take its top value there, or, with narrower rules or
/// rules that do not read (`why`), their saved or the board's value.
/// Nothing when no such pad follows the rule.
pub(crate) fn report_rule_bottom_unheld(doc: &PcbDoc, why: Option<&str>, report: &mut Report) {
    let bottom_copper = |p: &apcb::Pad| p.hole > 0.0 || p.common.layer == Layer::BOTTOM;
    let count = (doc.primitives.pads.iter())
        .filter(|p| takes_rule(p.mask_mode) && bottom_copper(p))
        .count();
    if count == 0 {
        return;
    }
    let mut detail = serde_json::json!({ "count": count });
    if let Some(why) = why {
        detail["why"] = why.into();
    }
    // Under narrower rules some of them may be covered by another rule, so
    // the count is an upper bound.
    let take = if why.is_some() {
        "may not take it there"
    } else {
        "do not take it there"
    };
    report.warn_detail(
        "pcb.mask_rule_bottom_unheld",
        format!(
            "the board-wide solder mask rule keeps a separate bottom value; it is not applied, so the {count} pad(s) with bottom copper that follow the rule {take}"
        ),
        detail,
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
    let copper = out.size_on(CopperLayer::Bottom);
    let kept = Pt::new(copper.x / MM_PER_MIL, copper.y / MM_PER_MIL);
    let Some(outcome) = bottom_outcome(src, src.size_bottom, kept) else {
        return;
    };
    let said = match outcome {
        BottomOutcome::Grown if is_board_octagon(out) => {
            "its bottom value is not carried (its opening is its outline, pcb.pad_octagon_opening)"
        }
        _ => outcome.said(Kept::Board),
    };
    report_bottom(src, Kept::Board, outcome, said, report);
}

/// What a drilled pad's separate bottom value does on the bottom face that
/// the one value kept (its top value) does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BottomOutcome {
    /// The source closes the bottom; the one value opens it.
    Opened,
    /// The source opens the bottom; the one value closes it.
    Closed,
    /// Both open it, grown by different values.
    Grown,
}

impl BottomOutcome {
    fn name(self) -> &'static str {
        match self {
            BottomOutcome::Opened => "opened",
            BottomOutcome::Closed => "closed",
            BottomOutcome::Grown => "grown",
        }
    }

    /// What it says, for the pad that keeps the one value.
    pub(crate) fn said(self, kept: Kept) -> &'static str {
        match (self, kept) {
            (BottomOutcome::Opened, Kept::Board) => {
                "the source closes its bottom solder mask; the board opens it"
            }
            (BottomOutcome::Closed, Kept::Board) => {
                "the source opens its bottom solder mask; the board closes it"
            }
            (BottomOutcome::Opened, Kept::Footprint) => {
                "the source closes its bottom solder mask; the footprint pad opens it"
            }
            (BottomOutcome::Closed, Kept::Footprint) => {
                "the source opens its bottom solder mask; the footprint pad closes it"
            }
            (BottomOutcome::Grown, _) => "its bottom opening is grown by the top value",
        }
    }
}

/// The pad that keeps the one solder mask value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    /// A board pad (`pcb.` codes).
    Board,
    /// A library footprint pad (`footprint.` codes).
    Footprint,
}

/// How drilled pad `src`'s separate bottom value differs on its bottom face
/// from its top value, which is kept: the source's opening judged on its
/// bottom copper `source_size`, the kept pad's on its copper `kept_size`
/// (mils). `None` when the values are equal, both close it, or the bottom
/// is tented (the source opens nothing there whatever the value; a kept
/// opening is `pcb.pad_tenting_lost`'s).
pub(crate) fn bottom_outcome(
    src: &apcb::Pad,
    source_size: Pt,
    kept_size: Pt,
) -> Option<BottomOutcome> {
    let (Some(top), Some(bottom)) = (src.mask_expansion, src.mask_expansion_bottom) else {
        return None;
    };
    if top == bottom || src.common.tent_bottom {
        return None;
    }
    let source = apcb::Pad {
        mask_expansion: Some(bottom),
        ..src.clone()
    };
    let (source_open, kept_open) = (
        decide(&source, source_size, false).mask,
        decide(src, kept_size, false).mask,
    );
    match (source_open, kept_open) {
        (false, true) => Some(BottomOutcome::Opened),
        (true, false) => Some(BottomOutcome::Closed),
        (true, true) => Some(BottomOutcome::Grown),
        (false, false) => None,
    }
}

/// Report `outcome` for pad `src`, kept as `kept`: `.pad_mask_bottom_lost`
/// when opened or closed, `.pad_mask_bottom_unheld` when grown, under
/// `pcb.` or `footprint.`.
pub(crate) fn report_bottom(
    src: &apcb::Pad,
    kept: Kept,
    outcome: BottomOutcome,
    said: &str,
    report: &mut Report,
) {
    let (Some(top), Some(bottom)) = (src.mask_expansion, src.mask_expansion_bottom) else {
        return;
    };
    let code = match (kept, outcome) {
        (Kept::Board, BottomOutcome::Grown) => "pcb.pad_mask_bottom_unheld",
        (Kept::Board, _) => "pcb.pad_mask_bottom_lost",
        (Kept::Footprint, BottomOutcome::Grown) => "footprint.pad_mask_bottom_unheld",
        (Kept::Footprint, _) => "footprint.pad_mask_bottom_lost",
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
            "outcome": outcome.name(),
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

    /// The source's bottom is judged on its own bottom copper, the board
    /// pad on the bottom copper it keeps. A bottom size the file cannot
    /// store (below 1 nm) takes the top size, 20 x 40 mil. The source's
    /// bottom, +3 mil on that speck, is open; the board's -5 mil on 20 x 40
    /// is open too: grown by other values. Judged on the speck alone, -5
    /// would close the board's bottom and read as lost.
    #[test]
    fn a_bottom_value_is_judged_on_the_bottom_copper_each_side_has() {
        let mut doc = board(Layer::TOP, true, 2, -5.0, 3.0);
        doc.primitives.pads[0].size_bottom = Pt::new(1e-9, 1e-9);
        let (pad, report) = converted(&doc);
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: -0.127 }));
        assert!(!of(&report, "pcb.pad_layer_size_dropped").is_empty());
        let items = unheld(&report);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["outcome"], "grown");
        assert!(of(&report, "pcb.pad_mask_bottom_lost").is_empty());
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

    /// A drilled pad of a flipped (bottom-side) component is judged on its
    /// bottom face's copper: 20 x 40 mil on top, 40 x 60 mil below. A -12
    /// mil bottom value would close the top's 20 mil side but leaves the
    /// bottom's 40 mil one open, so both open: grown, not lost.
    #[test]
    fn a_flipped_components_drilled_pad_is_judged_on_its_bottom_copper() {
        let mut doc = board(Layer::BOTTOM, true, 2, 1.0, -12.0);
        doc.board.copper_stack = [Layer::TOP, Layer::BOTTOM]
            .into_iter()
            .map(|l| (l, String::new()))
            .collect();
        let pad = &mut doc.primitives.pads[0];
        pad.size_mid = pad.size_top;
        pad.size_bottom = Pt::new(40.0, 60.0);
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: vec![pad.size_top; 29],
            ..Default::default()
        });
        let (out, report) = converted(&doc);
        assert!(out.layer_sizes.is_some());
        assert!(of(&report, "pcb.pad_mask_bottom_lost").is_empty());
        let items = unheld(&report);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["outcome"], "grown");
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
    /// differs from its top one is reported once, counting the following
    /// pads with bottom copper; an equal bottom value or none says nothing,
    /// and so does a board whose only following pad is on top. Under
    /// narrower rules it is reported too, with why.
    #[test]
    fn a_rule_bottom_value_is_reported_not_applied() {
        use altium_format::Params;
        use altium_format::pcb_rules::{Rule, Rules};
        let rule = |text: String| Rule {
            number: 13,
            params: Params::parse(text.as_bytes()),
        };
        let wide = |more: &str| {
            format!(
                "|RULEKIND=SolderMaskExpansion|ENABLED=TRUE|SCOPE1EXPRESSION=All\
                 |PRIORITY=2|EXPANSION=4mil{more}"
            )
        };
        let with_rules = |layer: Layer, rules: Vec<Rule>| {
            let mut doc = board(layer, false, 1, 0.0, 0.0);
            doc.rules = Rules {
                rules,
                unread: false,
                error: None,
            };
            converted(&doc).1
        };
        let separate = "|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil";
        let report = with_rules(Layer::BOTTOM, vec![rule(wide(separate))]);
        let items = of(&report, "pcb.mask_rule_bottom_unheld");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["count"], 1);
        assert!(items[0].detail.get("why").is_none());
        let top_only = with_rules(Layer::TOP, vec![rule(wide(separate))]);
        assert!(of(&top_only, "pcb.mask_rule_bottom_unheld").is_empty());
        let same = "|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=4mil";
        let report = with_rules(Layer::BOTTOM, vec![rule(wide(same))]);
        assert!(of(&report, "pcb.mask_rule_bottom_unheld").is_empty());
        let off = "|USESEPARATEEXPANSIONS=FALSE|EXPANSIONBOTTOM=2mil";
        let report = with_rules(Layer::BOTTOM, vec![rule(wide(off))]);
        assert!(of(&report, "pcb.mask_rule_bottom_unheld").is_empty());
        // A narrower rule above it: still reported, with why.
        let narrow = rule(
            "|RULEKIND=SolderMaskExpansion|ENABLED=TRUE|SCOPE1EXPRESSION=IsPad\
             |PRIORITY=1|EXPANSION=1mil"
                .to_string(),
        );
        let report = with_rules(Layer::BOTTOM, vec![rule(wide(separate)), narrow]);
        let items = of(&report, "pcb.mask_rule_bottom_unheld");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["why"], "scoped");
    }

    /// A tented bottom opens nothing in the source whatever its value: no
    /// bottom report of this pass; a kept board opening is the tenting
    /// report's.
    #[test]
    fn a_tented_bottom_has_no_bottom_report() {
        let tented = |top: f64, bottom: f64| {
            let mut doc = board(Layer::TOP, true, 2, top, bottom);
            doc.primitives.pads[0].common.tent_bottom = true;
            converted(&doc).1
        };
        fn lost(report: &Report) -> Vec<&str> {
            faces(report, "pcb.pad_tenting_lost")
        }
        let quiet = |report: &Report| {
            of(report, "pcb.pad_mask_bottom_lost").is_empty() && unheld(report).is_empty()
        };
        // The board closes it: nothing.
        let report = tented(-12.0, 3.0);
        assert!(quiet(&report) && lost(&report).is_empty());
        // The board opens it: the tenting report alone.
        for (top, bottom) in [(1.0, 3.0), (1.0, -12.0)] {
            let report = tented(top, bottom);
            assert!(quiet(&report), "{top} / {bottom}");
            assert_eq!(lost(&report), ["bottom"], "{top} / {bottom}");
        }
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
