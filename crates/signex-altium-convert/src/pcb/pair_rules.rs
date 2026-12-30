//! The board's differential pair routing rules (#157) as the project's
//! differential pair classes: per pair class, the first enabled rule by
//! priority gives the class its trace width and gap. The schematic's pair
//! directives name a class (`sch/diff_pairs.rs`), as the board rules do.
//! Fields: `docs/FORMAT_NOTES.md`, "Design rules"; mapping:
//! `docs/CONVERSION.md`, "Differential pair rules".

use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::Rule;
use serde_json::{Value, json};
use signex_types::diff_pair_class::DiffPairClass;

use super::LayerNames;
use super::clearance_rules::same_mm;
use super::pour_rules::{is_all, name, scope};
use super::rule_text;
use crate::board_length_groups::pair_class_scope;
use crate::units::mm;

/// Every name of the kinds read here, for the kinds not imported.
pub(crate) const READ_KINDS: [&str; 1] = ["DiffPairsRouting"];

/// Fields a pair class has no place for.
const UNHELD: [&str; 6] = [
    "MINLIMIT",
    "MAXLIMIT",
    "MAXUNCOUPLEDLENGTH",
    "IMPEDANCEPROFILEDRIVEN",
    "IMPEDANCEPROFILEID",
    "IMPEDANCEPROFILEVALUE",
];

/// What the board's pair rules give the project.
#[derive(Default)]
pub(crate) struct Plan {
    pub(crate) classes: Vec<DiffPairClass>,
    pub(crate) notes: Vec<(&'static str, String, Value)>,
}

impl Plan {
    fn note(&mut self, code: &'static str, message: String, detail: Value) {
        self.notes.push((code, message, detail));
    }
}

/// Why a per-layer value gives the pair class none.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LayerValue {
    /// A layer's value does not read, or is 0 or less.
    Unread,
    /// The board's copper layers hold different values.
    Differ,
}

impl LayerValue {
    fn why(self) -> &'static str {
        match self {
            LayerValue::Unread => "a copper layer's value does not read or is not above 0",
            LayerValue::Differ => "the copper layers hold different values",
        }
    }
}

/// The one value of `field` (`PREFWIDTH`, `PREFGAP`) over the board's
/// copper layers, mil: `Ok(None)` when no layer has one.
fn per_layer(
    rule: &Rule,
    field: &str,
    layers: Option<&LayerNames>,
) -> Result<Option<f64>, LayerValue> {
    let mut found: Option<f64> = None;
    for (key, text) in rule.params.iter() {
        let upper = key.to_ascii_uppercase();
        let Some((layer, f)) = upper.rsplit_once('_') else {
            continue;
        };
        if f != field {
            continue;
        }
        let Some(layer) = Layer::from_name(layer) else {
            continue;
        };
        if layers.is_none_or(|l| l.copper_of(layer).is_none()) {
            continue;
        }
        let v = altium_format::params::parse_length_mils(text)
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or(LayerValue::Unread)?;
        match found {
            Some(f) if !same_mm(mm(f), mm(v)) => return Err(LayerValue::Differ),
            _ => found = Some(v),
        }
    }
    Ok(found)
}

/// The plan of `doc`'s differential pair routing rules.
pub(crate) fn plan(doc: &PcbDoc) -> Plan {
    let mut plan = Plan::default();
    let layers = LayerNames::for_doc(doc).ok();
    let word = "differential pair";
    let rules = rule_text::ranked(&doc.rules.rules, &READ_KINDS, |rule| {
        (plan.notes).push(rule_text::uncertain(word, READ_KINDS[0], rule));
    });
    // Classes a rule decided, whether or not it gave them a value.
    let mut decided: Vec<String> = Vec::new();
    for rule in rules {
        let rname = name(rule);
        let (s1, s2) = (scope(rule, 1), scope(rule, 2));
        let class = pair_class_scope(&s1).filter(|_| is_all(&s2) || s2.trim().is_empty());
        let Some(class) = class else {
            plan.note(
                "pcb.rule_scoped",
                format!(
                    "differential pair rule {rname} is not carried: Signex keeps a pair's width and gap on a differential pair class, and the rule is not for one"
                ),
                json!({ "rule": rname, "rule_kind": READ_KINDS[0], "scope1": s1, "scope2": s2 }),
            );
            continue;
        };
        if let Some(by) = (decided.iter()).find(|c| c.eq_ignore_ascii_case(class)) {
            let by = by.clone();
            plan.note(
                "pcb.rule_shadowed",
                format!(
                    "differential pair rule {rname} ranks below another for pair class {by}, so it never applies"
                ),
                json!({ "rule": rname, "rule_kind": READ_KINDS[0], "class": by }),
            );
            continue;
        }
        decided.push(class.to_string());
        let mut entry = DiffPairClass {
            name: class.to_string(),
            impedance_ohm: None,
            impedance_tolerance_pct: None,
            width_mm: None,
            gap_mm: None,
            pair_by_suffix: true,
            unknown: Default::default(),
        };
        match per_layer(rule, "PREFWIDTH", layers.as_ref()) {
            Ok(v) => entry.width_mm = v.map(mm),
            Err(LayerValue::Differ) => plan.note(
                "pcb.pair_rule_layers_differ",
                format!(
                    "differential pair rule {rname}: its preferred width is not one value on every copper layer; the pair class keeps no width"
                ),
                json!({ "rule": rname, "field": "PREFWIDTH" }),
            ),
            Err(LayerValue::Unread) => plan.note(
                "pcb.rule_value_unread",
                format!(
                    "differential pair rule {rname}: a copper layer's preferred width does not read or is not above 0; the pair class keeps no width"
                ),
                json!({ "rule": rname, "rule_kind": READ_KINDS[0], "field": "PREFWIDTH" }),
            ),
        }
        // The preferred gap; with none, the one per-layer preferred gap.
        let gap: Result<Option<f64>, (&str, &str)> = match rule.params.get("MOSTFREQGAP") {
            Some(text) => altium_format::params::parse_length_mils(text)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(Some)
                .ok_or(("MOSTFREQGAP", "it does not read or is not above 0")),
            None => per_layer(rule, "PREFGAP", layers.as_ref()).map_err(|e| ("PREFGAP", e.why())),
        };
        match gap {
            Ok(v) => entry.gap_mm = v.map(mm),
            Err((field, why)) => plan.note(
                "pcb.rule_value_unread",
                format!(
                    "differential pair rule {rname}: its gap ({field}) is not carried, as {why}; the pair class keeps no gap"
                ),
                json!({ "rule": rname, "rule_kind": READ_KINDS[0], "field": field }),
            ),
        }
        let unheld: Vec<&str> = (UNHELD.into_iter())
            .filter(|k| rule.params.get(k).is_some())
            .collect();
        plan.note(
            "pcb.pair_rule_class",
            format!(
                "differential pair rule {rname} sets pair class {class}'s width and gap, which Signex routes with but does not check; its limits are not carried"
            ),
            json!({ "rule": rname, "class": class, "unheld": unheld }),
        );
        if entry.width_mm.is_some() || entry.gap_mm.is_some() {
            plan.classes.push(entry);
        }
    }
    for rule in rule_text::rules_of(&doc.rules.rules, &READ_KINDS, false) {
        (plan.notes).push(rule_text::disabled(word, READ_KINDS[0], rule));
    }
    plan
}

/// The board's pair classes for the project. What the rules held that the
/// classes do not is said when the board converts.
pub fn project_diff_pair_classes(doc: &PcbDoc) -> Vec<DiffPairClass> {
    plan(doc).classes
}

#[cfg(test)]
#[path = "pair_rules_tests.rs"]
mod tests;
