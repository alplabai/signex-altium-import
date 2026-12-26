//! A harness signal's flag on a stub (#31): where its net has no loose end,
//! the flag goes at the end of a 100 mil stub from a clear point of the
//! net, not along the entry's wire. Entry A is at (1000, 4950), B at
//! (1000, 4850); the connector's body is to their right.

use altium_format::sch::{Component, Pin, Pt, SchDoc, Shape, Text};
use signex_altium_convert::Report;
use signex_types::schematic::SchematicSheet;

use crate::support::*;

/// A one-pin part whose pin of `length` ends at `hot`, pointing right, at
/// the connector; its body is a rectangle behind the pin's root, 80 tall.
fn part(designator: &str, hot: Pt, length: f64) -> Component {
    let root = Pt::new(hot.x - length, hot.y);
    let body = Shape::Rectangle {
        a: Pt::new(root.x - 200.0, hot.y - 40.0),
        b: Pt::new(root.x, hot.y + 40.0),
        width: 1.0,
        filled: false,
    };
    let location = Pt::new(root.x - 100.0, hot.y);
    boxed(designator, location, body, (root, 0, length))
}

/// A one-pin part at `location` with `body`; its pin's root, rotation and
/// length.
fn boxed(name: &str, location: Pt, body: Shape, pin: (Pt, u8, f64)) -> Component {
    let (root, rotation, length) = pin;
    Component {
        lib_reference: "R".into(),
        part_count: 1,
        current_part_id: 1,
        unique_id: name.into(),
        location,
        designator: Some(Text {
            text: name.into(),
            ..Default::default()
        }),
        pins: vec![Pin {
            designator: "1".into(),
            location: root,
            length,
            rotation,
            owner_part_id: 1,
            ..Default::default()
        }],
        shapes: vec![(-1, 0, body)],
        ..Default::default()
    }
}

/// Wire runs to entry A from the left: straight, ending on a part's pin.
const TO_PIN_A: &str = "|RECORD=27|LocationCount=2|X1=40|Y1=495|X2=100|Y2=495|";
const TO_PIN_B: &str = "|RECORD=27|LocationCount=2|X1=40|Y1=485|X2=100|Y2=485|";

fn with_parts(main: &[&str], pins: &[(&str, Pt)]) -> SchDoc {
    let mut d = doc(main, &with_connector(&[]));
    for (name, hot) in pins {
        d.components.push(part(name, *hot, 200.0));
    }
    d
}

fn count(report: &Report, code: &str) -> usize {
    let items = report.items().iter();
    items.filter(|i| i.code == code).count()
}

fn stubs(report: &Report) -> usize {
    count(report, "sch.harness_label_stub")
}

fn flag<'a>(out: &'a SchematicSheet, text: &str) -> &'a signex_types::schematic::Label {
    out.labels.iter().find(|l| l.text == text).unwrap()
}

fn rectangle(a: Pt, b: Pt) -> Shape {
    Shape::Rectangle {
        a,
        b,
        width: 1.0,
        filled: false,
    }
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

/// Spec 2 and 7: the wire runs straight to a 200 mil pin facing the
/// connector. The stub starts at the pin's end (the nearest point of the
/// net that is clear); away from the connector would run along the pin, so
/// it goes across, down. One wire end meets the stub there, so no junction.
/// The net stays one with the pin.
#[test]
fn a_wire_to_a_pin_gets_a_stub_for_its_flag() {
    let d = with_parts(&[PORT, TO_PIN_A], &[("R1", Pt::new(400.0, 4950.0))]);
    let (out, report) = run(&d, &flat());
    let l = flag(&out, "P.A");
    assert_eq!(l.position.um_key(), at(400.0, 4850.0).um_key());
    assert_eq!(stubs(&report), 1);
    let (from, to) = (at(400.0, 4950.0).um_key(), at(400.0, 4850.0).um_key());
    let stub = out
        .wires
        .iter()
        .any(|w| w.start.um_key() == from && w.end.um_key() == to);
    assert!(stub);
    assert!(out.junctions.is_empty());
    let nets = Nets::of(&[&out]);
    assert!(nets.joined((0, l.position), (0, entry(&out, "A"))));
}

/// A hidden 100 mil pin, so no pin line: the stub away from the connector
/// would end on the body's edge, so it is not taken.
#[test]
fn a_stub_does_not_end_on_a_body_edge() {
    let mut d = doc(&[PORT, TO_PIN_A], &with_connector(&[]));
    let mut r1 = part("R1", Pt::new(400.0, 4950.0), 100.0);
    r1.pins[0].hidden = true;
    d.components.push(r1);
    let (out, report) = run(&d, &flat());
    assert_eq!(
        flag(&out, "P.A").position.um_key(),
        at(400.0, 4850.0).um_key()
    );
    assert_eq!(stubs(&report), 1);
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

/// The bend of spec 3 with a junction of the source on it: the stub adds
/// no second one.
#[test]
fn a_stub_start_with_a_junction_gets_no_second_one() {
    let bent = "|RECORD=27|LocationCount=3|X1=70|Y1=465|X2=70|Y2=495|X3=100|Y3=495|";
    let dot = "|RECORD=29|Location.X=70|Location.Y=495|";
    let d = with_parts(&[PORT, bent, dot], &[("R1", Pt::new(700.0, 4650.0))]);
    let (out, report) = run(&d, &flat());
    assert_eq!(stubs(&report), 1);
    let dots: Vec<_> = out.junctions.iter().map(|j| j.position.um_key()).collect();
    assert_eq!(dots, [at(700.0, 4950.0).um_key()]);
}

/// Spec 5: a stub that would cross another net's wire is not taken; the
/// next direction is.
#[test]
fn a_stub_does_not_cross_another_wire() {
    let across = "|RECORD=27|LocationCount=2|X1=35|Y1=490|X2=45|Y2=490|";
    let d = with_parts(&[PORT, TO_PIN_A, across], &[("R1", Pt::new(400.0, 4950.0))]);
    let (out, report) = run(&d, &flat());
    // Away (left) runs along the pin; down is crossed; up is clear.
    assert_eq!(
        flag(&out, "P.A").position.um_key(),
        at(400.0, 5050.0).um_key()
    );
    assert_eq!(stubs(&report), 1);
}

/// Spec 4: a part's body around the stub's start blocks every direction,
/// so the flag falls back to the entry, reported.
#[test]
fn a_body_that_blocks_every_stub_leaves_the_flag_on_the_entry() {
    let mut d = with_parts(&[PORT, TO_PIN_A], &[("R1", Pt::new(400.0, 4950.0))]);
    let body = rectangle(Pt::new(250.0, 4800.0), Pt::new(550.0, 5100.0));
    let root = Pt::new(100.0, 4500.0);
    d.components.push(boxed("U1", root, body, (root, 2, 100.0)));
    let (out, report) = run(&d, &flat());
    assert_eq!(stubs(&report), 0);
    assert_eq!(count(&report, "sch.harness_label_on_wire"), 1);
    assert_eq!(
        flag(&out, "P.A").position.um_key(),
        entry(&out, "A").um_key()
    );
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
    // Down from A ends on B's pin: A goes up.
    assert_eq!(a, at(400.0, 5050.0).um_key());
    assert_eq!(b, at(400.0, 4750.0).um_key());
}

/// Stubs that compete: A's stub goes down to (400, 4850). B's wire ends on
/// an upright pin at (500, 4850), so B's first choice, left, would end on
/// A's flag (a flagged point, refused before the clearance is asked); B's
/// others run along its pin or its wire, or end on A's wire. B falls back
/// to its entry.
#[test]
fn a_stub_keeps_clear_of_a_stub_placed_before_it() {
    let to_b = "|RECORD=27|LocationCount=2|X1=50|Y1=485|X2=100|Y2=485|";
    let mut d = with_parts(&[PORT, TO_PIN_A, to_b], &[("R1", Pt::new(400.0, 4950.0))]);
    let body = rectangle(Pt::new(460.0, 4450.0), Pt::new(540.0, 4650.0));
    let pin = (Pt::new(500.0, 4650.0), 1, 200.0);
    d.components
        .push(boxed("R2", Pt::new(500.0, 4550.0), body, pin));
    let (out, report) = run(&d, &flat());
    let a = flag(&out, "P.A").position.um_key();
    assert_eq!(a, at(400.0, 4850.0).um_key());
    assert_eq!(
        flag(&out, "P.B").position.um_key(),
        entry(&out, "B").um_key()
    );
    assert_eq!(stubs(&report), 1);
    assert_eq!(count(&report, "sch.harness_label_on_wire"), 1);
}

/// A stub does not cross one placed before it. A's stub runs down from
/// (400, 4950) to (400, 4850). B's wire runs slanted from entry B to an
/// upright pin at (450, 4900); a no-ERC mark keeps the entry's own stub
/// out. B's first choice, left to (350, 4900), crosses A's stub at
/// (400, 4900), touching no flagged point, so only the clearance holding
/// A's stub refuses it.
#[test]
fn a_stub_does_not_cross_a_stub_placed_before_it() {
    let to_b = "|RECORD=27|LocationCount=2|X1=45|Y1=490|X2=100|Y2=485|";
    let mut d = with_parts(&[PORT, TO_PIN_A, to_b], &[("R1", Pt::new(400.0, 4950.0))]);
    let body = rectangle(Pt::new(410.0, 4500.0), Pt::new(490.0, 4700.0));
    let pin = (Pt::new(450.0, 4700.0), 1, 200.0);
    d.components
        .push(boxed("R2", Pt::new(450.0, 4600.0), body, pin));
    d.no_ercs.push(Pt::new(950.0, 4850.0));
    let (out, report) = run(&d, &flat());
    let a = flag(&out, "P.A").position.um_key();
    assert_eq!(a, at(400.0, 4850.0).um_key());
    let b = flag(&out, "P.B").position.um_key();
    assert_ne!(b, at(350.0, 4900.0).um_key());
    // B's others: down along its pin, up across A's wire, right along its
    // own wire. It falls back to its entry.
    assert_eq!(b, entry(&out, "B").um_key());
    assert_eq!(count(&report, "sch.harness_label_on_wire"), 1);
}
