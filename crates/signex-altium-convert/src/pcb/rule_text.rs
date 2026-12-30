//! Shared by the board rules written as the project's DRC rule text
//! (#155): rule names and the rules of a kind.

use altium_format::pcb_rules::Rule;

/// A rule-text name for source rule `rule`: `<prefix>_<rule>[_<suffix>]`
/// in letters, digits and `_`, lower case, unique among `taken`.
pub(super) fn ident(taken: &mut Vec<String>, prefix: &str, rule: &str, suffix: &str) -> String {
    let mut base: String = format!("{prefix}_{rule}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if !suffix.is_empty() {
        base = format!("{base}_{suffix}");
    }
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}_{n}");
        n += 1;
    }
    taken.push(id.clone());
    id
}

/// The rules of any of `kinds` (a kind and its other names) that are
/// enabled, or with `enabled` false those written disabled (`ENABLED` a
/// false value), highest priority (1) first, then in file order.
pub(super) fn rules_of<'a>(rules: &'a [Rule], kinds: &[&str], enabled: bool) -> Vec<&'a Rule> {
    let state = |r: &Rule| {
        if enabled {
            r.enabled()
        } else {
            r.enabled_value() == Some(false)
        }
    };
    let mut out: Vec<&Rule> = (rules.iter())
        .filter(|r| kinds.iter().any(|k| r.is_kind(k)) && state(r))
        .collect();
    out.sort_by_key(|r| r.priority());
    out
}

/// The enabled rules of any of `kinds` that rank, highest priority first.
/// Each rule of those kinds whose `ENABLED` or `PRIORITY` does not read
/// may rank anywhere: it is passed to `uncertain` and left out.
pub(super) fn ranked<'a>(
    rules: &'a [Rule],
    kinds: &[&str],
    mut uncertain: impl FnMut(&Rule),
) -> Vec<&'a Rule> {
    let of_kind = |r: &&Rule| kinds.iter().any(|k| r.is_kind(k));
    (rules.iter())
        .filter(of_kind)
        .filter(|r| r.enabled_value().is_none() || (r.enabled() && r.priority_value().is_none()))
        .for_each(&mut uncertain);
    (rules_of(rules, kinds, true).into_iter())
        .filter(|r| r.priority_value().is_some())
        .collect()
}

/// What is said of a `word` rule (`rule_kind` in the detail) whose
/// `ENABLED` or `PRIORITY` does not read.
pub(super) fn uncertain(
    word: &str,
    rule_kind: &str,
    rule: &Rule,
) -> (&'static str, String, serde_json::Value) {
    let rname = super::pour_rules::name(rule);
    (
        "pcb.rule_uncertain",
        format!(
            "{word} rule {rname} is not carried: its ENABLED or PRIORITY does not read, so whether and where it applies is not known"
        ),
        serde_json::json!({ "rule": rname, "rule_kind": rule_kind }),
    )
}

/// What is said of a `word` rule written disabled that has nowhere to go:
/// Signex has no place for a disabled rule of its kind.
pub(super) fn disabled(
    word: &str,
    rule_kind: &str,
    rule: &Rule,
) -> (&'static str, String, serde_json::Value) {
    let rname = super::pour_rules::name(rule);
    (
        "pcb.rule_disabled",
        format!(
            "disabled {word} rule {rname} is not carried: Signex has no place for a disabled rule of this kind"
        ),
        serde_json::json!({ "rule": rname, "rule_kind": rule_kind }),
    )
}

/// Say a rule plan's notes.
pub(super) fn report_notes(
    notes: Vec<(&'static str, String, serde_json::Value)>,
    report: &mut crate::report::Report,
) {
    for (code, message, detail) in notes {
        report.warn_detail(code, message, detail);
    }
}

/// A boolean field as the rules read it: `TRUE`, `T`, `1` or `YES`, and
/// `FALSE`, `F`, `0` or `NO`, any case; `None` when missing or another
/// text.
pub(super) fn flag(rule: &Rule, key: &str) -> Option<bool> {
    let text = rule.params.get(key)?.trim().to_ascii_uppercase();
    match text.as_str() {
        "TRUE" | "T" | "1" | "YES" => Some(true),
        "FALSE" | "F" | "0" | "NO" => Some(false),
        _ => None,
    }
}
