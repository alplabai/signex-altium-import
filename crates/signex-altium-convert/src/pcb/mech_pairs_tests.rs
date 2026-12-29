//! #84: a board's mechanical layer pairs are carried as Signex pairs; what
//! Signex cannot hold is reported.

use altium_format::pcb::{Layer, PcbDoc, mechanical_pairs};
use signex_types::format::SnxPcb;
use signex_types::pcb::PcbBoard;

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

fn doc_with(params: &str) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.board.params = altium_format::Params::parse(params.as_bytes());
    doc.board.mechanical_pairs = mechanical_pairs(&doc.board.params);
    doc
}

fn convert_with(params: &str) -> (PcbBoard, Report) {
    let mut report = Report::default();
    let board = convert(&doc_with(params), &mut report).expect("converts");
    (board, report)
}

fn with_code<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
    report.items().iter().filter(|i| i.code == code).collect()
}

fn numbers(board: &PcbBoard) -> Vec<(u8, u8)> {
    board.options.mechanical_pairs.clone().into()
}

#[test]
fn two_pairs_are_carried_and_survive_the_file() {
    let (board, report) = convert_with(
        "|MECHPAIR0L1=MECHANICAL20|MECHPAIR0L2=MECHANICAL4|\
         MECHPAIR1L1=MECHANICAL24|MECHPAIR1L2=MECHANICAL25|",
    );
    assert_eq!(numbers(&board), [(4, 20), (24, 25)]);
    assert!(with_code(&report, "layer.mechanical_pair_not_held").is_empty());
    assert!(with_code(&report, "layer.mechanical_pair_unread").is_empty());
    assert!(with_code(&report, "layer.mechanical_pairs_not_carried").is_empty());
    let text = SnxPcb::new(board).write_string().expect("writes");
    assert!(text.contains("mechanical_pairs"), "{text}");
    let back = SnxPcb::parse(&text).expect("reads back").board;
    assert_eq!(numbers(&back), [(4, 20), (24, 25)]);
}

#[test]
fn a_pair_past_what_signex_holds_is_reported_and_the_rest_kept() {
    let (board, report) = convert_with(
        "|MECHPAIR0L1=MECHANICAL1|MECHPAIR0L2=MECHANICAL2|\
         MECHPAIR1L1=MECHANICAL3|MECHPAIR1L2=MECHANICAL40|",
    );
    assert_eq!(numbers(&board), [(1, 2)]);
    let items = with_code(&report, "layer.mechanical_pair_not_held");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].detail["pair"], serde_json::json!([3, 40]));
    assert!(
        items[0].message.contains("Mechanical 40"),
        "{}",
        items[0].message
    );
}

#[test]
fn a_malformed_pair_is_skipped_and_reported() {
    let (board, report) = convert_with(
        "|MECHPAIR0L1=MECHANICAL1|MECHPAIR0L2=MECHANICAL2|\
         MECHPAIR1L1=MECHANICAL3|MECHPAIR1L2=NOT A LAYER|",
    );
    assert_eq!(numbers(&board), [(1, 2)]);
    let unread = with_code(&report, "layer.mechanical_pair_unread");
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0].detail["pair"], 1);
}

/// Mechanical 13 and 15 named as the top and bottom assembly layers are
/// Signex's own sided assembly layers, which swap by themselves: no pair,
/// nothing reported. Assembly with a plain mechanical layer is reported.
#[test]
fn a_pair_of_sided_layers_needs_no_pair() {
    let names = "|LAYER69NAME=Top Assembly|LAYER71NAME=Bottom Assembly|";
    let (board, report) = convert_with(&format!(
        "{names}MECHPAIR0L1=MECHANICAL13|MECHPAIR0L2=MECHANICAL15|"
    ));
    assert!(board.options.mechanical_pairs.is_empty());
    assert!(with_code(&report, "layer.mechanical_pair_not_held").is_empty());

    let (board, report) = convert_with(&format!(
        "{names}MECHPAIR0L1=MECHANICAL13|MECHPAIR0L2=MECHANICAL2|"
    ));
    assert!(board.options.mechanical_pairs.is_empty());
    let items = with_code(&report, "layer.mechanical_pair_not_held");
    assert_eq!(items.len(), 1, "{:?}", report.items());
}

#[test]
fn no_pairs_means_no_pairs_and_no_report() {
    let (board, report) = convert_with("|LAYER57NAME=Mechanical 1|");
    assert!(board.options.mechanical_pairs.is_empty());
    for code in [
        "layer.mechanical_pair_not_held",
        "layer.mechanical_pair_unread",
        "layer.mechanical_pairs_not_carried",
    ] {
        assert!(with_code(&report, code).is_empty(), "{code}");
    }
}
