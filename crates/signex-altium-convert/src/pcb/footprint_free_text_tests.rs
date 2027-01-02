//! #214: a footprint's free text (not its designator or comment) keeps its
//! face, inversion and own mirror, and a TrueType one is placed as the
//! same string placed on the board: Signex draws both by one rule
//! (pcb-geom `footprint_free_text`), so both draw the same ink.

use altium_format::pcb::{Layer, Text, TextFont};
use altium_format::sch::Pt;
use pcb_geom::footprint_free_text;
use signex_types::format::{SNXPCB_FORMAT_FOOTPRINT_FREE_TEXT, SnxPcb};
use signex_types::pcb::{BoardText, FpGraphic, PcbBoard};
use signex_types::pcb_text_face::{BoardTextFace, FreeTextStyle};

use super::{CELL, HEIGHT, NEAR, asset, ink, sans, string};
use crate::board_fonts::FontAsset;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;
use crate::units::mm;

/// `texts` converted on a one-pad part on `side` turned by `rotation`,
/// with `files` at hand.
fn converted(side: Layer, rotation: f64, texts: Vec<Text>, files: &[FontAsset]) -> PcbBoard {
    let mut doc = one_pad_board(side, rotation);
    doc.primitives.texts = texts;
    let carried = Default::default();
    let report = &mut Report::default();
    crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &carried, files, report)
        .expect("converts")
}

/// `t` as a free text of the board's one footprint.
fn on_part(mut t: Text) -> Text {
    t.common.component = Some(0);
    t
}

/// The footprint's text drawings.
fn free_texts(board: &PcbBoard) -> Vec<&FpGraphic> {
    let graphics = board.footprints[0].graphics.iter();
    graphics.filter(|g| g.graphic_type == "text").collect()
}

/// The board string a footprint's free text draws as.
fn drawn_as(board: &PcbBoard) -> BoardText {
    let fp = &board.footprints[0];
    let text = footprint_free_text(fp, free_texts(board)[0]).expect("placed");
    text.expect("a text drawing")
}

/// A TrueType free text keeps its family, bold, italic, knockout and
/// margin (10 mil = 0.254 mm), the face the same record takes as a board
/// string, and the board writes them and reads them back.
#[test]
fn a_footprint_text_keeps_each_field_of_its_face() {
    let mut t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    (t.bold, t.italic, t.inverted) = (true, true, true);
    t.inverted_margin = Some(10.0);
    let board = converted(Layer::TOP, 0.0, vec![t.clone(), on_part(t)], &[]);
    let style = &free_texts(&board)[0].text_style;
    let want = BoardTextFace {
        font: Some("Built".into()),
        bold: true,
        italic: true,
        inverted: true,
        inverted_margin: Some(mm(10.0)),
    };
    assert_eq!(style.face, want);
    assert_eq!(style.face, board.texts[0].face, "the board string's face");
    assert_eq!(style.mirrored, None);
    let text = SnxPcb::new(board.clone()).write_string().expect("writes");
    let token = text.lines().next().and_then(|l| l.split('"').nth(1));
    assert_eq!(token, Some(SNXPCB_FORMAT_FOOTPRINT_FREE_TEXT), "{text}");
    let back = SnxPcb::parse(&text).expect("reads").board;
    assert_eq!(free_texts(&back)[0].text_style, *style);
}

/// A stroke free text, even one the source flags inverted (it draws it
/// plainly), and a TrueType one by its side with no flag set, set only
/// what the source has: nothing, and the family.
#[test]
fn a_footprint_text_without_a_face_sets_nothing() {
    let mut stroke = on_part(string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY));
    (stroke.font, stroke.font_name, stroke.inverted) = (TextFont::Stroke, None, true);
    let plain = on_part(string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY));
    let board = converted(Layer::TOP, 0.0, vec![stroke, plain], &[]);
    let texts = free_texts(&board);
    let stroke_style = &texts[0].text_style;
    assert!(stroke_style.is_default(), "{stroke_style:?}");
    let family_only = FreeTextStyle {
        face: BoardTextFace {
            font: Some("Built".into()),
            ..BoardTextFace::default()
        },
        ..FreeTextStyle::default()
    };
    assert_eq!(texts[1].text_style, family_only);
}

/// The board string a TrueType "H" turned by 30 degrees draws as, and the
/// one the same record draws as when it is a free text of a part on `side`
/// turned by 75 degrees, mirrored as the source draws it on `side`.
fn both_placed(side: Layer, mirrored: bool) -> (BoardText, BoardText, Vec<u8>) {
    let font = sans();
    let layer = if side == Layer::BOTTOM {
        Layer::BOTTOM_OVERLAY
    } else {
        Layer::TOP_OVERLAY
    };
    let mut t = string(Pt::new(1040.0, 1980.0), layer);
    (t.rotation, t.mirrored) = (30.0, mirrored);
    let files = [asset(font.clone())];
    let on_board = converted(side, 75.0, vec![t.clone()], &files);
    let on_footprint = converted(side, 75.0, vec![on_part(t)], &files);
    (on_board.texts[0].clone(), drawn_as(&on_footprint), font)
}

fn assert_same_string(board: &BoardText, free: &BoardText, font: &[u8]) {
    let off = (board.position.x - free.position.x).hypot(board.position.y - free.position.y);
    assert!(off < NEAR, "{:?} vs {:?}", board.position, free.position);
    assert!((board.font_size - mm(1466.0 * HEIGHT / CELL)).abs() < 1e-9);
    assert_eq!(free.font_size, board.font_size);
    let (turn, own) = (board.rotation, free.rotation);
    let apart = (turn - own).rem_euclid(360.0);
    assert!(apart.min(360.0 - apart) < 1e-9, "{turn} vs {own}");
    assert_eq!(free.face, board.face);
    let mirrors = |t: &BoardText| pcb_geom::board_text_placement(t).expect("placed").mirrored;
    assert_eq!(mirrors(free), mirrors(board));
    let (a, b) = (ink(board.clone(), font), ink(free.clone(), font));
    let apart = a.iter().zip(&b).any(|(x, y)| (x - y).abs() > NEAR);
    assert!(!apart, "board ink {a:?}, free text ink {b:?}");
}

/// On a top part, a TrueType free text lands where the same string on the
/// board does, through the part's turn: same anchor, height, turn, mirror
/// and ink, by its side or mirrored against it.
#[test]
fn a_footprint_text_on_a_top_part_is_placed_as_a_board_string() {
    for mirrored in [false, true] {
        let (board, free, font) = both_placed(Layer::TOP, mirrored);
        assert_same_string(&board, &free, &font);
    }
}

/// On a bottom part, through its flip and turn, and with a mirror against
/// the part's side too.
#[test]
fn a_footprint_text_on_a_bottom_part_is_placed_as_a_board_string() {
    for mirrored in [true, false] {
        let (board, free, font) = both_placed(Layer::BOTTOM, mirrored);
        assert_same_string(&board, &free, &font);
    }
}
