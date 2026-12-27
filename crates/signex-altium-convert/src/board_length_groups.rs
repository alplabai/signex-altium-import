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

use crate::report::Report;

/// The target and tolerance of a group made from a matched-length rule,
/// which checks only the spread of its nets: a band from 0 to 1 m that no
/// routed net falls outside, so only the skew is checked
/// (`docs/PCB_LENGTH_MATCHING.md`, "Skew").
pub(crate) const SKEW_ONLY_BAND_MM: f64 = 500.0;

/// Millimetres per mil.
const MM_PER_MIL: f64 = 0.0254;

/// The rule flags a group does not model: reported when `TRUE`.
const CHECK_FLAGS: [&str; 4] = [
    "CHECKDIFFPAIRVSDIFFPAIR",
    "CHECKNETSINDIFFPAIR",
    "CHECKOTHERS",
    "CHECKXSIGNALS",
];

/// The rule kinds the importer reads.
const READ_KINDS: [&str; 3] = [SOLDER_MASK_EXPANSION, PASTE_MASK_EXPANSION, MATCHED_LENGTHS];

/// The length-matching groups of `doc`'s matched-length rules, each rule
/// that cannot become one reported; then each other kind of rule, once.
pub(crate) fn length_groups(doc: &PcbDoc, report: &mut Report) -> Vec<LengthGroup> {
    report_other_kinds(&doc.rules.rules, report);
    let mut groups: Vec<LengthGroup> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let rules = (doc.rules.rules.iter()).filter(|r| r.is_kind(MATCHED_LENGTHS));
    for (k, rule) in rules.enumerate() {
        if !rule.enabled() {
            // Signex has no disabled group: an off rule checks nothing.
            not_carried(report, rule.params.str("NAME").trim(), "it is not enabled");
            continue;
        }
        let name = group_name(rule, k, &groups, report);
        let nets = match rule_nets(doc, rule) {
            Ok(nets) => nets,
            Err(why) => {
                not_carried(report, &name, &why);
                continue;
            }
        };
        let Some(skew) = rule
            .params
            .pcb_mils("TOLERANCE")
            .filter(|t| t.is_finite() && *t >= 0.0)
        else {
            not_carried(report, &name, "its TOLERANCE does not read as a length");
            continue;
        };
        let mut members = Vec::new();
        for net in nets {
            if taken.contains(&net) {
                report.warn_detail(
                    "pcb.length_rule_net_shared",
                    format!(
                        "net {net} left out of length group {name}: it is in an earlier matched-length rule's group, and a net is in one group only"
                    ),
                    serde_json::json!({ "group": name, "net": net }),
                );
            } else if !members.contains(&net) {
                members.push(net);
            }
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
            skew_mm: Some(skew * MM_PER_MIL),
        });
    }
    groups
}

/// The group's name: the rule's `NAME`, or `MatchedLengths<k>` with none;
/// a name an earlier group has takes a number, said once.
fn group_name(rule: &Rule, k: usize, groups: &[LengthGroup], report: &mut Report) -> String {
    let own = rule.params.str("NAME").trim().to_string();
    let base = if own.is_empty() {
        format!("{MATCHED_LENGTHS}{}", k + 1)
    } else {
        own
    };
    let used = |n: &str| groups.iter().any(|g| g.name == n);
    if !used(&base) {
        return base;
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
fn rule_nets(doc: &PcbDoc, rule: &Rule) -> Result<Vec<String>, String> {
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
        return Err("the board's differential pairs do not read".into());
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
    for name in names {
        match doc.diff_pairs.pairs.iter().find(|p| p.name == name) {
            Some(pair) => {
                nets.extend([pair.positive.clone(), pair.negative.clone()]);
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
    let nets: Vec<String> = nets.into_iter().filter(|n| !n.trim().is_empty()).collect();
    if nets.is_empty() {
        return Err(format!("its class {class_name} has no net"));
    }
    Ok(nets)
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
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for rule in rules {
        let kind = rule.params.str("RULEKIND").trim().to_string();
        if kind.is_empty() || READ_KINDS.iter().any(|k| rule.is_kind(k)) {
            continue;
        }
        *kinds.entry(kind).or_default() += 1;
    }
    for (kind, n) in kinds {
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
