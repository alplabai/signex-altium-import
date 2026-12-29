//! Overlined harness names (#30): each part of `PORT.ENTRY` is written
//! with its overbars before the parts are joined.

use crate::support::*;

/// Connector `BUS` with entries `D\0\` and `\X\`, port `B\U\S\` on it.
const CONNECTOR: [&str; 4] = [
    "|RECORD=215|Location.X=100|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
    "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop_Frac1=500000|Name=D\\0\\|",
    "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|DistanceFromTop_Frac1=500000|Name=\\X\\|",
    "|RECORD=217|OwnerIndexAdditionalList=T|Text=BUS|",
];
const PORT: &str =
    "|RECORD=18|Name=B\\U\\S\\|HarnessType=BUS|Location.X=170|Location.Y=490|Width=50|";

/// The port and each entry are written with their overbars; Signex joins
/// the signals by those written names (#119), so no signal label is added.
#[test]
fn the_port_and_entries_are_written_with_their_overbars() {
    let d = doc(&[PORT, WIRE_A, WIRE_B], &[&CONNECTOR[..], &[LINE]].concat());
    let out = sheet(&d, &flat());
    let texts: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["_~BUS~_"]);
    // A leading backslash bars nothing: `\X\` is `X` barred.
    let entries = out.harness.connectors[0].entries.iter();
    let mut names: Vec<&str> = entries.map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["_~D0~_", "_~X~_"]);
}

/// Entries `D\` and `D\\` of one connector are one name when written.
#[test]
fn two_entries_written_as_one_are_reported() {
    let connector = [
        CONNECTOR[0],
        "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop_Frac1=500000|Name=D\\|",
        "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|DistanceFromTop_Frac1=500000|Name=D\\\\|",
        CONNECTOR[3],
    ];
    let d = doc(&[PORT, WIRE_A, WIRE_B], &[&connector[..], &[LINE]].concat());
    let (_, report) = run(&d, &flat());
    let joined = report
        .items()
        .iter()
        .filter(|i| i.code == "sch.overline_names_joined");
    assert_eq!(joined.count(), 1);
}

/// A net label `N\` and a harness entry `N\\` name different things: a
/// net, and a signal of the harness. No report.
#[test]
fn a_net_label_and_a_harness_entry_are_not_compared() {
    let connector = [
        CONNECTOR[0],
        "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop_Frac1=500000|Name=N\\\\|",
        CONNECTOR[3],
    ];
    let label = "|RECORD=25|Location.X=300|Location.Y=300|Text=N\\|";
    let d = doc(&[PORT, WIRE_A, label], &[&connector[..], &[LINE]].concat());
    let (_, report) = run(&d, &flat());
    let codes = codes(&report);
    assert!(!codes.contains(&"sch.overline_names_joined"), "{codes:?}");
}
