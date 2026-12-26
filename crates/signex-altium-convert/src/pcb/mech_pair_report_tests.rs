//! #84: a board's mechanical layer pairs are reported, not carried.

use altium_format::pcb::{Layer, mechanical_pairs};

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

fn report_for(params: &str) -> Report {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.board.params = altium_format::Params::parse(params.as_bytes());
    doc.board.mechanical_pairs = mechanical_pairs(&doc.board.params);
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    report
}

fn with_code<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
    report.items().iter().filter(|i| i.code == code).collect()
}

#[test]
fn pairs_across_both_ranges_are_reported_once() {
    let report = report_for(
        "|MECHPAIR0L1=MECHANICAL20|MECHPAIR0L2=MECHANICAL4|\
         MECHPAIR1L1=MECHANICAL24|MECHPAIR1L2=MECHANICAL25|",
    );
    let items = with_code(&report, "layer.mechanical_pairs_not_carried");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].detail["count"], 2);
    assert_eq!(
        items[0].detail["pairs"],
        serde_json::json!([[20, 4], [24, 25]])
    );
    assert!(
        items[0].message.contains("20-4, 24-25"),
        "{}",
        items[0].message
    );
    assert!(with_code(&report, "layer.mechanical_pair_unread").is_empty());
}

#[test]
fn a_malformed_pair_is_skipped_and_reported() {
    let report = report_for(
        "|MECHPAIR0L1=MECHANICAL1|MECHPAIR0L2=MECHANICAL2|\
         MECHPAIR1L1=MECHANICAL3|MECHPAIR1L2=NOT A LAYER|",
    );
    let carried = with_code(&report, "layer.mechanical_pairs_not_carried");
    assert_eq!(carried[0].detail["count"], 1);
    let unread = with_code(&report, "layer.mechanical_pair_unread");
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].detail["pair"], 1);
}

#[test]
fn no_pairs_means_no_report() {
    let report = report_for("|LAYER57NAME=Mechanical 1|");
    assert!(with_code(&report, "layer.mechanical_pairs_not_carried").is_empty());
    assert!(with_code(&report, "layer.mechanical_pair_unread").is_empty());
}
