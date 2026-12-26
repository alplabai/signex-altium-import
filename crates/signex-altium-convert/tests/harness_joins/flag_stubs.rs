//! A harness signal's flag on a stub (#31): where its net has no loose end,
//! the flag goes at the end of a 100 mil stub from a clear point of the
//! net, not along the entry's wire. Entry A is at (1000, 4950), B at
//! (1000, 4850); the connector's body is to their right.

use altium_format::sch::{Component, Pin, Pt, SchDoc, Text};
use signex_altium_convert::Report;
use signex_types::schematic::SchematicSheet;

use crate::support::*;

/// A one-pin part whose pin ends at `hot`, pointing left, its body right.
fn part(designator: &str, hot: Pt) -> Component {
    Component {
        lib_reference: "R".into(),
        part_count: 1,
        current_part_id: 1,
        location: Pt::new(hot.x + 300.0, hot.y),
        designator: Some(Text {
            text: designator.into(),
            ..Default::default()
        }),
        pins: vec![Pin {
            designator: "1".into(),
            location: Pt::new(hot.x + 200.0, hot.y),
            length: 200.0,
            rotation: 2,
            owner_part_id: 1,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// Wire runs to entry A from the left: straight, ending on a part's pin.
const TO_PIN_A: &str = "|RECORD=27|LocationCount=2|X1=40|Y1=495|X2=100|Y2=495|";
const TO_PIN_B: &str = "|RECORD=27|LocationCount=2|X1=40|Y1=485|X2=100|Y2=485|";

fn with_parts(main: &[&str], pins: &[(&str, Pt)]) -> SchDoc {
    let mut d = doc(main, &with_connector(&[]));
    for (name, hot) in pins {
        d.components.push(part(name, *hot));
    }
    d
}

fn stubs(report: &Report) -> usize {
    let items = report.items().iter();
    items.filter(|i| i.code == "sch.harness_label_stub").count()
}

fn flag<'a>(out: &'a SchematicSheet, text: &str) -> &'a signex_types::schematic::Label {
    out.labels.iter().find(|l| l.text == text).unwrap()
}

/// Spec 1: a loose end is used as before; no stub.
#[test]
fn a_loose_end_takes_the_flag_without_a_stub() {
    let d = doc(&[PORT, WIRE_A], &with_connector(&[]));
    let (out, report) = run(&d, &flat());
    assert_eq!(
        flag(&out, "P.A").position.um_key(),
        at(800.0, 4950.0).um_key()
    );
    assert_eq!(stubs(&report), 0);
}

/// Spec 2 and 7: the wire runs straight to a pin. The stub starts at the
/// pin's end (the nearest point of the net that is clear), goes away from
/// the connector, and the flag faces away from it; one wire end meets the
/// stub there, so no junction. The net stays one with the pin.
#[test]
fn a_wire_to_a_pin_gets_a_stub_for_its_flag() {
    let d = with_parts(&[PORT, TO_PIN_A], &[("R1", Pt::new(400.0, 4950.0))]);
    let (out, report) = run(&d, &flat());
    let l = flag(&out, "P.A");
    assert_eq!(l.position.um_key(), at(300.0, 4950.0).um_key());
    assert_eq!(stubs(&report), 1);
    let (from, to) = (at(400.0, 4950.0).um_key(), at(300.0, 4950.0).um_key());
    let stub = out
        .wires
        .iter()
        .any(|w| w.start.um_key() == from && w.end.um_key() == to);
    assert!(stub);
    assert!(out.junctions.is_empty());
    let nets = Nets::of(&[&out]);
    assert!(nets.joined((0, l.position), (0, entry(&out, "A"))));
}

/// Spec 3 and 7: with a bend, the stub starts at the bend, the clear point
/// nearest the entry, and three wire ends then meet there: a junction.
#[test]
fn a_stub_starts_at_the_nearest_clear_bend() {
    let bent = "|RECORD=27|LocationCount=3|X1=70|Y1=465|X2=70|Y2=495|X3=100|Y3=495|";
    let d = with_parts(&[PORT, bent], &[("R1", Pt::new(700.0, 4650.0))]);
    let (out, report) = run(&d, &flat());
    assert_eq!(
        flag(&out, "P.A").position.um_key(),
        at(600.0, 4950.0).um_key()
    );
    assert_eq!(stubs(&report), 1);
    let dots: Vec<_> = out.junctions.iter().map(|j| j.position.um_key()).collect();
    assert_eq!(dots, [at(700.0, 4950.0).um_key()]);
}

/// Spec 5: a stub that would cross another net's wire is not taken; the
/// next direction is.
#[test]
fn a_stub_does_not_cross_another_wire() {
    let across = "|RECORD=27|LocationCount=2|X1=35|Y1=490|X2=35|Y2=500|";
    let d = with_parts(&[PORT, TO_PIN_A, across], &[("R1", Pt::new(400.0, 4950.0))]);
    let (out, report) = run(&d, &flat());
    // Away (left) is crossed; across (down, the first of the two) is clear.
    assert_eq!(
        flag(&out, "P.A").position.um_key(),
        at(400.0, 4850.0).um_key()
    );
    assert_eq!(stubs(&report), 1);
}

/// Spec 6: two signals side by side each get a stub of their own.
#[test]
fn two_signals_get_stubs_of_their_own() {
    let pins = [
        ("R1", Pt::new(400.0, 4950.0)),
        ("R2", Pt::new(400.0, 4850.0)),
    ];
    let d = with_parts(&[PORT, TO_PIN_A, TO_PIN_B], &pins);
    let (out, report) = run(&d, &flat());
    let a = flag(&out, "P.A").position.um_key();
    let b = flag(&out, "P.B").position.um_key();
    assert_ne!(a, b);
    assert_eq!(stubs(&report), 2);
    assert_eq!(a, at(300.0, 4950.0).um_key());
    assert_eq!(b, at(300.0, 4850.0).um_key());
}
