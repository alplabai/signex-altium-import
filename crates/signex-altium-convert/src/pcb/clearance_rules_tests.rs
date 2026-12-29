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
/// applied with no error, or kept as written disabled.
fn compiles(text: &str) {
    let compiled = signex_drc_dsl::compile(text);
    assert!(!compiled.unparsed, "does not parse: {text}");
    let errors: Vec<_> = (compiled.diagnostics.iter())
        .filter(|d| matches!(d.level, signex_drc_dsl::Level::Error))
        .collect();
    assert!(errors.is_empty(), "{errors:?} in {text}");
    assert_eq!(compiled.not_applied, 0, "{text}");
    let disabled = text.lines().filter(|l| l.starts_with("disabled ")).count();
    assert_eq!(compiled.disabled, disabled, "{text}");
    assert_eq!(
        compiled.rules.len() + compiled.disabled,
        text.lines().count(),
        "{text}"
    );
}

/// The source rule and the rule Signex applies of each note `code` says
/// between two nets.
fn read_apart(plan: &Plan, code: &str) -> Vec<(String, String)> {
    (plan.notes.iter())
        .filter(|n| n.0 == code && n.2.get("signex_rule").is_some())
        .map(|n| {
            let name = |k: &str| n.2[k].as_str().unwrap_or("").to_string();
            (name("rule"), name("signex_rule"))
        })
        .collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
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

/// A net rule below a class rule holding the net: the source applies the
/// class rule to the net, Signex the net's own, which asks less. A rule
/// equal to the board whose nets no other rule covers writes no line.
#[test]
fn where_signex_differs_is_said() {
    let doc = board_with(&[
        clear("Power", 1, "InNetClass('POWER')", "All", "|GAP=20mil"),
        clear("Gnd", 2, "InNet('GND')", "All", "|GAP=5mil"),
        clear("Same", 3, "InNet('SIG')", "All", "|GAP=10mil"),
        clear("Board", 4, "All", "All", "|GAP=10mil"),
    ]);
    let plan = plan(&doc);
    // GND with copper of no net, and GND with SIG.
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_looser"),
        [pair("Power", "Board"), pair("Power", "Same")]
    );
    assert!(read_apart(&plan, "pcb.clearance_rule_stricter").is_empty());
    assert_eq!(note(&plan, "pcb.clearance_rule_redundant")["rule"], "Same");
    assert_eq!(plan.lines.len(), 2, "{:?}", plan.lines);
    compiles(&plan.lines.join("\n"));
}

/// Two rules for different nets: between them the source applies the
/// higher one, Signex the larger.
#[test]
fn rules_for_two_nets_take_the_larger_in_signex() {
    let plan = plan(&board_with(&[
        clear("Gnd", 1, "InNet('GND')", "All", "|GAP=5mil"),
        clear("Sig", 2, "InNet('SIG')", "All", "|GAP=20mil"),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_stricter"),
        [pair("Gnd", "Board"), pair("Gnd", "Sig")]
    );
    assert!(read_apart(&plan, "pcb.clearance_rule_looser").is_empty());
}

/// A pair of classes below a rule for one of them: the source applies the
/// class rule, Signex ranks the pair above it.
#[test]
fn a_class_pair_below_its_class_rule_is_said() {
    let plan = plan(&board_with(&[
        clear("Power", 1, "InNetClass('POWER')", "All", "|GAP=20mil"),
        clear(
            "Pair",
            2,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            "|GAP=30mil",
        ),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_stricter"),
        [pair("Power", "Pair")]
    );
    assert!(read_apart(&plan, "pcb.clearance_rule_looser").is_empty());
    compiles(&plan.lines.join("\n"));
}

/// A net rule below a pair of classes holding the net: between the classes
/// both read the pair (in Signex the other side takes it, as a pair of
/// classes covers a side in either order); against the net's own class
/// the source applies the net rule and Signex keeps the board's on the
/// other side.
#[test]
fn a_net_rule_against_a_class_pair_holding_it_is_said() {
    let plan = plan(&board_with(&[
        clear(
            "Pair",
            1,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            "|GAP=30mil",
        ),
        clear("Gnd", 2, "InNet('GND')", "All", "|GAP=5mil"),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert!(read_apart(&plan, "pcb.clearance_rule_looser").is_empty());
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_stricter"),
        [pair("Gnd", "Board")]
    );
}

/// A class rule on the pair's second class, above the pair: the source
/// applies the class rule, Signex the pair, which covers both sides.
#[test]
fn a_class_pair_below_a_rule_for_its_second_class_reads_looser() {
    let plan = plan(&board_with(&[
        clear("Sig", 1, "InNetClass('SIGNALS')", "All", "|GAP=30mil"),
        clear(
            "Pair",
            2,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            "|GAP=5mil",
        ),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_looser"),
        [pair("Sig", "Pair")]
    );
    assert!(read_apart(&plan, "pcb.clearance_rule_stricter").is_empty());
}

/// A class pair above a rule for its second class: both read the pair
/// between the classes, so nothing is said.
#[test]
fn a_class_pair_above_a_rule_for_its_second_class_reads_alike() {
    let plan = plan(&board_with(&[
        clear(
            "Pair",
            1,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            "|GAP=30mil",
        ),
        clear("Sig", 2, "InNetClass('SIGNALS')", "All", "|GAP=40mil"),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert!(read_apart(&plan, "pcb.clearance_rule_looser").is_empty());
    assert!(read_apart(&plan, "pcb.clearance_rule_stricter").is_empty());
}

/// Past the cap of ways the nets read, the comparison is said and left.
#[test]
fn too_many_ways_of_reading_are_said_once() {
    let nets: Vec<String> = (0..600).map(|i| format!("N{i}")).collect();
    let mut rules: Vec<String> = (nets.iter().enumerate())
        .map(|(i, n)| {
            clear(
                n,
                i as u32 + 1,
                &format!("InNet('{n}')"),
                "All",
                "|GAP=20mil",
            )
        })
        .collect();
    rules.push(clear("Board", 700, "All", "All", "|GAP=10mil"));
    let mut doc = board_with(&rules);
    doc.nets = nets;
    let plan = plan(&doc);
    let skipped: Vec<_> = (plan.notes.iter())
        .filter(|n| n.0 == "pcb.clearance_reading_skipped")
        .collect();
    assert_eq!(skipped.len(), 1);
    assert!(read_apart(&plan, "pcb.clearance_rule_stricter").is_empty());
}

/// A rule equal to the board still writes its line where another rule
/// covers some of its nets: else Signex would apply that one.
#[test]
fn a_rule_equal_to_the_board_is_written_where_another_covers_its_nets() {
    let plan = plan(&board_with(&[
        clear("Gnd", 1, "InNet('GND')", "All", "|GAP=10mil"),
        clear("Power", 2, "InNetClass('POWER')", "All", "|GAP=20mil"),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert!(!codes(&plan).contains(&"pcb.clearance_rule_redundant"));
    assert_eq!(
        plan.lines[0],
        "rule clearance_gnd on clearance when net == \"GND\" require clearance >= 0.254mm then error"
    );
    // Between GND and VCC Signex still keeps POWER's side.
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_stricter"),
        [pair("Gnd", "Power")]
    );
    compiles(&plan.lines.join("\n"));
}

/// The nets of a class rule that a class listed before it also holds are
/// said by name: Signex gives them the earlier class.
#[test]
fn nets_in_an_earlier_class_are_said() {
    let mut doc = board_with(&[
        clear("Power", 1, "InNetClass('POWER')", "All", "|GAP=20mil"),
        clear("Board", 2, "All", "All", "|GAP=10mil"),
    ]);
    doc.classes.classes.insert(0, class(" FIRST ", &["GND"]));
    let plan = plan(&doc);
    let overlap = note(&plan, "pcb.clearance_class_overlap");
    assert_eq!(overlap["class"], "POWER");
    assert_eq!(overlap["earlier"], "FIRST");
    assert_eq!(overlap["nets"], serde_json::json!(["GND"]));
    // So between GND and copper of no net Signex keeps the board's.
    assert_eq!(
        read_apart(&plan, "pcb.clearance_rule_looser"),
        [pair("Power", "Board")]
    );
}

/// A pair of classes reads the same in either order: the second rule for
/// it never applies, and the line names them in one order.
#[test]
fn a_class_pair_reads_the_same_either_way() {
    let plan = plan(&board_with(&[
        clear(
            "Sp",
            1,
            "InNetClass('SIGNALS')",
            "InNetClass('POWER')",
            "|GAP=30mil",
        ),
        clear(
            "Ps",
            2,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            "|GAP=40mil",
        ),
        clear("Board", 3, "All", "All", "|GAP=10mil"),
    ]));
    assert_eq!(
        plan.lines,
        [
            "rule clearance_sp on clearance when class == \"POWER\" and other_class == \"SIGNALS\" require clearance >= 0.762mm then error"
        ]
    );
    let shadowed = note(&plan, "pcb.clearance_rule_shadowed");
    assert_eq!(shadowed["rule"], "Ps");
    assert_eq!(shadowed["by"], "Sp");
}

/// A rule's object-pair value asking less than the board's is said: Signex
/// keeps the larger side.
#[test]
fn an_object_pair_value_below_the_board_is_said() {
    let pairs = "|GAP=20mil|IGNOREPADTOPADCLEARANCEINFOOTPRINT=FALSE|OBJECTCLEARANCES=\
        ClearanceObj_Track-ClearanceObj_Via:50000;ClearanceObj_Arc-ClearanceObj_Via:50000";
    let plan = plan(&board_with(&[
        clear("Gnd", 1, "InNet('GND')", "All", pairs),
        clear("Board", 2, "All", "All", "|GAP=10mil"),
    ]));
    let stricter = note(&plan, "pcb.clearance_rule_stricter");
    assert_eq!(stricter["rule"], "Gnd");
    assert_eq!(stricter["pair"], "track-via");
    assert!((stricter["board_mm"].as_f64().unwrap() - 0.254).abs() < 1e-9);
    compiles(&plan.lines.join("\n"));
}

/// A value over what the rule text holds is said and writes no line; the
/// setting with no settled meaning is said.
#[test]
fn a_value_past_the_rule_text_and_the_pad_setting_are_said() {
    let plan = plan(&board_with(&[
        clear("Huge", 1, "InNet('GND')", "All", "|GAP=5000mil"),
        clear(
            "Board",
            2,
            "All",
            "All",
            "|GAP=10mil|IGNOREPADTOPADCLEARANCEINFOOTPRINT=TRUE",
        ),
    ]));
    assert!(plan.lines.is_empty(), "{:?}", plan.lines);
    assert_eq!(note(&plan, "pcb.clearance_rule_too_large")["rule"], "Huge");
    assert_eq!(
        note(&plan, "pcb.clearance_ignore_pad_to_pad")["rule"],
        "Board"
    );
}

/// Every kind of line the plan writes compiles together: each scope with
/// its object pairs, a class pair with pairs, a disabled rule, and names
/// that are empty or not ASCII.
#[test]
fn every_kind_of_line_compiles() {
    let pairs = |gap: &str| {
        format!(
            "|GAP={gap}|IGNOREPADTOPADCLEARANCEINFOOTPRINT=FALSE|OBJECTCLEARANCES=\
             ClearanceObj_Track-ClearanceObj_Via:500000;ClearanceObj_Arc-ClearanceObj_Via:500000;\
             ClearanceObj_SMDPad-ClearanceObj_THPad:450000;ClearanceObj_Track-ClearanceObj_Track:400000;\
             ClearanceObj_Arc-ClearanceObj_Arc:400000;ClearanceObj_Arc-ClearanceObj_Track:400000"
        )
    };
    let accented = format!("R{}gle", char::from_u32(0xE8).unwrap());
    let off = "|RULEKIND=Clearance|ENABLED=FALSE|NAME=Off|PRIORITY=6|SCOPE1EXPRESSION=InNetClass('SIGNALS')|SCOPE2EXPRESSION=InNetClass('POWER')|GAP=60mil|";
    let plan = plan(&board_with(&[
        clear("Net", 1, "InNet('GND')", "All", &pairs("30mil")),
        clear("Class", 2, "InNetClass('POWER')", "All", &pairs("25mil")),
        clear(
            "Pair",
            3,
            "InNetClass('POWER')",
            "InNetClass('SIGNALS')",
            &pairs("35mil"),
        ),
        clear("", 4, "InNet('VCC')", "All", "|GAP=15mil"),
        clear(&accented, 5, "InNet('SIG')", "All", "|GAP=45mil"),
        off.to_string(),
        clear("Board", 7, "All", "All", &pairs("10mil")),
    ]));
    let has = |part: &str| plan.lines.iter().any(|l| l.contains(part));
    assert!(has("when net == \"GND\""), "{:?}", plan.lines);
    assert!(
        has("between track and via when class == \"POWER\" and other_class == \"SIGNALS\""),
        "{:?}",
        plan.lines
    );
    assert!(has("rule clearance_ on clearance when net == \"VCC\""));
    // The test record is UTF-8 bytes, which the reader takes as the
    // file's 8-bit code page: the accented letter reads as two characters,
    // each a `_` in the name.
    assert!(
        has("rule clearance_r__gle on clearance"),
        "{:?}",
        plan.lines
    );
    assert!(
        plan.lines
            .iter()
            .any(|l| l.starts_with("disabled rule clearance_off"))
    );
    assert!(has(
        "rule clearance_board_pad_pad on clearance between pad and pad require"
    ));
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
    // A pour keeps its own clearance against tracks (#123), but not
    // against holes and texts, which Signex does not measure by pairs.
    assert!(!unheld.contains(&serde_json::json!("Poly-Track")));
    assert!(
        unheld.contains(&serde_json::json!("Hole-Poly")),
        "{unheld:?}"
    );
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

/// A pair table that does not read, repeats a pair, or names an object
/// kind not known in its exact case keeps the rule's own value for every
/// pair and is said.
#[test]
fn an_unread_pair_table_is_said() {
    for table in [
        "ClearanceObj_Track-ClearanceObj_Via:abc",
        "ClearanceObj_Track-ClearanceObj_Via:1;ClearanceObj_Via-ClearanceObj_Track:2",
        "Track-Via:100000",
        "ClearanceObj_track-ClearanceObj_Via:100000",
        "ClearanceObj_Wire-ClearanceObj_Via:100000",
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

/// A disabled rule applies nowhere: one for a net is written disabled, a
/// board-wide one is said, as the board setup has no place for it.
#[test]
fn disabled_rules_are_written_disabled_or_said() {
    let off = "|RULEKIND=Clearance|ENABLED=FALSE|NAME=Off|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=30mil|";
    let off_net = "|RULEKIND=Clearance|ENABLED=FALSE|NAME=Off Net|PRIORITY=2|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|GAP=30mil|";
    let plan = plan(&board_with(&[
        off.to_string(),
        off_net.to_string(),
        clear("On", 3, "All", "All", "|GAP=12mil"),
    ]));
    assert!((plan.board_mm.unwrap() - 0.3048).abs() < 1e-9);
    assert_eq!(
        plan.lines,
        [
            "disabled rule clearance_off_net on clearance when net == \"GND\" require clearance >= 0.762mm then error"
        ]
    );
    assert_eq!(codes(&plan), ["pcb.clearance_rule_disabled"]);
    assert_eq!(note(&plan, "pcb.clearance_rule_disabled")["rule"], "Off");
    compiles(&plan.lines.join("\n"));
}

/// A rule whose `ENABLED` or `PRIORITY` does not read may rank anywhere:
/// it is not carried, and said.
#[test]
fn a_rule_of_unknown_rank_is_said() {
    let maybe = "|RULEKIND=Clearance|ENABLED=MAYBE|NAME=Maybe|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=30mil|";
    let unranked = format!(
        "{CLEAR}|NAME=Unranked|PRIORITY=high|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|GAP=30mil|"
    );
    let plan = plan(&board_with(&[
        maybe.to_string(),
        unranked,
        clear("On", 2, "All", "All", "|GAP=12mil"),
    ]));
    assert!((plan.board_mm.unwrap() - 0.3048).abs() < 1e-9);
    assert!(plan.lines.is_empty(), "{:?}", plan.lines);
    let uncertain: Vec<_> = (plan.notes.iter())
        .filter(|n| n.0 == "pcb.clearance_rule_uncertain")
        .map(|n| n.2["rule"].as_str().unwrap())
        .collect();
    assert_eq!(uncertain, ["Maybe", "Unranked"]);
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
