//! Solder mask and paste expansion on a board: each pad's own values and
//! the board's value rule. A pad's own value is one its mode byte marks as
//! the pad's (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"); the
//! rule is the enabled whole-board design rule of each kind with the
//! highest priority ("Design rules"). The mapping is in
//! `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION};
use signex_types::pcb_pad_mask::{MaskExpansionRule, MaskValue, PadMask};

use crate::report::Report;
use crate::units::mm;

const RULES_UNREAD: &str = "the board's design rules end in a record that does not read; the rules after it are not imported";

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

/// Report, once per board, the pads whose paste or mask mode byte is 0:
/// read as following the rule, which is not proven.
pub(crate) fn report_mode_zero(doc: &PcbDoc, report: &mut Report) {
    let zero = doc
        .primitives
        .pads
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
}

/// The board's value rule, each kind from its whole-board rule, and a
/// report of every rule it cannot carry.
pub(crate) fn mask_rule(doc: &PcbDoc, report: &mut Report) -> MaskExpansionRule {
    if doc.rules.unread {
        report.warn("pcb.rules_unread", RULES_UNREAD);
    }
    let rules = &doc.rules.rules;
    MaskExpansionRule {
        solder: board_rule(rules, SOLDER_MASK_EXPANSION, "solder_mask", report),
        paste: board_rule(rules, PASTE_MASK_EXPANSION, "paste", report),
    }
}

/// The value of the enabled whole-board rule of `kind` with the highest
/// priority, or none. `name` says which in the report.
fn board_rule(rules: &[Rule], kind: &str, name: &'static str, report: &mut Report) -> MaskValue {
    let what = name.replace('_', " ");
    let enabled: Vec<&Rule> = rules
        .iter()
        .filter(|r| r.is_kind(kind) && r.enabled())
        .collect();
    let scoped = enabled.iter().filter(|r| !r.is_board_wide()).count();
    if scoped > 0 {
        report.warn_detail(
            "pcb.mask_rule_scoped",
            format!(
                "{scoped} {what} expansion rule(s) for only part of the board not imported; the objects they cover take the board-wide rule"
            ),
            serde_json::json!({ "rule": name, "count": scoped }),
        );
    }
    let Some(rule) = enabled
        .iter()
        .filter(|r| r.is_board_wide())
        .min_by_key(|r| r.priority())
    else {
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
            rules: Rules { rules, unread },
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
            rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=2|EXPANSION=4mil"
            )),
            rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=2mil"
            )),
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=3|EXPANSION=0mil|ISTENTINGTOP=TRUE",
            ),
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=4|EXPANSION=1mil",
            ),
            // A disabled rule applies to nothing: no loss.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsPad|SCOPE2EXPRESSION=All\
                 |ENABLED=FALSE|PRIORITY=5|EXPANSION=9mil",
            ),
        ];
        let doc = board(rules, false);
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report);
        assert_eq!(got.solder, MaskValue::Length { mm: 0.0508 });
        assert_eq!(got.paste, MaskValue::ZERO);
        let item = &report.items()[0];
        assert_eq!(item.code, "pcb.mask_rule_scoped");
        assert_eq!(item.detail["count"], 2);
        assert_eq!(item.detail["rule"], "solder_mask");
        assert_eq!(codes(&report), ["pcb.mask_rule_scoped"]);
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
        report_mode_zero(&doc, &mut report);
        assert_eq!(codes(&report), ["pcb.pad_mode_zero"]);
        assert_eq!(report.items()[0].detail["pads"], 2);
    }
}
