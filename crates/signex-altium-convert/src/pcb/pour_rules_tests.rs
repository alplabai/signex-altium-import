use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::{Rule, Rules};
use signex_types::pcb::{PCB_THERMAL_BRIDGE_MM, PCB_THERMAL_GAP_MM, Zone};

use super::*;
use crate::report::Report;

/// A board whose rules are `rules`, each a parameter block.
fn board_with(rules: &[&str]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.rules = Rules {
        rules: rules
            .iter()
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

/// A pour of net `net` with the importer's defaults, the rules applied.
fn applied(doc: &PcbDoc, net: &str) -> (Zone, Report) {
    let mut zone = crate::pcb::zone(doc, None, "TopCopper".into(), Vec::new());
    zone.fill_type = "pour".into();
    zone.clearance = 0.0;
    zone.net_name = net.into();
    let mut rules = PourRules::read(doc);
    rules.apply(&mut zone);
    let mut report = Report::default();
    rules.report(&mut report);
    (zone, report)
}

fn codes(report: &Report) -> Vec<&'static str> {
    report.items().iter().map(|i| i.code).collect()
}

fn detail<'a>(report: &'a Report, code: &str) -> &'a serde_json::Value {
    let item = report.items().iter().find(|i| i.code == code);
    &item.unwrap_or_else(|| panic!("no {code}")).detail
}

const CLEAR: &str = "|RULEKIND=Clearance|ENABLED=TRUE|NETSCOPE=DifferentNets";
const CONNECT: &str = "|RULEKIND=PolygonConnect|ENABLED=TRUE|NETSCOPE=AnyNet";
const OUTLINE: &str = "|RULEKIND=BoardOutlineClearance|ENABLED=TRUE|NETSCOPE=DifferentNets";

/// #123 point 1: the board-wide clearance rule sets the pour's clearance:
/// its own value when it lists no pour pairs, else the pour pairs' value;
/// a pour with no rule keeps deferring to the board (0).
#[test]
fn a_pour_keeps_the_clearance_its_rule_sets() {
    let plain = format!(
        "{CLEAR}|NAME=Clearance_2|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=3.937mil|OBJECTCLEARANCES=|"
    );
    let (zone, report) = applied(&board_with(&[&plain]), "0V");
    assert_eq!(zone.clearance, 0.1);
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let pairs: Vec<String> = COPPER_KINDS
        .iter()
        .map(|k| format!("ClearanceObj_{k}-ClearanceObj_Poly:80000"))
        .collect();
    let by_pair = format!(
        "{CLEAR}|NAME=Clearance|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=4mil|OBJECTCLEARANCES={};ClearanceObj_Poly-ClearanceObj_Hole:0|",
        pairs.join(";")
    );
    let (zone, report) = applied(&board_with(&[&by_pair]), "0V");
    assert_eq!(zone.clearance, 0.2032);
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let (zone, _) = applied(&board_with(&[]), "0V");
    assert_eq!(zone.clearance, 0.0);
}

/// #123 point 1: where the pour pairs differ by object kind the pour
/// keeps the widest, said once; a rule for some objects near the pour
/// only (above the board-wide one) is said and passed over; `InNet` of
/// the pour's own net against `All` decides like `All`.
#[test]
fn scoped_and_per_object_clearances_are_said() {
    let mixed = format!(
        "{CLEAR}|NAME=Mixed|PRIORITY=3|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=6mil|OBJECTCLEARANCES=ClearanceObj_Track-ClearanceObj_Poly:100000|"
    );
    let hv = format!(
        "{CLEAR}|NAME=HV|PRIORITY=1|SCOPE1EXPRESSION=InNet('+HV')|SCOPE2EXPRESSION=All|GAP=16mil|"
    );
    let (zone, report) = applied(&board_with(&[&mixed, &hv]), "GND");
    assert_eq!(zone.clearance, 0.254);
    assert_eq!(
        detail(&report, "pcb.pour_clearance_scoped")["rules"],
        serde_json::json!(["HV"])
    );
    let by_kind = detail(&report, "pcb.pour_clearance_by_object");
    assert_eq!(by_kind["narrowest_mm"], 0.1524);
    assert_eq!(by_kind["widest_mm"], 0.254);

    let (zone, report) = applied(&board_with(&[&mixed, &hv]), "+HV");
    assert_eq!(zone.clearance, 0.4064, "the pour's own net rule decides");
    assert!(!codes(&report).contains(&"pcb.pour_clearance_scoped"));
}

/// #123 point 2: a board-wide Direct connect joins pads solidly (no
/// relief); Relief takes the rule's air gap and spoke width; a vias-only
/// Direct rule above it is what Signex does already and says nothing.
#[test]
fn the_connect_style_sets_the_pours_relief() {
    let direct = format!(
        "{CONNECT}|NAME=PolygonConnect|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=10mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle|"
    );
    let (zone, report) = applied(&board_with(&[&direct]), "0V");
    assert!(!zone.thermal_relief);
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let vias = format!(
        "{CONNECT}|NAME=Vias|PRIORITY=1|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct|"
    );
    let relief = format!(
        "{CONNECT}|NAME=PolygonConnect|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|RELIEFCONDUCTORWIDTH=8mil|AIRGAPWIDTH=5mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle|"
    );
    let (zone, report) = applied(&board_with(&[&vias, &relief]), "0V");
    assert!(zone.thermal_relief);
    assert_eq!((zone.thermal_gap, zone.thermal_width), (0.127, 0.2032));
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #123 point 2: what the relief cannot hold is said: two spokes or 45-degree
/// spokes, a rule for some pads only, a style that is not read (the
/// pour then keeps Signex's relief).
#[test]
fn connect_rules_the_pour_cannot_hold_are_said() {
    let two = format!(
        "{CONNECT}|NAME=Two|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=10mil|RELIEFENTRIES=2|POLYGONRELIEFANGLE=45 Angle|"
    );
    let part = format!(
        "{CONNECT}|NAME=Knob|PRIORITY=1|SCOPE1EXPRESSION=HasFootprint('KNOB')|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|"
    );
    let (zone, report) = applied(&board_with(&[&two, &part]), "0V");
    assert!(zone.thermal_relief);
    assert_eq!(
        detail(&report, "pcb.pour_connect_scoped")["rules"],
        serde_json::json!(["Knob"])
    );
    let spokes = detail(&report, "pcb.pour_relief_spokes");
    assert_eq!(
        (spokes["entries"].as_str(), spokes["angle"].as_str()),
        (Some("2"), Some("45 Angle"))
    );

    let odd = format!(
        "{CONNECT}|NAME=Odd|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Sideways|"
    );
    let (zone, report) = applied(&board_with(&[&odd]), "0V");
    assert!(zone.thermal_relief);
    assert_eq!(
        (zone.thermal_gap, zone.thermal_width),
        (PCB_THERMAL_GAP_MM, PCB_THERMAL_BRIDGE_MM)
    );
    let unread = detail(&report, "pcb.pour_rule_unread");
    assert_eq!(
        (unread["rule"].as_str(), unread["field"].as_str()),
        (Some("Odd"), Some("CONNECTSTYLE"))
    );
}

/// #123 point 3: a board-wide outline clearance becomes the project's
/// edge rule; a gap for pours alone (here 12 mil over 0 for all copper)
/// writes no rule and is not said, as each pour keeps it (#128); a board
/// imported alone says its rule has no project.
#[test]
fn the_outline_clearance_becomes_the_projects_edge_rule() {
    let all = format!(
        "{OUTLINE}|NAME=BoardOutlineClearance|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=15mil|"
    );
    let mut report = Report::default();
    let text = outline_rule_text(&board_with(&[&all]), &mut report);
    assert_eq!(
        text.as_deref(),
        Some("rule board_outline_clearance on edge require clearance >= 0.381mm")
    );
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let pours = format!(
        "{OUTLINE}|NAME=BoardOutlineClearance|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=0mil|OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:120000|"
    );
    let mut report = Report::default();
    assert_eq!(outline_rule_text(&board_with(&[&pours]), &mut report), None);
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let mut report = Report::default();
    report_outline_rule_without_project(&board_with(&[&all]), &mut report);
    let alone = detail(&report, "pcb.edge_clearance_no_project");
    assert!(
        alone["rule"]
            .as_str()
            .is_some_and(|r| r.ends_with(">= 0.381mm"))
    );

    let scoped = format!(
        "{OUTLINE}|NAME=Edge_GND|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|GAP=20mil|"
    );
    let mut report = Report::default();
    assert_eq!(
        outline_rule_text(&board_with(&[&scoped]), &mut report),
        None
    );
    assert_eq!(
        detail(&report, "pcb.edge_clearance_scoped")["rules"],
        serde_json::json!(["Edge_GND"])
    );
}

/// #128: each pour keeps the board-wide outline clearance as its own: the
/// value for pours when the rule has one (also above or below the value
/// for all copper), else the rule's gap. No rule, a rule for some objects
/// only, or a gap of 0 for both: the pour follows the board's edge rule.
#[test]
fn a_pour_keeps_the_outline_clearance_as_its_own() {
    let rule = |extra: &str| {
        format!(
            "{OUTLINE}|NAME=BoardOutlineClearance|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|{extra}|"
        )
    };
    let edge = |rules: &[&str]| applied(&board_with(rules), "GND").0.edge_clearance;
    assert_eq!(edge(&[&rule("GAP=15mil")]), Some(0.381));
    let pours = "OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:120000";
    assert_eq!(edge(&[&rule(&format!("GAP=0mil|{pours}"))]), Some(0.3048));
    assert_eq!(edge(&[&rule(&format!("GAP=20mil|{pours}"))]), Some(0.3048));
    let none = "OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:0";
    assert_eq!(edge(&[&rule(&format!("GAP=20mil|{none}"))]), Some(0.0));
    assert_eq!(edge(&[&rule("GAP=0mil")]), None);
    assert_eq!(edge(&[]), None);
    let scoped = format!(
        "{OUTLINE}|NAME=Edge_GND|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|GAP=20mil|"
    );
    assert_eq!(edge(&[&scoped]), None);
    // The first whole-board rule by priority decides.
    let low = format!(
        "{OUTLINE}|NAME=Low|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=40mil|"
    );
    assert_eq!(edge(&[&low, &rule("GAP=15mil")]), Some(0.381));
}
