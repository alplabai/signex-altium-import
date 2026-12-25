//! Solder mask and paste expansion on a board: each pad's own values and
//! the board's value rule. A pad's own value is one its mode byte marks as
//! the pad's (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"); the
//! rule is the enabled whole-board design rule of each kind with the
//! highest priority ("Design rules"). The mapping is in
//! `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION};
use altium_format::sch::Pt;
use signex_types::pcb::Pad;
use signex_types::pcb_layer::CopperLayer;
use signex_types::pcb_pad_mask::{MaskExpansionRule, MaskValue, PadMask};

use crate::pad_openings::{BOARD_CODES, decide, report_removed};
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

const RULES_UNREAD: &str = "the board's design rules do not read whole (the stream does not read, or ends in a record that does not); the rules not read are not imported";

/// A pad's own expansions. A value of its own becomes a length in mm; a
/// pad that follows the rule (or whose mode is not proven) sets none, so
/// the board's rule applies.
pub(crate) fn pad_mask(pad: &apcb::Pad) -> PadMask {
    let own = |mils: Option<f64>| {
        mils.map(|e| MaskValue::Length { mm: mm(e) })
            .filter(|v| v.is_valid())
    };
    PadMask {
        solder: own(pad.mask_expansion),
        paste: own(pad.paste_expansion),
    }
}

/// Report the pads' mode bytes whose reading is not proven, each read as
/// following the board's rule: once per board the pads with a paste or
/// mask mode byte of 0, and pad by pad a byte above 2, which no file read
/// so far shows.
pub(crate) fn report_modes(doc: &PcbDoc, report: &mut Report) {
    let pads = &doc.primitives.pads;
    let zero = pads
        .iter()
        .filter(|p| p.paste_mode == Some(0) || p.mask_mode == Some(0))
        .count();
    if zero > 0 {
        report.warn_detail(
            "pcb.pad_mode_zero",
            format!(
                "{zero} pad(s) have a paste or mask mode byte of 0, read as following the board's rule; what 0 means is not proven"
            ),
            serde_json::json!({ "pads": zero }),
        );
    }
    for p in pads {
        for (mode, what) in [(p.paste_mode, "paste"), (p.mask_mode, "mask")] {
            if let Some(m) = mode.filter(|m| *m > 2) {
                report.warn_detail(
                    "pcb.pad_mode_unknown",
                    format!(
                        "pad {} has {what} mode byte {m}, which no file read so far shows; read as following the board's rule",
                        p.name
                    ),
                    serde_json::json!({ "pad": p.name, "mode": what, "byte": m }),
                );
            }
        }
    }
}

/// Report each face of drilled pad `src` on which its own expansion takes
/// the solder mask opening of `out`, the pad it became, away. The pad
/// lists no mask layer: fabrication opens mask on both faces, each grown
/// by the value on that face's copper ([`Pad::size_on`]).
pub(crate) fn report_drilled_mask(src: &apcb::Pad, out: &Pad, report: &mut Report) {
    for (face, layer) in [("top", CopperLayer::Top), ("bottom", CopperLayer::Bottom)] {
        let copper = out.size_on(layer);
        let open = decide(
            src,
            Pt::new(copper.x / MM_PER_MIL, copper.y / MM_PER_MIL),
            false,
        );
        report_removed(src, open, false, Some(face), &BOARD_CODES, report);
        if !open.mask {
            report_netlist_open(src, face, report);
        }
    }
}

/// Report a pad that lists no solder mask layer on `face` and opens no
/// mask there: the mask Gerber covers it, but the IPC-356 netlist still
/// marks it open (signex #4298).
pub(crate) fn report_netlist_open(p: &apcb::Pad, face: &str, report: &mut Report) {
    report.warn_detail(
        "pcb.pad_netlist_mask_open",
        format!(
            "pad {}: the solder mask Gerber covers it on the {face} face, but the IPC-356 netlist still marks it open there (signex #4298)",
            p.name
        ),
        serde_json::json!({ "pad": p.name, "face": face }),
    );
}

/// The board's value rule, each kind from its whole-board rule, and a
/// report of every rule it cannot carry.
pub(crate) fn mask_rule(doc: &PcbDoc, report: &mut Report) -> MaskExpansionRule {
    if doc.rules.unread {
        report.warn_detail(
            "pcb.rules_unread",
            RULES_UNREAD,
            serde_json::json!({ "error": doc.rules.error }),
        );
    }
    let rules = &doc.rules.rules;
    MaskExpansionRule {
        solder: board_rule(rules, SOLDER_MASK_EXPANSION, "solder_mask", report),
        paste: board_rule(rules, PASTE_MASK_EXPANSION, "paste", report),
    }
}

/// The value of the enabled whole-board rule of `kind` with the highest
/// priority, or none. `name` says which in the report. A narrower rule
/// below that one in priority never applies (the board-wide rule covers
/// every object first), so only those above it are reported.
fn board_rule(rules: &[Rule], kind: &str, name: &'static str, report: &mut Report) -> MaskValue {
    let what = name.replace('_', " ");
    let of_kind: Vec<&Rule> = rules.iter().filter(|r| r.is_kind(kind)).collect();
    let enabled: Vec<&Rule> = of_kind.iter().copied().filter(|r| r.enabled()).collect();
    let winner = enabled
        .iter()
        .filter(|r| r.is_board_wide())
        .min_by_key(|r| r.priority());
    let scoped = enabled
        .iter()
        .filter(|r| !r.is_board_wide() && winner.is_none_or(|w| r.priority() < w.priority()))
        .count();
    if scoped > 0 {
        report.warn_detail(
            "pcb.mask_rule_scoped",
            format!(
                "{scoped} {what} expansion rule(s) for only part of the board not imported; the objects they cover take the board's value"
            ),
            serde_json::json!({ "rule": name, "count": scoped }),
        );
    }
    let Some(rule) = winner else {
        if !of_kind.is_empty() {
            report.warn_detail(
                "pcb.mask_rule_none",
                format!(
                    "the board has {what} expansion rules but no enabled board-wide one; 0 is used"
                ),
                serde_json::json!({ "rule": name }),
            );
        }
        return MaskValue::ZERO;
    };
    if rule.tents() {
        report.warn_detail(
            "pcb.mask_rule_tenting",
            format!(
                "the board-wide {what} rule tents (covers with mask) the objects it applies to; tenting is not imported, so they keep their openings"
            ),
            serde_json::json!({ "rule": name }),
        );
    }
    let value = rule
        .expansion_mils()
        .map(|e| MaskValue::Length { mm: mm(e) })
        .filter(|v| v.is_valid());
    value.unwrap_or_else(|| {
        report.warn_detail(
            "pcb.mask_rule_unread",
            format!(
                "the board-wide {what} expansion rule has no value that reads; the board's rule is no expansion"
            ),
            serde_json::json!({ "rule": name, "expansion": rule.params.str("EXPANSION") }),
        );
        MaskValue::ZERO
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::Params;
    use altium_format::pcb_rules::Rules;

    fn rule(text: &str) -> Rule {
        Rule {
            number: 0,
            params: Params::parse(text.as_bytes()),
        }
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    fn board(rules: Vec<Rule>, unread: bool) -> PcbDoc {
        PcbDoc {
            rules: Rules {
                rules,
                unread,
                error: None,
            },
            ..Default::default()
        }
    }

    const WIDE: &str = "|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|ENABLED=TRUE";

    #[test]
    fn the_whole_board_rules_become_the_value_rule() {
        let doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=4mil|ISTENTINGTOP=FALSE"
                )),
                rule(&format!(
                    "|RULEKIND=PasteMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=-2mil"
                )),
            ],
            false,
        );
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report);
        assert_eq!(got.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(got.paste, MaskValue::Length { mm: -0.0508 });
        assert!(report.is_empty(), "{:?}", codes(&report));
    }

    #[test]
    fn a_narrower_rule_is_reported_and_the_highest_whole_board_one_wins() {
        let rules = vec![
            // First in the stream but lower in priority: taking the first
            // board-wide rule would give 2 mil.
            rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=3|EXPANSION=2mil"
            )),
            rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=2|EXPANSION=4mil"
            )),
            // Above the winner: it would apply to vias, so it is a loss.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=1|EXPANSION=0mil|ISTENTINGTOP=TRUE",
            ),
            // Below the winner: the board-wide rule covers its objects first.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=4|EXPANSION=1mil",
            ),
            // A disabled rule applies to nothing: no loss.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsPad|SCOPE2EXPRESSION=All\
                 |ENABLED=FALSE|PRIORITY=0|EXPANSION=9mil",
            ),
        ];
        let doc = board(rules, false);
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report);
        assert_eq!(got.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(got.paste, MaskValue::ZERO);
        let item = &report.items()[0];
        assert_eq!(item.code, "pcb.mask_rule_scoped");
        assert_eq!(item.detail["count"], 1);
        assert_eq!(item.detail["rule"], "solder_mask");
        assert_eq!(codes(&report), ["pcb.mask_rule_scoped"]);
    }

    #[test]
    fn rules_of_a_kind_with_no_enabled_board_wide_one_are_reported_as_none() {
        let rules = vec![
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=2|EXPANSION=1mil",
            ),
            rule(
                "|RULEKIND=PasteMaskExpansion|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All\
                 |ENABLED=FALSE|PRIORITY=1|EXPANSION=-2mil",
            ),
        ];
        let doc = board(rules, false);
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report);
        assert_eq!(got.solder, MaskValue::ZERO);
        assert_eq!(got.paste, MaskValue::ZERO);
        assert_eq!(
            codes(&report),
            [
                "pcb.mask_rule_scoped",
                "pcb.mask_rule_none",
                "pcb.mask_rule_none"
            ]
        );
        let items = report.items();
        assert_eq!(items[0].detail["count"], 1);
        assert_eq!(items[1].detail["rule"], "solder_mask");
        assert_eq!(items[2].detail["rule"], "paste");
        assert!(
            items[1..]
                .iter()
                .all(|i| !i.message.contains("board-wide rule")),
            "{items:?}"
        );
        // No rule of a kind at all says nothing.
        let mut quiet = Report::default();
        mask_rule(&board(Vec::new(), false), &mut quiet);
        assert!(quiet.is_empty(), "{:?}", codes(&quiet));
    }

    #[test]
    fn a_tenting_or_unreadable_rule_is_reported() {
        let doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=4mil|ISTENTINGBOTTOM=TRUE"
                )),
                rule(&format!(
                    "|RULEKIND=PasteMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=wide"
                )),
            ],
            true,
        );
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report);
        assert_eq!(got.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(got.paste, MaskValue::ZERO);
        assert_eq!(
            codes(&report),
            [
                "pcb.rules_unread",
                "pcb.mask_rule_tenting",
                "pcb.mask_rule_unread"
            ]
        );
    }

    #[test]
    fn only_a_value_of_the_pad_own_is_carried() {
        let pad = apcb::Pad {
            mask_expansion: Some(2.0),
            paste_expansion: None,
            ..Default::default()
        };
        assert_eq!(
            pad_mask(&pad),
            PadMask {
                solder: Some(MaskValue::Length { mm: 0.0508 }),
                paste: None,
            }
        );
        assert!(pad_mask(&apcb::Pad::default()).is_rule());
    }

    #[test]
    fn pads_with_mode_zero_are_counted_once() {
        let mut doc = PcbDoc::default();
        for (paste, mask) in [(Some(0), Some(1)), (Some(1), Some(0)), (Some(2), Some(1))] {
            doc.primitives.pads.push(apcb::Pad {
                paste_mode: paste,
                mask_mode: mask,
                ..Default::default()
            });
        }
        let mut report = Report::default();
        report_modes(&doc, &mut report);
        assert_eq!(codes(&report), ["pcb.pad_mode_zero"]);
        assert_eq!(report.items()[0].detail["pads"], 2);
    }

    #[test]
    fn a_mode_byte_above_2_is_reported_pad_by_pad() {
        let doc = PcbDoc {
            primitives: apcb::Primitives {
                pads: vec![
                    apcb::Pad {
                        name: "3".into(),
                        paste_mode: Some(1),
                        mask_mode: Some(7),
                        mask_expansion: None,
                        ..Default::default()
                    },
                    apcb::Pad {
                        name: "4".into(),
                        paste_mode: Some(3),
                        mask_mode: Some(2),
                        mask_expansion: Some(1.0),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut report = Report::default();
        report_modes(&doc, &mut report);
        assert_eq!(
            codes(&report),
            ["pcb.pad_mode_unknown", "pcb.pad_mode_unknown"]
        );
        let items = report.items();
        assert_eq!(items[0].detail["pad"], "3");
        assert_eq!(items[0].detail["mode"], "mask");
        assert_eq!(items[0].detail["byte"], 7);
        assert_eq!(items[1].detail["pad"], "4");
        assert_eq!(items[1].detail["mode"], "paste");
        assert!(
            items[0].message.contains("which no file read so far shows"),
            "{}",
            items[0].message
        );
        // Such a pad sets no value of its own: it follows the board's rule.
        assert_eq!(pad_mask(&doc.primitives.pads[0]).solder, None);
    }
}
