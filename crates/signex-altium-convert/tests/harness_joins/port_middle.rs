//! A port on the middle of a harness line.

use signex_altium_convert::sch::SchOptions;
use signex_types::schematic::HAlign;

use crate::support::*;

#[test]
fn a_port_is_placed_at_its_end_on_the_line() {
    // The line runs down through (1700, 4700), where the port's right end is.
    let port = "|RECORD=18|Name=P|HarnessType=BUS|Location.X=120|Location.Y=470|Width=50|";
    let down = "|RECORD=218|LocationCount=2|X1=170|Y1=520|X2=170|Y2=450|";
    let out = sheet(
        &doc(&[port], &with_connector(&[down])),
        &SchOptions::default(),
    );
    let port = &out.labels[0];
    assert_eq!(port.position.um_key(), at(1700.0, 4700.0).um_key());
    // Its body runs left from there.
    assert_eq!((port.rotation, port.justify), (180.0, HAlign::Right));
}

/// #31: the port's far end is 0.3 mil off the middle of a harness line
/// from the connector. It is moved onto the line, so the port joins the
/// harness (its signal is named) and its label lies on the line.
#[test]
fn a_far_end_just_off_a_lines_middle_joins_the_harness() {
    let port = "|RECORD=18|Name=P|HarnessType=BUS|Location.X=120|Location.Y=500|Width=50|";
    let mut d = doc(&[port, WIRE_A], &CONNECTOR);
    let bent = [(1600.0, 4900.0), (1700.3, 4900.0), (1700.3, 5200.0)];
    let bent = bent.iter().map(|&(x, y)| altium_format::sch::Pt::new(x, y));
    d.harness.wires.push(bent.collect());
    let out = sheet(&d, &flat());
    let port = out.labels.iter().find(|l| l.text == "P").unwrap();
    assert_eq!(port.position.um_key(), at(1700.3, 5000.0).um_key());
    assert!(out.labels.iter().any(|l| l.text == "P.A"));
}

#[test]
fn a_port_is_placed_at_its_end_on_an_entry() {
    let port = "|RECORD=18|Name=N|Location.X=50|Location.Y=495|Width=50|";
    let out = sheet(&doc(&[PORT, port], &with_connector(&[])), &flat());
    let port = out.labels.iter().find(|l| l.text == "N").unwrap();
    assert_eq!(port.position.um_key(), entry(&out, "A").um_key());
    assert!(out.labels.iter().any(|l| l.text == "P.A"));
}

#[test]
fn a_port_inside_a_wire_stays_there() {
    // Its location is on the middle of a wire, its far end on a harness line,
    // at the middle or, for a port without a harness type, at the end.
    let wire = "|RECORD=27|LocationCount=2|X1=120|Y1=460|X2=120|Y2=480|";
    let port = "|RECORD=18|Name=X|Location.X=120|Location.Y=470|Width=50|";
    let typed = "|RECORD=18|Name=X|HarnessType=Z|Location.X=120|Location.Y=470|Width=50|";
    let middle = "|RECORD=218|LocationCount=2|X1=170|Y1=520|X2=170|Y2=450|";
    let end = "|RECORD=218|LocationCount=2|X1=170|Y1=470|X2=170|Y2=450|";
    for (port, line) in [(port, middle), (port, end), (typed, middle)] {
        let out = sheet(&doc(&[port, wire], &[line]), &SchOptions::default());
        let key = at(1200.0, 4700.0).um_key();
        assert_eq!(out.labels[0].position.um_key(), key, "{port} {line}");
    }
}

#[test]
fn a_harness_port_over_a_wire_goes_to_the_end_of_its_line() {
    let wire = "|RECORD=27|LocationCount=2|X1=120|Y1=460|X2=120|Y2=480|";
    let typed = "|RECORD=18|Name=X|HarnessType=Z|Location.X=120|Location.Y=470|Width=50|";
    let end = "|RECORD=218|LocationCount=2|X1=170|Y1=470|X2=170|Y2=450|";
    let out = sheet(&doc(&[typed, wire], &[end]), &SchOptions::default());
    let key = at(1700.0, 4700.0).um_key();
    assert_eq!(out.labels[0].position.um_key(), key);
}

#[test]
fn only_a_harness_port_is_placed_on_the_middle_of_a_line() {
    let port = "|RECORD=18|Name=X|Location.X=120|Location.Y=470|Width=50|";
    let line = "|RECORD=218|LocationCount=2|X1=170|Y1=520|X2=170|Y2=450|";
    let out = sheet(&doc(&[port], &[line]), &SchOptions::default());
    let key = at(1200.0, 4700.0).um_key();
    assert_eq!(out.labels[0].position.um_key(), key);
}

#[test]
fn a_wire_end_comes_before_a_line_passing_by() {
    // The left end is wired, the right end only lies on the line.
    let port = "|RECORD=18|Name=X|Location.X=120|Location.Y=470|Width=50|";
    let wire = "|RECORD=27|LocationCount=2|X1=90|Y1=470|X2=120|Y2=470|";
    let down = "|RECORD=218|LocationCount=2|X1=170|Y1=520|X2=170|Y2=450|";
    let out = sheet(&doc(&[port, wire], &[down]), &SchOptions::default());
    let key = at(1200.0, 4700.0).um_key();
    assert_eq!(out.labels[0].position.um_key(), key);
}
