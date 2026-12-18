//! Only connectors leaving right were seen in a real file, so a wrong guess
//! about the other sides must not pass in silence.

use signex_altium_convert::sch::SchOptions;

use crate::support::*;

#[test]
fn entries_on_the_other_side_of_their_wires_are_reported() {
    // Side 0: the entries are read as on the right, the wires end left.
    let left = CONNECTOR[0].replace("|HarnessConnectorSide=1", "");
    let connector = [&left, CONNECTOR[1], CONNECTOR[2], CONNECTOR[3]];
    let (_, report) = run(&doc(&[WIRE_A, WIRE_B], &connector), &SchOptions::default());
    assert_eq!(codes(&report), ["sch.harness_entry_side"; 2]);
    assert_eq!(report.items()[0].detail["entry"], "A");
    assert_eq!(report.items()[0].detail["side"], 0);
}

#[test]
fn an_entry_with_nothing_on_either_side_is_fine() {
    let (_, report) = run(&doc(&[WIRE_A], &CONNECTOR), &SchOptions::default());
    assert!(report.is_empty(), "{report}");
}
