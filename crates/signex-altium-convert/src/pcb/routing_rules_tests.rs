//! #155: the board's width, routing via and hole size rules.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_classes::{Class, Classes, NET_CLASS};
use altium_format::pcb_rules::{Rule, Rules};

use super::*;
use crate::report::Report;

/// A board with nets GND, VCC and SIG, classes POWER (GND, VCC) and
/// SIGNALS (SIG), and `rules`.
fn board_with(rules: &[String]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.nets = vec!["GND".into(), "VCC".into(), "SIG".into()];
    let class = |name: &str, members: &[&str]| Class {
        name: name.into(),
        kind: NET_CLASS,
        members: members.iter().map(|m| m.to_string()).collect(),
        superclass: false,
    };
    doc.classes = Classes {
        classes: vec![class("POWER", &["GND", "VCC"]), class("SIGNALS", &["SIG"])],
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

/// An enabled rule of `kind`: name, priority, first scope and its fields.
fn rule(kind: &str, name: &str, priority: u32, scope: &str, rest: &str) -> String {
    format!(
        "|RULEKIND={kind}|ENABLED=TRUE|NAME={name}|PRIORITY={priority}|SCOPE1EXPRESSION={scope}|SCOPE2EXPRESSION=All{rest}|"
    )
}

fn width(name: &str, priority: u32, scope: &str, rest: &str) -> String {
    rule("Width", name, priority, scope, rest)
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

/// Each `code` note's limit, source rule and Signex rule.
fn read_apart(plan: &Plan, code: &str) -> Vec<(String, String, String)> {
    (plan.notes.iter())
        .filter(|n| n.0 == code)
        .map(|n| {
            let s = |k: &str| n.2[k].as_str().unwrap_or("").to_string();
            (s("limit"), s("rule"), s("signex_rule"))
        })
        .collect()
}

fn near(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 1e-9)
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
    assert_eq!(
        compiled.rules.len() + compiled.disabled,
        text.lines().count(),
        "{text}"
    );
}

/// A board-wide width rule sets the setup's minimum and preferred width,
/// and is written as a board-wide line too, as Signex checks only written
/// limits.
#[test]
fn a_board_wide_width_rule_sets_the_setup_and_writes_a_line() {
    let doc = board_with(&[width(
        "Board",
        1,
        "All",
        "|MINLIMIT=8mil|MAXLIMIT=20mil|PREFEREDWIDTH=12mil",
    )]);
    let plan = plan(&doc);
    assert!(near(plan.track_min_width, 0.2032));
    assert!(near(plan.trace_width, 0.3048));
    assert_eq!(
        plan.lines,
        ["rule track_board on track require width >= 0.2032mm and width <= 0.508mm then error"]
    );
    assert!(codes(&plan).is_empty(), "{:?}", codes(&plan));

    let mut report = Report::default();
    let board = crate::pcb::convert_document(&doc, "t.PcbDoc", &mut report).unwrap();
    let setup = board.setup.unwrap();
    assert!((setup.track_min_width - 0.2032).abs() < 1e-9);
    assert!((setup.trace_width - 0.3048).abs() < 1e-9);
    compiles(&plan.lines.join("\n"));
}

/// Rules for a net and a class become lines; a class rule's preferred
/// width goes to the net class; Signex reads them as the source does.
#[test]
fn scoped_width_rules_become_lines_and_class_widths() {
    let doc = board_with(&[
        width("Gnd", 1, "InNet('GND')", "|MINLIMIT=6mil|MAXLIMIT=15mil"),
        width(
            "Power",
            2,
            "InNetClass('POWER')",
            "|MINLIMIT=12mil|MAXLIMIT=30mil|PREFEREDWIDTH=20mil",
        ),
        width("Board", 3, "All", "|MINLIMIT=10mil|MAXLIMIT=10mil"),
    ]);
    let plan = plan(&doc);
    assert_eq!(
        plan.lines,
        [
            "rule track_gnd on track when net == \"GND\" require width >= 0.1524mm and width <= 0.381mm then error",
            "rule track_power on track when class == \"POWER\" require width >= 0.3048mm and width <= 0.762mm then error",
            "rule track_board on track require width >= 0.254mm and width <= 0.254mm then error",
        ]
    );
    assert!(near(plan.classes["power"].trace_width, 0.508));
    assert!(read_apart(&plan, "pcb.rule_stricter").is_empty());
    assert!(read_apart(&plan, "pcb.rule_looser").is_empty());
    compiles(&plan.lines.join("\n"));

    let classes = crate::pcb::project_net_classes(&doc, &mut Report::default());
    assert!((classes[0].trace_width - 0.508).abs() < 1e-9);
}

/// A net rule below a class rule holding the net: the source applies the
/// class rule, Signex the net's own, for each limit.
#[test]
fn a_net_width_rule_below_its_class_rule_reads_looser() {
    let plan = plan(&board_with(&[
        width(
            "Power",
            1,
            "InNetClass('POWER')",
            "|MINLIMIT=12mil|MAXLIMIT=30mil",
        ),
        width("Gnd", 2, "InNet('GND')", "|MINLIMIT=6mil|MAXLIMIT=40mil"),
        width("Board", 3, "All", "|MINLIMIT=10mil|MAXLIMIT=50mil"),
    ]));
    let looser = read_apart(&plan, "pcb.rule_looser");
    let row = |limit: &str| (limit.to_string(), "Power".to_string(), "Gnd".to_string());
    assert_eq!(looser, [row("width >="), row("width <=")]);
    assert!(read_apart(&plan, "pcb.rule_stricter").is_empty());
}

/// A board-wide via rule sets the setup's minimums and preferred sizes and
/// writes a line; its largest sizes are said.
#[test]
fn a_board_wide_via_rule_sets_the_setup() {
    let plan = plan(&board_with(&[rule(
        "RoutingVias",
        "Vias",
        1,
        "All",
        "|MINWIDTH=20mil|WIDTH=24mil|MAXWIDTH=40mil|MINHOLEWIDTH=10mil|HOLEWIDTH=12mil|MAXHOLEWIDTH=20mil",
    )]));
    assert!(near(plan.via_min_diameter, 0.508));
    assert!(near(plan.via_diameter, 0.6096));
    assert!(near(plan.via_min_drill, 0.254));
    assert!(near(plan.via_drill, 0.3048));
    assert_eq!(
        plan.lines,
        ["rule via_vias on via require diameter >= 0.508mm and drill >= 0.254mm then error"]
    );
    assert_eq!(
        note(&plan, "pcb.via_rule_max")["fields"],
        serde_json::json!(["MAXWIDTH", "MAXHOLEWIDTH"])
    );
    compiles(&plan.lines.join("\n"));
}

/// Hole size rules: absolute limits as a line, a bound of 0 left out, a
/// rule in percent said and written nowhere.
#[test]
fn hole_size_rules() {
    let plan = plan(&board_with(&[
        rule(
            "HoleSize",
            "Zero",
            1,
            "InNet('GND')",
            "|MINLIMIT=0mil|MAXLIMIT=40mil",
        ),
        rule(
            "HoleSize",
            "Percent",
            2,
            "InNet('VCC')",
            "|ABSOLUTEVALUES=FALSE|MINPERCENT=20|MAXPERCENT=80",
        ),
        rule(
            "HoleSize",
            "Board",
            3,
            "All",
            "|MINLIMIT=4mil|MAXLIMIT=200mil",
        ),
    ]));
    assert_eq!(
        plan.lines,
        [
            "rule hole_zero on hole when net == \"GND\" require diameter <= 1.016mm then error",
            "rule hole_board on hole require diameter >= 0.1016mm and diameter <= 5.08mm then error",
        ]
    );
    assert_eq!(note(&plan, "pcb.hole_rule_percent")["rule"], "Percent");
    // GND's rule checks no minimum; Signex takes the board-wide one for
    // that limit alone.
    let stricter = read_apart(&plan, "pcb.rule_stricter");
    let row = (
        "diameter >=".to_string(),
        "Zero".to_string(),
        "Board".to_string(),
    );
    assert_eq!(stricter, [row]);
    assert!(read_apart(&plan, "pcb.rule_looser").is_empty());
    // VCC is checked in percent in the source; Signex takes both limits
    // from the board-wide rule.
    let replaced = read_apart(&plan, "pcb.hole_rule_percent_replaced");
    let row = |limit: &str| {
        (
            limit.to_string(),
            "Percent".to_string(),
            "Board".to_string(),
        )
    };
    assert_eq!(replaced, [row("diameter >="), row("diameter <=")]);
    compiles(&plan.lines.join("\n"));
}

/// A width or via limit written as 0 is no limit in the source: where
/// Signex takes the board-wide one's instead, it is said.
#[test]
fn a_limit_written_as_0_is_compared_as_no_limit() {
    let plan = plan(&board_with(&[
        width("Free", 1, "InNet('GND')", "|MINLIMIT=0mil|MAXLIMIT=20mil"),
        rule(
            "RoutingVias",
            "Free Vias",
            1,
            "InNet('GND')",
            "|MINWIDTH=0mil|MINHOLEWIDTH=10mil",
        ),
        width("Board", 2, "All", "|MINLIMIT=6mil|MAXLIMIT=20mil"),
        rule(
            "RoutingVias",
            "Vias",
            2,
            "All",
            "|MINWIDTH=20mil|MINHOLEWIDTH=8mil",
        ),
    ]));
    let row =
        |limit: &str, rule: &str, by: &str| (limit.to_string(), rule.to_string(), by.to_string());
    assert_eq!(
        read_apart(&plan, "pcb.rule_stricter"),
        [
            row("width >=", "Free", "Board"),
            row("diameter >=", "Free Vias", "Vias"),
        ]
    );
    let free = note(&plan, "pcb.rule_stricter");
    assert_eq!(free["net"], "GND");
    assert_eq!(free["source_mm"], Value::Null);
    compiles(&plan.lines.join("\n"));
}

/// Scoped via rules become lines for a net and a class, and compile.
#[test]
fn scoped_via_rules_become_lines() {
    let plan = plan(&board_with(&[
        rule(
            "RoutingVias",
            "Gnd",
            1,
            "InNet('GND')",
            "|MINWIDTH=30mil|MINHOLEWIDTH=15mil",
        ),
        rule(
            "RoutingVias",
            "Power",
            2,
            "InNetClass('POWER')",
            "|MINWIDTH=24mil|MINHOLEWIDTH=12mil",
        ),
        rule(
            "RoutingVias",
            "Vias",
            3,
            "All",
            "|MINWIDTH=20mil|MINHOLEWIDTH=10mil",
        ),
    ]));
    assert_eq!(
        plan.lines,
        [
            "rule via_gnd on via when net == \"GND\" require diameter >= 0.762mm and drill >= 0.381mm then error",
            "rule via_power on via when class == \"POWER\" require diameter >= 0.6096mm and drill >= 0.3048mm then error",
            "rule via_vias on via require diameter >= 0.508mm and drill >= 0.254mm then error",
        ]
    );
    compiles(&plan.lines.join("\n"));
}

/// A disabled width rule keeps its lines for one layer; a hole size rule
/// whose `ABSOLUTEVALUES` does not read is not carried.
#[test]
fn a_disabled_rule_keeps_its_layer_lines_and_an_unread_mode_is_said() {
    let off = "|RULEKIND=Width|ENABLED=FALSE|NAME=Off|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|MINLIMIT=6mil|MAXLIMIT=12mil|TOPLAYER_MINWIDTH=8mil|";
    let plan = plan(&board_with(&[
        off.to_string(),
        rule(
            "HoleSize",
            "Odd",
            1,
            "All",
            "|ABSOLUTEVALUES=MAYBE|MINLIMIT=4mil",
        ),
    ]));
    assert_eq!(
        plan.lines,
        [
            "disabled rule track_off on track when net == \"GND\" require width >= 0.1524mm and width <= 0.3048mm then error",
            "disabled rule track_off_topcopper on track when net == \"GND\" and layer == TopCopper require width >= 0.2032mm and width <= 0.3048mm then error",
        ]
    );
    let unread = note(&plan, "pcb.rule_value_unread");
    assert_eq!(unread["rule"], "Odd");
    assert_eq!(unread["field"], "ABSOLUTEVALUES");
    compiles(&plan.lines.join("\n"));
}

/// A hole size rule whose `ABSOLUTEVALUES` does not read still ranks
/// above the rules below it in the source; Signex takes its nets' limits
/// from the next written rule, and that is said, as for a rule in
/// percent.
#[test]
fn nets_under_an_unread_hole_mode_take_the_next_rule() {
    let plan = plan(&board_with(&[
        rule(
            "HoleSize",
            "Odd",
            1,
            "InNet('GND')",
            "|ABSOLUTEVALUES=MAYBE|MINLIMIT=4mil",
        ),
        rule(
            "HoleSize",
            "Board",
            2,
            "All",
            "|MINLIMIT=4mil|MAXLIMIT=200mil",
        ),
    ]));
    assert_eq!(
        plan.lines,
        ["rule hole_board on hole require diameter >= 0.1016mm and diameter <= 5.08mm then error"]
    );
    let row = |limit: &str| (limit.to_string(), "Odd".to_string(), "Board".to_string());
    assert_eq!(
        read_apart(&plan, "pcb.hole_rule_percent_replaced"),
        [row("diameter >="), row("diameter <=")]
    );
    let said = (plan.notes.iter())
        .find(|n| n.0 == "pcb.hole_rule_percent_replaced")
        .unwrap();
    assert!(
        said.1.contains("whose ABSOLUTEVALUES does not read"),
        "{}",
        said.1
    );
    assert_eq!(said.2["net"], "GND");
    compiles(&plan.lines.join("\n"));
}

/// A minimum above the maximum is refused by the rule text: neither is
/// written, and it is said.
#[test]
fn a_minimum_above_the_maximum_is_said() {
    let plan = plan(&board_with(&[
        width(
            "Upside",
            1,
            "InNet('GND')",
            "|MINLIMIT=20mil|MAXLIMIT=10mil",
        ),
        width("Board", 2, "All", "|MINLIMIT=10mil|MAXLIMIT=10mil"),
    ]));
    assert_eq!(note(&plan, "pcb.rule_min_above_max")["rule"], "Upside");
    assert!(!plan.lines.iter().any(|l| l.contains("track_upside")));
}

/// Per-layer widths on a layer of the board are written for that layer;
/// a layer the board does not have is left out.
#[test]
fn per_layer_widths_become_layer_lines() {
    let doc = board_with(&[
        width(
            "Power",
            1,
            "InNetClass('POWER')",
            "|MINLIMIT=12mil|MAXLIMIT=30mil|TOPLAYER_MINWIDTH=8mil|TOPLAYER_MAXWIDTH=30mil|MIDLAYER5_MINWIDTH=3mil",
        ),
        width(
            "Board",
            2,
            "All",
            "|MINLIMIT=8mil|MAXLIMIT=20mil|TopLayer_MinWidth=6mil",
        ),
    ]);
    let plan = plan(&doc);
    assert_eq!(
        plan.lines,
        [
            "rule track_power on track when class == \"POWER\" require width >= 0.3048mm and width <= 0.762mm then error",
            "rule track_power_topcopper on track when class == \"POWER\" and layer == TopCopper require width >= 0.2032mm and width <= 0.762mm then error",
            "rule track_board on track require width >= 0.2032mm and width <= 0.508mm then error",
            "rule track_board_topcopper on track when layer == TopCopper require width >= 0.1524mm and width <= 0.508mm then error",
        ]
    );
    assert!(read_apart(&plan, "pcb.rule_stricter").is_empty());
    assert!(read_apart(&plan, "pcb.rule_looser").is_empty());
    compiles(&plan.lines.join("\n"));
}

/// Disabled rules: one for a net is written disabled, a board-wide one is
/// said; a rule of unknown rank is said and left out; a rule below the
/// board-wide one never applies.
#[test]
fn disabled_unknown_and_shadowed_rules() {
    let off = "|RULEKIND=Width|ENABLED=FALSE|NAME=Off|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|MINLIMIT=6mil|MAXLIMIT=12mil|";
    let off_board = "|RULEKIND=Width|ENABLED=FALSE|NAME=Off Board|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|";
    let maybe = "|RULEKIND=Width|ENABLED=MAYBE|NAME=Maybe|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|";
    let plan = plan(&board_with(&[
        off.to_string(),
        off_board.to_string(),
        maybe.to_string(),
        width("Board", 3, "All", "|MINLIMIT=8mil|MAXLIMIT=20mil"),
        width("Below", 4, "InNet('SIG')", "|MINLIMIT=8mil|MAXLIMIT=30mil"),
    ]));
    assert!(
        plan.lines.contains(
            &"disabled rule track_off on track when net == \"GND\" require width >= 0.1524mm and width <= 0.3048mm then error"
                .to_string()
        ),
        "{:?}",
        plan.lines
    );
    assert_eq!(note(&plan, "pcb.rule_disabled")["rule"], "Off Board");
    assert_eq!(note(&plan, "pcb.rule_uncertain")["rule"], "Maybe");
    let shadowed = note(&plan, "pcb.rule_shadowed");
    assert_eq!(shadowed["rule"], "Below");
    assert_eq!(shadowed["by"], "Board");
    compiles(&plan.lines.join("\n"));
}

/// A board-wide rule equal to Signex's defaults is said, and its line is
/// still written, so Signex checks it.
#[test]
fn a_board_wide_rule_at_the_defaults_is_said_and_written() {
    let plan = plan(&board_with(&[width(
        "Board",
        1,
        "All",
        "|MINLIMIT=0.1mm|MAXLIMIT=1mm|PREFEREDWIDTH=0.25mm",
    )]));
    assert_eq!(codes(&plan), ["pcb.rule_default"]);
    assert_eq!(plan.lines.len(), 1);
}

/// A board imported alone says once that its rule lines have no project
/// and that Signex does not check the setup's minimums; a board with no
/// such rule says nothing.
#[test]
fn a_board_alone_says_what_is_not_checked() {
    let doc = board_with(&[width("Board", 1, "All", "|MINLIMIT=8mil|MAXLIMIT=20mil")]);
    let mut report = Report::default();
    report_without_project(&doc, &mut report);
    let items = report.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].code, "pcb.rule_no_project");
    assert_eq!(items[0].detail["rule_lines"], 1);
    assert_eq!(items[0].detail["setup_minimums"], true);

    let mut report = Report::default();
    report_without_project(&board_with(&[]), &mut report);
    assert!(report.items().is_empty());
}

/// The project's rule text carries the width, via and hole lines after
/// the clearance ones, and compiles.
#[test]
fn the_projects_rule_text_holds_these_lines() {
    let doc = board_with(&[
        "|RULEKIND=Clearance|ENABLED=TRUE|NETSCOPE=DifferentNets|NAME=Clear|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|GAP=20mil|".to_string(),
        width("Board", 1, "All", "|MINLIMIT=8mil|MAXLIMIT=20mil"),
        rule("RoutingVias", "Vias", 1, "InNetClass('POWER')", "|MINWIDTH=20mil|MINHOLEWIDTH=10mil|WIDTH=24mil|HOLEWIDTH=12mil"),
        rule("HoleSize", "Holes", 1, "All", "|MINLIMIT=4mil|MAXLIMIT=200mil"),
    ]);
    let text = crate::pcb::project_rule_text(&doc, &mut Report::default()).unwrap();
    let names: Vec<&str> = text.lines().map(|l| l.split(' ').nth(1).unwrap()).collect();
    let (clearance, rest) = names.split_at(names.len() - 3);
    assert!(!clearance.is_empty(), "{text}");
    assert!(
        clearance.iter().all(|n| n.starts_with("clearance_")),
        "{text}"
    );
    assert_eq!(rest, ["track_board", "via_vias", "hole_holes"]);
    compiles(&text);
}
