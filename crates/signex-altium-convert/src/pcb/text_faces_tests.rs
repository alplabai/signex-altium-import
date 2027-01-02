use altium_format::pcb::{Layer, Text, TextAnchor, TextFont};
use signex_types::format::{SNXPCB_FORMAT_INVERTED_BOX, SnxPcb};
use signex_types::pcb::PcbBoard;
use signex_types::pcb_text_face::{BoardTextFace, InvertedBox};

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
        [serde_json::json!({
            "saved_box": 1,
            "box_carried": 0,
            "box_unmeasured_justification": 0,
            "margin_capped": 1,
        })]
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

/// Justification bytes: centre-middle and centre-bottom, whose saved box is
/// measured; left-top and right-bottom, not measured.
const CENTRE_MIDDLE: u8 = 5;
const CENTRE_BOTTOM: u8 = 6;
const LEFT_TOP: u8 = 1;
const RIGHT_BOTTOM: u8 = 9;

/// A TrueType string `words` justified `j`, framed `frame` mils when set,
/// inverted or not, with the saved-box byte `flag`.
fn framed(words: &str, j: u8, frame: Option<(f64, f64)>, inverted: bool, flag: bool) -> Text {
    let mut t = string(TextFont::TrueType, Some("Face"), words);
    (t.inverted, t.inverted_box) = (inverted, flag);
    t.anchor = TextAnchor {
        frame,
        justification: j,
        snap: None,
    };
    t
}

/// #4585: an inverted string with the saved-box byte set carries its frame
/// as the face's saved box, mm (100 x 50 mil = 2.54 x 1.27 mm), centre-
/// middle or centre-bottom; without the byte, or not inverted, it carries
/// none.
#[test]
fn an_inverted_string_with_a_saved_box_carries_its_frame() {
    let mut tally = FaceTally::default();
    let frame = Some((100.0, 50.0));
    let want = InvertedBox {
        width: 2.54,
        height: 1.27,
    };
    for j in [CENTRE_MIDDLE, CENTRE_BOTTOM] {
        let face = tally.face(&framed("BOX", j, frame, true, true));
        assert_eq!(face.inverted_box, Some(want), "justification {j}");
    }
    let face = tally.face(&framed("GROWN", CENTRE_MIDDLE, frame, true, false));
    assert!(face.inverted && face.inverted_box.is_none(), "{face:?}");
    let face = tally.face(&framed("PLAIN", CENTRE_MIDDLE, frame, false, true));
    assert!(!face.inverted && face.inverted_box.is_none(), "{face:?}");
    assert_eq!((tally.saved_box, tally.box_carried), (2, 2));
    assert_eq!(tally.box_unmeasured_justification, 0);
}

/// #4585 review: a usable saved box of a justification not measured yet
/// (left-top, right-bottom, and 0, the block ending before the byte) is
/// not carried and is counted apart, in the detail and the line.
#[test]
fn a_saved_box_of_an_unmeasured_justification_is_not_carried() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let frame = Some((100.0, 50.0));
    doc.primitives.texts = vec![
        framed("BOX", CENTRE_MIDDLE, frame, true, true),
        framed("TOP", LEFT_TOP, frame, true, true),
        framed("CORNER", RIGHT_BOTTOM, frame, true, true),
        framed("CUT", 0, frame, true, true),
        framed("LOOSE", CENTRE_MIDDLE, None, true, true),
    ];
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(face_of(&board, "BOX").inverted_box.is_some());
    for words in ["TOP", "CORNER", "CUT", "LOOSE"] {
        assert_eq!(face_of(&board, words).inverted_box, None, "{words}");
    }
    let detail = serde_json::json!({
        "saved_box": 5,
        "box_carried": 1,
        "box_unmeasured_justification": 3,
        "margin_capped": 0,
    });
    assert_eq!(details(&report, "pcb.text_knockout_box"), [detail]);
    let item = (report.items().iter()).find(|i| i.code == "pcb.text_knockout_box");
    assert_eq!(
        item.expect("the line").message,
        "inverted board strings: 5 have a saved knockout box, 1 drawn as that box \
         centred on the ink, 3 as the glyphs plus the margin (their justification is \
         not yet measured) and 1 as the glyphs plus the margin"
    );
}

/// #4585: an unframed string, and a frame Signex does not draw (a side of
/// 0, or past 1000 mm), carry no saved box; the knockout line counts the
/// carried boxes apart from the rest, and the board writes the box token
/// and reads the box back.
#[test]
fn only_a_usable_frame_is_carried_and_the_line_counts_it() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![
        framed("BOX", CENTRE_MIDDLE, Some((200.0, 40.0)), true, true),
        framed("LOOSE", CENTRE_MIDDLE, None, true, true),
        framed("FLAT", CENTRE_MIDDLE, Some((200.0, 0.0)), true, true),
        framed("HUGE", CENTRE_MIDDLE, Some((50_000.0, 40.0)), true, true),
    ];
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let want = InvertedBox {
        width: 5.08,
        height: 1.016,
    };
    assert_eq!(face_of(&board, "BOX").inverted_box, Some(want));
    for words in ["LOOSE", "FLAT", "HUGE"] {
        assert_eq!(face_of(&board, words).inverted_box, None, "{words}");
    }
    assert_eq!(
        details(&report, "pcb.text_knockout_box"),
        [serde_json::json!({
            "saved_box": 4,
            "box_carried": 1,
            "box_unmeasured_justification": 0,
            "margin_capped": 0,
        })]
    );
    let item = (report.items().iter()).find(|i| i.code == "pcb.text_knockout_box");
    assert_eq!(
        item.expect("the line").message,
        "inverted board strings: 4 have a saved knockout box, 1 drawn as that box \
         centred on the ink and 3 as the glyphs plus the margin"
    );
    let text = SnxPcb::new(board).write_string().expect("writes");
    assert_eq!(token(&text), Some(SNXPCB_FORMAT_INVERTED_BOX), "{text}");
    let back = SnxPcb::parse(&text).expect("reads").board;
    assert_eq!(face_of(&back, "BOX").inverted_box, Some(want));
}

/// #4585: when every saved box is carried, the line says so.
#[test]
fn the_line_says_when_every_saved_box_is_carried() {
    let mut tally = FaceTally::default();
    tally.face(&framed(
        "BOX",
        CENTRE_MIDDLE,
        Some((100.0, 50.0)),
        true,
        true,
    ));
    let mut report = Report::default();
    tally.report(&BTreeSet::new(), &mut report);
    let item = (report.items().iter()).find(|i| i.code == "pcb.text_knockout_box");
    assert_eq!(
        item.expect("the line").message,
        "inverted board strings: 1 have a saved knockout box, drawn as that box centred \
         on the ink"
    );
}
