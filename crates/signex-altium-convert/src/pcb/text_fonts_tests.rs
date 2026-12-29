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

/// A text of the board's one footprint: it does not keep its face (#145).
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

/// #126: a board says once how many texts are in a TrueType font, each
/// font named once and sorted, how many of those are inverted, and how
/// many barcodes there are; an inverted stroke text is not counted. Since
/// #145 these are footprint texts (a board string keeps its face), and a
/// barcode still counts as a board string.
#[test]
fn a_board_says_once_which_texts_lose_their_font() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![
        fp_text(TextFont::TrueType, Some("Press Start 2P"), false),
        fp_text(TextFont::TrueType, Some("Arial"), true),
        fp_text(TextFont::TrueType, Some("Arial"), false),
        fp_text(TextFont::Stroke, None, true),
        text(TextFont::Barcode, None, false),
    ];
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    assert_eq!(
        lines(&report),
        [serde_json::json!({
            "truetype": 3,
            "fonts": ["Arial", "Press Start 2P"],
            "inverted": 1,
            "barcodes": 1,
            "unknown_kinds": 0,
        })]
    );
    assert_eq!(
        message(&report),
        "3 footprint text(s) in a TrueType font (Arial, Press Start 2P; 1 of them inverted) \
         and 1 barcode(s) are drawn with Signex's stroke font"
    );
}

/// Review of #126: only imported texts with something to draw count: a
/// TrueType text dropped from the multi-layer and an empty one are left
/// out.
#[test]
fn dropped_and_empty_texts_are_not_counted() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut dropped = fp_text(TextFont::TrueType, Some("Calibri"), true);
    dropped.common.layer = Layer::MULTI_LAYER;
    let mut empty = fp_text(TextFont::TrueType, Some("Fira Code"), false);
    empty.text.clear();
    doc.primitives.texts = vec![
        dropped,
        empty,
        fp_text(TextFont::TrueType, Some("Arial"), false),
    ];
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    let found = lines(&report);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["truetype"], 1);
    assert_eq!(found[0]["fonts"], serde_json::json!(["Arial"]));
    assert_eq!(found[0]["inverted"], 0);
    assert_eq!(
        message(&report),
        "1 footprint text(s) in a TrueType font (Arial; 0 of them inverted) \
         are drawn with Signex's stroke font"
    );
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

/// #126 and its review: a kind byte the format does not define counts as
/// TrueType and is said apart; barcodes alone get a line of their own.
#[test]
fn unknown_kinds_are_said_and_barcodes_alone() {
    let odd = FontTally::of(&[text(TextFont::Other(7), Some("Arial"), false)]);
    assert_eq!((odd.truetype, odd.unknown_kinds, odd.barcodes), (1, 1, 0));
    let mut report = Report::default();
    odd.report(&mut report);
    assert_eq!(lines(&report)[0]["unknown_kinds"], 1);
    assert_eq!(
        message(&report),
        "1 footprint text(s) in a TrueType font (Arial; 0 of them inverted; 1 of them of a font \
         kind the format does not define, read as TrueType) are drawn with Signex's stroke font"
    );
    let tally = FontTally::of(&[text(TextFont::Barcode, None, true)]);
    let mut report = Report::default();
    tally.report(&mut report);
    assert_eq!(
        message(&report),
        "1 barcode(s) are drawn with Signex's stroke font"
    );
}
