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

#[test]
fn a_signal_name_joins_the_written_parts() {
    let d = doc(&[PORT, WIRE_A, WIRE_B], &[&CONNECTOR[..], &[LINE]].concat());
    let out = sheet(&d, &flat());
    let texts: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
    // A leading backslash bars nothing: `\X\` is `X` barred.
    for want in ["_~BUS~_._~D0~_", "_~BUS~_._~X~_"] {
        assert!(texts.contains(&want), "{want} not in {texts:?}");
    }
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
