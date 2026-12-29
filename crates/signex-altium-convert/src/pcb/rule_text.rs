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
