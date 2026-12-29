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
fn wires_that_cross_at_an_entry_are_not_joined() {
    let down = "|RECORD=27|LocationCount=2|X1=100|Y1=520|X2=100|Y2=490|";
    for opts in [SchOptions::default(), flat()] {
        let (out, report) = run(&doc(&[PORT, THROUGH, down], &with_connector(&[])), &opts);
        assert!(out.junctions.is_empty());
        let nets = Nets::of(&[&out]);
        assert!(!nets.joined((0, at(800.0, 4950.0)), (0, at(1000.0, 5200.0))));
        // No name for the entry's net, which would be put on one of the wires.
        assert!(out.labels.iter().all(|l| l.text != "P.A"));
        let items = report.items().iter();
        let items: Vec<_> = items
            .filter(|i| i.code == "sch.harness_entry_crossing")
            .collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["entry"], "A");
        let place = at(1000.0, 4950.0);
        assert_eq!(items[0].detail["x"].as_f64().unwrap(), 25.4);
        assert!((items[0].detail["y"].as_f64().unwrap() - place.y).abs() < 1e-6);
    }
}

#[test]
fn a_wire_that_ends_on_a_crossing_is_joined_to_the_entry() {
    let down = "|RECORD=27|LocationCount=2|X1=100|Y1=520|X2=100|Y2=490|";
    let ending = "|RECORD=27|LocationCount=2|X1=100|Y1=495|X2=120|Y2=520|";
    for (main, ends) in [
        (&[PORT, THROUGH, down][..], false),
        (&[PORT, THROUGH, down, ending], true),
    ] {
        let d = doc(main, &with_connector(&[]));
        let (out, report) = run(&d, &SchOptions::default());
        let nets = Nets::of(&[&out]);
        let a = (0, entry(&out, "A"));
        assert_eq!(nets.joined(a, (0, at(1200.0, 5200.0))), ends);
        // A wire that ends on the crossing gets a junction there (#28): the
        // source joins it to both crossing wires, so the entry is on all
        // three, and the crossing is no longer one without a junction.
        assert_eq!(nets.joined(a, (0, at(800.0, 4950.0))), ends);
        let items = report.items().iter();
        let crossing = items.filter(|i| i.code == "sch.harness_entry_crossing");
        let crossing: Vec<_> = crossing.collect();
        if ends {
            assert!(crossing.is_empty());
            let items = report.items().iter();
            let added: Vec<_> = items.filter(|i| i.code == "sch.junction_added").collect();
            assert_eq!(added.len(), 1);
            assert_eq!(added[0].detail["crossing"], true);
            assert_eq!(out.junctions.len(), 1);
            continue;
        }
        assert_eq!(crossing.len(), 1);
        assert_eq!(crossing[0].detail["wire_ends"], ends);
        let says = crossing[0].message.contains("only to the wire that ends");
        assert_eq!(says, ends, "{}", crossing[0].message);
    }
}

#[test]
fn a_junction_on_a_crossing_joins_the_entry_too() {
    let down = "|RECORD=27|LocationCount=2|X1=100|Y1=520|X2=100|Y2=490|";
    let dot = "|RECORD=29|Location.X=100|Location.Y=495|";
    let main = [PORT, THROUGH, down, dot];
    let (out, report) = run(&doc(&main, &with_connector(&[])), &flat());
    let nets = Nets::of(&[&out]);
    assert!(nets.joined((0, entry(&out, "A")), (0, at(1000.0, 5200.0))));
    // #119: nothing is added for the port's signals on a flat design.
    assert!(codes(&report).is_empty(), "{report}");
}

/// #119: a net label on a wire through an entry stays a net label; it used
/// to become the signal's global label on a flat design.
#[test]
fn a_name_on_a_wire_through_an_entry_stays_a_net_label() {
    let label = "|RECORD=25|Location.X=80|Location.Y=495|Text=P.A|";
    let out = sheet(&doc(&[PORT, THROUGH, label], &with_connector(&[])), &flat());
    let named: Vec<_> = out.labels.iter().filter(|l| l.text == "P.A").collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].label_type, LabelType::Net);
}
