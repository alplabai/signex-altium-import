//! #157: the board's short circuit and unrouted net rules.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::{Rule, Rules};

use super::*;
use crate::report::Report;

fn board_with(rules: &[String]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.rules = Rules {
        rules: (rules.iter())
            .map(|p| Rule {
                number: 1,
                params: Params::parse(p.as_bytes()),
            })
            .collect(),
        unread: false,
        error: None,
    };
    doc
}

fn rule(kind: &str, name: &str, enabled: &str, priority: u32, s1: &str, rest: &str) -> String {
    format!(
        "|RULEKIND={kind}|ENABLED={enabled}|NAME={name}|PRIORITY={priority}|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION=All{rest}|"
    )
}

fn codes(plan: &Plan) -> Vec<&'static str> {
    plan.notes.iter().map(|n| n.0).collect()
}

/// The board-wide rules Signex checks by default: nothing written, said
/// as info.
#[test]
fn default_checks_write_nothing_and_say_so() {
    let plan = plan(&board_with(&[
        rule("ShortCircuit", "Short", "TRUE", 1, "All", "|ALLOWED=FALSE"),
        rule("UnRoutedNet", "Open", "TRUE", 1, "All", ""),
    ]));
    assert!(plan.severity.is_empty());
    assert_eq!(
        codes(&plan),
        ["pcb.check_rule_default", "pcb.check_rule_default"]
    );
    assert_eq!(plan.notes[0].2["rule_id"], "builtin::short");
    assert_eq!(plan.notes[1].2["rule_id"], "builtin::unconnected");
}

/// A board-wide rule that allows shorts turns the short check off; only
/// disabled rules leave the check on, as Signex's default, said as info.
#[test]
fn allowed_shorts_turn_the_check_off_and_disabled_rules_leave_it_on() {
    let plan = plan(&board_with(&[
        rule("ShortCircuit", "Any", "TRUE", 1, "All", "|ALLOWED=TRUE"),
        rule("BrokenNet", "Off", "FALSE", 1, "All", ""),
    ]));
    assert_eq!(plan.severity["builtin::short"], "off");
    assert!(!plan.severity.contains_key("builtin::unconnected"));
    assert_eq!(
        codes(&plan),
        ["pcb.check_rule_off", "pcb.check_rule_default"]
    );
    assert_eq!(plan.notes[1].2["disabled"], true);

    let plan = super::plan(&board_with(&[rule(
        "ShortCircuit",
        "Off",
        "FALSE",
        1,
        "All",
        "|ALLOWED=TRUE",
    )]));
    assert!(plan.severity.is_empty());
    assert_eq!(codes(&plan), ["pcb.check_rule_default"]);
    let doc = board_with(&[rule(
        "ShortCircuit",
        "Any",
        "TRUE",
        1,
        "All",
        "|ALLOWED=TRUE",
    )]);
    assert_eq!(project_drc_severity(&doc).len(), 1);
}

/// A rule for some objects is said, allowed shorts named; one below the
/// board-wide rule never applies; an unknown rank is said.
#[test]
fn scoped_shadowed_and_uncertain_rules_are_said() {
    let plan = plan(&board_with(&[
        rule(
            "ShortCircuit",
            "Tie",
            "TRUE",
            1,
            "InNet('GND')",
            "|ALLOWED=TRUE",
        ),
        rule("ShortCircuit", "Short", "TRUE", 2, "All", "|ALLOWED=FALSE"),
        rule("ShortCircuit", "Below", "TRUE", 3, "All", "|ALLOWED=TRUE"),
        rule("UnRoutedNet", "Maybe", "MAYBE", 1, "All", ""),
    ]));
    assert!(plan.severity.is_empty());
    let scoped = (plan.notes.iter())
        .find(|n| n.0 == "pcb.check_rule_scoped")
        .unwrap();
    assert_eq!(scoped.2["rule"], "Tie");
    assert_eq!(scoped.2["allowed"], true);
    let shadowed = (plan.notes.iter())
        .find(|n| n.0 == "pcb.rule_shadowed")
        .unwrap();
    assert_eq!(shadowed.2["rule"], "Below");
    assert!(codes(&plan).contains(&"pcb.rule_uncertain"));
}

/// A board imported alone says the checks its rules turn off.
#[test]
fn a_board_alone_says_the_checks_turned_off() {
    let doc = board_with(&[rule(
        "ShortCircuit",
        "Any",
        "TRUE",
        1,
        "All",
        "|ALLOWED=TRUE",
    )]);
    let mut report = Report::default();
    report_without_project(&doc, &mut report);
    let items = report.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].code, "pcb.check_rule_no_project");
    assert_eq!(items[0].detail["checks_off"][0], "builtin::short");

    let mut report = Report::default();
    report_without_project(&board_with(&[]), &mut report);
    assert!(report.items().is_empty());
}
