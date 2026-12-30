//! #157: plane connect and plane clearance rules on plane pours.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc, Vertex};
use altium_format::pcb_classes::{Class, Classes, NET_CLASS};
use altium_format::pcb_rules::{Rule, Rules};
use altium_format::sch::Pt;

use super::*;
use crate::report::Report;

/// The one-pad board, net GND, with `rules`.
fn board_with(rules: &[String]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.nets = vec!["GND".into()];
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

fn rule(kind: &str, name: &str, priority: u32, s1: &str, rest: &str) -> String {
    format!(
        "|RULEKIND={kind}|ENABLED=TRUE|NAME={name}|PRIORITY={priority}|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION=All{rest}|"
    )
}

/// A plane pour on GND, as `plane_pours` makes it before the rules.
fn plane(doc: &PcbDoc) -> Zone {
    let mut z = crate::pcb::zone(doc, Some(0), "Inner1Copper".into(), Vec::new());
    z.clearance = 0.0;
    z
}

fn applied(doc: &PcbDoc) -> (Zone, Report) {
    let mut rules = PlaneRules::read(doc);
    let mut z = plane(doc);
    rules.apply(&mut z);
    let mut report = Report::default();
    rules.report(&mut report);
    (z, report)
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

/// A relief rule for the plane's net sets its relief; a plane clearance
/// rule for the whole board sets its clearance.
#[test]
fn relief_and_clearance_rules_set_the_plane_pour() {
    let doc = board_with(&[
        rule(
            "PlaneConnect",
            "Relief",
            1,
            "InNet('GND')",
            "|PLANECONNECTSTYLE=Relief|RELIEFAIRGAP=12mil|RELIEFCONDUCTORWIDTH=15mil|RELIEFENTRIES=4",
        ),
        rule("PlaneClearance", "Clear", 1, "All", "|CLEARANCE=25mil"),
    ]);
    let (z, report) = applied(&doc);
    assert!(z.thermal_relief);
    assert!((z.thermal_gap - 0.3048).abs() < 1e-9);
    assert!((z.thermal_width - 0.381).abs() < 1e-9);
    assert!((z.clearance - 0.635).abs() < 1e-9);
    // Signex keeps the clearance from the other net's copper, not its hole.
    assert_eq!(codes(&report), ["pcb.plane_clearance_from_land"]);
    assert_eq!(report.items()[0].detail["rule"], "Clear");
}

/// A rule for a net class holding the plane's net covers the plane; one
/// for a class without it does not.
#[test]
fn a_class_rule_holding_the_planes_net_covers_it() {
    let class = |name: &str, members: &[&str]| Class {
        name: name.into(),
        kind: NET_CLASS,
        members: members.iter().map(|m| m.to_string()).collect(),
        superclass: false,
    };
    let mut doc = board_with(&[
        rule(
            "PlaneConnect",
            "Other",
            1,
            "InNetClass('SIGNALS')",
            "|PLANECONNECTSTYLE=Relief",
        ),
        rule(
            "PlaneConnect",
            "Power",
            2,
            "InNetClass('power')",
            "|PLANECONNECTSTYLE=Direct",
        ),
    ]);
    doc.classes = Classes {
        classes: vec![class("POWER", &["GND"]), class("SIGNALS", &["SIG"])],
        unread: false,
        error: None,
    };
    let (z, report) = applied(&doc);
    assert!(!z.thermal_relief);
    assert!(codes(&report).is_empty(), "{:?}", codes(&report));
}

/// A disabled plane rule is said, not dropped.
#[test]
fn a_disabled_plane_rule_is_said() {
    let off = |kind: &str, name: &str| {
        format!(
            "|RULEKIND={kind}|ENABLED=FALSE|NAME={name}|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|"
        )
    };
    let doc = board_with(&[off("PlaneConnect", "Off1"), off("PlaneClearance", "Off2")]);
    let (z, report) = applied(&doc);
    assert!((z.clearance - 0.0).abs() < 1e-9);
    assert_eq!(codes(&report), ["pcb.rule_disabled", "pcb.rule_disabled"]);
    assert_eq!(report.items()[0].detail["rule"], "Off1");
    assert_eq!(report.items()[1].detail["rule_kind"], "PlaneClearance");
}

/// Missing fields take their defaults; a direct rule joins directly.
#[test]
fn defaults_and_direct_connect() {
    let doc = board_with(&[
        rule("PowerPlaneConnectStyle", "Plain", 1, "All", ""),
        rule("PowerPlaneClearance", "Clear", 1, "All", ""),
    ]);
    let (z, _) = applied(&doc);
    assert!(z.thermal_relief);
    assert!((z.thermal_gap - 0.254).abs() < 1e-9);
    assert!((z.thermal_width - 0.254).abs() < 1e-9);
    assert!((z.clearance - 0.508).abs() < 1e-9);

    let doc = board_with(&[rule(
        "PlaneConnect",
        "Direct",
        1,
        "All",
        "|PLANECONNECTSTYLE=DirectConnect",
    )]);
    let (z, _) = applied(&doc);
    assert!(!z.thermal_relief);
}

/// What the plane pour cannot hold is said: pads and vias apart, spokes
/// and expansion, no connect, an unread style, a rule for some objects,
/// and rules on a board with no plane.
#[test]
fn what_a_plane_pour_cannot_hold_is_said() {
    let doc = board_with(&[
        rule(
            "PlaneConnect",
            "Vias",
            1,
            "IsVia",
            "|PLANECONNECTSTYLE=Direct",
        ),
        rule(
            "PlaneConnect",
            "Split",
            2,
            "All",
            "|PLANECONNECTSTYLE=Relief|RELIEFENTRIES=2|RELIEFEXPANSION=30mil|VIA.PLANECONNECTSTYLE=Direct",
        ),
    ]);
    let (_, report) = applied(&doc);
    assert_eq!(
        codes(&report),
        [
            "pcb.plane_rule_scoped",
            "pcb.plane_connect_split",
            "pcb.plane_relief_unheld"
        ]
    );

    let doc = board_with(&[rule(
        "PlaneConnect",
        "None",
        1,
        "All",
        "|PLANECONNECTSTYLE=NoConnect",
    )]);
    assert_eq!(codes(&applied(&doc).1), ["pcb.plane_no_connect"]);

    let doc = board_with(&[rule(
        "PlaneConnect",
        "Odd",
        1,
        "All",
        "|PLANECONNECTSTYLE=Spiral",
    )]);
    assert_eq!(codes(&applied(&doc).1), ["pcb.rule_value_unread"]);

    let doc = board_with(&[rule("PlaneClearance", "Clear", 1, "All", "")]);
    let mut report = Report::default();
    PlaneRules::read(&doc).report(&mut report);
    assert_eq!(codes(&report), ["pcb.plane_rule_no_plane"]);
}

/// Through the board's conversion: the plane pour takes the rules.
#[test]
fn a_converted_plane_takes_the_rules() {
    let mut doc = board_with(&[
        rule(
            "PlaneConnect",
            "Direct",
            1,
            "All",
            "|PLANECONNECTSTYLE=Direct",
        ),
        rule("PlaneClearance", "Clear", 1, "All", "|CLEARANCE=30mil"),
    ]);
    let stack = [Layer::TOP, Layer(39), Layer::BOTTOM];
    doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
    let corners = [(0.0, 0.0), (2000.0, 0.0), (2000.0, 2000.0), (0.0, 2000.0)];
    doc.board.outline = (corners.iter())
        .map(|&(x, y)| Vertex {
            at: Pt::new(x, y),
            arc: None,
        })
        .collect();
    doc.board.params = Params::parse(b"|PLANE1NETNAME=GND|");
    let mut report = Report::default();
    let board = crate::pcb::convert(&doc, &mut report).unwrap();
    let plane = (board.zones.iter())
        .find(|z| z.layer == "Inner1Copper" && z.fill_type == super::super::zones::POUR_FILL)
        .expect("the plane pour");
    assert!(!plane.thermal_relief);
    assert!((plane.clearance - 0.762).abs() < 1e-9);
}
