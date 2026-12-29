//! A harness line that runs over a connector's entry without ending there.

use signex_altium_convert::sch::SchOptions;

use crate::support::*;

/// Connector Z, entry ZA at (300, 5350), and its line: right, then down over
/// entry A of [`CONNECTOR`] at (1000, 4950).
const OTHER: [&str; 4] = [
    "|RECORD=215|Location.X=30|Location.Y=540|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
    "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop_Frac1=500000|Name=ZA|",
    "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=Z|",
    "|RECORD=218|LocationCount=3|X1=90|Y1=530|X2=100|Y2=530|X3=100|Y3=490|",
];
const WIRE_ZA: &str = "|RECORD=27|LocationCount=2|X1=10|Y1=535|X2=30|Y2=535|";

#[test]
fn the_entry_keeps_its_own_signal() {
    let d = doc(&[PORT, WIRE_A, WIRE_B, WIRE_ZA], &with_connector(&OTHER));
    let out = sheet(&d, &flat());
    // #119: only the port is a label; no signal label is added.
    let names: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(names, ["P"]);
    let nets = Nets::of(&[&out]);
    assert!(!nets.joined((0, entry(&out, "A")), (0, entry(&out, "ZA"))));
}

#[test]
fn it_is_reported_since_signex_reads_it_as_nested() {
    let d = doc(&[PORT, WIRE_A, WIRE_B, WIRE_ZA], &with_connector(&OTHER));
    for opts in [SchOptions::default(), flat()] {
        let (_, report) = run(&d, &opts);
        let over = report.items().iter();
        let over: Vec<_> = over
            .filter(|i| i.code == "sch.harness_line_over_entry")
            .collect();
        assert_eq!(over.len(), 1);
        assert_eq!(over[0].detail["harness"], "BUS");
        assert_eq!(over[0].detail["entry"], "A");
        assert_eq!(over[0].detail["line"], "Z");
    }
}

#[test]
fn a_line_that_ends_there_is_still_nested() {
    let ends = "|RECORD=218|LocationCount=3|X1=90|Y1=530|X2=100|Y2=530|X3=100|Y3=495|";
    let other = [OTHER[0], OTHER[1], OTHER[2], ends];
    let (out, report) = run(&doc(&[PORT, WIRE_ZA], &with_connector(&other)), &flat());
    // Nested: Z's line is A's harness, so ZA's signal is P.A.ZA in Signex's
    // naming (#119); the importer adds no label for it.
    entry(&out, "ZA");
    assert!(out.labels.iter().all(|l| l.text != "P.A.ZA"));
    assert!(!codes(&report).contains(&"sch.harness_line_over_entry"));
}
