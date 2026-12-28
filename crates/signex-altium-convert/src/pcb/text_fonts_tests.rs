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

fn lines(report: &Report) -> Vec<serde_json::Value> {
    let items = report.items().iter();
    let found = items.filter(|i| i.code == "pcb.text_font_stroke");
    found.map(|i| i.detail.clone()).collect()
}

/// #126: a board says once how many texts are in a TrueType font, each
/// font named once and sorted, how many of those are inverted, and how
/// many barcodes there are; an inverted stroke text is not counted.
#[test]
fn a_board_says_once_which_texts_lose_their_font() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![
        text(TextFont::TrueType, Some("Press Start 2P"), false),
        text(TextFont::TrueType, Some("Arial"), true),
        text(TextFont::TrueType, Some("Arial"), false),
        text(TextFont::Stroke, None, true),
        text(TextFont::Barcode, None, false),
    ];
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    let found = lines(&report);
    assert_eq!(
        found,
        [serde_json::json!({
            "truetype": 3,
            "fonts": ["Arial", "Press Start 2P"],
            "inverted": 1,
            "barcodes": 1,
        })]
    );
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.text_font_stroke");
    assert_eq!(
        item.expect("the line").message,
        "3 board text(s) in a TrueType font (Arial, Press Start 2P), 1 of them inverted, \
         and 1 barcode(s) are drawn with Signex's stroke font"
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

/// #126: a kind byte the format does not define counts as TrueType, as
/// the reader names its font; barcodes alone get a line of their own.
#[test]
fn odd_kinds_and_barcodes_alone() {
    let odd = FontTally::of(&[text(TextFont::Other(7), Some("Arial"), false)]);
    assert_eq!((odd.truetype, odd.barcodes), (1, 0));
    let tally = FontTally::of(&[text(TextFont::Barcode, None, true)]);
    let mut report = Report::default();
    tally.report(&mut report);
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.text_font_stroke");
    assert_eq!(
        item.expect("the line").message,
        "1 barcode(s) are drawn with Signex's stroke font"
    );
}
