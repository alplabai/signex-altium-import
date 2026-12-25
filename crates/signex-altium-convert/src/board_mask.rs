//! Solder mask and paste expansion on a board: each pad's own values and
//! the board's value rule. A pad's own value is one its mode byte marks as
//! the pad's (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"); the
//! rule is the enabled whole-board design rule of each kind with the
//! highest priority ("Design rules"). The mapping is in
//! `docs/CONVERSION.md`, "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION};
use altium_format::sch::Pt;
use signex_types::pcb::Pad;
use signex_types::pcb_layer::CopperLayer;
use signex_types::pcb_pad_mask::{MaskExpansionRule, MaskKind, MaskValue, PadMask};

use crate::pad_openings::{BOARD_CODES, decide, report_removed};
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

const RULES_UNREAD: &str = "the board's design rules do not read whole (the stream does not read, or ends in a record that does not); the rules not read are not imported";

/// A pad's own expansions. A value of its own becomes a length in mm; a
/// pad that follows the rule (or whose mode is not proven) sets none, so
/// the board's rule applies.
pub(crate) fn pad_mask(pad: &apcb::Pad) -> PadMask {
    PadMask {
        solder: pad.mask_expansion.and_then(length),
        paste: pad.paste_expansion.and_then(length),
    }
}

/// An expansion in mils as a value that can be stored, or none.
fn length(mils: f64) -> Option<MaskValue> {
    Some(MaskValue::Length { mm: mm(mils) }).filter(|v| v.is_valid())
}

/// Report pad by pad a paste or mask mode byte above 2, which no file read
/// so far shows; it is read as following the board's rule. A byte of 0
/// (not yet computed) follows the rule as 1 does and says nothing.
pub(crate) fn report_modes(doc: &PcbDoc, report: &mut Report) {
    for p in &doc.primitives.pads {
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

/// The board's rules of one kind as the conversion reads them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct KindRule {
    /// The board's value: its whole-board rule's.
    pub(crate) value: MaskValue,
    /// Narrower rules, which are not evaluated, cover some objects.
    pub(crate) scoped: bool,
}

/// The board's solder mask and paste rules.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BoardRules {
    pub(crate) solder: KindRule,
    pub(crate) paste: KindRule,
}

impl BoardRules {
    /// The board's value rule.
    pub(crate) fn value(&self) -> MaskExpansionRule {
        MaskExpansionRule {
            solder: self.solder.value,
            paste: self.paste.value,
        }
    }
}

/// The board's rules, each kind from its whole-board rule, and a report of
/// every rule it cannot carry.
pub(crate) fn mask_rule(doc: &PcbDoc, report: &mut Report) -> BoardRules {
    if doc.rules.unread {
        report.warn_detail(
            "pcb.rules_unread",
            RULES_UNREAD,
            serde_json::json!({ "error": doc.rules.error }),
        );
    }
    let rules = &doc.rules.rules;
    BoardRules {
        solder: board_rule(
            rules,
            SOLDER_MASK_EXPANSION,
            kind_name(MaskKind::Solder),
            report,
        ),
        paste: board_rule(
            rules,
            PASTE_MASK_EXPANSION,
            kind_name(MaskKind::Paste),
            report,
        ),
    }
}

/// The name of a kind in the report details.
fn kind_name(kind: MaskKind) -> &'static str {
    match kind {
        MaskKind::Solder => "solder_mask",
        MaskKind::Paste => "paste",
    }
}

/// The value of the enabled whole-board rule of `kind` with the highest
/// priority, or none, and whether narrower rules apply. `name` says which
/// in the report. A narrower rule below that one in priority never applies
/// (the board-wide rule covers every object first), so only those above it
/// are reported.
fn board_rule(rules: &[Rule], kind: &str, name: &'static str, report: &mut Report) -> KindRule {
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
                "{scoped} {what} expansion rule(s) for only part of the board not imported; pads that saved the value the rules gave them take that saved value (pcb.rule_cache_used), other objects take the board's value"
            ),
            serde_json::json!({ "rule": name, "count": scoped }),
        );
    }
    KindRule {
        value: board_value(winner.copied(), !of_kind.is_empty(), name, report),
        scoped: scoped > 0,
    }
}

/// The value of the board-wide rule `winner`, or none; `has_kind` says the
/// board has rules of its kind, so none is reported.
fn board_value(
    winner: Option<&Rule>,
    has_kind: bool,
    name: &'static str,
    report: &mut Report,
) -> MaskValue {
    let what = name.replace('_', " ");
    let Some(rule) = winner else {
        if has_kind {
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
    let value = rule.expansion_mils().and_then(length);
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

/// How far a pad's saved value may sit from the board's and still be the
/// same: two rounding steps of [`mm`], as a value set in mm is saved in
/// whole 1/10000 mil.
const SAME_MM: f64 = 2e-5;

/// How many pad names a `pcb.rule_cache_differs` detail lists.
const FIRST_PADS: usize = 5;

/// The pads as the board converts them, with the rule cache applied
/// (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"). Where narrower
/// rules of a kind cover some objects, a pad whose mode byte is 1 takes the
/// value the rules gave it at the last save as its own, reported once per
/// kind. Elsewhere the board's value stands, and pads whose saved value
/// differs from it are reported once per kind.
pub(crate) fn with_rule_cache<'a>(
    doc: &'a PcbDoc,
    rules: &BoardRules,
    report: &mut Report,
) -> Cow<'a, PcbDoc> {
    let mut out = Cow::Borrowed(doc);
    for (kind, rule) in [
        (MaskKind::Solder, rules.solder),
        (MaskKind::Paste, rules.paste),
    ] {
        if rule.scoped {
            take_rule_cache(&mut out, kind, report);
        } else {
            report_cache_differs(&doc.primitives.pads, kind, rule.value, report);
        }
    }
    out
}

/// Give each pad that saved a value of `kind` from the board's rules that
/// value as its own, and report how many did.
fn take_rule_cache(doc: &mut Cow<'_, PcbDoc>, kind: MaskKind, report: &mut Report) {
    let cached: Vec<usize> = (0..doc.primitives.pads.len())
        .filter(|&i| rule_cache(&doc.primitives.pads[i], kind).is_some())
        .collect();
    if cached.is_empty() {
        return;
    }
    let pads = &mut doc.to_mut().primitives.pads;
    for &i in &cached {
        let saved = rule_cache(&pads[i], kind);
        *own_expansion(&mut pads[i], kind) = saved;
    }
    let name = kind_name(kind);
    let what = name.replace('_', " ");
    report.warn_detail(
        "pcb.rule_cache_used",
        format!(
            "{} pad(s) take the {what} expansion they saved from the board's rules as their own, as the narrower {what} rules are not imported",
            cached.len()
        ),
        serde_json::json!({ "rule": name, "pads": cached.len() }),
    );
}

/// Report once the pads whose saved value of `kind` differs from the
/// board's `value`, which they keep.
fn report_cache_differs(pads: &[apcb::Pad], kind: MaskKind, value: MaskValue, report: &mut Report) {
    let differ: Vec<&str> = pads
        .iter()
        .filter(|p| {
            rule_cache(p, kind)
                .and_then(length)
                .is_some_and(|v| !same(v, value))
        })
        .map(|p| p.name.as_str())
        .collect();
    if differ.is_empty() {
        return;
    }
    let name = kind_name(kind);
    let what = name.replace('_', " ");
    let first = &differ[..differ.len().min(FIRST_PADS)];
    report.warn_detail(
        "pcb.rule_cache_differs",
        format!(
            "{} pad(s) saved a {what} expansion from the board's rules that differs from the board's value (first: {}); the board's value is used",
            differ.len(),
            first.join(", ")
        ),
        serde_json::json!({ "rule": name, "pads": differ.len(), "first": first }),
    );
}

/// The value in mils pad `p` saved from the board's rules for `kind`
/// (mode byte 1), when it reads as a value that can be stored.
fn rule_cache(p: &apcb::Pad, kind: MaskKind) -> Option<f64> {
    let saved = match kind {
        MaskKind::Solder => p.mask_rule_cache,
        MaskKind::Paste => p.paste_rule_cache,
    };
    saved.filter(|e| length(*e).is_some())
}

/// Pad `p`'s own expansion of `kind`, in mils.
fn own_expansion(p: &mut apcb::Pad, kind: MaskKind) -> &mut Option<f64> {
    match kind {
        MaskKind::Solder => &mut p.mask_expansion,
        MaskKind::Paste => &mut p.paste_expansion,
    }
}

/// Whether two values are the same to the file's resolution.
fn same(a: MaskValue, b: MaskValue) -> bool {
    match (a, b) {
        (MaskValue::Length { mm: a }, MaskValue::Length { mm: b }) => (a - b).abs() <= SAME_MM,
        _ => a == b,
    }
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
        let got = mask_rule(&doc, &mut report).value();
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
        let got = mask_rule(&doc, &mut report).value();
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
        let got = mask_rule(&doc, &mut report).value();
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
        let got = mask_rule(&doc, &mut report).value();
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

    /// Mode byte 0 is "not yet computed": the pad follows the rule, as with
    /// 1, and nothing is reported.
    #[test]
    fn pads_with_mode_zero_follow_the_rule_unreported() {
        let mut doc = PcbDoc::default();
        for (paste, mask) in [(Some(0), Some(1)), (Some(1), Some(0)), (Some(0), Some(0))] {
            doc.primitives.pads.push(apcb::Pad {
                paste_mode: paste,
                mask_mode: mask,
                ..Default::default()
            });
        }
        let mut report = Report::default();
        report_modes(&doc, &mut report);
        assert!(report.is_empty(), "{:?}", codes(&report));
        assert!(doc.primitives.pads.iter().all(|p| pad_mask(p).is_rule()));
    }

    fn cached_pad(name: &str, mask_mode: u8, mask_cache: Option<f64>) -> apcb::Pad {
        apcb::Pad {
            name: name.into(),
            mask_mode: Some(mask_mode),
            paste_mode: Some(0),
            mask_rule_cache: mask_cache,
            ..Default::default()
        }
    }

    /// Narrower mask rules cover some pads: the pads that saved the rules'
    /// value (mode 1) take it as their own; the others take the board's
    /// value. Reported once, with the count.
    #[test]
    fn on_a_scoped_board_saved_pads_take_their_cached_value() {
        let mut doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=2|EXPANSION=4mil"
                )),
                rule(
                    "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=InNet('GND')\
                     |SCOPE2EXPRESSION=All|ENABLED=TRUE|PRIORITY=1|EXPANSION=1mil",
                ),
            ],
            false,
        );
        doc.primitives.pads = vec![
            cached_pad("1", 1, Some(1.0)),
            cached_pad("2", 1, Some(1.0)),
            cached_pad("3", 0, None),
            cached_pad("4", 1, Some(4.0)),
        ];
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert!(rules.solder.scoped && !rules.paste.scoped);
        let out = with_rule_cache(&doc, &rules, &mut report);
        let own: Vec<Option<MaskValue>> = out
            .primitives
            .pads
            .iter()
            .map(|p| pad_mask(p).solder)
            .collect();
        let one = Some(MaskValue::Length { mm: 0.0254 });
        let four = Some(MaskValue::Length { mm: 0.1016 });
        assert_eq!(own, [one, one, None, four]);
        assert!(
            out.primitives
                .pads
                .iter()
                .all(|p| pad_mask(p).paste.is_none())
        );
        assert_eq!(rules.value().solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(
            codes(&report),
            ["pcb.mask_rule_scoped", "pcb.rule_cache_used"]
        );
        let used = &report.items()[1];
        assert_eq!(used.detail["rule"], "solder_mask");
        assert_eq!(used.detail["pads"], 3);
        assert!(
            report.items()[0].message.contains("saved value"),
            "{}",
            report.items()[0].message
        );
    }

    /// With no narrower rule, a saved value that differs from the board's
    /// is reported once, with the count and the first pads; the board's
    /// value stands. A saved value equal to it to the file's resolution,
    /// and a pad in mode 0, say nothing.
    #[test]
    fn a_differing_cache_keeps_the_board_value_and_is_reported() {
        let mut doc = board(
            vec![rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=0.1mm"
            ))],
            false,
        );
        let mut pads: Vec<apcb::Pad> = (1..=7)
            .map(|n| cached_pad(&n.to_string(), 1, Some(2.0)))
            .collect();
        // 0.1 mm saved in whole 1/10000 mil.
        pads.push(cached_pad("same", 1, Some(3.937)));
        pads.push(cached_pad("zero", 0, None));
        doc.primitives.pads = pads;
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        let out = with_rule_cache(&doc, &rules, &mut report);
        assert!(matches!(out, Cow::Borrowed(_)));
        assert!(out.primitives.pads.iter().all(|p| pad_mask(p).is_rule()));
        assert_eq!(codes(&report), ["pcb.rule_cache_differs"]);
        let item = &report.items()[0];
        assert_eq!(item.detail["rule"], "solder_mask");
        assert_eq!(item.detail["pads"], 7);
        assert_eq!(
            item.detail["first"],
            serde_json::json!(["1", "2", "3", "4", "5"])
        );
        assert!(
            item.message.contains("first: 1, 2, 3, 4, 5"),
            "{}",
            item.message
        );
    }

    /// A mask rule's second scope does not narrow it: SCOPE1 `All` is
    /// board-wide, nothing is scoped.
    #[test]
    fn a_rule_with_scope1_all_and_a_narrow_scope2_is_board_wide() {
        let doc = board(
            vec![rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=IsPad\
                 |ENABLED=TRUE|PRIORITY=1|EXPANSION=4mil",
            )],
            false,
        );
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert_eq!(rules.solder.value, MaskValue::Length { mm: 0.1016 });
        assert!(!rules.solder.scoped);
        assert!(report.is_empty(), "{:?}", codes(&report));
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
