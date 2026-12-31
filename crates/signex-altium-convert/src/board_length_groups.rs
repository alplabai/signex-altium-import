//! A board's matched-length rules as Signex skew-only length-matching
//! groups (#107): per enabled rule, one group of the nets of the
//! differential pairs in the rule's pair class, or one group per pair when
//! the rule matches the nets within each pair only, or one group of a net
//! class's nets (#163), with the rule's tolerance as the group's skew
//! (signex #4365, `LengthGroup::skew_mm`).
//! Every other rule kind the importer does not read is reported once per
//! kind. Rules: `docs/CONVERSION.md`, "Matched-length rules".

use std::collections::{BTreeMap, HashSet};

use altium_format::pcb::PcbDoc;
use altium_format::pcb_classes::NET_CLASS;
use altium_format::pcb_diff_pairs::DIFF_PAIR_CLASS;
use altium_format::pcb_rules::{
    MATCHED_LENGTHS, PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION,
};
use signex_types::pcb_length::{LengthGroup, LengthTopology};
use uuid::Uuid;

use crate::pcb::pour_rules;
use crate::report::Report;
use crate::units::mm;

/// The rule flags a group does not model: reported when `TRUE`, except the
/// two a per-pair group expresses ([`per_pair`]).
const CHECK_FLAGS: [&str; 4] = [
    CHECK_PAIR_VS_PAIR,
    CHECK_NETS_IN_PAIR,
    "CHECKOTHERS",
    "CHECKXSIGNALS",
];
const CHECK_PAIR_VS_PAIR: &str = "CHECKDIFFPAIRVSDIFFPAIR";
const CHECK_NETS_IN_PAIR: &str = "CHECKNETSINDIFFPAIR";

/// The rule kinds the importer reads in full. A clearance rule is read for
/// pours (`crate::pcb::pour_rules`) and for the other copper
/// (`crate::pcb::clearance_rules`, #155), which says what it leaves out;
/// width, via and hole size rules in `crate::pcb::routing_rules`.
const READ_KINDS: [&str; 6] = [
    SOLDER_MASK_EXPANSION,
    PASTE_MASK_EXPANSION,
    MATCHED_LENGTHS,
    pour_rules::POLYGON_CONNECT,
    pour_rules::OUTLINE_CLEARANCE,
    pour_rules::CLEARANCE,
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
        let RuleNets {
            pairs,
            blank,
            net_class,
            missing,
        } = match rule_nets(doc, rule) {
            Ok(found) => found,
            Err(why) => {
                not_carried(report, &base, &why);
                continue;
            }
        };
        // A net class member the board lacks is in no group (#163).
        if !missing.is_empty() {
            report.warn_detail(
                "pcb.length_rule_class_net_missing",
                format!(
                    "matched-length rule {base}: its net class names nets the board does not have, so the group lacks them: {}",
                    missing.join(", ")
                ),
                serde_json::json!({ "rule": base, "nets": missing }),
            );
        }
        // A pair side whose net is blank or not on the board is in no group.
        for (pair, side, why) in blank {
            report.warn_detail(
                "pcb.length_rule_pair_net_missing",
                format!("matched-length rule {base}: differential pair {pair} {why}, so the group lacks it"),
                serde_json::json!({ "rule": base, "pair": pair, "side": side, "why": why }),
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
        // A net class has no pairs: its rule is always one group.
        let each_pair = !net_class && per_pair(rule);
        // One group per pair, named `<rule> <pair>`, or one of every net.
        let units: Vec<(String, Vec<String>)> = if each_pair {
            (pairs.into_iter())
                .map(|(pair, nets)| (format!("{base} {pair}"), nets))
                .collect()
        } else {
            vec![(
                base.clone(),
                pairs.into_iter().flat_map(|(_, n)| n).collect(),
            )]
        };
        let mut built = None;
        for unit in units {
            let shape = (skew, each_pair);
            let Some(group) = build_group(unit, shape, &groups, &mut taken, report) else {
                continue;
            };
            built.get_or_insert_with(|| group.name.clone());
            groups.push(group);
        }
        // Said once per rule: of the rule when it gave groups per pair,
        // else of its one group.
        if let Some(group) = built {
            let name = if each_pair { base } else { group };
            report_flags(rule, &name, each_pair, report);
        }
    }
    groups
}

/// Whether `rule` matches the two nets of each pair against each other
/// only (`CHECKNETSINDIFFPAIR` on, `CHECKDIFFPAIRVSDIFFPAIR` off): then each
/// pair is a group of its own.
fn per_pair(rule: &Rule) -> bool {
    flag_set(rule, CHECK_NETS_IN_PAIR) && !flag_set(rule, CHECK_PAIR_VS_PAIR)
}

fn flag_set(rule: &Rule, flag: &str) -> bool {
    rule.params.str(flag).trim().eq_ignore_ascii_case("TRUE")
}

/// The skew-only group `unit` of `nets` (target and tolerance 0, so only
/// the skew is checked), less the nets an earlier group holds; `None`, said,
/// when fewer than two nets are left, as a skew needs two to measure.
fn build_group(
    (unit, nets): (String, Vec<String>),
    (skew, each_pair): (f64, bool),
    groups: &[LengthGroup],
    taken: &mut HashSet<String>,
    report: &mut Report,
) -> Option<LengthGroup> {
    let mut members = Vec::new();
    let mut shared = Vec::new();
    for net in nets {
        if taken.contains(&net) {
            shared.push(net);
        } else if !members.contains(&net) {
            members.push(net);
        }
    }
    if members.len() < 2 {
        let why = match (shared.is_empty(), members.len()) {
            // Nothing taken: a blank net, or a pair whose two names are one
            // net.
            (true, _) if each_pair => "its pair has fewer than two distinct nets",
            (true, _) => "its class has fewer than two distinct nets",
            (false, 0) => "every net is in an earlier group",
            (false, _) => "every net but one is in an earlier group",
        };
        not_carried(report, &unit, why);
        return None;
    }
    let name = group_name(&unit, groups, report);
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
    Some(LengthGroup {
        uuid: Uuid::new_v4(),
        name,
        target_mm: 0.0,
        tolerance_mm: 0.0,
        topology: LengthTopology::default(),
        members,
        skew_mm: Some(skew),
    })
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

/// The pairs in the class `rule`'s first scope names, in the class's order,
/// each with its nets, positive then negative, or for a net class (#163)
/// one unit of the class's nets; why when the rule's scope is not one the
/// importer reads or its pairs are not known.
fn rule_nets(doc: &PcbDoc, rule: &Rule) -> Result<RuleNets, String> {
    let scope1 = rule.params.str("SCOPE1EXPRESSION");
    let class = match (pair_class_scope(scope1), net_class_scope(scope1)) {
        (Some(pair), _) => ClassScope::Pair(pair),
        (None, Some(net)) => ClassScope::Net(net),
        (None, None) => {
            return Err(format!(
                "its scope {scope1:?} is not a differential pair class or a net class"
            ));
        }
    };
    let scope2 = rule.params.str("SCOPE2EXPRESSION");
    if !scope2.trim().eq_ignore_ascii_case("All") {
        return Err(format!("its second scope {scope2:?} is not All"));
    }
    if doc.classes.unread {
        return Err("the board's classes do not read".into());
    }
    let class_name = match class {
        ClassScope::Pair(name) => name,
        ClassScope::Net(name) => return class_nets(doc, name),
    };
    if doc.diff_pairs.unread {
        let error = doc.diff_pairs.error.as_deref().unwrap_or("not known");
        return Err(format!(
            "the board's differential pairs do not read ({error})"
        ));
    }
    // Class names compare in any ASCII case, as the other class scopes do.
    let class = (doc.classes.classes.iter())
        .find(|c| c.kind == DIFF_PAIR_CLASS && c.name.eq_ignore_ascii_case(class_name))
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
    let mut pairs = Vec::new();
    let mut missing = Vec::new();
    let mut blank = Vec::new();
    // Pair names compare in any ASCII case too, as class names do.
    for name in names {
        match (doc.diff_pairs.pairs.iter()).find(|p| p.name.eq_ignore_ascii_case(name)) {
            Some(pair) => {
                let mut nets = Vec::new();
                for (net, side) in [(&pair.positive, "positive"), (&pair.negative, "negative")] {
                    if net.trim().is_empty() {
                        blank.push((pair.name.clone(), side, format!("names no {side} net")));
                    } else if !doc.nets.iter().any(|n| n == net) {
                        let why = format!("names {side} net {net}, which the board does not have");
                        blank.push((pair.name.clone(), side, why));
                    } else {
                        // The board writes its nets with overlines turned
                        // to Signex's form; members must name them so.
                        nets.push(crate::overline::name(net));
                    }
                }
                pairs.push((pair.name.clone(), nets));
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
    if pairs.iter().all(|(_, nets)| nets.is_empty()) {
        return Err(format!("its class {class_name} has no net"));
    }
    Ok(RuleNets {
        pairs,
        blank,
        net_class: false,
        missing: Vec::new(),
    })
}

/// The class a matched-length rule's first scope names, by its kind.
enum ClassScope<'a> {
    Pair(&'a str),
    /// A net class (#163).
    Net(&'a str),
}

/// The nets of the net class named `class_name` (#163), in the class's
/// order, as one unit named after the class; every board net for the
/// built-in all-nets class. A member the board does not have is left out
/// and listed in `missing`.
fn class_nets(doc: &PcbDoc, class_name: &str) -> Result<RuleNets, String> {
    // Class names compare in any ASCII case, as the other class scopes do.
    let class = (doc.classes.classes.iter())
        .find(|c| c.kind == NET_CLASS && c.name.eq_ignore_ascii_case(class_name))
        .ok_or_else(|| format!("the board has no net class {class_name}"))?;
    let names: Vec<&String> = if class.superclass {
        doc.nets.iter().collect()
    } else {
        class.members.iter().collect()
    };
    let mut nets = Vec::new();
    let mut missing = Vec::new();
    for net in names.into_iter().filter(|n| !n.trim().is_empty()) {
        // Members match board nets in any ASCII case, as the class scopes
        // do (#155); the board's spelling is kept.
        if let Some(board_net) = doc.nets.iter().find(|n| n.eq_ignore_ascii_case(net)) {
            // Named as the board writes its nets, overlines in Signex's form.
            nets.push(crate::overline::name(board_net));
        } else {
            missing.push(net.clone());
        }
    }
    if nets.is_empty() {
        return Err(format!("its class {class_name} has no net"));
    }
    Ok(RuleNets {
        pairs: vec![(class.name.clone(), nets)],
        blank: Vec::new(),
        net_class: true,
        missing,
    })
}

/// The pairs a rule's pair class gives, each with its nets, and each
/// (pair, side, why) whose net is blank or not on the board, which no
/// group can hold; for a net class (#163) one unit of its nets and the
/// members the board lacks. Nets are named as the board writes them.
struct RuleNets {
    pairs: Vec<(String, Vec<String>)>,
    blank: Vec<(String, &'static str, String)>,
    /// The rule names a net class, not a pair class.
    net_class: bool,
    /// Net class members the board does not have.
    missing: Vec<String>,
}

/// The class name of an `InDifferentialPairClass('<name>')` scope, the
/// function name in any case; `None` for any other scope.
pub(crate) fn pair_class_scope(scope: &str) -> Option<&str> {
    named_scope(scope, "InDifferentialPairClass")
}

/// The class name of an `InNetClass('<name>')` scope (#163), the function
/// name in any case; `None` for any other scope.
fn net_class_scope(scope: &str) -> Option<&str> {
    named_scope(scope, "InNetClass")
}

/// The one quoted name of a `<function>('<name>')` scope, the function
/// name in any case; `None` for any other scope.
fn named_scope<'a>(scope: &'a str, function: &str) -> Option<&'a str> {
    let scope = scope.trim();
    let open = scope.find('(')?;
    let (head, rest) = scope.split_at(open);
    if !head.trim().eq_ignore_ascii_case(function) {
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

/// Each `CHECK*` flag of `rule` that is `TRUE` and that its groups do not
/// express: a group checks the skew over all its nets, which may not be
/// what the flag asks for. Groups per pair express the two pair flags.
fn report_flags(rule: &Rule, name: &str, each_pair: bool, report: &mut Report) {
    let expressed = |f: &&str| each_pair && [CHECK_NETS_IN_PAIR, CHECK_PAIR_VS_PAIR].contains(f);
    let set: Vec<&str> = (CHECK_FLAGS.iter())
        .copied()
        .filter(|f| flag_set(rule, f) && !expressed(f))
        .collect();
    if set.is_empty() {
        return;
    }
    let checks = if each_pair {
        "each pair's group checks the skew of its two nets"
    } else {
        "the group checks the skew over all its nets"
    };
    report.warn_detail(
        "pcb.length_rule_flags",
        format!(
            "matched-length rule {name}: {checks}; what {} asks for is not modelled",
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
        let mut read = READ_KINDS
            .iter()
            .chain(&crate::pcb::routing_rules::READ_KINDS)
            .chain(&crate::pcb::spacing_rules::READ_KINDS)
            .chain(&crate::pcb::check_rules::READ_KINDS)
            .chain(&crate::pcb::pair_rules::READ_KINDS)
            .chain(&crate::pcb::plane_rules::READ_KINDS);
        if read.any(|k| rule.is_kind(k)) {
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
            // `rule_kind`, not `kind`: a summary splits a message by its
            // items' `kind`, which names an object kind.
            serde_json::json!({ "rule_kind": kind, "count": n }),
        );
    }
}

#[cfg(test)]
#[path = "board_length_groups_tests.rs"]
mod tests;
