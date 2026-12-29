//! Signals of one harness that Signex would join by their names.

use std::collections::HashSet;

use altium_format::harness_file::HarnessFile;
use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::harness::{definitions, entry_names};
use signex_altium_convert::sch::SchOptions;

use crate::netlist::{on_one_net, one_pin_part, project_netlist};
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
        ..flat()
    };
    // Both sheets write the entry as X_A, the path Signex joins them by
    // (#119); neither gets a label for it.
    let mut out = [sheet(&one, &opts), sheet(&two, &opts)];
    for s in &out {
        let texts: Vec<&str> = s.labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["P"]);
    }
    // A part on X_A of each sheet, and one on the other leaf of each: X.A
    // (entry A under X) on the first, B on the second.
    let points = [
        (entry(&out[0], "X_A"), entry(&out[0], "A")),
        (entry(&out[1], "X_A"), entry(&out[1], "B")),
    ];
    let parts = [("U1", "U3"), ("U2", "U4")];
    for ((s, (renamed, other)), (a, b)) in out.iter_mut().zip(points).zip(parts) {
        one_pin_part(s, a, renamed);
        one_pin_part(s, b, other);
    }
    let [one_out, two_out] = out;
    let nets = project_netlist(vec![("one.snxsch", one_out), ("two.snxsch", two_out)]);
    assert!(on_one_net(&nets, "U1", "U2"), "X_A with X_A");
    assert!(!on_one_net(&nets, "U1", "U3"));
    assert!(!on_one_net(&nets, "U2", "U4"));
    assert!(!on_one_net(&nets, "U3", "U4"), "X.A is not B");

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
        // #119: no label for the renamed signal on either design.
        let labels: HashSet<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
        assert!(!labels.contains("P.UNNAMED_2"));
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

/// Port P on a connector UP whose entry X goes on as [`CONNECTOR`].
fn nested() -> SchDoc {
    let up = [
        "|RECORD=215|Location.X=170|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop=1|Name=X|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let port = "|RECORD=18|Name=P|HarnessType=UP|Location.X=230|Location.Y=490|Width=50|";
    doc(&[port, WIRE_A], &with_connector(&up))
}

/// A connector UP with the wired entry `name`, its harness on sheet entry P.
fn parent(name: &str) -> SchDoc {
    let name = format!("Name={name}|");
    let up = with_connector(&[]);
    let up = up.iter().map(|r| r.replace("Name=A|", &name));
    let up: Vec<String> = up.map(|r| r.replace("Text=BUS", "Text=UP")).collect();
    let up: Vec<&str> = up.iter().map(String::as_str).collect();
    let symbol = "|RECORD=15|UniqueID=SH1|Location.X=170|Location.Y=500|XSize=50|YSize=50|";
    let pin = "|RECORD=16|OwnerIndex=1|Name=P|DistanceFromTop=1|HarnessType=UP|";
    doc(&[symbol, pin, WIRE_A], &up)
}

#[test]
fn an_entry_with_a_dot_is_not_a_nested_one_of_another_sheet() {
    // Signex joins the parent's sheet entry to the child's port name by name.
    let (parent, child) = (parent("X.A"), nested());
    for docs in [[&parent, &child], [&child, &parent]] {
        let opts = SchOptions {
            harness_entry_names: entry_names(docs),
            ..Default::default()
        };
        let (up, report) = run(&parent, &opts);
        entry(&up, "X_A");
        assert_eq!(codes(&report), ["sch.harness_entry_renamed"]);
        assert_eq!(report.items()[0].detail["entry"], "X.A");
        assert_eq!(report.items()[0].detail["written"], "X_A");
        let (down, report) = run(&child, &opts);
        entry(&down, "X");
        entry(&down, "A");
        assert!(report.is_empty(), "{report}");
    }
}

#[test]
fn a_new_entry_name_is_no_piece_of_another() {
    // A harness under X.A with entry B would become X_A.B, an entry's name.
    let docs = [&parent("X.A"), &nested(), &parent("X_A.B")];
    let names = entry_names(docs);
    assert_eq!(names.len(), 1);
    assert_eq!(names["X.A"], "X_A_2");
}
