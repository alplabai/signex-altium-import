//! An entry on the middle of a wire.

use signex_altium_convert::sch::SchOptions;
use signex_types::schematic::LabelType;

use crate::support::*;

/// A's wire runs on to (1200, 4950).
const THROUGH: &str = "|RECORD=27|LocationCount=2|X1=80|Y1=495|X2=120|Y2=495|";

#[test]
fn an_entry_inside_a_wire_gets_a_junction() {
    // B's wire only ends there.
    let d = doc(&[PORT, THROUGH, WIRE_B], &with_connector(&[]));
    for opts in [SchOptions::default(), flat()] {
        let out = sheet(&d, &opts);
        let nets = Nets::of(&[&out]);
        assert!(nets.joined((0, entry(&out, "A")), (0, at(800.0, 4950.0))));
        assert_eq!(out.junctions.len(), 1);
    }
}

#[test]
fn a_junction_the_sheet_has_is_not_doubled() {
    let dot = "|RECORD=29|Location.X=100|Location.Y=495|";
    let d = doc(&[PORT, THROUGH, dot], &with_connector(&[]));
    assert_eq!(sheet(&d, &flat()).junctions.len(), 1);
}

#[test]
fn a_harness_entry_over_a_wire_gets_none() {
    // Entry A goes on as a harness; the wire under it is another net.
    let nested = "|RECORD=218|LocationCount=2|X1=100|Y1=495|X2=60|Y2=495|";
    let crossing = "|RECORD=27|LocationCount=2|X1=100|Y1=520|X2=100|Y2=490|";
    let d = doc(&[PORT, crossing], &with_connector(&[nested]));
    assert!(sheet(&d, &flat()).junctions.is_empty());
}

#[test]
fn a_name_on_a_wire_through_an_entry_is_reused() {
    let label = "|RECORD=25|Location.X=80|Location.Y=495|Text=P.A|";
    let out = sheet(&doc(&[PORT, THROUGH, label], &with_connector(&[])), &flat());
    let named: Vec<_> = out.labels.iter().filter(|l| l.text == "P.A").collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].label_type, LabelType::Global);
}
