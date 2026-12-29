//! Overlined harness names (#30): the port and each entry are written with
//! their overbars, and Signex joins a flat design's signals by those
//! written names.

use crate::support::*;

/// #119: entry `A\` under port P on one sheet and `A\\` on another are
/// both written `_~A~_`; with global ports Signex joins the two signals,
/// the source keeps them apart, so the project check reports them.
#[test]
fn entries_written_as_one_across_sheets_are_reported() {
    let sheet = |entry: &str| {
        let records = with_connector(&[]);
        let records: Vec<String> = (records.iter())
            .map(|r| r.replace("Name=A|", &format!("Name={entry}|")))
            .collect();
        let records: Vec<&str> = records.iter().map(String::as_str).collect();
        doc(&[crate::support::PORT, WIRE_A, WIRE_B], &records)
    };
    let (one, two) = (sheet("A\\"), sheet("A\\\\"));
    let sheets = [("one.SchDoc", &one), ("two.SchDoc", &two)];
    let joined = |global: bool| {
        let mut report = signex_altium_convert::Report::default();
        signex_altium_convert::report_project_joins(sheets.iter().copied(), global, &mut report);
        let items = report.items().iter();
        let items = items.filter(|i| i.code == "sch.overline_names_joined");
        items.map(|i| i.detail.clone()).collect::<Vec<_>>()
    };
    let found = joined(true);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["written"], "P._~A~_");
    assert_eq!(found[0]["harness"], "P");
    assert_eq!(found[0]["names"], serde_json::json!(["P.A\\", "P.A\\\\"]));
    // Hierarchical ports join only through their parent's sheet entry.
    assert!(joined(false).is_empty());
}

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
