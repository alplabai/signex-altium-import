//! The global names of harness signals: no two nets share one.

use std::collections::HashMap;

use altium_format::sch::SchDoc;
use signex_altium_convert::harness::port_signal_names;
use signex_altium_convert::sch::SchOptions;
use signex_types::schematic::{LabelType, SchematicSheet};

use crate::support::*;

/// Every sheet of a flat project converted with the project's names.
fn project(docs: &[&SchDoc]) -> Vec<SchematicSheet> {
    let opts = SchOptions {
        harness_net_names: port_signal_names(docs.iter().copied()),
        ..flat()
    };
    docs.iter().map(|d| sheet(d, &opts)).collect()
}

/// Port Q of type UP, whose entry X goes on as the `BUS` connector.
fn nested(port: &str) -> SchDoc {
    let up = [
        "|RECORD=215|Location.X=170|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop=1|Name=X|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let port =
        format!("|RECORD=18|Name={port}|HarnessType=UP|Location.X=230|Location.Y=490|Width=50|");
    doc(&[&port, WIRE_A], &with_connector(&up))
}

#[test]
fn names_with_dots_stay_apart() {
    // Entry X.A of port P, and entry A of port P.X.
    let dotted = PORT.replace("Name=P", "Name=P.X");
    let (one, two) = (nested("P"), doc(&[&dotted, WIRE_A], &with_connector(&[])));
    let out = project(&[&one, &two, &one]);
    let nets = Nets::of(&[&out[0], &out[1], &out[2]]);
    let a = [0, 1, 2].map(|i| (i, entry(&out[i], "A")));
    assert!(!nets.joined(a[0], a[1]), "two nets are shorted");
    assert!(nets.joined(a[0], a[2]), "one net is split");
}

#[test]
fn a_label_on_another_wire_does_not_name_the_entry() {
    // Label SIG is on A's wire, but Signex gives it to the wire that ends
    // there, or to the one of two crossing wires whose ends come first.
    let label = "|RECORD=25|Location.X=90|Location.Y=495|Text=SIG|";
    let ending = "|RECORD=27|LocationCount=2|X1=90|Y1=495|X2=90|Y2=520|";
    let crossing = "|RECORD=27|LocationCount=2|X1=70|Y1=505|X2=110|Y2=485|";
    let two = doc(&[PORT, WIRE_A, label], &with_connector(&[]));
    for other in [ending, crossing] {
        let one = doc(&[PORT, WIRE_A, other, label], &with_connector(&[]));
        let out = project(&[&one, &two]);
        let nets = Nets::of(&[&out[0], &out[1]]);
        let a = [0, 1].map(|i| (i, entry(&out[i], "A")));
        assert!(nets.joined(a[0], a[1]), "{other}");
    }
}

#[test]
fn a_label_on_the_entrys_own_wire_is_not_doubled() {
    // The other wire crosses, and its ends come after those of A's wire.
    let label = "|RECORD=25|Location.X=90|Location.Y=495|Text=SIG|";
    let crossing = "|RECORD=27|LocationCount=2|X1=90|Y1=470|X2=90|Y2=520|";
    let one = doc(&[PORT, WIRE_A, crossing, label], &with_connector(&[]));
    let two = doc(&[PORT, WIRE_A, label], &with_connector(&[]));
    let out = project(&[&one, &two]);
    let named = out[0].labels.iter().filter(|l| l.text == "SIG");
    assert_eq!(named.count(), 1);
    let nets = Nets::of(&[&out[0], &out[1]]);
    let a = [0, 1].map(|i| (i, entry(&out[i], "A")));
    assert!(nets.joined(a[0], a[1]));
}

/// #28: a wire that ends on the crossing at entry A gets a junction there,
/// so the entry is on the crossing wires' net, and the label on one of them
/// names the signal, not the fallback.
#[test]
fn a_label_reached_through_an_added_junction_names_the_signal() {
    let label = "|RECORD=25|Location.X=90|Location.Y=495|Text=SIG|";
    let through = "|RECORD=27|LocationCount=2|X1=80|Y1=495|X2=120|Y2=495|";
    let down = "|RECORD=27|LocationCount=2|X1=100|Y1=520|X2=100|Y2=490|";
    let ending = "|RECORD=27|LocationCount=2|X1=100|Y1=495|X2=120|Y2=520|";
    let one = doc(&[PORT, through, down, ending, label], &with_connector(&[]));
    let two = doc(&[PORT, WIRE_A, label], &with_connector(&[]));
    let out = project(&[&one, &two]);
    for s in &out {
        assert!(s.labels.iter().all(|l| l.text != "P.A"), "{:?}", s.labels);
    }
    let nets = Nets::of(&[&out[0], &out[1]]);
    let a = [0, 1].map(|i| (i, entry(&out[i], "A")));
    assert!(nets.joined(a[0], a[1]));
}

#[test]
fn a_label_on_crossing_wires_that_joins_them_is_reported() {
    let label = "|RECORD=25|Location.X=90|Location.Y=495|Text=SIG|";
    let two = doc(&[PORT, WIRE_A, label], &with_connector(&[]));
    // Signex gives the label to the first wire, which is not A's, so A's gets
    // one too; to A's wire, which the second crosses; and to the third, which
    // ends there.
    for (other, joins) in [
        (
            "|RECORD=27|LocationCount=2|X1=70|Y1=505|X2=110|Y2=485|",
            true,
        ),
        (
            "|RECORD=27|LocationCount=2|X1=90|Y1=470|X2=90|Y2=520|",
            false,
        ),
        (
            "|RECORD=27|LocationCount=2|X1=90|Y1=495|X2=90|Y2=520|",
            false,
        ),
    ] {
        let one = doc(&[PORT, WIRE_A, other, label], &with_connector(&[]));
        let opts = SchOptions {
            harness_net_names: port_signal_names([&one, &two]),
            ..flat()
        };
        let (_, report) = run(&one, &opts);
        let items = report.items().iter();
        let items: Vec<_> = items
            .filter(|i| i.code == "sch.harness_label_crossing")
            .collect();
        assert_eq!(items.len(), usize::from(joins), "{other}");
        for item in items {
            assert_eq!(item.detail["label"], "SIG");
            let place = at(900.0, 4950.0);
            assert!((item.detail["x"].as_f64().unwrap() - place.x).abs() < 1e-6);
            assert!((item.detail["y"].as_f64().unwrap() - place.y).abs() < 1e-6);
        }
    }
}

#[test]
fn a_fallback_name_that_exists_is_not_used() {
    let harness = doc(&[PORT, WIRE_A], &with_connector(&[]));
    let far = "|RECORD=27|LocationCount=2|X1=300|Y1=300|X2=320|Y2=300|";
    for other in [
        "|RECORD=18|Name=P.A|Location.X=320|Location.Y=300|Width=50|",
        "|RECORD=17|Text=P.A|Location.X=320|Location.Y=300|IsCrossSheetConnector=T|",
    ] {
        let out = project(&[&harness, &doc(&[far, other], &[])]);
        let nets = Nets::of(&[&out[0], &out[1]]);
        let joined = nets.joined((0, entry(&out[0], "A")), (1, at(3200.0, 3000.0)));
        assert!(!joined, "shorted by {other}");
    }
}

#[test]
fn a_fallback_name_on_another_net_of_the_sheet_is_not_used() {
    // Also for a sheet converted alone, without the project's names.
    let far = "|RECORD=27|LocationCount=2|X1=300|Y1=300|X2=320|Y2=300|";
    let label = "|RECORD=25|Location.X=300|Location.Y=300|Text=P.A|";
    let d = doc(&[PORT, WIRE_A, far, label], &with_connector(&[]));
    let (alone, report) = run(&d, &flat());
    assert!(codes(&report).contains(&"sch.harness_name_changed"));
    for out in [alone, project(&[&d]).remove(0)] {
        let nets = Nets::of(&[&out]);
        assert!(!nets.joined((0, entry(&out, "A")), (0, at(3000.0, 3000.0))));
    }
}

#[test]
fn a_picked_label_that_is_the_fallback_of_another_signal() {
    // The net of A is called P.B; B has no label of its own.
    let label = "|RECORD=25|Location.X=85|Location.Y=495|Text=P.B|";
    let d = doc(&[PORT, WIRE_A, WIRE_B, label], &with_connector(&[]));
    for out in [sheet(&d, &flat()), project(&[&d, &d]).remove(0)] {
        let nets = Nets::of(&[&out]);
        assert!(!nets.joined((0, entry(&out, "A")), (0, entry(&out, "B"))));
    }
    let names = port_signal_names([&d, &d]);
    assert_eq!(names["P.A"], "P.B");
}

#[test]
fn names_without_a_clash_stay_as_they_were() {
    let d = doc(&[PORT, WIRE_A, WIRE_B], &with_connector(&[]));
    assert_eq!(port_signal_names([&d, &d]), HashMap::new());
    let (out, report) = run(&d, &flat());
    let global = |l: &&signex_types::schematic::Label| l.label_type == LabelType::Global;
    let names: Vec<&str> = out
        .labels
        .iter()
        .filter(global)
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(names, ["P", "P.A", "P.B"]);
    assert_eq!(codes(&report), ["sch.harness_port_labels"]);
}
