//! A board's matched-length rules as Signex length-matching groups (#107):
//! one group per enabled rule, named after it, whose members are the nets
//! of the differential pairs in the rule's pair class, with the rule's
//! tolerance as the group's skew (signex #4365, `LengthGroup::skew_mm`).
//! Every other rule kind the importer does not read is reported once per
//! kind. Rules: `docs/CONVERSION.md`, "Matched-length rules".

use std::collections::{BTreeMap, HashSet};

use altium_format::pcb::PcbDoc;
use altium_format::pcb_diff_pairs::DIFF_PAIR_CLASS;
use altium_format::pcb_rules::{
    MATCHED_LENGTHS, PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION,
};
use signex_types::pcb_length::{LengthGroup, LengthTopology};
use uuid::Uuid;

use crate::pcb::pour_rules;
use crate::report::Report;
use crate::units::mm;

/// The target and tolerance of a group made from a matched-length rule,
/// which checks only the spread of its nets: a band from 0 to 1 m that no
/// routed net falls outside, so only the skew is checked
/// (`docs/PCB_LENGTH_MATCHING.md`, "Skew").
pub(crate) const SKEW_ONLY_BAND_MM: f64 = 500.0;

/// The rule flags a group does not model: reported when `TRUE`.
const CHECK_FLAGS: [&str; 4] = [
    "CHECKDIFFPAIRVSDIFFPAIR",
    "CHECKNETSINDIFFPAIR",
    "CHECKOTHERS",
    "CHECKXSIGNALS",
];

/// The rule kinds the importer reads in full. A clearance rule is read for
/// pours only (`crate::pcb::pour_rules`), so it is still reported: the
/// board's other copper does not keep it.
const READ_KINDS: [&str; 5] = [
    SOLDER_MASK_EXPANSION,
    PASTE_MASK_EXPANSION,
    MATCHED_LENGTHS,
    pour_rules::POLYGON_CONNECT,
    pour_rules::OUTLINE_CLEARANCE,
];

/// The length-matching groups of `doc`'s matched-length rules, each rule
/// that cannot become one reported; then each other kind of rule, once.
pub(crate) fn length_groups(doc: &PcbDoc, report: &mut Report) -> Vec<LengthGroup> {
    report_other_kinds(&doc.rules.rules, report);
    let mut groups: Vec<LengthGroup> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let rules = (doc.rules.rules.iter()).filter(|r| r.is_kind(MATCHED_LENGTHS));
    for (k, rule) in rules.enumerate() {
        let base = rule_name(rule, k);
        match rule.enabled_value() {
            Some(true) => {}
            // Signex has no disabled group: an off rule checks nothing.
            Some(false) => {
                not_carried(report, &base, "it is not enabled");
                continue;
            }
            None => {
                not_carried(report, &base, "its ENABLED does not read as true or false");
                continue;
            }
        }
        let RuleNets { nets, blank } = match rule_nets(doc, rule) {
            Ok(found) => found,
            Err(why) => {
                not_carried(report, &base, &why);
                continue;
            }
        };
        // A pair with a blank net name gives that side to no group.
        for (pair, side) in blank {
            report.warn_detail(
                "pcb.length_rule_pair_net_missing",
                format!(
                    "matched-length rule {base}: differential pair {pair} names no {side} net, so the group lacks it"
                ),
                serde_json::json!({ "rule": base, "pair": pair, "side": side }),
            );
        }
        let skew = match rule.params.pcb_mils("TOLERANCE").filter(|t| t.is_finite()) {
            Some(t) if t >= 0.0 => mm(t),
            Some(_) => {
                not_carried(report, &base, "its TOLERANCE is negative");
                continue;
            }
            None => {
                not_carried(report, &base, "its TOLERANCE does not read as a length");
                continue;
            }
        };
        let mut members = Vec::new();
        let mut shared = Vec::new();
        for net in nets {
            if taken.contains(&net) {
                shared.push(net);
            } else if !members.contains(&net) {
                members.push(net);
            }
        }
        // A skew needs two nets to measure.
        if members.len() < 2 {
            let why = match (shared.is_empty(), members.len()) {
                // Nothing taken: a blank net, or a pair whose two names
                // are one net.
                (true, _) => "its class has fewer than two distinct nets",
                (false, 0) => "every net is in an earlier group",
                (false, _) => "every net but one is in an earlier group",
            };
            not_carried(report, &base, why);
            continue;
        }
        let name = group_name(&base, &groups, report);
        for net in shared {
            report.warn_detail(
                "pcb.length_rule_net_shared",
                format!(
                    "net {net} left out of length group {name}: it is in an earlier matched-length rule's group, and a net is in one group only"
                ),
                serde_json::json!({ "group": name, "net": net }),
            );
        }
        taken.extend(members.iter().cloned());
        report_flags(rule, &name, report);
        groups.push(LengthGroup {
            uuid: Uuid::new_v4(),
            name,
            target_mm: SKEW_ONLY_BAND_MM,
            tolerance_mm: SKEW_ONLY_BAND_MM,
            topology: LengthTopology::default(),
            members,
            skew_mm: Some(skew),
        });
    }
    groups
}

/// The rule's `NAME`, or `MatchedLengths<k>` with none (`k` from 1, the
/// rule's place among the matched-length rules).
fn rule_name(rule: &Rule, k: usize) -> String {
    let own = rule.params.str("NAME").trim();
    if own.is_empty() {
        format!("{MATCHED_LENGTHS}{}", k + 1)
    } else {
        own.to_string()
    }
}

/// The group's name: `base`, or with a number when an earlier group has
/// it, said once.
fn group_name(base: &str, groups: &[LengthGroup], report: &mut Report) -> String {
    let used = |n: &str| groups.iter().any(|g| g.name == n);
    if !used(base) {
        return base.to_string();
    }
    let name = (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| !used(n))
        .expect("2.. is unbounded");
    report.warn_detail(
        "pcb.length_rule_renamed",
        format!(
            "matched-length rule {base} became length group {name}: an earlier group has its name"
        ),
        serde_json::json!({ "rule": base, "group": name }),
    );
    name
}

/// The nets of the pairs in the class `rule`'s first scope names, positive
/// then negative, in the class's order; why when the rule's scope is not
/// one the importer reads or its pairs are not known.
fn rule_nets(doc: &PcbDoc, rule: &Rule) -> Result<RuleNets, String> {
    let scope1 = rule.params.str("SCOPE1EXPRESSION");
    let Some(class_name) = pair_class_scope(scope1) else {
        return Err(format!(
            "its scope {scope1:?} is not a differential pair class"
        ));
    };
    let scope2 = rule.params.str("SCOPE2EXPRESSION");
    if !scope2.trim().eq_ignore_ascii_case("All") {
        return Err(format!("its second scope {scope2:?} is not All"));
    }
    if doc.classes.unread {
        return Err("the board's classes do not read".into());
    }
    if doc.diff_pairs.unread {
        let error = doc.diff_pairs.error.as_deref().unwrap_or("not known");
        return Err(format!(
            "the board's differential pairs do not read ({error})"
        ));
    }
    let class = (doc.classes.classes.iter())
        .find(|c| c.kind == DIFF_PAIR_CLASS && c.name == class_name)
        .ok_or_else(|| format!("the board has no differential pair class {class_name}"))?;
    let names: Vec<&str> = if class.superclass {
        doc.diff_pairs
            .pairs
            .iter()
            .map(|p| p.name.as_str())
            .collect()
    } else {
        class.members.iter().map(String::as_str).collect()
    };
    let mut nets = Vec::new();
    let mut missing = Vec::new();
    let mut blank = Vec::new();
    for name in names {
        match doc.diff_pairs.pairs.iter().find(|p| p.name == name) {
            Some(pair) => {
                for (net, side) in [(&pair.positive, "positive"), (&pair.negative, "negative")] {
                    if net.trim().is_empty() {
                        blank.push((pair.name.clone(), side));
                    } else {
                        nets.push(net.clone());
                    }
                }
            }
            None => missing.push(name.to_string()),
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "its class {class_name} names differential pairs the board does not have: {}",
            missing.join(", ")
        ));
    }
    if nets.is_empty() {
        return Err(format!("its class {class_name} has no net"));
    }
    Ok(RuleNets { nets, blank })
}

/// The nets a rule's pair class gives, and each (pair, side) whose net name
/// is blank, which no group can hold.
struct RuleNets {
    nets: Vec<String>,
    blank: Vec<(String, &'static str)>,
}

/// The class name of an `InDifferentialPairClass('<name>')` scope, the
/// function name in any case; `None` for any other scope.
fn pair_class_scope(scope: &str) -> Option<&str> {
    let scope = scope.trim();
    let open = scope.find('(')?;
    let (head, rest) = scope.split_at(open);
    if !head.trim().eq_ignore_ascii_case("InDifferentialPairClass") {
        return None;
    }
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?.trim();
    let name = inner.strip_prefix('\'')?.strip_suffix('\'')?;
    (!name.contains('\'')).then_some(name)
}

fn not_carried(report: &mut Report, name: &str, why: &str) {
    report.warn_detail(
        "pcb.length_rule_not_carried",
        format!("matched-length rule {name} not imported: {why}"),
        serde_json::json!({ "rule": name, "why": why }),
    );
}

/// Each `CHECK*` flag of `rule` that is `TRUE`: the group checks the skew
/// over all its nets, which may not be what the flag asks for.
fn report_flags(rule: &Rule, name: &str, report: &mut Report) {
    let set: Vec<&str> = (CHECK_FLAGS.iter())
        .copied()
        .filter(|f| rule.params.str(f).trim().eq_ignore_ascii_case("TRUE"))
        .collect();
    if set.is_empty() {
        return;
    }
    report.warn_detail(
        "pcb.length_rule_flags",
        format!(
            "matched-length rule {name}: the group checks the skew over all its nets; what {} asks for is not modelled",
            set.join(", ")
        ),
        serde_json::json!({ "rule": name, "flags": set }),
    );
}

/// Each kind of rule the importer does not read, once, with how many rules
/// of it the board has; in kind order.
fn report_other_kinds(rules: &[Rule], report: &mut Report) {
    // By kind in any case, as `Rule::is_kind` compares; shown as first
    // written. A rule with no kind is "(none)".
    let mut kinds: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for rule in rules {
        if READ_KINDS.iter().any(|k| rule.is_kind(k)) {
            continue;
        }
        let written = rule.params.str("RULEKIND").trim();
        let kind = if written.is_empty() {
            "(none)"
        } else {
            written
        };
        let entry = kinds.entry(kind.to_ascii_lowercase());
        entry.or_insert_with(|| (kind.to_string(), 0)).1 += 1;
    }
    for (kind, n) in kinds.into_values() {
        report.warn_detail(
            "pcb.rule_kind_not_imported",
            format!("design rules of kind {kind} not imported ({n})"),
            serde_json::json!({ "kind": kind, "count": n }),
        );
    }
}

#[cfg(test)]
#[path = "board_length_groups_tests.rs"]
mod tests;
