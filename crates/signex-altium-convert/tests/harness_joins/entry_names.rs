//! Signals of one harness that Signex would join by their names.

use std::collections::HashSet;

use altium_format::harness_file::HarnessFile;
use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::harness::{definitions, entry_names, port_signal_names};
use signex_altium_convert::sch::{PortScope, SchOptions};

use crate::support::*;

/// Port P on a connector UP with entry X, that goes on as [`CONNECTOR`], and
/// entry X.A, a signal.
fn dotted() -> SchDoc {
    let up = [
        "|RECORD=215|Location.X=170|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop=1|Name=X|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop=1|DistanceFromTop_Frac1=500000|Name=X.A|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let port = "|RECORD=18|Name=P|HarnessType=UP|Location.X=230|Location.Y=490|Width=50|";
    let wire = "|RECORD=27|LocationCount=2|X1=165|Y1=485|X2=170|Y2=485|";
    doc(&[port, WIRE_A, wire], &with_connector(&up))
}

/// [`CONNECTOR`] with both names taken away.
fn blank() -> SchDoc {
    let names = with_connector(&[]);
    let names: Vec<String> = names
        .iter()
        .map(|r| r.replace("Name=A|", "").replace("Name=B|", ""))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    doc(&[PORT, WIRE_A, WIRE_B], &names)
}

#[test]
fn an_entry_with_a_dot_is_not_a_nested_one() {
    let d = dotted();
    for opts in [SchOptions::default(), flat()] {
        let (out, report) = run(&d, &opts);
        let renamed = report.items().iter();
        let renamed: Vec<_> = renamed
            .filter(|i| i.code == "sch.harness_entry_renamed")
            .collect();
        assert_eq!(renamed.len(), 1);
        assert_eq!(renamed[0].detail["entry"], "X.A");
        assert_eq!(renamed[0].detail["written"], "X_A");
        let nets = Nets::of(&[&out]);
        assert!(!nets.joined((0, entry(&out, "A")), (0, entry(&out, "X_A"))));
    }
}

#[test]
fn a_renamed_entry_has_the_new_name_on_every_sheet() {
    // The other sheet has no harness on X, and its own definition file.
    let other = with_connector(&[]);
    let other: Vec<String> = other
        .iter()
        .map(|r| r.replace("Name=A|", "Name=X.A|"))
        .collect();
    let other: Vec<&str> = other.iter().map(String::as_str).collect();
    let (one, two) = (dotted(), doc(&[PORT, WIRE_A], &other));
    let names = entry_names([&one, &two]);
    assert_eq!(names.len(), 1);
    let opts = SchOptions {
        harness_entry_names: names,
        harness_net_names: port_signal_names([&one, &two]),
        ..flat()
    };
    let out = [sheet(&one, &opts), sheet(&two, &opts)];
    let nets = Nets::of(&[&out[0], &out[1]]);
    let (a, b) = (entry(&out[0], "X_A"), entry(&out[1], "X_A"));
    assert!(nets.joined((0, a), (1, b)));

    let file = HarnessFile::parse("UP=X,X.A");
    let defs = definitions(&[("S".into(), file)], [&one, &two], &mut Report::default());
    assert_eq!(defs[0].entry_names(), ["X", "X_A"]);
}

#[test]
fn two_entries_without_a_name_are_two_signals() {
    let d = blank();
    for opts in [SchOptions::default(), flat()] {
        let (out, report) = run(&d, &opts);
        assert!(codes(&report).contains(&"sch.harness_entry_renamed"));
        let entries = out.harness.connectors.iter().flat_map(|c| &c.entries);
        let names: Vec<&str> = entries.map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["", "UNNAMED_2"]);
        let nets = Nets::of(&[&out]);
        assert!(!nets.joined((0, at(800.0, 4950.0)), (0, at(800.0, 4850.0))));
        let labels: HashSet<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
        let flat = opts.port_scope == PortScope::Global;
        assert_eq!(labels.contains("P.UNNAMED_2"), flat);
    }
}

#[test]
fn names_that_stay_apart_are_kept() {
    // Entry X.A with no entry X beside it.
    let records = with_connector(&[]);
    let records: Vec<String> = records
        .iter()
        .map(|r| r.replace("Name=A|", "Name=X.A|"))
        .collect();
    let records: Vec<&str> = records.iter().map(String::as_str).collect();
    let (out, report) = run(&doc(&[PORT, WIRE_A], &records), &SchOptions::default());
    entry(&out, "X.A");
    assert!(report.is_empty(), "{report}");
}
