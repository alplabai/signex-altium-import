//! #155: the board's clearance rules for its copper other than pours.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_classes::{Class, Classes};
use altium_format::pcb_rules::{Rule, Rules};

use super::*;
use crate::report::Report;

const CLEAR: &str = "|RULEKIND=Clearance|ENABLED=TRUE|NETSCOPE=DifferentNets";

/// A board with nets GND, VCC and SIG, class POWER (GND, VCC), and `rules`.
fn board_with(rules: &[String]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.nets = vec!["GND".into(), "VCC".into(), "SIG".into()];
    doc.classes = Classes {
        classes: vec![
            class("POWER", &["GND", "VCC"]),
            class("SIGNALS", &["SIG"]),
            Class {
                name: "All Nets".into(),
                kind: NET_CLASS,
                members: Vec::new(),
                superclass: true,
            },
        ],
        unread: false,
        error: None,
    };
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

fn class(name: &str, members: &[&str]) -> Class {
    Class {
        name: name.into(),
        kind: NET_CLASS,
        members: members.iter().map(|m| m.to_string()).collect(),
        superclass: false,
    }
}

/// A clearance rule: name, priority, both scopes and the rest of its
/// fields.
fn clear(name: &str, priority: u32, s1: &str, s2: &str, rest: &str) -> String {
    format!(
        "{CLEAR}|NAME={name}|PRIORITY={priority}|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION={s2}{rest}|"
    )
}

fn codes(plan: &Plan) -> Vec<&'static str> {
    plan.notes.iter().map(|n| n.0).collect()
}

fn note<'a>(plan: &'a Plan, code: &str) -> &'a Value {
    let found = plan.notes.iter().find(|n| n.0 == code);
    &found
        .unwrap_or_else(|| panic!("no {code} in {:?}", codes(plan)))
        .2
}

/// The rule text compiles in Signex: it parses, and every rule in it is
/// applied with no error.
fn compiles(text: &str) {
    let compiled = signex_drc_dsl::compile(text);
    assert!(!compiled.unparsed, "does not parse: {text}");
    let errors: Vec<_> = (compiled.diagnostics.iter())
        .filter(|d| matches!(d.level, signex_drc_dsl::Level::Error))
        .collect();
    assert!(errors.is_empty(), "{errors:?} in {text}");
    assert_eq!(compiled.not_applied, 0, "{text}");
    assert_eq!(compiled.rules.len(), text.lines().count(), "{text}");
}

/// The board-wide rule sets the board's clearance, writes no rule line,
/// and the rules below it are left out as never applying.
#[test]
fn the_board_wide_rule_sets_the_boards_clearance() {
    let doc = board_with(&[
        clear("Board", 2, "All", "All", "|GAP=10mil"),
        clear("Below", 3, "InNet('GND')", "All", "|GAP=30mil"),
    ]);
    let plan = plan(&doc);
    assert!((plan.board_mm.unwrap() - 0.254).abs() < 1e-9);
    assert!(plan.lines.is_empty(), "{:?}", plan.lines);
    assert_eq!(codes(&plan), ["pcb.clearance_rule_shadowed"]);
    assert_eq!(note(&plan, "pcb.clearance_rule_shadowed")["by"], "Board");

    let mut report = Report::default();
    let board = crate::pcb::convert_document(&doc, "t.PcbDoc", &mut report).unwrap();
    assert!((board.setup.unwrap().clearance - 0.254).abs() < 1e-9);
    let said: Vec<_> = (report.items().iter())
        .map(|i| i.code)
        .filter(|c| c.starts_with("pcb.clearance") || *c == "pcb.rule_kind_not_imported")
        .collect();
    assert_eq!(said, ["pcb.clearance_rule_shadowed"]);
}

/// The generic value is `GENERICCLEARANCE`, else `GAP`, else 10 mil; a
/// value equal to Signex's default is said as info and changes nothing.
#[test]
fn the_generic_value_and_the_default() {
    let generic = board_with(&[clear(
        "B",
        1,
        "All",
        "All",
        "|GAP=20mil|GENERICCLEARANCE=12mil",
    )]);
    assert!((plan(&generic).board_mm.unwrap() - 0.3048).abs() < 1e-9);
    let neither = board_with(&[clear("B", 1, "All", "All", "")]);
    assert!((plan(&neither).board_mm.unwrap() - 0.254).abs() < 1e-9);

    let default = board_with(&[clear("B", 1, "All", "All", "|GAP=0.2mm")]);
    let plan = plan(&default);
    assert!((plan.board_mm.unwrap() - PCB_DEFAULT_CLEARANCE_MM).abs() < 1e-9);
    assert_eq!(codes(&plan), ["pcb.clearance_default"]);
}

/// Rules above the board-wide one become rule lines for a net, a class and
/// a pair of classes; a later rule for the same objects never applies.
#[test]
fn scoped_rules_become_rule_lines() {
    let doc = board_with(&[
        clear("Net Rule", 1, "InNet('gnd')", "All", "|GAP=30mil"),
        clear("Power", 2, "All", "InNetClass('POWER')", "|GAP=0.5mm"),
        clear(
            "Pair",
            3,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            "|GAP=40mil",
        ),
        clear("Again", 4, "InNet('GND')", "All", "|GAP=50mil"),
        clear("Board", 5, "All", "All", "|GAP=10mil"),
    ]);
    let plan = plan(&doc);
    assert_eq!(
        plan.lines,
        [
            "rule clearance_net_rule on clearance when net == \"GND\" require clearance >= 0.762mm then error",
            "rule clearance_power on clearance when class == \"POWER\" require clearance >= 0.5mm then error",
            "rule clearance_pair on clearance when class == \"POWER\" and other_class == \"SIGNALS\" require clearance >= 1.016mm then error",
        ]
    );
    assert_eq!(note(&plan, "pcb.clearance_rule_shadowed")["by"], "Net Rule");
    compiles(&plan.lines.join("\n"));
}

/// Scopes the rule text cannot hold are not carried, each said with why.
#[test]
fn scopes_the_rule_text_cannot_hold_are_said() {
    let doc = board_with(&[
        clear("Missing", 1, "InNet('NOPE')", "All", "|GAP=30mil"),
        clear("Pattern", 2, "InNet('S*')", "All", "|GAP=30mil"),
        clear("Comp", 3, "InComponent('U1')", "All", "|GAP=30mil"),
        clear("NetNet", 4, "InNet('GND')", "InNet('VCC')", "|GAP=30mil"),
        clear("Board", 5, "All", "All", "|GAP=10mil"),
    ]);
    let plan = plan(&doc);
    assert!(plan.lines.is_empty(), "{:?}", plan.lines);
    let scoped: Vec<_> = (plan.notes.iter())
        .filter(|n| n.0 == "pcb.clearance_rule_scoped")
        .map(|n| n.2["rule"].as_str().unwrap())
        .collect();
    assert_eq!(scoped, ["Missing", "Pattern", "Comp", "NetNet"]);
}

/// Where Signex reads a rule differently it is said: a net rule asking
/// less than the board, and a net rule below a class rule holding it.
#[test]
fn where_signex_differs_is_said() {
    let doc = board_with(&[
        clear("Power", 1, "InNetClass('POWER')", "All", "|GAP=20mil"),
        clear("Gnd", 2, "InNet('GND')", "All", "|GAP=5mil"),
        clear("Same", 3, "InNet('SIG')", "All", "|GAP=10mil"),
        clear("Board", 4, "All", "All", "|GAP=10mil"),
    ]);
    let plan = plan(&doc);
    assert_eq!(note(&plan, "pcb.clearance_rule_stricter")["rule"], "Gnd");
    assert_eq!(note(&plan, "pcb.clearance_rule_order")["above"], "Power");
    assert_eq!(note(&plan, "pcb.clearance_rule_redundant")["rule"], "Same");
    assert_eq!(plan.lines.len(), 2, "{:?}", plan.lines);
    compiles(&plan.lines.join("\n"));
}

/// Object-pair values that differ from the rule's own become lines between
/// tracks, pads and vias; arcs go with tracks (the widest kept), and fill
/// values the rule's own does not give are said.
#[test]
fn object_pairs_become_rule_lines() {
    let pairs = "|GAP=10mil|IGNOREPADTOPADCLEARANCEINFOOTPRINT=FALSE|OBJECTCLEARANCES=\
        ClearanceObj_Track-ClearanceObj_Via:200000;\
        ClearanceObj_Arc-ClearanceObj_Track:150000;\
        ClearanceObj_Fill-ClearanceObj_Track:50000;\
        ClearanceObj_Poly-ClearanceObj_Track:300000";
    let doc = board_with(&[clear("Board", 1, "All", "All", pairs)]);
    let plan = plan(&doc);
    assert_eq!(
        plan.lines,
        [
            "rule clearance_board_track_track on clearance between track and track require clearance >= 0.381mm then error",
            "rule clearance_board_track_via on clearance between track and via require clearance >= 0.508mm then error",
        ]
    );
    let by_object = note(&plan, "pcb.clearance_by_object");
    // Track-track holds 10 and 15 mil (arcs), track-via 20 and 10 mil.
    assert_eq!(
        by_object["mixed"],
        serde_json::json!(["track-track", "track-via"])
    );
    let unheld = by_object["unheld"].as_array().unwrap();
    assert!(
        unheld.contains(&serde_json::json!("Fill-Track")),
        "{unheld:?}"
    );
    // Hole pairs take the generic value, which no rule-text object gives.
    assert!(
        unheld.contains(&serde_json::json!("Hole-Track")),
        "{unheld:?}"
    );
    // A pour keeps its own clearance (#123).
    assert!(!unheld.iter().any(|p| p.as_str().unwrap().contains("Poly")));
    compiles(&plan.lines.join("\n"));
}

/// The implied zeros for pairs with a hole, in their order: no value keys
/// zero them, a table key (even empty) replaces those zeros, and no
/// `IGNOREPADTOPADCLEARANCEINFOOTPRINT` key zeros them again.
#[test]
fn hole_pairs_take_the_implied_zeros_in_order() {
    let values = |rest: &str| {
        let doc = board_with(&[clear("B", 1, "All", "All", rest)]);
        let rule = &doc.rules.rules[0];
        let generic = generic_mils(rule).unwrap();
        Values::of(rule, generic, pair_table(rule).unwrap())
    };
    // No value keys, no table: a hole pair is 0, the others 10 mil.
    let v = values("|IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE");
    assert_eq!(v.pair("Hole", "Track"), 0.0);
    assert_eq!(v.pair("Via", "Track"), 10.0);
    // An empty table, present: a hole pair takes the generic value.
    let v = values("|IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE|OBJECTCLEARANCES=");
    assert_eq!(v.pair("Hole", "Track"), 10.0);
    // A listed hole pair keeps its value while the ignore key is there.
    let v = values(
        "|GAP=8mil|IGNOREPADTOPADCLEARANCEINFOOTPRINT=FALSE|OBJECTCLEARANCES=ClearanceObj_Hole-ClearanceObj_Via:120000",
    );
    assert_eq!(v.pair("Via", "Hole"), 12.0);
    assert_eq!(v.pair("Hole", "Track"), 8.0);
    // With the ignore key absent, every hole pair is 0 again.
    let v = values("|GAP=8mil|OBJECTCLEARANCES=ClearanceObj_Hole-ClearanceObj_Via:120000");
    assert_eq!(v.pair("Via", "Hole"), 0.0);
    assert_eq!(v.pair("Via", "Track"), 8.0);
}

/// A pair table that does not read, or repeats a pair, keeps the rule's
/// own value for every pair and is said.
#[test]
fn an_unread_pair_table_is_said() {
    for table in [
        "ClearanceObj_Track-ClearanceObj_Via:abc",
        "ClearanceObj_Track-ClearanceObj_Via:1;ClearanceObj_Via-ClearanceObj_Track:2",
        "Track-Via:100000",
    ] {
        let rest = format!("|GAP=10mil|OBJECTCLEARANCES={table}");
        let plan = plan(&board_with(&[clear("B", 1, "All", "All", &rest)]));
        assert!(plan.lines.is_empty(), "{table}: {:?}", plan.lines);
        assert_eq!(codes(&plan), ["pcb.clearance_pairs_unread"], "{table}");
    }
    let bad = plan(&board_with(&[clear("B", 1, "All", "All", "|GAP=wide")]));
    assert_eq!(bad.board_mm, None);
    assert_eq!(codes(&bad), ["pcb.clearance_rule_unread"]);
}

/// Same-net rules are not carried; any-net and adjacent-layer rules are
/// carried for what Signex checks and said.
#[test]
fn net_scope_and_layer_kind_are_said() {
    let same = "|RULEKIND=Clearance|ENABLED=TRUE|NETSCOPE=SameNetOnly|NAME=Same|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=3mil|";
    let any = "|RULEKIND=Clearance|ENABLED=TRUE|NETSCOPE=AnyNet|LAYERKIND=AdjacentLayer|NAME=Any|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=9mil|";
    let plan = plan(&board_with(&[same.to_string(), any.to_string()]));
    assert!((plan.board_mm.unwrap() - 0.2286).abs() < 1e-9);
    assert_eq!(
        codes(&plan),
        [
            "pcb.clearance_same_net",
            "pcb.clearance_any_net",
            "pcb.clearance_adjacent_layer"
        ]
    );
}

/// A disabled rule takes no part.
#[test]
fn a_disabled_rule_takes_no_part() {
    let off = "|RULEKIND=Clearance|ENABLED=FALSE|NAME=Off|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=30mil|";
    let plan = plan(&board_with(&[
        off.to_string(),
        clear("On", 2, "All", "All", "|GAP=12mil"),
    ]));
    assert!((plan.board_mm.unwrap() - 0.3048).abs() < 1e-9);
    assert!(plan.notes.is_empty(), "{:?}", codes(&plan));
}

/// The board's net classes become the project's by the board's net names;
/// a repeated name is left out and said; built-in classes are not written.
#[test]
fn net_classes_become_the_projects() {
    let mut doc = board_with(&[]);
    doc.classes.classes.push(class("power", &["X"]));
    let mut report = Report::default();
    let classes = project_net_classes(&doc, &mut report);
    let names: Vec<_> = classes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["POWER", "SIGNALS"]);
    assert_eq!(classes[0].nets, ["GND", "VCC"]);
    let said: Vec<_> = report.items().iter().map(|i| i.code).collect();
    assert_eq!(said, ["pcb.net_class_repeated"]);
}

/// The project's rule text holds the outline clearance line and the
/// clearance lines, and Signex compiles all of it; a board with neither
/// writes none.
#[test]
fn the_projects_rule_text_compiles() {
    let outline = "|RULEKIND=BoardOutlineClearance|ENABLED=TRUE|NAME=Edge|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=15mil|";
    let doc = board_with(&[
        outline.to_string(),
        clear("Net", 1, "InNet('VCC')", "All", "|GAP=25mil"),
        clear(
            "Board",
            2,
            "All",
            "All",
            "|GAP=10mil|IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE|OBJECTCLEARANCES=ClearanceObj_SMDPad-ClearanceObj_THPad:150000",
        ),
    ]);
    let mut report = Report::default();
    let text = project_rule_text(&doc, &mut report).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(
        text.starts_with("rule board_outline_clearance on edge"),
        "{text}"
    );
    compiles(&text);

    let none = board_with(&[clear("Board", 1, "All", "All", "|GAP=10mil")]);
    assert_eq!(project_rule_text(&none, &mut Report::default()), None);
}

/// A board imported alone says once how many rule lines and classes no
/// project holds; a board with neither says nothing.
#[test]
fn a_board_alone_says_what_no_project_holds() {
    let doc = board_with(&[
        clear("Net", 1, "InNet('VCC')", "All", "|GAP=25mil"),
        clear("Board", 2, "All", "All", "|GAP=10mil"),
    ]);
    let mut report = Report::default();
    report_clearance_rules_without_project(&doc, &mut report);
    let items = report.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].code, "pcb.clearance_no_project");
    assert_eq!(items[0].detail["rule_lines"], 1);
    assert_eq!(items[0].detail["net_classes"], 2);

    let mut bare = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    bare.classes = Classes::default();
    let mut report = Report::default();
    report_clearance_rules_without_project(&bare, &mut report);
    assert!(report.items().is_empty());
}
