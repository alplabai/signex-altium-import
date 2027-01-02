use altium_format::pcb::{Layer, Text, TextFont};
use signex_types::format::SnxPcb;
use signex_types::pcb::PcbBoard;
use signex_types::pcb_text_face::BoardTextFace;

use super::*;
use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

/// A free board text on the top overlay.
fn string(font: TextFont, name: Option<&str>, words: &str) -> Text {
    Text {
        common: altium_format::pcb::Common {
            layer: Layer::TOP_OVERLAY,
            ..Default::default()
        },
        text: words.into(),
        height: 60.0,
        font,
        font_name: name.map(str::to_string),
        ..Default::default()
    }
}

fn face_of<'a>(board: &'a PcbBoard, words: &str) -> &'a BoardTextFace {
    let found = board.texts.iter().find(|t| t.text == words);
    &found.expect("the string").face
}

fn details(report: &Report, code: &str) -> Vec<serde_json::Value> {
    let items = report.items().iter().filter(|i| i.code == code);
    items.map(|i| i.detail.clone()).collect()
}

fn token(text: &str) -> Option<&str> {
    text.lines().next().and_then(|l| l.split('"').nth(1))
}

/// #145: a TrueType board string keeps its family, bold and italic, and an
/// inverted one its knockout with the margin (5 mil = 0.127 mm); an
/// inverted stroke string stays plain, as the source draws it; a barcode
/// keeps the stroke font. The families are named once, sorted, and the
/// barcode is the only text the stroke-font line counts.
#[test]
fn a_truetype_board_string_keeps_its_face() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut logo = string(TextFont::TrueType, Some("Press Start 2P"), "LOGO");
    logo.bold = true;
    logo.italic = true;
    logo.inverted = true;
    logo.inverted_margin = Some(5.0);
    let mut plain = string(TextFont::Stroke, None, "REV");
    plain.inverted = true;
    plain.bold = true;
    doc.primitives.texts = vec![
        logo,
        string(TextFont::TrueType, Some("Arial"), "NOTE"),
        plain,
        string(TextFont::Barcode, None, "CODE"),
    ];
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert_eq!(
        face_of(&board, "LOGO"),
        &BoardTextFace {
            font: Some("Press Start 2P".into()),
            bold: true,
            italic: true,
            inverted: true,
            inverted_margin: Some(0.127),
            inverted_box: None,
        }
    );
    assert_eq!(
        face_of(&board, "NOTE"),
        &BoardTextFace {
            font: Some("Arial".into()),
            ..BoardTextFace::default()
        }
    );
    assert!(
        face_of(&board, "REV").is_default(),
        "an inverted stroke string"
    );
    assert!(face_of(&board, "CODE").is_default(), "a barcode");
    assert_eq!(
        details(&report, "pcb.text_font_families"),
        [serde_json::json!({
            "strings": 2,
            "families": ["Arial", "Press Start 2P"],
            "unknown_kinds": 0,
        })]
    );
    let stroke = details(&report, "pcb.text_font_stroke");
    assert_eq!(stroke, [serde_json::json!({ "barcodes": 1 })]);
    assert!(details(&report, "pcb.text_knockout_box").is_empty());
}

/// #145: the board writes the faces as `snxpcb/1.27` and reads them back
/// the same.
#[test]
fn a_board_strings_face_round_trips_on_1_27() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut logo = string(TextFont::TrueType, Some("Calibri"), "LOGO");
    logo.bold = true;
    logo.inverted = true;
    logo.inverted_margin = Some(10.0);
    doc.primitives.texts = vec![logo];
    let board = convert(&doc, &mut Report::default()).expect("converts");
    let face = face_of(&board, "LOGO").clone();
    let text = SnxPcb::new(board).write_string().expect("writes");
    assert_eq!(token(&text), Some("snxpcb/1.27"), "{text}");
    let back = SnxPcb::parse(&text).expect("reads").board;
    assert_eq!(face_of(&back, "LOGO"), &face);
    assert_eq!(face.inverted_margin, Some(0.254));
}

/// #145: a board whose strings and footprint free texts are all stroke
/// text writes no face key, keeps its older token and says nothing new.
#[test]
fn a_board_without_truetype_strings_keeps_its_output() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut on_part = string(TextFont::Stroke, None, "PART");
    on_part.common.component = Some(0);
    on_part.inverted = true;
    doc.primitives.texts = vec![string(TextFont::Stroke, None, "REV"), on_part];
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(board.texts.iter().all(|t| t.face.is_default()));
    let mut graphics = board.footprints[0].graphics.iter();
    assert!(graphics.all(|g| g.text_style.is_default()));
    let text = SnxPcb::new(board).write_string().expect("writes");
    assert_ne!(token(&text), Some("snxpcb/1.27"), "{text}");
    let free_text_token = signex_types::format::SNXPCB_FORMAT_FOOTPRINT_FREE_TEXT;
    assert_ne!(token(&text), Some(free_text_token), "{text}");
    assert!(!text.contains("font ="), "{text}");
    assert!(details(&report, "pcb.text_font_families").is_empty());
    assert!(details(&report, "pcb.text_font_stroke").is_empty());
}

/// #145 and its review: an inverted string with a saved knockout box, and
/// one with a margin over what Signex draws, are said once; the huge
/// margin is left unset (Signex's default share), not held at 100 mm.
#[test]
fn a_saved_knockout_box_and_a_huge_margin_are_said() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut boxed = string(TextFont::TrueType, Some("Arial"), "BOX");
    boxed.inverted = true;
    boxed.inverted_box = true;
    boxed.inverted_margin = Some(0.0);
    let mut wide = string(TextFont::TrueType, Some("Arial"), "WIDE");
    wide.inverted = true;
    wide.inverted_margin = Some(5000.0);
    doc.primitives.texts = vec![boxed, wide];
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert_eq!(face_of(&board, "WIDE").inverted_margin, None);
    assert_eq!(face_of(&board, "BOX").inverted_margin, Some(0.0));
    assert_eq!(
        details(&report, "pcb.text_knockout_box"),
        [serde_json::json!({"saved_box": 1, "margin_capped": 1})]
    );
}

/// #145 review: a margin of exactly 100 mm is kept; an inverted string
/// whose record ends before the margin sets none; the knockout line names
/// only the counts it has.
#[test]
fn a_missing_margin_is_unset_and_the_line_names_only_its_counts() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut edge = string(TextFont::TrueType, Some("Arial"), "EDGE");
    edge.inverted = true;
    edge.inverted_margin = Some(100.0 / 0.0254);
    let mut short = string(TextFont::TrueType, Some("Arial"), "SHORT");
    short.inverted = true;
    short.inverted_margin = None;
    short.inverted_box = true;
    doc.primitives.texts = vec![edge, short];
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert_eq!(face_of(&board, "EDGE").inverted_margin, Some(100.0));
    let face = face_of(&board, "SHORT");
    assert!(face.inverted);
    assert_eq!(face.inverted_margin, None);
    let item = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.text_knockout_box");
    let message = &item.expect("the line").message;
    assert!(message.contains("1 have a saved knockout box"), "{message}");
    assert!(!message.contains("margin over"), "{message}");
}

/// #145: a font kind the format does not define is read as TrueType: the
/// string keeps the face its name gives, and the line says so.
#[test]
fn an_undefined_font_kind_is_carried_as_truetype() {
    let mut tally = FaceTally::default();
    let face = tally.face(&string(TextFont::Other(7), Some("Calibri"), "ODD"));
    assert_eq!(face.font.as_deref(), Some("Calibri"));
    let mut report = Report::default();
    tally.report(&BTreeSet::new(), &mut report);
    assert_eq!(
        details(&report, "pcb.text_font_families")[0]["unknown_kinds"],
        1
    );
    let message = &report.items()[0].message;
    assert!(message.contains("read as TrueType"), "{message}");
}

/// #168: a family the project's fonts hold (copied from the board's
/// embedded fonts, compared without case) is not named as one to add; a
/// board whose every family is held has no families line.
#[test]
fn the_families_line_names_only_the_families_not_carried() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![
        string(TextFont::TrueType, Some("OldMan"), "LOGO"),
        string(TextFont::TrueType, Some("Arial"), "NOTE"),
    ];
    let carried: BTreeSet<String> = ["oldman".to_string()].into();
    let mut report = Report::default();
    let board = crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &carried, &[], &mut report)
        .expect("converts");
    assert_eq!(face_of(&board, "LOGO").font.as_deref(), Some("OldMan"));
    assert_eq!(
        details(&report, "pcb.text_font_families"),
        [serde_json::json!({
            "strings": 2,
            "families": ["Arial"],
            "unknown_kinds": 0,
            "carried": ["OldMan"],
        })]
    );
    let item = (report.items().iter()).find(|i| i.code == "pcb.text_font_families");
    let message = &item.expect("the line").message;
    assert!(message.contains("(Arial)"), "{message}");

    let all: BTreeSet<String> = ["oldman".to_string(), "arial".to_string()].into();
    let mut report = Report::default();
    crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &all, &[], &mut report)
        .expect("converts");
    assert!(details(&report, "pcb.text_font_families").is_empty());
}
