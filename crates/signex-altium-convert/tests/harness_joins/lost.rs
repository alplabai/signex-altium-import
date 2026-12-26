//! Harness connections that Signex cannot carry are reported.

use signex_altium_convert::sch::SchOptions;

use crate::support::*;

const SYMBOL_1: &str = "|RECORD=15|UniqueID=SH1|Location.X=170|Location.Y=500|XSize=50|YSize=50|";
const SYMBOL_2: &str = "|RECORD=15|UniqueID=SH2|Location.X=300|Location.Y=500|XSize=50|YSize=50|";
/// On the left side of symbol 1 at (1700, 4900), of symbol 2 at (3000, 4900).
const ENTRY_1: &str = "|RECORD=16|OwnerIndex=1|Name=P|DistanceFromTop=1|HarnessType=BUS|";
const ENTRY_2: &str = "|RECORD=16|OwnerIndex=2|Name=Q|DistanceFromTop=1|HarnessType=BUS|";
const ACROSS: &str = "|RECORD=218|LocationCount=2|X1=170|Y1=490|X2=300|Y2=490|";

fn reported(main: &[&str], additional: &[&str]) -> Vec<serde_json::Value> {
    let opts = SchOptions {
        sheet_name: "Top".into(),
        ..Default::default()
    };
    let (_, report) = run(&doc(main, additional), &opts);
    let lost = |i: &&signex_altium_convert::report::Item| i.code == "sch.harness_not_carried";
    let items = report.items().iter().filter(lost);
    items.map(|i| i.detail.clone()).collect()
}

#[test]
fn two_sheet_entries_without_a_connector() {
    let got = reported(&[SYMBOL_1, SYMBOL_2, ENTRY_1, ENTRY_2], &[ACROSS]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["sheet"], "Top");
    assert_eq!(got[0]["harness"], "BUS");
    assert_eq!(got[0]["names"], serde_json::json!(["P", "Q"]));
}

#[test]
fn two_sheet_entries_that_touch() {
    let beside = "|RECORD=15|UniqueID=SH3|Location.X=120|Location.Y=500|XSize=50|YSize=50|";
    let right = "|RECORD=16|OwnerIndex=2|Name=Q|Side=1|DistanceFromTop=1|HarnessType=BUS|";
    assert_eq!(reported(&[SYMBOL_1, beside, ENTRY_1, right], &[]).len(), 1);
}

#[test]
fn two_ports_without_a_connector() {
    let other = "|RECORD=18|Name=R|HarnessType=BUS|Location.X=110|Location.Y=490|Width=50|";
    assert_eq!(reported(&[PORT, other], &[LINE]).len(), 1);
}

#[test]
fn a_connector_entry_straight_to_a_sheet_entry() {
    // Entry B of a connector of another type goes on as the harness BUS.
    let outer = [
        "|RECORD=215|Location.X=170|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|Name=X|",
        "|RECORD=217|OwnerIndexAdditionalList=T|Text=UP|",
    ];
    let symbol = "|RECORD=15|UniqueID=SH4|Location.X=120|Location.Y=500|XSize=50|YSize=50|";
    let entry = "|RECORD=16|OwnerIndex=1|Name=P|Side=1|DistanceFromTop=1|HarnessType=BUS|";
    assert_eq!(reported(&[symbol, entry], &outer).len(), 1);
}

#[test]
fn what_signex_carries_is_not_reported() {
    // A connector, and a port that passes a harness on to a sheet entry.
    let main = [
        PORT,
        SYMBOL_2,
        "|RECORD=16|OwnerIndex=2|Name=Q|DistanceFromTop=1|",
    ];
    assert!(reported(&main, &with_connector(&[])).is_empty());
    let port = "|RECORD=18|Name=P|HarnessType=BUS|Location.X=120|Location.Y=490|Width=50|";
    assert!(reported(&[SYMBOL_1, ENTRY_1, port], &[ACROSS]).is_empty());
    // An end in the open joins nothing in the source either.
    assert!(reported(&[SYMBOL_1, ENTRY_1], &[ACROSS]).is_empty());
}
