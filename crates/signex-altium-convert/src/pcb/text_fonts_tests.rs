use altium_format::pcb::{Layer, Text, TextFont};

use super::*;
use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

fn text(font: TextFont, name: Option<&str>, inverted: bool) -> Text {
    Text {
        common: altium_format::pcb::Common {
            layer: Layer::TOP_OVERLAY,
            ..Default::default()
        },
        text: "T".into(),
        height: 60.0,
        font,
        font_name: name.map(str::to_string),
        inverted,
        ..Default::default()
    }
}

/// A free text of the board's one footprint.
fn fp_text(font: TextFont, name: Option<&str>, inverted: bool) -> Text {
    let mut t = text(font, name, inverted);
    t.common.component = Some(0);
    t
}

fn lines(report: &Report) -> Vec<serde_json::Value> {
    let items = report.items().iter();
    let found = items.filter(|i| i.code == "pcb.text_font_stroke");
    found.map(|i| i.detail.clone()).collect()
}

fn message(report: &Report) -> String {
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.text_font_stroke");
    item.expect("the line").message.clone()
}

/// #126: a board says once how many barcodes it draws with the stroke
/// font, on the board or on a footprint. Since #214 a footprint's TrueType
/// free text keeps its face, as a board string does (#145), so it is not
/// counted; nor is a stroke text.
#[test]
fn a_board_says_once_how_many_barcodes_lose_their_font() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![
        fp_text(TextFont::TrueType, Some("Sans"), false),
        fp_text(TextFont::TrueType, Some("Serif"), true),
        fp_text(TextFont::Stroke, None, true),
        fp_text(TextFont::Barcode, None, false),
        text(TextFont::Barcode, None, false),
    ];
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    assert_eq!(lines(&report), [serde_json::json!({ "barcodes": 2 })]);
    assert_eq!(
        message(&report),
        "2 barcode(s) are drawn with Signex's stroke font"
    );
}

/// Review of #126: only imported texts with something to draw count: a
/// barcode dropped from the multi-layer and an empty one are left out.
#[test]
fn dropped_and_empty_texts_are_not_counted() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut dropped = fp_text(TextFont::Barcode, None, false);
    dropped.common.layer = Layer::MULTI_LAYER;
    let mut empty = fp_text(TextFont::Barcode, None, false);
    empty.text.clear();
    doc.primitives.texts = vec![dropped, empty, fp_text(TextFont::Barcode, None, false)];
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    assert_eq!(lines(&report), [serde_json::json!({ "barcodes": 1 })]);
}

/// #126: a board of stroke texts only says nothing.
#[test]
fn a_stroke_only_board_says_nothing() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![text(TextFont::Stroke, None, false); 3];
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    assert!(lines(&report).is_empty());
}

/// A kind byte the format does not define is read as TrueType and keeps
/// its face, so it is not counted here; a barcode is.
#[test]
fn unknown_kinds_are_not_counted_and_barcodes_are() {
    let odd = FontTally::of(&[text(TextFont::Other(7), Some("Sans"), false)]);
    assert_eq!(odd, FontTally::default());
    let mut report = Report::default();
    odd.report(&mut report);
    assert!(lines(&report).is_empty());
    let tally = FontTally::of(&[text(TextFont::Barcode, None, true)]);
    let mut report = Report::default();
    tally.report(&mut report);
    assert_eq!(
        message(&report),
        "1 barcode(s) are drawn with Signex's stroke font"
    );
}
