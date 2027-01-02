use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::{Rule, Rules};
use altium_format::sch::Pt;
use std::collections::BTreeMap;

use signex_types::pad_thermal::{PadConnect, PadThermal};
use signex_types::pcb::{PCB_THERMAL_BRIDGE_MM, PCB_THERMAL_GAP_MM, Zone};
use signex_types::schematic::Point;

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
        "{CONNECT}|NAME=Knob|PRIORITY=1|SCOPE1EXPRESSION=InComponent('ENC1')|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|"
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

/// A connect rule for the pours of net GND that joins each object kind
/// its own way: through-hole pads and vias directly, surface pads by a
/// relief of 10 mil, with `via` the vias' style.
fn gnd_by_kind(via: &str) -> String {
    let kind = |k: &str, style: &str| {
        format!(
            "{k}.CONNECTSTYLE={style}|{k}.RELIEFCONDUCTORWIDTH=10mil|{k}.RELIEFENTRIES=4|{k}.POLYGONRELIEFANGLE=90 Angle|{k}.AIRGAPWIDTH=10mil|"
        )
    };
    format!(
        "{CONNECT}|NAME=PolygonConnect_2|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|{}{}{}",
        kind("THPAD", "Direct"),
        kind("SMDPAD", "Relief"),
        kind("VIA", via)
    )
}

/// The rt-shaped rule as the source writes it, keys and values as read
/// from a sample board's `Rules6` record: no plain `CONNECTSTYLE`, one
/// set of values per object kind.
const GND_BY_KIND_AS_SAVED: &str = "|SELECTION=FALSE|LAYER=TOP|LOCKED=FALSE|POLYGONOUTLINE=FALSE|USERROUTED=TRUE|KEEPOUT=FALSE|UNIONINDEX=0|RULEKIND=PolygonConnect|NETSCOPE=AnyNet|LAYERKIND=SameLayer|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|NAME=PolygonConnect_2|ENABLED=TRUE|PRIORITY=1|COMMENT=|UNIQUEID=MHWQIFQL|DEFINEDBYLOGICALDOCUMENT=FALSE|THPAD.CONNECTSTYLE=Direct|THPAD.RELIEFCONDUCTORWIDTH=10mil|THPAD.RELIEFENTRIES=4|THPAD.POLYGONRELIEFANGLE=90 Angle|THPAD.AIRGAPWIDTH=10mil|SMDPAD.CONNECTSTYLE=Relief|SMDPAD.RELIEFCONDUCTORWIDTH=10mil|SMDPAD.RELIEFENTRIES=4|SMDPAD.POLYGONRELIEFANGLE=90 Angle|SMDPAD.AIRGAPWIDTH=10mil|VIA.CONNECTSTYLE=Direct|VIA.RELIEFCONDUCTORWIDTH=10mil|VIA.RELIEFENTRIES=4|VIA.POLYGONRELIEFANGLE=90 Angle|VIA.AIRGAPWIDTH=10mil";

/// Pads of net GND for [`gnd_board`].
#[derive(Default)]
struct GndPads {
    /// Plated through-hole pads.
    through: usize,
    /// Surface pads on the top layer.
    surface: usize,
    /// Unplated holes.
    unplated: usize,
}

/// A board with `rules`, net GND, and `pads` of that net, 10 mil apart
/// along the board.
fn gnd_board(rules: &[&str], pads: GndPads) -> PcbDoc {
    let mut doc = board_with(rules);
    doc.nets = vec!["GND".into()];
    let pad = |(i, (hole, plated, layer)): (usize, (f64, bool, Layer))| {
        let mut pad = altium_format::pcb::Pad {
            hole,
            plated,
            position: Pt::new(1000.0 + 10.0 * i as f64, 2000.0),
            ..Default::default()
        };
        pad.common.net = Some(0);
        pad.common.layer = layer;
        pad
    };
    let kinds = std::iter::repeat_n((30.0, true, Layer::MULTI_LAYER), pads.through)
        .chain(std::iter::repeat_n((0.0, false, Layer::TOP), pads.surface))
        .chain(std::iter::repeat_n(
            (30.0, false, Layer::MULTI_LAYER),
            pads.unplated,
        ));
    doc.primitives.pads = kinds.enumerate().map(pad).collect();
    doc
}

/// A square outline, mm, from `(lo, lo)` to `(hi, hi)`.
fn square(lo: f64, hi: f64) -> Vec<Point> {
    vec![
        Point::new(lo, lo),
        Point::new(hi, lo),
        Point::new(hi, hi),
        Point::new(lo, hi),
    ]
}

/// A pour of net `net` on `layer` over every pad of the board, the rules
/// applied.
fn applied_on(doc: &PcbDoc, net: &str, layer: &str) -> (Zone, Report) {
    applied_in(doc, net, layer, square(-1000.0, 1000.0))
}

/// A pour of net `net` on `layer` with `outline`, the rules applied.
fn applied_in(doc: &PcbDoc, net: &str, layer: &str, outline: Vec<Point>) -> (Zone, Report) {
    let mut zone = crate::pcb::zone(doc, None, layer.into(), outline);
    zone.fill_type = "pour".into();
    zone.net_name = net.into();
    let mut rules = PourRules::read(doc);
    rules.apply(&mut zone);
    let mut report = Report::default();
    rules.report(&mut report);
    (zone, report)
}

fn pads(through: usize, surface: usize) -> GndPads {
    GndPads {
        through,
        surface,
        ..Default::default()
    }
}

/// #194: a connect rule for a pour's own net covers every pad the pour
/// joins. Set per object kind, an inner-layer pour meets through-hole
/// pads and vias only, both joined directly here, so it joins directly,
/// though the same net's surface pads are relieved on the top layer.
#[test]
fn an_inner_pour_joins_as_its_rule_joins_through_hole_pads() {
    let rule = gnd_by_kind("Direct");
    let doc = gnd_board(&[&rule], pads(2, 3));
    let (zone, report) = applied_on(&doc, "GND", "Inner1Copper");
    assert!(!zone.thermal_relief);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #194: a top-layer pour that meets surface pads of its net only takes
/// the rule's values for surface pads: a relief of 10 mil by 10 mil.
#[test]
fn a_pour_meeting_surface_pads_only_takes_their_relief() {
    let rule = gnd_by_kind("Direct");
    let doc = gnd_board(&[&rule], pads(0, 3));
    let (zone, report) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief);
    assert_eq!((zone.thermal_gap, zone.thermal_width), (0.254, 0.254));
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #194: a pour meeting both kinds, which the rule joins differently,
/// takes the kind with more pads and says so; a via style Signex does not
/// draw (vias join directly) is said as a rule not carried.
#[test]
fn a_pour_meeting_both_kinds_takes_the_commoner_and_says_so() {
    let rule = gnd_by_kind("Relief");
    let doc = gnd_board(&[&rule], pads(1, 2));
    let (zone, report) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief);
    let said = detail(&report, "pcb.pour_connect_by_kind");
    assert_eq!(
        (said["kept"].as_str(), said["layer"].as_str()),
        (Some("surface"), Some("TopCopper"))
    );
    assert_eq!(
        (
            said["through_hole_pads"].as_u64(),
            said["surface_pads"].as_u64()
        ),
        (Some(1), Some(2))
    );
    assert_eq!(
        detail(&report, "pcb.pour_connect_scoped")["rules"],
        serde_json::json!(["PolygonConnect_2"])
    );

    let doc = gnd_board(&[&rule], pads(3, 2));
    let (zone, _) = applied_on(&doc, "GND", "TopCopper");
    assert!(!zone.thermal_relief, "through-hole pads are the commoner");

    // A tie keeps the through-hole values.
    let doc = gnd_board(&[&rule], pads(2, 2));
    let (zone, report) = applied_on(&doc, "GND", "TopCopper");
    assert!(!zone.thermal_relief, "a tie");
    let said = detail(&report, "pcb.pour_connect_by_kind");
    assert_eq!(said["kept"].as_str(), Some("through-hole"));

    // Unplated holes are never joined: 1 plated and 3 unplated against 2
    // surface pads keeps the surface values.
    let with_holes = GndPads {
        unplated: 3,
        ..pads(1, 2)
    };
    let doc = gnd_board(&[&rule], with_holes);
    let (zone, _) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief, "unplated holes are not counted");
}

/// #194: the rule exactly as the source saves it (no plain style beside
/// the per-kind keys): an inner-layer pour joins directly, a top-layer
/// pour over surface pads only is relieved by 10 mil, and nothing is said,
/// as its via style is Direct.
#[test]
fn the_saved_per_kind_rule_reads_per_pad_kind() {
    let doc = gnd_board(&[GND_BY_KIND_AS_SAVED], pads(2, 3));
    let (zone, report) = applied_on(&doc, "GND", "Inner1Copper");
    assert!(!zone.thermal_relief);
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let doc = gnd_board(&[GND_BY_KIND_AS_SAVED], pads(0, 3));
    let (zone, report) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief);
    assert_eq!((zone.thermal_gap, zone.thermal_width), (0.254, 0.254));
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #194: only pads inside the pour count. A pour clear of every pad of
/// its net, or of a net the board does not list, takes the through-hole
/// values.
#[test]
fn a_pour_with_no_pads_of_its_net_in_it_takes_the_through_hole_values() {
    let rule = gnd_by_kind("Direct");
    let doc = gnd_board(&[&rule], pads(0, 3));
    let far = square(500.0, 510.0);
    let (zone, report) = applied_in(&doc, "GND", "TopCopper", far);
    assert!(!zone.thermal_relief);
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let doc = gnd_board(&[&rule.replace("'GND'", "'AGND'")], pads(0, 3));
    let (zone, _) = applied_on(&doc, "AGND", "TopCopper");
    assert!(!zone.thermal_relief, "a net the board does not list");
}

/// #194: a per-kind rule with no via style set says nothing of vias.
#[test]
fn a_per_kind_rule_without_a_via_style_says_nothing_of_vias() {
    let rule = gnd_by_kind("Direct");
    let start = rule.find("VIA.").expect("via keys");
    let doc = gnd_board(&[&rule[..start]], pads(2, 0));
    let (zone, report) = applied_on(&doc, "GND", "Inner1Copper");
    assert!(!zone.thermal_relief);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #194: a plain rule for the pour's own net above a board-wide one
/// decides for the pour.
#[test]
fn an_own_net_rule_above_the_board_wide_one_decides() {
    let own = format!(
        "{CONNECT}|NAME=Ground|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct|"
    );
    let all = format!(
        "{CONNECT}|NAME=PolygonConnect|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=5mil|"
    );
    let doc = gnd_board(&[&own, &all], pads(2, 0));
    let (zone, report) = applied_on(&doc, "GND", "Inner1Copper");
    assert!(!zone.thermal_relief);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #198: a rule with the pour's own net on both sides covers every object
/// the pour joins, as `All` on the objects' side does: it decides for the
/// pour and is not said as a rule for some objects only. With another
/// net on the objects' side it does not cover the pour, which takes the
/// next rule.
#[test]
fn an_own_net_rule_on_both_sides_decides_unsaid() {
    let both = |objects: &str| {
        format!(
            "{CONNECT}|NAME=Ground|PRIORITY=1|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION={objects}|CONNECTSTYLE=Direct|"
        )
    };
    let all = format!(
        "{CONNECT}|NAME=PolygonConnect|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=5mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle|"
    );
    for objects in ["InNet('GND')", "InNet('gnd')"] {
        let own = both(objects);
        let doc = gnd_board(&[&own, &all], pads(2, 0));
        let (zone, report) = applied_on(&doc, "GND", "TopCopper");
        assert!(!zone.thermal_relief, "{objects}");
        assert!(report.items().is_empty(), "{objects}: {:?}", codes(&report));
    }
    // Set per object kind, it is read per kind as the one-sided rule is.
    let by_kind =
        gnd_by_kind("Direct").replace("SCOPE2EXPRESSION=All", "SCOPE2EXPRESSION=InNet('GND')");
    let doc = gnd_board(&[&by_kind, &all], pads(0, 2));
    let (zone, report) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief, "surface pads take the SMD relief");
    // The rule's 10/10 mil, not the next rule's 5/10 mil.
    assert_eq!((zone.thermal_gap, zone.thermal_width), (0.254, 0.254));
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let other = both("InNet('VCC')");
    let doc = gnd_board(&[&other, &all], pads(2, 0));
    let (zone, _) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief, "the next rule decides");
    assert_eq!((zone.thermal_gap, zone.thermal_width), (0.127, 0.254));

    // Some objects of the pour's net only: still said.
    let some = both("IsPad");
    let doc = gnd_board(&[&some, &all], pads(2, 0));
    let (zone, report) = applied_on(&doc, "GND", "TopCopper");
    assert!(zone.thermal_relief, "the next rule decides");
    assert_eq!(
        detail(&report, "pcb.pour_connect_scoped")["rules"],
        serde_json::json!(["Ground"])
    );
}

/// #194: a rule for another net's pours does not cover this pour, which
/// takes the next rule, and nothing is said.
#[test]
fn another_nets_connect_rule_is_passed_over() {
    let rule = gnd_by_kind("Direct");
    let all = format!(
        "{CONNECT}|NAME=PolygonConnect|PRIORITY=3|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=5mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle|"
    );
    let doc = gnd_board(&[&rule, &all], pads(2, 0));
    let (zone, report) = applied_on(&doc, "+1V8", "Inner2Copper");
    assert!(zone.thermal_relief);
    assert_eq!((zone.thermal_gap, zone.thermal_width), (0.127, 0.254));
    assert!(report.items().is_empty(), "{:?}", codes(&report));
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
        Some("rule board_outline_clearance on edge require clearance >= 0.381mm then error")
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
    assert_eq!(
        alone["rule"],
        "rule board_outline_clearance on edge require clearance >= 0.381mm then error"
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
    // The first rule by priority whose one side fits the pour decides.
    let low = format!(
        "{OUTLINE}|NAME=Low|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=40mil|"
    );
    assert_eq!(edge(&[&low, &rule("GAP=15mil")]), Some(0.381));
}

/// #128 review: a rule for pours (`InPolygon`) or for one net's objects
/// (`InNet`) sets the gap of the pours it covers, above a lower-priority
/// rule for the whole board; a pour of another net, or a rule for objects
/// that are no pour, leaves it to the next rule.
#[test]
fn a_pour_takes_the_first_outline_rule_that_covers_it() {
    let rule = |name: &str, prio: u8, s1: &str, gap: &str| {
        format!(
            "{OUTLINE}|NAME={name}|PRIORITY={prio}|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION=All|GAP={gap}|"
        )
    };
    let board = rule("Board", 2, "All", "15mil");
    let pours = rule("Pours", 1, "InPolygon", "40mil");
    let gnd = rule("Edge_GND", 1, "InNet('GND')", "20mil");
    let tracks = rule("Tracks", 1, "IsTrack", "30mil");
    let class = rule("Class", 1, "InNetClass('PWR')", "40mil");
    let edge = |rules: &[&str], net: &str| applied(&board_with(rules), net).0.edge_clearance;
    assert_eq!(edge(&[&pours, &board], "GND"), Some(1.016));
    assert_eq!(edge(&[&gnd, &board], "GND"), Some(0.508));
    assert_eq!(edge(&[&gnd, &board], "VCC"), Some(0.381));
    assert_eq!(edge(&[&gnd], "VCC"), None);
    assert_eq!(edge(&[&tracks, &board], "GND"), Some(0.381));
    // A scope not read for a pour: the next rule decides, and the board
    // says the pours did not take that rule.
    let (zone, report) = applied(&board_with(&[&class, &board]), "GND");
    assert_eq!(zone.edge_clearance, Some(0.381));
    assert_eq!(
        detail(&report, "pcb.pour_edge_scoped")["rules"],
        serde_json::json!(["Class"])
    );
    let (_, quiet) = applied(&board_with(&[&gnd, &board]), "VCC");
    assert!(
        quiet
            .items()
            .iter()
            .all(|i| i.code != "pcb.pour_edge_scoped")
    );
    // A rule for pours alone loses nothing: it is not reported as scoped;
    // one for a net's objects or for tracks is (their other copper).
    let mut report = Report::default();
    outline_rule_text(&board_with(&[&pours, &gnd, &tracks, &board]), &mut report);
    assert_eq!(
        detail(&report, "pcb.edge_clearance_scoped")["rules"],
        serde_json::json!(["Edge_GND", "Tracks"])
    );
}

/// #128 review: a pour value present but not a length is said, and the
/// pour keeps the rule's GAP; a readable pour value is kept when the GAP of
/// a rule for pours does not read.
#[test]
fn an_unreadable_outline_value_for_pours_is_said() {
    let rule = |s1: &str, gap: &str, pours: &str| {
        format!(
            "{OUTLINE}|NAME=Edge|PRIORITY=1|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION=All|GAP={gap}|OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:{pours}|"
        )
    };
    for bad in ["-5000", "abc"] {
        let (zone, report) = applied(&board_with(&[&rule("All", "15mil", bad)]), "GND");
        assert_eq!(zone.edge_clearance, Some(0.381), "{bad}");
        let d = detail(&report, "pcb.pour_rule_unread");
        assert_eq!(d["field"], "ClearanceObj_Poly-ClearanceObj_OutlineEdge");
        assert_eq!(d["falls_back_to"], "the rule's GAP");
    }
    let (zone, report) = applied(&board_with(&[&rule("InPolygon", "x", "120000")]), "GND");
    assert_eq!(zone.edge_clearance, Some(0.3048));
    assert_eq!(detail(&report, "pcb.pour_rule_unread")["field"], "GAP");
    let (zone, report) = applied(&board_with(&[&rule("InPolygon", "x", "abc")]), "GND");
    assert_eq!(zone.edge_clearance, None);
    let items = report
        .items()
        .iter()
        .filter(|i| i.code == "pcb.pour_rule_unread");
    assert_eq!(items.count(), 2);
}

/// The footprint pattern of the encoder ENC1 on the issue's board (#200).
const ENCODER: &str = "PEC11R-4215K-S0024";

/// The issue's rules (#200): the encoder's pads relieved by 10 mil by
/// 10 mil, 4 spokes at 90 degrees, above every pad joined directly.
fn encoder_rules(pattern: &str) -> [String; 2] {
    [
        format!(
            "{CONNECT}|NAME=PolygonConnect_1|PRIORITY=1|SCOPE1EXPRESSION=HasFootprint('{pattern}')|SCOPE2EXPRESSION=All|CONNECTSTYLE=Relief|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=10mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle|"
        ),
        format!(
            "{CONNECT}|NAME=PolygonConnect|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|CONNECTSTYLE=Direct|RELIEFCONDUCTORWIDTH=10mil|AIRGAPWIDTH=10mil|RELIEFENTRIES=4|POLYGONRELIEFANGLE=90 Angle|"
        ),
    ]
}

/// Two through-hole pads of net GND, the first of the encoder, the second
/// of a resistor, with `rules`.
fn encoder_board(rules: &[String]) -> PcbDoc {
    let rules: Vec<&str> = rules.iter().map(String::as_str).collect();
    let mut doc = gnd_board(&rules, pads(2, 0));
    let part = |pattern: &str| altium_format::pcb::Component {
        position: Pt::new(1000.0, 2000.0),
        pattern: pattern.into(),
        ..Default::default()
    };
    doc.components = vec![part(ENCODER), part("R0603")];
    for (i, pad) in doc.primitives.pads.iter_mut().enumerate() {
        pad.common.component = Some(i as u16);
        pad.name = "1".into();
        pad.size_top = Pt::new(60.0, 60.0);
        pad.size_bottom = Pt::new(60.0, 60.0);
    }
    doc
}

/// An inner pour of `net` over every pad, the rules applied: the pour, the
/// pads given values of their own, and what the board says.
fn applied_with_pads(doc: &PcbDoc, net: &str) -> (Zone, BTreeMap<usize, PadThermal>, Report) {
    let mut zone = crate::pcb::zone(doc, None, "Inner1Copper".into(), square(-1000.0, 1000.0));
    zone.fill_type = "pour".into();
    zone.net_name = net.into();
    let mut rules = PourRules::read(doc);
    rules.apply(&mut zone);
    let pads = rules.take_pad_thermals();
    let mut report = Report::default();
    rules.report(&mut report);
    (zone, pads, report)
}

/// #200: a connect rule for one part's pads above the rule for every pad.
/// The pour takes the rule for every pad (Direct); the encoder's pad takes
/// the relief as its own; the resistor's pad follows the pour. Nothing is
/// said: the rule is carried.
#[test]
fn a_rule_for_one_parts_pads_gives_them_their_own_relief() {
    let doc = encoder_board(&encoder_rules(ENCODER));
    let (zone, pads, report) = applied_with_pads(&doc, "GND");
    assert!(!zone.thermal_relief);
    let relief = PadThermal {
        air_gap: Some(0.254),
        spoke_width: Some(0.254),
        spokes: Some(4),
        connect: PadConnect::Relief,
    };
    assert_eq!(pads, BTreeMap::from([(0, relief)]));
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    // The pattern is matched as every scope is: letter case aside, and
    // `*` and `?` as wildcards.
    for pattern in [
        ENCODER.to_ascii_lowercase().as_str(),
        "PEC11R*",
        "pec11r-4215?-S0024",
    ] {
        let doc = encoder_board(&encoder_rules(pattern));
        let (_, pads, report) = applied_with_pads(&doc, "GND");
        assert_eq!(pads, BTreeMap::from([(0, relief)]), "{pattern}");
        assert!(report.items().is_empty(), "{pattern}: {:?}", codes(&report));
    }

    // On the board the encoder's pad carries it, the resistor's none.
    let mut doc = encoder_board(&encoder_rules(ENCODER));
    let vertices = [
        (-500.0, -500.0),
        (5000.0, -500.0),
        (5000.0, 5000.0),
        (-500.0, 5000.0),
    ]
    .iter()
    .map(|&(x, y)| altium_format::pcb::Vertex {
        at: Pt::new(x, y),
        arc: None,
    })
    .collect();
    doc.polygons.push(altium_format::pcb::Polygon {
        layer: Layer::TOP,
        net: Some(0),
        vertices,
        params: Params::parse(b"|POURINDEX=1|"),
    });
    let board = crate::pcb::convert(&doc, &mut Report::default()).expect("converts");
    assert!(!board.zones[0].thermal_relief);
    assert_eq!(board.footprints[0].pads[0].thermal, relief);
    assert!(board.footprints[1].pads[0].thermal.is_rule());
}

/// #200: a part rule that joins its pads as the pour does gives them
/// nothing of their own; one whose pattern names no part on the board
/// gives nothing to any pad. Neither is said: nothing of it is lost.
#[test]
fn a_part_rule_that_changes_no_pad_gives_none_and_is_unsaid() {
    let [_, direct] = encoder_rules(ENCODER);
    let same = direct
        .replace("NAME=PolygonConnect|PRIORITY=2", "NAME=Part|PRIORITY=1")
        .replace(
            "SCOPE1EXPRESSION=All",
            &format!("SCOPE1EXPRESSION=HasFootprint('{ENCODER}')"),
        );
    let doc = encoder_board(&[same, direct]);
    let (zone, pads, report) = applied_with_pads(&doc, "GND");
    assert!(!zone.thermal_relief);
    assert!(pads.is_empty(), "{pads:?}");
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let doc = encoder_board(&encoder_rules("KNOB"));
    let (zone, pads, report) = applied_with_pads(&doc, "GND");
    assert!(!zone.thermal_relief);
    assert!(pads.is_empty(), "{pads:?}");
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// #200: a part rule for another net's pours covers none of this one's
/// pads; `HasFootprint` on the pour's side is still not read, and is said.
#[test]
fn a_part_rule_is_read_on_the_pads_side_only() {
    let [relief, direct] = encoder_rules(ENCODER);
    let other_net = relief.replace("SCOPE2EXPRESSION=All", "SCOPE2EXPRESSION=InNet('3V3')");
    let doc = encoder_board(&[other_net, direct.clone()]);
    let (_, pads, report) = applied_with_pads(&doc, "GND");
    assert!(pads.is_empty(), "{pads:?}");
    assert!(report.items().is_empty(), "{:?}", codes(&report));

    let pour_side = relief
        .replace(
            &format!("SCOPE1EXPRESSION=HasFootprint('{ENCODER}')"),
            "SCOPE1EXPRESSION=All",
        )
        .replace(
            "SCOPE2EXPRESSION=All",
            &format!("SCOPE2EXPRESSION=HasFootprint('{ENCODER}')"),
        );
    let doc = encoder_board(&[pour_side, direct]);
    let (zone, pads, report) = applied_with_pads(&doc, "GND");
    assert!(!zone.thermal_relief);
    assert!(pads.is_empty(), "{pads:?}");
    assert_eq!(
        detail(&report, "pcb.pour_connect_scoped")["rules"],
        serde_json::json!(["PolygonConnect_1"])
    );
}

/// #200 review: a pad's own connect style holds for every pour of its
/// net, the planes too. A plane of the pad's net that joins it as the
/// pad's values do keeps them on the pad; one that would then join it
/// otherwise (here Direct on its plane rules) leaves the pad following
/// the pours, and the board says so.
#[test]
fn a_part_rule_yields_to_a_plane_it_would_change() {
    let doc = encoder_board(&encoder_rules(ENCODER));
    let (_, pads, _) = applied_with_pads(&doc, "GND");
    let plane = |relieved: bool| {
        let mut z = crate::pcb::zone(
            &doc,
            Some(0),
            "Inner2Copper".into(),
            square(-1000.0, 1000.0),
        );
        z.fill_type = "pour".into();
        z.thermal_relief = relieved;
        z.thermal_gap = 0.254;
        z.thermal_width = 0.254;
        z
    };
    let at = [Some((0, 0)), Some((1, 0))];
    for (relieved, kept) in [(true, true), (false, false)] {
        let mut board = crate::pcb::convert(&doc, &mut Report::default()).expect("converts");
        let mut report = Report::default();
        let planes = [plane(relieved)];
        pad_connect::give_pad_thermals(pads.clone(), &doc, &at, &planes, &mut board, &mut report);
        let thermal = board.footprints[0].pads[0].thermal;
        assert_eq!(thermal.connect == PadConnect::Relief, kept, "{relieved}");
        assert!(board.footprints[1].pads[0].thermal.is_rule());
        if kept {
            assert!(report.items().is_empty(), "{:?}", codes(&report));
        } else {
            assert!(thermal.is_rule());
            let pads = &detail(&report, "pcb.pad_connect_plane")["pads"];
            assert_eq!(pads[0]["pad"], "1");
            assert_eq!(pads[0]["plane"], "Inner2Copper");
        }
    }
}
