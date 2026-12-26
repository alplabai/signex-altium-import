//! A board's narrower solder mask and paste rules, applied pad by pad
//! (#50): each pad that follows the rules takes the value, tenting and
//! paste sizing of the rule that covers it (`rule_scope`). A pad whose
//! rule is not known (a rule before the match was skipped) keeps the
//! value it saved from the rules, as before. Mapping:
//! `docs/CONVERSION.md`, "Solder mask and paste expansion rules".

use altium_format::pcb::PcbDoc;
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION};
use signex_types::pcb_pad_mask::{MaskKind, MaskValue};

use crate::board_mask::{
    CachedPads, FIRST_PADS, follows_rule, kind_name, length, own_expansion, rule_cache, same,
    take_rule_cache,
};
use crate::board_paste::{NO_PASTE_MILS, PasteSizing, closes, is_no_paste};
use crate::report::Report;
use crate::rule_scope::{Choice, RuleChoice, pad_facts};

/// The value in mils that applies where no rule of `kind` matches: solder
/// mask 4 mil; paste 0 (not confirmed, `docs/FORMAT_NOTES.md`).
fn default_mils(kind: MaskKind) -> f64 {
    match kind {
        MaskKind::Solder => 4.0,
        MaskKind::Paste => 0.0,
    }
}

/// Which rule of `kind` covers each pad of `doc` that follows the rules
/// (a drilled pad has no paste); each skipped rule reported once.
fn choose(doc: &PcbDoc, kind: MaskKind, report: &mut Report) -> Vec<Option<Choice>> {
    let rule_kind = match kind {
        MaskKind::Solder => SOLDER_MASK_EXPANSION,
        MaskKind::Paste => PASTE_MASK_EXPANSION,
    };
    let mut rules = RuleChoice::new(&doc.rules.rules, rule_kind, kind_name(kind), report);
    let chosen = (doc.primitives.pads.iter())
        .map(|p| {
            let paste_on_hole = matches!(kind, MaskKind::Paste) && p.hole > 0.0;
            (follows_rule(p, kind) && !paste_on_hole).then(|| rules.choose(&pad_facts(doc, p)))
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
    report: &mut Report,
) {
    let chosen = choose(&out.doc, kind, report);
    let rules = &out.doc.rules.rules;
    // Per pad that follows the rules: its rule's value, `None` when the
    // rule is not known or its value does not read.
    let values: Vec<Option<Option<f64>>> = (chosen.iter())
        .map(|c| c.map(|c| value_mils(rules, c, kind).filter(|v| length(*v).is_some())))
        .collect();
    let undecided: Vec<bool> = values.iter().map(|v| matches!(v, Some(None))).collect();
    let mut taken = Vec::new();
    let mut differ = Vec::new();
    for (i, (p, value)) in out.doc.primitives.pads.iter().zip(&values).enumerate() {
        let Some(Some(v)) = *value else { continue };
        let Some(lv) = length(v) else { continue };
        let saved = rule_cache(p, kind).and_then(length);
        if saved.is_some_and(|c| !same(c, lv)) {
            differ.push(p.name.clone());
        }
        if !same(lv, board) {
            taken.push((i, v));
        }
    }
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
    report_scoped(kind, taken.len(), unknown, &differ, report);
    take_rule_cache(out, kind, board, "scoped", &|i| undecided[i], report);
    out.chosen[usize::from(matches!(kind, MaskKind::Paste))] = chosen;
}

fn report_scoped(
    kind: MaskKind,
    taken: usize,
    unknown: usize,
    differ: &[String],
    report: &mut Report,
) {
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
                "{unknown} pad(s) follow the board's {what} rules, but which rule covers them is not known (a rule tried before is skipped, pcb.rule_scope_skipped); they take their saved value (pcb.rule_cache_used), else the board's"
            ),
            serde_json::json!({ "rule": name, "pads": unknown }),
        );
    }
    if !differ.is_empty() {
        let first = &differ[..differ.len().min(FIRST_PADS)];
        report.warn_detail(
            "pcb.rule_cache_differs",
            format!(
                "{} pad(s) saved a {what} expansion from the board's rules that differs from the value of the rule that covers them (first: {}); the rule's value is used",
                differ.len(),
                first.join(", ")
            ),
            serde_json::json!({ "rule": name, "pads": differ.len(), "first": first }),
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

/// Report, once per narrower solder mask rule that covers a pad, a tenting
/// field of it that does not read: the pads it covers keep their own bits
/// on those faces.
pub(crate) fn report_chosen_tenting_unread(out: &CachedPads<'_>, report: &mut Report) {
    let rules = &out.doc.rules.rules;
    let mut said: Vec<usize> = Vec::new();
    for c in out.chosen[0].iter().flatten() {
        let Choice::Rule(r) = *c else { continue };
        let unread = rules[r].tenting_unread();
        if unread.is_empty() || said.contains(&r) {
            continue;
        }
        said.push(r);
        let name = rules[r].params.string("NAME");
        report.warn_detail(
            "pcb.mask_rule_tenting_unread",
            format!(
                "the solder mask rule {name:?} covers pads, but its tenting field {} does not read as true or false; those pads keep their own tenting on the faces it would set",
                unread.join(", ")
            ),
            serde_json::json!({ "rule": "solder_mask", "scoped_rule": name, "fields": unread }),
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
    use altium_format::pcb::Layer;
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
            two_pads(
                PASTE_MASK_EXPANSION,
                &[
                    "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil",
                    &format!("|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1{narrow}"),
                ],
            )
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
}
