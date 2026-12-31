//! A board's narrower solder mask and paste rules, applied pad by pad
//! (#50): each pad that follows the rules takes the value, tenting and
//! paste sizing of the rule that covers it (`rule_scope`). A pad whose
//! rule is not known (a rule before the match was skipped) keeps the
//! value it saved from the rules, as before. Mapping:
//! `docs/CONVERSION.md`, "Solder mask and paste expansion rules".

use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION};
use signex_types::pcb_pad_mask::{MaskKind, MaskValue};

use crate::board_mask::{
    CachedPads, follows_rule, kind_name, length, own_expansion, report_cache_differs, same,
    take_rule_cache,
};
use crate::board_paste::{NO_PASTE_MILS, PasteSizing, closes, is_no_paste};
use crate::report::Report;
use crate::rule_scope::{Choice, PadFacts, RuleChoice};

/// The value in mils that applies where no rule of `kind` matches: solder
/// mask 4 mil; paste 0 (not confirmed, `docs/FORMAT_NOTES.md`). Vias
/// take the solder mask one too (#169).
pub(crate) fn default_mils(kind: MaskKind) -> f64 {
    match kind {
        MaskKind::Solder => 4.0,
        MaskKind::Paste => 0.0,
    }
}

/// Which rule of `kind` covers each pad of `doc` that follows the rules
/// (a drilled pad has no paste); each skipped rule reported once.
fn choose(
    doc: &PcbDoc,
    kind: MaskKind,
    facts: &[PadFacts],
    report: &mut Report,
) -> Vec<Option<Choice>> {
    let rule_kind = match kind {
        MaskKind::Solder => SOLDER_MASK_EXPANSION,
        MaskKind::Paste => PASTE_MASK_EXPANSION,
    };
    let mut rules = RuleChoice::new(&doc.rules.rules, rule_kind, kind_name(kind));
    let chosen = (doc.primitives.pads.iter().zip(facts))
        .map(|(p, f)| {
            let paste_on_hole = matches!(kind, MaskKind::Paste) && p.hole > 0.0;
            (follows_rule(p, kind) && !paste_on_hole).then(|| rules.choose(f))
        })
        .collect();
    rules.report_skips(report);
    chosen
}

/// The value in mils choice `c` gives a pad for `kind`; `None` when the
/// rule is not known, or the chosen rule's value does not read. A paste
/// rule that sizes otherwise than by its expansion has its expansion, or
/// 0 without one; its sizing is applied apart ([`take_paste_sizing`]).
fn value_mils(rules: &[Rule], c: Choice, kind: MaskKind) -> Option<f64> {
    let rule = match c {
        Choice::Undecided => return None,
        Choice::Default => return Some(default_mils(kind)),
        Choice::Rule(r) => &rules[r],
    };
    match kind {
        MaskKind::Paste if PasteSizing::of(rule) != PasteSizing::Expansion => {
            let value = rule.expansion_mils().filter(|v| !is_no_paste(*v));
            Some(value.unwrap_or(0.0))
        }
        _ => rule.expansion_mils(),
    }
}

/// Give each pad that follows the rules of `kind` on a board with
/// narrower rules the value of the rule that covers it, as its own where
/// it differs from the board's `board` value; a pad whose rule is not
/// known takes its saved value (`board_mask::take_rule_cache`). Reported
/// once per kind: the pads that took a value, those whose rule is not
/// known (`pcb.mask_rule_scoped`), and those whose saved value differs
/// from their rule's.
pub(crate) fn take_scoped(
    out: &mut CachedPads<'_>,
    kind: MaskKind,
    board: MaskValue,
    facts: &[PadFacts],
    report: &mut Report,
) {
    let chosen = choose(&out.doc, kind, facts, report);
    let rules = &out.doc.rules.rules;
    // Per pad that follows the rules: its rule's value, `None` when the
    // rule is not known or its value does not read.
    let values: Vec<Option<Option<f64>>> = (chosen.iter())
        .map(|c| c.map(|c| value_mils(rules, c, kind).filter(|v| length(*v).is_some())))
        .collect();
    let undecided: Vec<bool> = values.iter().map(|v| matches!(v, Some(None))).collect();
    let mut taken = Vec::new();
    for (i, value) in values.iter().enumerate() {
        let Some(Some(v)) = *value else { continue };
        let Some(lv) = length(v) else { continue };
        if !same(lv, board) {
            taken.push((i, v));
        }
    }
    // A saved value set against the rule's own, where the rule sizes by
    // its expansion (a no-paste or percent rule gives no such value).
    let sized = |i: usize| match chosen[i] {
        Some(Choice::Rule(r)) if matches!(kind, MaskKind::Paste) => {
            PasteSizing::of(&out.doc.rules.rules[r]) != PasteSizing::Expansion
        }
        _ => false,
    };
    let expected = |i: usize| match values[i] {
        Some(Some(v)) if !sized(i) => length(v),
        _ => None,
    };
    report_cache_differs(&out.doc.primitives.pads, kind, &expected, true, report);
    if !taken.is_empty() {
        let count = out.doc.primitives.pads.len();
        out.resize(count);
        for &(i, v) in &taken {
            *own_expansion(&mut out.doc.to_mut().primitives.pads[i], kind) = Some(v);
            // A value the rules give it, as a saved one is.
            out.mark_from_rules(i, kind);
        }
    }
    let unknown = undecided.iter().filter(|u| **u).count();
    report_scoped(kind, taken.len(), unknown, report);
    take_rule_cache(out, kind, board, "scoped", &|i| undecided[i], report);
    out.chosen[usize::from(matches!(kind, MaskKind::Paste))] = chosen;
}

fn report_scoped(kind: MaskKind, taken: usize, unknown: usize, report: &mut Report) {
    let name = kind_name(kind);
    let what = name.replace('_', " ");
    if taken > 0 {
        report.warn_detail(
            "pcb.rule_scope_chosen",
            format!(
                "{taken} pad(s) take, as their own, the {what} expansion of the narrower rule that covers them (or the default where none does)"
            ),
            serde_json::json!({ "rule": name, "pads": taken }),
        );
    }
    if unknown > 0 {
        report.warn_detail(
            "pcb.mask_rule_scoped",
            format!(
                "{unknown} pad(s) follow the board's {what} rules, but the value of the rule that covers them is not known (a rule tried before is skipped, pcb.rule_scope_skipped, or the covering rule's EXPANSION does not read); they take their saved value (pcb.rule_cache_used), else the board's"
            ),
            serde_json::json!({ "rule": name, "pads": unknown }),
        );
    }
}

/// The tenting of the solder mask rule that covers pad `i`: none for the
/// default or a pad whose rule is not known (it keeps its own bits).
pub(crate) fn chosen_tenting(out: &CachedPads<'_>, i: usize) -> [Option<bool>; 2] {
    match out.chosen[0].get(i).copied().flatten() {
        Some(Choice::Rule(r)) => out.doc.rules.rules[r].tenting(),
        _ => [None, None],
    }
}

/// The narrower rules of `kind` (solder mask 0, paste 1) that cover a pad,
/// each once with the pads it covers; a board-wide rule is left out (its
/// fields are reported as the board's, `board_mask::mask_rule`).
fn chosen_rules(out: &CachedPads<'_>, kind: usize) -> Vec<(usize, Vec<usize>)> {
    let mut by_rule: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, c) in out.chosen[kind].iter().enumerate() {
        let Some(Choice::Rule(r)) = *c else { continue };
        if out.doc.rules.rules[r].is_board_wide() {
            continue;
        }
        match by_rule.iter_mut().find(|(k, _)| *k == r) {
            Some((_, pads)) => pads.push(i),
            None => by_rule.push((r, vec![i])),
        }
    }
    by_rule
}

/// Report, once per narrower rule that covers a pad, what of it the pads
/// cannot take: a solder mask rule's tenting field that does not read
/// (they keep their own bits on those faces) or separate bottom value
/// (not applied, as the board-wide rule's is not); a paste rule's
/// `USEPASTE` or `PERCENT` that does not read (read as not set).
pub(crate) fn report_chosen_fields(out: &CachedPads<'_>, report: &mut Report) {
    let rules = &out.doc.rules.rules;
    let pads = &out.doc.primitives.pads;
    for (r, covered) in chosen_rules(out, 0) {
        let rule = &rules[r];
        let name = rule.params.string("NAME");
        let unread = rule.tenting_unread();
        if !unread.is_empty() {
            report.warn_detail(
                "pcb.mask_rule_tenting_unread",
                format!(
                    "the solder mask rule {name:?} covers pads, but its tenting field {} does not read as true or false; those pads keep their own tenting on the faces it would set",
                    unread.join(", ")
                ),
                serde_json::json!({ "rule": "solder_mask", "scoped_rule": name, "fields": unread }),
            );
        }
        let bottom = rule.bottom_expansion_mils();
        let with_bottom = |i: &usize| {
            let p = &pads[*i];
            p.hole > 0.0 || p.common.layer == Layer::BOTTOM
        };
        let count = covered.iter().filter(|i| with_bottom(i)).count();
        if bottom.is_some() && bottom != rule.expansion_mils() && count > 0 {
            report.warn_detail(
                "pcb.mask_rule_bottom_unheld",
                format!(
                    "the solder mask rule {name:?} keeps a separate bottom value; it is not applied, so the {count} pad(s) with bottom copper it covers do not take it there"
                ),
                serde_json::json!({ "count": count, "scoped_rule": name }),
            );
        }
    }
    for (r, _) in chosen_rules(out, 1) {
        let unread = rules[r].paste_unread();
        if unread.is_empty() {
            continue;
        }
        let name = rules[r].params.string("NAME");
        report.warn_detail(
            "pcb.paste_rule_field_unread",
            format!(
                "the paste rule {name:?} covers pads, but its field {} does not read; it is read as not set (paste used, sized by the expansion)",
                unread.join(", ")
            ),
            serde_json::json!({ "rule": "paste", "scoped_rule": name, "fields": unread }),
        );
    }
}

/// Whether pad `i` follows the solder mask rules and its rule is not known.
pub(crate) fn tenting_unknown(out: &CachedPads<'_>, i: usize) -> bool {
    out.chosen[0].get(i).copied().flatten() == Some(Choice::Undecided)
}

/// The paste sizing of the rule that covers each pad on a board with
/// narrower paste rules: a no-paste rule (or a percent that shrinks the
/// pad away) closes the pad now; a percent rule sizes it once its shape is
/// final (`board_paste::apply_paste_percent`). A pad whose rule is not
/// known, or that takes the default, is sized by its expansion. Returns,
/// per pad, whether its rule is not known.
pub(crate) fn take_paste_sizing(out: &mut CachedPads<'_>) -> Vec<bool> {
    let sizing: Vec<Option<PasteSizing>> = (out.chosen[1].iter())
        .map(|c| match c {
            Some(Choice::Rule(r)) => Some(PasteSizing::of(&out.doc.rules.rules[*r])),
            Some(_) => Some(PasteSizing::Expansion),
            None => None,
        })
        .collect();
    let unknown = (out.chosen[1].iter())
        .map(|c| *c == Some(Choice::Undecided))
        .collect();
    let close: Vec<bool> = (out.doc.primitives.pads.iter().zip(&sizing))
        .map(|(p, s)| s.is_some_and(|s| closes(p, s)))
        .collect();
    if close.iter().any(|c| *c) {
        out.resize(close.len());
        for (i, _) in close.iter().enumerate().filter(|(_, c)| **c) {
            out.doc.to_mut().primitives.pads[i].paste_expansion = Some(NO_PASTE_MILS);
            out.no_paste[i] = true;
        }
    }
    out.paste_sizing = sizing;
    unknown
}

#[cfg(test)]
mod tests {
    use altium_format::Params;
    use altium_format::sch::Pt;
    use signex_types::pcb::PcbBoard;

    use super::*;
    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;
    use crate::units::mm;

    /// The one pad's board with a second pad "2" beside it, both following
    /// the rules (mode 1); pad "1" on net GND, pad "2" on no net; `rules`
    /// of `kind`.
    fn two_pads(kind: &str, rules: &[&str]) -> PcbDoc {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.nets = vec!["GND".into()];
        let p = &mut doc.primitives.pads[0];
        (p.mask_mode, p.paste_mode, p.common.net) = (Some(1), Some(1), Some(0));
        let mut other = doc.primitives.pads[0].clone();
        (other.name, other.common.net) = ("2".into(), None);
        other.position = Pt::new(1200.0, 2050.0);
        doc.primitives.pads.push(other);
        doc.rules.rules = (rules.iter())
            .map(|r| Rule {
                number: 0,
                params: Params::parse(format!("|RULEKIND={kind}|ENABLED=TRUE{r}").as_bytes()),
            })
            .collect();
        doc
    }

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    /// Two rules: the pad on net GND takes the narrow rule's 1 mil as its
    /// own; the other takes the All rule's 4 mil, the board's value, so it
    /// stays on the rule. Every pad's rule is known: no fallback.
    #[test]
    fn pads_in_a_net_take_the_narrow_rule_and_others_the_all_rule() {
        let mut doc = two_pads(
            SOLDER_MASK_EXPANSION,
            &[
                "|NAME=All|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
                "|NAME=Gnd|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1|EXPANSION=1mil",
            ],
        );
        // A saved value that differs from the rule now covering it.
        doc.primitives.pads[0].mask_rule_cache = Some(3.0);
        let (board, report) = converted(&doc);
        let pads = &board.footprints[0].pads;
        assert_eq!(pads[0].mask.solder, Some(MaskValue::Length { mm: mm(1.0) }));
        assert_eq!(pads[1].mask.solder, None);
        let board_value = board.options.mask_expansion.solder;
        assert_eq!(board_value, MaskValue::Length { mm: mm(4.0) });
        let chosen = (report.items().iter())
            .find(|i| i.code == "pcb.rule_scope_chosen")
            .expect("said");
        assert_eq!(chosen.detail["pads"], 1);
        let differs = (report.items().iter())
            .find(|i| i.code == "pcb.rule_cache_differs")
            .expect("said");
        assert_eq!(differs.detail["first"][0], "1");
        let c = codes(&report);
        let fallback = ["pcb.mask_rule_scoped", "pcb.rule_cache_used"];
        for absent in fallback.into_iter().chain(["pcb.rule_scope_skipped"]) {
            assert!(!c.contains(&absent), "{absent}: {c:?}");
        }
    }

    /// No rule matches and none is skipped: a pad takes the default,
    /// 4 mil, as its own where the board's value (none: 0) differs.
    #[test]
    fn a_pad_no_rule_covers_takes_the_default() {
        let doc = two_pads(
            SOLDER_MASK_EXPANSION,
            &["|SCOPE1EXPRESSION=IsVia|PRIORITY=1|EXPANSION=1mil"],
        );
        let (board, _) = converted(&doc);
        let pads = &board.footprints[0].pads;
        let four = Some(MaskValue::Length { mm: mm(4.0) });
        assert_eq!([pads[0].mask.solder, pads[1].mask.solder], [four, four]);
    }

    /// A narrow paste rule's sizing applies to the pads it covers alone: a
    /// no-paste rule on net GND closes pad "1"; a percent rule there sizes
    /// it, and the other pad keeps the All rule's expansion.
    #[test]
    fn a_narrow_paste_rule_sizes_only_its_pads() {
        let rules = |narrow: &str| {
            let narrow = format!("|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1{narrow}");
            let all = "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil";
            two_pads(PASTE_MASK_EXPANSION, &[all, narrow.as_str()])
        };
        let paste = |board: &PcbBoard, k: usize| {
            let pad = &board.footprints[0].pads[k];
            let open = pad.layers.iter().any(|l| l.ends_with("Paste"));
            (open, pad.mask.paste)
        };
        let (board, report) = converted(&rules("|USEPASTE=FALSE"));
        assert!(!paste(&board, 0).0);
        assert_eq!(paste(&board, 1), (true, None));
        assert!(!codes(&report).contains(&"pcb.paste_rule_unused"));
        let (board, _) = converted(&rules("|PERCENT=-36"));
        // 20 x 40 mil at -36% of the area: each side shrinks by the same
        // growth, a value of the pad's own.
        assert!(paste(&board, 0).0);
        let shrunk = matches!(paste(&board, 0).1, Some(MaskValue::Length { mm: v }) if v < 0.0);
        assert!(shrunk);
        assert_eq!(paste(&board, 1), (true, None));
    }

    /// [`two_pads`] with `rules` as written, ENABLED included.
    fn as_written(kind: &str, rules: &[&str]) -> PcbDoc {
        let mut doc = two_pads(kind, &[]);
        doc.rules.rules = (rules.iter())
            .map(|r| Rule {
                number: 0,
                params: Params::parse(format!("|RULEKIND={kind}{r}").as_bytes()),
            })
            .collect();
        doc
    }

    fn solder(board: &PcbBoard, k: usize) -> Option<MaskValue> {
        board.footprints[0].pads[k].mask.solder
    }

    /// At a priority tie, saved order decides, for the board as for each
    /// pad: a narrow rule saved before the All rule at its priority makes
    /// the board scoped, and the GND pad takes it.
    #[test]
    fn a_narrow_rule_saved_before_the_winner_at_its_priority_ranks_first() {
        let doc = as_written(
            SOLDER_MASK_EXPANSION,
            &[
                "|ENABLED=TRUE|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1|EXPANSION=1mil",
                "|ENABLED=TRUE|SCOPE1EXPRESSION=All|PRIORITY=1|EXPANSION=4mil",
            ],
        );
        let (board, _) = converted(&doc);
        assert_eq!(solder(&board, 0), Some(MaskValue::Length { mm: mm(1.0) }));
        assert_eq!(solder(&board, 1), None);
    }

    /// A narrow rule's separate bottom value is said only where it covers
    /// a pad with bottom copper: here only top surface pads.
    #[test]
    fn a_narrow_bottom_value_over_top_pads_says_nothing() {
        let doc = two_pads(
            SOLDER_MASK_EXPANSION,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
                "|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=1mil\
                 |USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil",
            ],
        );
        let (_, report) = converted(&doc);
        assert!(!codes(&report).contains(&"pcb.mask_rule_bottom_unheld"));
    }

    /// What a narrow rule's pads cannot take is said once per rule, with
    /// the rule's name: its separate bottom value where it covers a
    /// drilled pad, a paste field that does not read.
    #[test]
    fn a_narrow_rule_reports_what_its_pads_cannot_take() {
        let mut doc = two_pads(
            SOLDER_MASK_EXPANSION,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
                "|NAME=Pads|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=1mil\
                 |USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil",
            ],
        );
        let p = &mut doc.primitives.pads[1];
        (p.common.layer, p.hole, p.plated) = (Layer::MULTI_LAYER, 10.0, true);
        let (_, report) = converted(&doc);
        let bottom: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.mask_rule_bottom_unheld")
            .collect();
        assert_eq!(bottom.len(), 1, "{:?}", codes(&report));
        assert_eq!(bottom[0].detail["scoped_rule"], "Pads");
        assert_eq!(bottom[0].detail["count"], 1);

        let doc = two_pads(
            PASTE_MASK_EXPANSION,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil",
                "|NAME=Odd|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=0mil|USEPASTE=maybe",
            ],
        );
        let (_, report) = converted(&doc);
        let unread: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.paste_rule_field_unread")
            .collect();
        assert_eq!(unread.len(), 1, "{:?}", codes(&report));
        assert_eq!(unread[0].detail["scoped_rule"], "Odd");
        assert_eq!(unread[0].detail["fields"], serde_json::json!(["USEPASTE"]));
    }

    /// The board and the per-pad choice read ENABLED and PRIORITY one way:
    /// a narrow rule enabled by `YES` at priority `1.0` makes the board
    /// scoped, and the GND pad takes it.
    #[test]
    fn enabled_words_and_real_priorities_make_a_board_scoped() {
        let doc = as_written(
            SOLDER_MASK_EXPANSION,
            &[
                "|ENABLED=TRUE|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
                "|ENABLED=YES|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1.0|EXPANSION=1mil",
            ],
        );
        let (board, _) = converted(&doc);
        assert_eq!(solder(&board, 0), Some(MaskValue::Length { mm: mm(1.0) }));
        assert_eq!(solder(&board, 1), None);
    }

    /// A rule whose ENABLED does not read may apply: with no match after
    /// it, every pad's rule is not known and keeps its saved value (none
    /// here, so the board's), not the 4 mil default.
    #[test]
    fn a_rule_whose_enabled_does_not_read_leaves_the_pads_undecided() {
        let doc = as_written(
            SOLDER_MASK_EXPANSION,
            &[
                "|ENABLED=maybe|SCOPE1EXPRESSION=All|PRIORITY=1|EXPANSION=2mil",
                "|ENABLED=TRUE|SCOPE1EXPRESSION=IsVia|PRIORITY=2|EXPANSION=1mil",
            ],
        );
        let (board, report) = converted(&doc);
        assert_eq!([solder(&board, 0), solder(&board, 1)], [None, None]);
        let unknown = (report.items().iter())
            .find(|i| i.code == "pcb.mask_rule_scoped")
            .expect("said");
        assert_eq!(unknown.detail["pads"], 2);
    }

    /// A pad on its own mask settings (mode 2) keeps its own value on a
    /// scoped board; no rule is chosen for it.
    #[test]
    fn a_manual_pad_keeps_its_own_value() {
        let mut doc = two_pads(
            SOLDER_MASK_EXPANSION,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
                "|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1|EXPANSION=1mil",
            ],
        );
        let p = &mut doc.primitives.pads[0];
        (p.mask_mode, p.mask_expansion) = (Some(2), Some(3.0));
        let (board, _) = converted(&doc);
        assert_eq!(solder(&board, 0), Some(MaskValue::Length { mm: mm(3.0) }));
    }

    /// The paste default where no rule matches is 0, the board's value
    /// with no board-wide rule: nothing is taken. A drilled pad has no
    /// paste and takes no rule.
    #[test]
    fn the_paste_default_and_a_drilled_pad() {
        let mut doc = two_pads(
            PASTE_MASK_EXPANSION,
            &["|SCOPE1EXPRESSION=IsVia|PRIORITY=1|EXPANSION=-3mil"],
        );
        let p = &mut doc.primitives.pads[1];
        (p.common.layer, p.hole, p.plated) = (Layer::MULTI_LAYER, 10.0, true);
        let (board, report) = converted(&doc);
        let pads = &board.footprints[0].pads;
        assert_eq!([pads[0].mask.paste, pads[1].mask.paste], [None, None]);
        let c = codes(&report);
        assert!(!c.contains(&"pcb.rule_scope_chosen"), "{c:?}");
        assert!(!c.contains(&"pcb.mask_rule_scoped"), "{c:?}");
    }

    /// #55: a rule scoped by a net class decides: the pad whose net the
    /// class holds takes it, the other the All rule.
    #[test]
    fn a_net_class_rule_decides_its_pads() {
        let mut doc = two_pads(
            SOLDER_MASK_EXPANSION,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
                "|SCOPE1EXPRESSION=InNetClass('Power')|PRIORITY=1|EXPANSION=1mil",
            ],
        );
        doc.classes.classes = vec![altium_format::pcb_classes::Class {
            name: "Power".into(),
            kind: altium_format::pcb_classes::NET_CLASS,
            members: vec!["GND".into()],
            superclass: false,
        }];
        let (board, report) = converted(&doc);
        let pads = &board.footprints[0].pads;
        let one = Some(MaskValue::Length { mm: mm(1.0) });
        assert_eq!([pads[0].mask.solder, pads[1].mask.solder], [one, None]);
        assert!(!codes(&report).contains(&"pcb.mask_rule_scoped"));
    }
}
