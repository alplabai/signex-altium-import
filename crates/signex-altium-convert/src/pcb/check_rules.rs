//! The board's short circuit and unrouted net rules (#157). Signex checks
//! both by default; the project's DRC severity map (`builtin::short`,
//! `builtin::unconnected`) can turn either off. Mapping:
//! `docs/CONVERSION.md`, "Short circuit and unrouted net rules".

use std::collections::BTreeMap;

use altium_format::pcb::PcbDoc;
use altium_format::pcb_rules::Rule;
use serde_json::{Value, json};

use super::pour_rules::{is_all, name, scope};
use super::rule_text::{self, flag, rules_of};

/// Every name of the kinds read here, for the kinds not imported.
pub(crate) const READ_KINDS: [&str; 3] = ["ShortCircuit", "UnRoutedNet", "BrokenNet"];

/// A kind of check read here.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Short,
    Unrouted,
}

impl Kind {
    const ALL: [Kind; 2] = [Kind::Short, Kind::Unrouted];

    fn names(self) -> &'static [&'static str] {
        match self {
            Kind::Short => &["ShortCircuit"],
            Kind::Unrouted => &["UnRoutedNet", "BrokenNet"],
        }
    }

    fn rule_kind(self) -> &'static str {
        self.names()[0]
    }

    fn word(self) -> &'static str {
        match self {
            Kind::Short => "short circuit",
            Kind::Unrouted => "unrouted net",
        }
    }

    fn rule_id(self) -> &'static str {
        match self {
            Kind::Short => "builtin::short",
            Kind::Unrouted => "builtin::unconnected",
        }
    }
}

/// What the board's check rules give the project.
#[derive(Default)]
pub(crate) struct Plan {
    /// Rule id -> severity, for checks set away from Signex's default.
    pub(crate) severity: BTreeMap<String, String>,
    pub(crate) notes: Vec<(&'static str, String, Value)>,
}

impl Plan {
    fn note(&mut self, code: &'static str, message: impl Into<String>, detail: Value) {
        self.notes.push((code, message.into(), detail));
    }
}

/// Whether a short circuit rule allows the shorts it covers.
fn allows(rule: &Rule) -> bool {
    flag(rule, "ALLOWED") == Some(true)
}

/// The plan of `doc`'s short circuit and unrouted net rules. Per kind,
/// the first enabled rule for the whole board decides: checked (Signex's
/// default, said as info), or for a short circuit rule that allows
/// shorts, off. With no enabled rule but a disabled one, the check stays
/// on (said as info). A rule for some objects only is said: Signex checks
/// them as the board-wide rule does.
pub(crate) fn plan(doc: &PcbDoc) -> Plan {
    let mut plan = Plan::default();
    for kind in Kind::ALL {
        let rules = rule_text::ranked(&doc.rules.rules, kind.names(), |rule| {
            (plan.notes).push(rule_text::uncertain(kind.word(), kind.rule_kind(), rule));
        });
        let mut decided = false;
        for rule in &rules {
            let rname = name(rule);
            let (s1, s2) = (scope(rule, 1), scope(rule, 2));
            let board = is_all(&s1) && (kind == Kind::Unrouted || is_all(&s2));
            if !board {
                let allowed = kind == Kind::Short && allows(rule);
                plan.note(
                    "pcb.check_rule_scoped",
                    format!(
                        "{} rule {rname} is for some objects only; Signex checks them as the rest of the board{}",
                        kind.word(),
                        if allowed {
                            ", so the shorts it allows are reported"
                        } else {
                            ""
                        }
                    ),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "scope1": s1, "scope2": s2, "allowed": allowed }),
                );
                continue;
            }
            if decided {
                plan.note(
                    "pcb.rule_shadowed",
                    format!(
                        "{} rule {rname} ranks below a board-wide one, so it never applies",
                        kind.word()
                    ),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind() }),
                );
                continue;
            }
            decided = true;
            if kind == Kind::Short && allows(rule) {
                plan.severity.insert(kind.rule_id().into(), "off".into());
                plan.note(
                    "pcb.check_rule_off",
                    format!(
                        "short circuit rule {rname} allows shorts on the whole board; Signex's short check is turned off"
                    ),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "rule_id": kind.rule_id() }),
                );
            } else {
                plan.note(
                    "pcb.check_rule_default",
                    format!(
                        "{} rule {rname} is checked by default in Signex",
                        kind.word()
                    ),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "rule_id": kind.rule_id() }),
                );
            }
        }
        let disabled = rules_of(&doc.rules.rules, kind.names(), false);
        // Only disabled rules are as no rule: Signex keeps its own check on
        // (stricter, never looser), and says so.
        if rules.is_empty() && !disabled.is_empty() {
            let rname = name(disabled[0]);
            plan.note(
                "pcb.check_rule_default",
                format!(
                    "{} rule {rname} is disabled and no other is enabled; the {} check stays on, as Signex's default",
                    kind.word(),
                    kind.word()
                ),
                json!({ "rule": rname, "rule_kind": kind.rule_kind(), "rule_id": kind.rule_id(), "disabled": true }),
            );
        }
    }
    plan
}

/// The project's DRC severities from the board's check rules: only the
/// checks the rules turn off. What the rules hold is said when the board
/// converts.
pub fn project_drc_severity(doc: &PcbDoc) -> BTreeMap<String, String> {
    plan(doc).severity
}

/// For a board imported alone: once, the checks its rules turn off and the
/// pair classes its pair rules set, which only a project holds.
pub(crate) fn report_without_project(doc: &PcbDoc, report: &mut crate::report::Report) {
    let off: Vec<String> = plan(doc).severity.into_keys().collect();
    let classes = super::pair_rules::plan(doc).classes.len();
    if off.is_empty() && classes == 0 {
        return;
    }
    report.warn_detail(
        "pcb.check_rule_no_project",
        "the board's short circuit, unrouted net and differential pair rules have no project: a board imported alone keeps neither the checks they turn off nor the pair classes they set; import the project to keep them",
        json!({ "checks_off": off, "pair_classes": classes }),
    );
}

#[cfg(test)]
#[path = "check_rules_tests.rs"]
mod tests;
