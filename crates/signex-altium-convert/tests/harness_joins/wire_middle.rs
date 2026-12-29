//! A wire end, bend point, pin or power port on the middle of a wire (#28):
//! the source joins it there, Signex only at a junction, which is added.
//! Records count in 10 mil; wire A runs from (1000, 5000) to (2000, 5000).

use altium_format::sch::{Component, Pin, Pt, SchDoc, Text};
use signex_altium_convert::Report;
use signex_altium_convert::report::Item;
use signex_altium_convert::sch::SchOptions;
use signex_types::schematic::{SchematicSheet, SymbolTransform};

use crate::support::*;

const A: &str = "|RECORD=27|LocationCount=2|X1=100|Y1=500|X2=200|Y2=500|";
/// Down from A's middle at (1500, 5000).
const TEE: &str = "|RECORD=27|LocationCount=2|X1=150|Y1=500|X2=150|Y2=550|";

fn added(report: &Report) -> Vec<&Item> {
    let items = report.items().iter();
    items.filter(|i| i.code == "sch.junction_added").collect()
}

/// The junctions of `out`, by micrometre.
fn dots(out: &SchematicSheet) -> Vec<(i64, i64)> {
    out.junctions.iter().map(|j| j.position.um_key()).collect()
}

fn objects(item: &Item) -> Vec<&str> {
    let list = item.detail["objects"].as_array().unwrap();
    list.iter().map(|o| o.as_str().unwrap()).collect()
}

/// A one-pin part whose pin ends at `hot`, pointing up; with `two_units`
/// the pin is of unit 2 and unit 1 is placed.
fn part(hot: Pt, two_units: bool) -> Component {
    Component {
        lib_reference: "R".into(),
        part_count: if two_units { 2 } else { 1 },
        current_part_id: 1,
        // One source id per placed part: by where it is (#89).
        unique_id: format!("R1@{},{}", hot.x, hot.y),
        location: Pt::new(hot.x, hot.y - 300.0),
        designator: Some(Text {
            text: "R1".into(),
            ..Default::default()
        }),
        pins: vec![Pin {
            designator: "1".into(),
            location: Pt::new(hot.x, hot.y - 200.0),
            length: 200.0,
            rotation: 1,
            owner_part_id: if two_units { 2 } else { 1 },
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// Where Signex draws the pins of `out`, by micrometre.
fn pins(out: &SchematicSheet) -> Vec<(i64, i64)> {
    let on = |s: &signex_types::schematic::Symbol| {
        let t = SymbolTransform::from_symbol(s);
        let lib = out.body_of(s).unwrap();
        let pins = lib.pins.iter().map(|p| t.apply(p.pin.position).um_key());
        pins.collect::<Vec<_>>()
    };
    out.symbols.iter().flat_map(on).collect()
}

fn convert(d: &SchDoc) -> (SchematicSheet, Report) {
    run(d, &SchOptions::default())
}

#[test]
fn a_tee_gets_one_junction_and_one_net() {
    let (out, report) = convert(&doc(&[A, TEE], &[]));
    let t = at(1500.0, 5000.0);
    assert_eq!(dots(&out), [t.um_key()]);
    let items = added(&report);
    assert_eq!(items.len(), 1);
    assert_eq!(objects(items[0]), ["wire"]);
    assert_eq!(items[0].detail["wires"], 1);
    assert_eq!(items[0].detail["crossing"], false);
    let nets = Nets::of(&[&out]);
    assert!(nets.joined((0, at(1000.0, 5000.0)), (0, at(1500.0, 5500.0))));
}

#[test]
fn a_bend_point_on_a_middle_gets_one() {
    let bent = "|RECORD=27|LocationCount=3|X1=120|Y1=550|X2=120|Y2=500|X3=110|Y3=470|";
    let (out, report) = convert(&doc(&[A, bent], &[]));
    assert_eq!(dots(&out), [at(1200.0, 5000.0).um_key()]);
    assert_eq!(added(&report).len(), 1);
}

#[test]
fn a_plain_crossing_gets_none() {
    let across = "|RECORD=27|LocationCount=2|X1=150|Y1=450|X2=150|Y2=550|";
    let (out, report) = convert(&doc(&[A, across], &[]));
    assert!(out.junctions.is_empty());
    assert!(added(&report).is_empty());
}

#[test]
fn an_end_on_a_crossing_joins_all_three() {
    let across = "|RECORD=27|LocationCount=2|X1=150|Y1=450|X2=150|Y2=550|";
    let slanted = "|RECORD=27|LocationCount=2|X1=120|Y1=530|X2=150|Y2=500|";
    let (out, report) = convert(&doc(&[A, across, slanted], &[]));
    assert_eq!(dots(&out), [at(1500.0, 5000.0).um_key()]);
    let items = added(&report);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].detail["wires"], 2);
    assert_eq!(items[0].detail["crossing"], true);
    let nets = Nets::of(&[&out]);
    let a = (0, at(1000.0, 5000.0));
    assert!(nets.joined(a, (0, at(1500.0, 4500.0))));
    assert!(nets.joined(a, (0, at(1200.0, 5300.0))));
}

#[test]
fn a_tee_with_a_junction_is_left_alone() {
    let dot = "|RECORD=29|Location.X=150|Location.Y=500|";
    let (out, report) = convert(&doc(&[A, TEE, dot], &[]));
    assert_eq!(out.junctions.len(), 1);
    assert!(added(&report).is_empty());
}

#[test]
fn a_pin_on_a_middle_is_joined() {
    let hot = Pt::new(1400.0, 5000.0);
    let mut d = doc(&[A], &[]);
    d.components.push(part(hot, false));
    let (out, report) = convert(&d);
    let t = at(1400.0, 5000.0).um_key();
    assert_eq!(dots(&out), [t]);
    assert_eq!(pins(&out), [t]);
    assert_eq!(objects(added(&report)[0]), ["pin"]);

    // A pin of a unit that is not placed is not shown: nothing to join.
    let mut d = doc(&[A], &[]);
    d.components.push(part(hot, true));
    let (out, report) = convert(&d);
    assert!(out.junctions.is_empty());
    assert!(added(&report).is_empty());
}

#[test]
fn power_ports_on_a_middle_are_joined() {
    let power = "|RECORD=17|UniqueID=PW1|Text=VCC|Location.X=160|Location.Y=500|";
    let off_sheet = "|RECORD=17|Text=S|Location.X=170|Location.Y=500|IsCrossSheetConnector=T|";
    let (out, report) = convert(&doc(&[A, power, off_sheet], &[]));
    let want = [at(1600.0, 5000.0), at(1700.0, 5000.0)].map(|p| p.um_key());
    assert_eq!(dots(&out), want);
    let items = added(&report);
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|i| objects(i) == ["power_port"]));
}

#[test]
fn a_wire_end_and_a_pin_at_one_point_give_one_junction() {
    let mut d = doc(&[A, TEE], &[]);
    d.components.push(part(Pt::new(1500.0, 5000.0), false));
    let (out, report) = convert(&d);
    assert_eq!(out.junctions.len(), 1);
    let items = added(&report);
    assert_eq!(items.len(), 1);
    assert_eq!(objects(items[0]), ["pin", "wire"]);
}

#[test]
fn wires_end_to_end_get_none() {
    let left = "|RECORD=27|LocationCount=2|X1=100|Y1=500|X2=150|Y2=500|";
    let (out, report) = convert(&doc(&[left, TEE], &[]));
    assert!(out.junctions.is_empty());
    assert!(added(&report).is_empty());
}

#[test]
fn an_entry_at_a_tee_gets_one_junction_and_no_crossing_report() {
    // Entry A at (1000, 4950): a wire runs through it, another ends there,
    // going up, away from entry B at (1000, 4850), which it would cross.
    let through = "|RECORD=27|LocationCount=2|X1=80|Y1=495|X2=120|Y2=495|";
    let up = "|RECORD=27|LocationCount=2|X1=100|Y1=495|X2=100|Y2=520|";
    let d = doc(&[PORT, through, up], &with_connector(&[]));
    let (out, report) = run(&d, &flat());
    assert_eq!(dots(&out), [at(1000.0, 4950.0).um_key()]);
    assert_eq!(added(&report).len(), 1);
    assert!(!codes(&report).contains(&"sch.harness_entry_crossing"));
}

/// #119: the junction joins A's signal to the upright wire; no signal label.
#[test]
fn a_signal_reaching_a_wire_through_a_tee_gets_only_the_junction() {
    // A's wire ends on the middle of an upright wire, with no junction.
    let upright = "|RECORD=27|LocationCount=2|X1=80|Y1=520|X2=80|Y2=470|";
    let d = doc(&[PORT, WIRE_A, upright], &with_connector(&[]));
    let (out, report) = run(&d, &flat());
    assert_eq!(added(&report).len(), 1);
    assert!(out.labels.iter().all(|l| l.text != "P.A"));
    let nets = Nets::of(&[&out]);
    assert!(nets.joined((0, entry(&out, "A")), (0, at(800.0, 5200.0))));
}

/// A wire end 0.3 mil off another wire's middle is not on it: no junction.
/// The wider port-end match (#31) is the port's alone.
#[test]
fn a_wire_end_just_off_a_middle_gets_none() {
    let d = SchDoc {
        wires: vec![
            vec![Pt::new(1000.0, 5000.0), Pt::new(2000.0, 5000.0)],
            vec![Pt::new(1500.0, 5000.3), Pt::new(1500.0, 5500.0)],
        ],
        ..Default::default()
    };
    let (out, report) = convert(&d);
    assert!(out.junctions.is_empty());
    assert!(added(&report).is_empty());
}
