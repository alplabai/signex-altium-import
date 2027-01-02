//! #180: a TrueType board string is sized by its face's cap height and
//! centred on its anchor, so Signex draws its ink where the source does.
//! The face is built here, table by table, with the metrics of a common
//! sans face: 2048 units per em, a cell of 1854 + 434, a cap height of
//! 1466, and an "H" drawn as one box from (161, 0) to (1317, 1466) with an
//! advance of 1479. No font file is added.

use std::collections::BTreeSet;
use std::sync::Arc;

use altium_format::params::Params;
use altium_format::pcb::{Common, Layer, PcbDoc, Text, TextAnchor, TextFont};
use altium_format::sch::Pt;
use pcb_geom::{BoardTextField, board_text_ink, draw_glyphs, footprint_text, nm_to_mm};
use signex_types::image_asset::content_hash;
use signex_types::pcb::{BoardText, PcbBoard};
use signex_types::pcb_text_face::GlyphSource;
use signex_types::project::{FontEmbedding, FontFace, project_font_asset_path};
use signex_types::schematic::HAlign;

use super::*;
use crate::pcb::Frame;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;
use crate::units::mm;

#[path = "text_sizes_cff_tests.rs"]
mod cff;

#[path = "footprint_free_text_tests.rs"]
mod free_text;

/// The face's cell height, font units.
const CELL: f64 = 1854.0 + 434.0;
/// The text height of #180, mils (1.524 mm).
const HEIGHT: f64 = 60.0;
/// Within this of the expected, mm: a font unit at this height is 0.0007 mm.
const NEAR: f64 = 0.002;

/// A font unit at [`HEIGHT`], mm.
fn unit_mm() -> f64 {
    mm(HEIGHT) / CELL
}

/// A font file of `tables`, tags in sorted order, each 4-byte aligned.
fn font_of(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut font = 0x0001_0000u32.to_be_bytes().to_vec();
    font.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    font.extend_from_slice(&[0; 6]);
    let start = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in tables {
        font.extend_from_slice(*tag);
        font.extend_from_slice(&[0; 4]);
        font.extend_from_slice(&((start + body.len()) as u32).to_be_bytes());
        font.extend_from_slice(&(data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    font.extend_from_slice(&body);
    font
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// A regular-weight `OS/2` table of `version` (96 bytes for 2 and up, 86
/// for 1) with the Windows ascent and descent and, from version 2, the
/// cap height.
fn os2(version: u16, cap: i16) -> Vec<u8> {
    let mut t = vec![0u8; if version >= 2 { 96 } else { 86 }];
    t[0..2].copy_from_slice(&version.to_be_bytes());
    t[4..6].copy_from_slice(&400u16.to_be_bytes());
    t[62..64].copy_from_slice(&0x0040u16.to_be_bytes());
    t[74..76].copy_from_slice(&1854u16.to_be_bytes());
    t[76..78].copy_from_slice(&434u16.to_be_bytes());
    if version >= 2 {
        t[88..90].copy_from_slice(&cap.to_be_bytes());
    }
    t
}

/// A cmap mapping the space to glyph 2 and 'H' to glyph 1, or 'A' in its
/// place when `with_h` is false: one Windows Unicode BMP subtable of
/// format 4.
fn cmap(with_h: bool) -> Vec<u8> {
    cmap_in(1, 0, if with_h { 0x48 } else { 0x41 })
}

/// A cmap of one Windows subtable of format 4 in `encoding`, mapping the
/// space to glyph 2 and `code` to glyph 1, each kept at `base` plus its
/// code.
fn cmap_in(encoding: u16, base: u16, code: u16) -> Vec<u8> {
    let (space, letter) = (base + 0x20, base + code);
    let (space_delta, delta) = (2u16.wrapping_sub(space), 1u16.wrapping_sub(letter));
    let mut t = words(&[0, 1, 3, encoding, 0, 12, 4, 40, 0, 6, 4, 1, 2]);
    t.extend(words(&[space, letter, 0xFFFF, 0, space, letter, 0xFFFF]));
    t.extend(words(&[space_delta, delta, 1, 0, 0, 0]));
    t
}

/// Glyph 0 empty, glyph 1 the "H" box, glyph 2 (the space) empty; the
/// long loca for them.
fn glyf_loca() -> (Vec<u8>, Vec<u8>) {
    let header = [1i16, 161, 0, 1317, 1466];
    let mut h: Vec<u8> = header.iter().flat_map(|v| v.to_be_bytes()).collect();
    h.extend(words(&[3, 0]));
    h.extend([1u8; 4]);
    let deltas = [161i16, 0, 1156, 0, 0, 1466, 0, -1466];
    h.extend(deltas.iter().flat_map(|v| v.to_be_bytes()));
    let loca = [0u32, 0, h.len() as u32, h.len() as u32];
    (h, loca.iter().flat_map(|v| v.to_be_bytes()).collect())
}

/// The face; `os2` is its `OS/2` table, if any, and `hhea` its ascender
/// and descender.
fn face(os2: Option<Vec<u8>>, hhea: (i16, i16), with_h: bool) -> Vec<u8> {
    face_with(os2, hhea, cmap(with_h))
}

/// [`face`] with `cmap` as its character map.
fn face_with(os2: Option<Vec<u8>>, hhea: (i16, i16), cmap: Vec<u8>) -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&2048u16.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut hhea_t = vec![0u8; 36];
    hhea_t[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea_t[4..6].copy_from_slice(&hhea.0.to_be_bytes());
    hhea_t[6..8].copy_from_slice(&hhea.1.to_be_bytes());
    hhea_t[34..36].copy_from_slice(&3u16.to_be_bytes());
    let hmtx = words(&[1024, 0, 1479, 161, 569, 0]);
    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend(3u16.to_be_bytes());
    let (glyf, loca) = glyf_loca();
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if let Some(os2) = os2 {
        tables.push((b"OS/2", os2));
    }
    tables.extend([
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea_t),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name()),
    ]);
    font_of(&tables)
}

/// A name table giving the family "Built" and the PostScript name
/// "Built-Regular": Windows Unicode records in US English, as Signex's
/// lookup reads a face's registered family.
fn name() -> Vec<u8> {
    let strings: [(u16, &str); 2] = [(1, "Built"), (6, "Built-Regular")];
    let utf16: Vec<Vec<u8>> = (strings.iter())
        .map(|(_, s)| s.encode_utf16().flat_map(u16::to_be_bytes).collect())
        .collect();
    let mut t = words(&[0, strings.len() as u16, 6 + 12 * strings.len() as u16]);
    let mut offset = 0u16;
    for ((id, _), bytes) in strings.iter().zip(&utf16) {
        t.extend(words(&[3, 1, 0x409, *id, bytes.len() as u16, offset]));
        offset += bytes.len() as u16;
    }
    t.extend(utf16.concat());
    t
}

fn sans() -> Vec<u8> {
    face(Some(os2(4, 1466)), (1854, -434), true)
}

/// The file as a project lists it: named by the hash of its bytes.
fn asset(bytes: Vec<u8>) -> FontAsset {
    FontAsset {
        path: project_font_asset_path(&content_hash(&bytes), "ttf"),
        bytes: Arc::new(bytes),
        faces: vec![FontFace {
            family: "Built".into(),
            style: "Regular".into(),
        }],
        embedding: FontEmbedding::Installable,
    }
}

/// A TrueType "H" in the built face at [`HEIGHT`], at `at`, on `layer`.
fn string(at: Pt, layer: Layer) -> Text {
    Text {
        common: Common {
            layer,
            ..Default::default()
        },
        text: "H".into(),
        height: HEIGHT,
        position: at,
        font: TextFont::TrueType,
        font_name: Some("Built".into()),
        ..Default::default()
    }
}

fn board_with(t: Text, files: &[FontAsset], report: &mut Report) -> (PcbDoc, PcbBoard) {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![t];
    let board =
        crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &BTreeSet::new(), files, report)
            .expect("converts");
    (doc, board)
}

/// The ink Signex draws `text` with, from `font`: (min x, min y, max x,
/// max y), mm, board space (y down).
fn ink(mut text: BoardText, font: &[u8]) -> [f64; 4] {
    let source = GlyphSource::of(&text).expect("a TrueType string");
    let glyphs = draw_glyphs(font, 0, source).expect("draws");
    text.drawn_glyphs = Some(Arc::new(glyphs));
    let bounds = (board_text_ink(&text).expect("ink").bounds()).expect("some ink");
    [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y].map(nm_to_mm)
}

fn assert_near(got: [f64; 4], want: [f64; 4]) {
    let off = got.iter().zip(&want).any(|(g, w)| (g - w).abs() > NEAR);
    assert!(!off, "ink {got:?}, expected {want:?}");
}

/// The case of #180: an "H" at 1.524 mm at the origin draws 0.98 mm tall,
/// its bottom on the baseline and its left edge on the position: the
/// source starts a plain string's ink there, not its pen.
#[test]
fn an_h_at_the_source_height_draws_its_cap_height_from_the_baseline() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let (doc, board) = board_with(
        string(at, Layer::TOP_OVERLAY),
        &[asset(font.clone())],
        &mut report,
    );
    let text = board.texts[0].clone();
    // Rounded to the importer's 10 nm, as every length it writes.
    let cap = mm(1466.0 * HEIGHT / CELL);
    assert!((text.font_size - cap).abs() < 1e-9, "{}", text.font_size);
    assert!((cap - 0.9765).abs() < 0.001, "{cap}");
    let base = Frame::for_doc(&doc).world(at);
    let ink_w = (1317.0 - 161.0) * unit_mm();
    let want = [base.x, base.y - cap, base.x + ink_w, base.y];
    assert_near(ink(text, &font), want);
    assert!(
        report
            .items()
            .iter()
            .all(|i| i.code != "pcb.text_truetype_unmeasured")
    );
}

/// Turned 90 degrees counter-clockwise about its position, the line runs
/// up from it and its cap height to the left.
#[test]
fn a_turned_string_turns_about_its_position() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.rotation = 90.0;
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let base = Frame::for_doc(&doc).world(at);
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [base.x - cap, base.y - ink_w, base.x, base.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// A mirrored string on the bottom overlay reads from its position to the
/// left, still standing on its baseline.
#[test]
fn a_mirrored_string_runs_the_other_way_from_its_position() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::BOTTOM_OVERLAY);
    t.mirrored = true;
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let base = Frame::for_doc(&doc).world(at);
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [base.x - ink_w, base.y - cap, base.x, base.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// A framed string sits in its frame by its justification: centred, the
/// line's ink is centred across the frame (the "H" is 161 units in from
/// its advance on the left and 162 on the right) and its cap height up.
#[test]
fn a_framed_string_sits_in_its_frame_by_its_justification() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.anchor.frame = Some((400.0, 100.0));
    t.anchor.justification = 5;
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    let scale = HEIGHT / CELL;
    let along = 200.0 - (161.0 - 162.0) * scale / 2.0;
    let centre = Frame::for_doc(&doc).world(Pt::new(1000.0 + along, 2050.0));
    let got = board.texts[0].position;
    assert!((got.x - centre.x).abs() < 1e-9 && (got.y - centre.y).abs() < 1e-9);
}

/// With no face in the project the string keeps its saved height and
/// position, and one line counts it with its family.
#[test]
fn a_string_without_its_face_keeps_its_values_and_is_reported() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let (doc, board) = board_with(string(at, Layer::TOP_OVERLAY), &[], &mut report);
    let text = &board.texts[0];
    assert_eq!(text.font_size, mm(HEIGHT));
    assert_eq!(text.position, Frame::for_doc(&doc).world(at));
    let lines: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.text_truetype_unmeasured")
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].detail,
        serde_json::json!({
            "strings": 1,
            "families": ["Built"],
            "why": {"no_face": 1},
            "unknown_justification": 0,
        })
    );
    assert!(
        !lines[0].message.contains("project"),
        "{}",
        lines[0].message
    );
}

/// A string of several lines keeps its saved height and position, even
/// with its face at hand: Signex draws it as one line.
#[test]
fn a_string_of_several_lines_is_left_unmeasured() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.text = "H\r\nH".into();
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    assert_eq!(board.texts[0].font_size, mm(HEIGHT));
    assert_eq!(board.texts[0].position, Frame::for_doc(&doc).world(at));
    let line = (report.items().iter()).find(|i| i.code == "pcb.text_truetype_unmeasured");
    let line = line.expect("the line");
    assert_eq!(line.detail["why"], serde_json::json!({"multi_line": 1}));
    // The face was at hand: no family is named as one to add.
    assert_eq!(line.detail["families"], serde_json::json!([]));
    assert!(line.message.contains("multi_line 1"), "{}", line.message);
    assert!(!line.message.contains("no face"), "{}", line.message);
}

/// Framed left-top with no margin, the line's ink starts at the frame's
/// left edge and its cap height reaches the top.
#[test]
fn a_left_top_framed_string_sits_in_the_frames_corner() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.anchor.frame = Some((400.0, 100.0));
    t.anchor.justification = 1;
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    let scale = HEIGHT / CELL;
    let (half_w, half_cap) = (1479.0 * scale / 2.0, 1466.0 * scale / 2.0);
    let centre = Pt::new(1000.0 + half_w - 161.0 * scale, 2100.0 - half_cap);
    let want = Frame::for_doc(&doc).world(centre);
    let got = board.texts[0].position;
    assert!((got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9);
}

/// A justification the format does not define is placed left-bottom in
/// the frame and counted.
#[test]
fn an_unknown_justification_is_placed_left_bottom_and_counted() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.anchor.frame = Some((400.0, 100.0));
    t.anchor.justification = 12;
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    let scale = HEIGHT / CELL;
    let along = 1479.0 * scale / 2.0 - 161.0 * scale;
    let centre = Pt::new(1000.0 + along, 2000.0 + 1466.0 * scale / 2.0);
    let want = Frame::for_doc(&doc).world(centre);
    let got = board.texts[0].position;
    assert!((got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9);
    let line = (report.items().iter()).find(|i| i.code == "pcb.text_truetype_unmeasured");
    let detail = &line.expect("the line").detail;
    assert_eq!(detail["strings"], 0);
    assert_eq!(detail["unknown_justification"], 1);
}

/// #203 review: an unframed string with a snap point and a justification
/// the format does not define is placed from its position, and counted.
#[test]
fn an_unknown_justification_with_a_snap_point_is_counted() {
    let mut report = Report::default();
    let mut t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    t.anchor.snap = Some(Pt::new(1200.0, 2100.0));
    t.anchor.justification = 12;
    board_with(t, &[asset(sans())], &mut report);
    let line = (report.items().iter()).find(|i| i.code == "pcb.text_truetype_unmeasured");
    let detail = &line.expect("the line").detail;
    assert_eq!(detail["strings"], 0);
    assert_eq!(detail["unknown_justification"], 1);
}

/// A framed string in the built face, `justification` and a 5 mil margin.
fn framed(at: Pt, justification: u8, inverted: bool) -> Text {
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.anchor.frame = Some((400.0, 100.0));
    t.anchor.justification = justification;
    t.inverted_margin = Some(5.0);
    t.inverted = inverted;
    t
}

/// Framed left-bottom, the line sits in the frame inset by its margin: its
/// ink starts the margin in from the left edge and its baseline the margin
/// up from the bottom.
#[test]
fn a_left_bottom_framed_string_sits_its_margin_in_from_the_corner() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let t = framed(at, 3, false);
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let corner = Frame::for_doc(&doc).world(Pt::new(1005.0, 2005.0));
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [corner.x, corner.y - cap, corner.x + ink_w, corner.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// Framed right-top, its ink ends the margin in from the right edge and
/// its cap height reaches the margin down from the top.
#[test]
fn a_right_top_framed_string_sits_its_margin_in_from_the_corner() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let t = framed(at, 7, false);
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let corner = Frame::for_doc(&doc).world(Pt::new(1395.0, 2095.0));
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [corner.x - ink_w, corner.y, corner.x, corner.y + cap];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// Framed centre-middle, the ink is centred across the frame and the cap
/// height up it: a centred column or row is not inset by the margin.
#[test]
fn a_centred_framed_string_is_not_inset() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let (doc, board) = board_with(framed(at, 5, false), &[asset(font.clone())], &mut report);
    let centre = Frame::for_doc(&doc).world(Pt::new(1200.0, 2050.0));
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [
        centre.x - ink_w / 2.0,
        centre.y - cap / 2.0,
        centre.x + ink_w / 2.0,
        centre.y + cap / 2.0,
    ];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// Turned 90 degrees, a framed left-bottom string keeps its inset in the
/// text's own frame: its ink runs up from the margin above the position and
/// its baseline is the margin left of it.
#[test]
fn a_turned_framed_string_keeps_its_margin_in_its_own_frame() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = framed(at, 3, false);
    t.rotation = 90.0;
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let corner = Frame::for_doc(&doc).world(Pt::new(995.0, 2005.0));
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [corner.x - cap, corner.y - ink_w, corner.x, corner.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// A leading space has no ink: a framed left-bottom " H" starts its ink,
/// the "H", the margin in from the frame's left edge, not a space later.
#[test]
fn a_framed_strings_leading_space_does_not_move_its_ink() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = framed(at, 3, false);
    t.text = " H".into();
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let corner = Frame::for_doc(&doc).world(Pt::new(1005.0, 2005.0));
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [corner.x, corner.y - cap, corner.x + ink_w, corner.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// An inverted framed string sits in its frame as any other does (#189):
/// left-bottom, its ink the margin in from the corner.
#[test]
fn an_inverted_framed_string_sits_by_its_ink_like_any_other() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let (doc, board) = board_with(framed(at, 3, true), &[asset(sans())], &mut report);
    assert_at(&doc, &board, h_centre_for_ink_at(1005.0, 2005.0));
}

/// The built "H" at [`HEIGHT`], mils: its ink's left and right from the
/// line's start, the line's advance and its cap height.
fn h_mils() -> (f64, f64, f64, f64) {
    let scale = HEIGHT / CELL;
    (
        161.0 * scale,
        1317.0 * scale,
        1479.0 * scale,
        1466.0 * scale,
    )
}

/// The position Signex is given for the "H" whose ink starts at `x` and
/// whose baseline is at `y`, mils: the centre of its line's box.
fn h_centre_for_ink_at(x: f64, y: f64) -> Pt {
    let (left, _, advance, cap) = h_mils();
    Pt::new(x - left + advance / 2.0, y + cap / 2.0)
}

fn assert_at(doc: &PcbDoc, board: &PcbBoard, want: Pt) {
    let want = Frame::for_doc(doc).world(want);
    let got = board.texts[0].position;
    let near = (got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9;
    assert!(near, "at {got:?}, expected {want:?}");
}

/// For each of the nine justifications, inverted or not, the ink sits the
/// margin in from the justified sides of the frame, or centred on it
/// (#189): across by the ink, up by the baseline and the cap height.
#[test]
fn a_framed_strings_ink_sits_the_margin_in_for_every_justification() {
    let (left, right, _, cap) = h_mils();
    let ink_w = right - left;
    for inverted in [false, true] {
        for justification in 1..=9u8 {
            let mut report = Report::default();
            let t = framed(Pt::new(1000.0, 2000.0), justification, inverted);
            let (doc, board) = board_with(t, &[asset(sans())], &mut report);
            let x = match (justification - 1) / 3 {
                0 => 1005.0,
                1 => 1200.0 - ink_w / 2.0,
                _ => 1395.0 - ink_w,
            };
            let y = match (justification - 1) % 3 {
                0 => 2095.0 - cap,
                1 => 2050.0 - cap / 2.0,
                _ => 2005.0,
            };
            assert_at(&doc, &board, h_centre_for_ink_at(x, y));
        }
    }
}

/// A framed line with no ink (no glyph of it states a box) sits in the
/// frame by its box, with no margin: left-bottom, at the frame's corner.
#[test]
fn a_framed_line_with_no_ink_takes_no_margin() {
    let mut report = Report::default();
    let mut t = framed(Pt::new(1000.0, 2000.0), 3, false);
    t.text = " ".into();
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    let (_, _, _, cap) = h_mils();
    // The built face's space, glyph 2, advances 569 units.
    let space = 569.0 * HEIGHT / CELL;
    assert_at(
        &doc,
        &board,
        Pt::new(1000.0 + space / 2.0, 2000.0 + cap / 2.0),
    );
}

/// A margin over the knockout's cap is taken as 0 for the placement too,
/// so a crafted margin cannot throw the string far out of its frame; one
/// under the cap is kept.
#[test]
fn a_margin_over_the_cap_places_the_ink_at_the_frames_corner() {
    let cap_mils = signex_types::pcb_text_face::MAX_INVERTED_MARGIN_MM / mm(1.0);
    for (margin, inset) in [(cap_mils * 2.0, 0.0), (cap_mils / 2.0, cap_mils / 2.0)] {
        let mut report = Report::default();
        let mut t = framed(Pt::new(1000.0, 2000.0), 3, false);
        t.inverted_margin = Some(margin);
        let (doc, board) = board_with(t, &[asset(sans())], &mut report);
        let want = h_centre_for_ink_at(1000.0 + inset, 2000.0 + inset);
        assert_at(&doc, &board, want);
    }
}

/// Mirrored on the bottom overlay and framed left-bottom with a margin,
/// the ink Signex draws runs to the left from the margin in from the
/// frame's corner, its baseline the margin above it.
#[test]
fn a_mirrored_framed_string_draws_its_ink_the_margin_in_from_the_corner() {
    let font = sans();
    let mut report = Report::default();
    let mut t = string(Pt::new(1000.0, 2000.0), Layer::BOTTOM_OVERLAY);
    t.mirrored = true;
    t.anchor.frame = Some((400.0, 100.0));
    t.anchor.justification = 3;
    t.inverted_margin = Some(25.0);
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let (left, right, _, cap) = h_mils();
    let frame = Frame::for_doc(&doc);
    let top_left = frame.world(Pt::new(975.0 - (right - left), 2025.0 + cap));
    let bottom_right = frame.world(Pt::new(975.0, 2025.0));
    let want = [top_left.x, top_left.y, bottom_right.x, bottom_right.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// A bold string whose family has no bold face in the project is drawn
/// regular, and one line per board counts it with its family; a string
/// that is not bold is not counted.
#[test]
fn a_bold_string_without_a_bold_face_is_reported_once() {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut bold = string(at, Layer::TOP_OVERLAY);
    bold.bold = true;
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![bold.clone(), bold, string(at, Layer::TOP_OVERLAY)];
    let files = [asset(sans())];
    crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &BTreeSet::new(), &files, &mut report)
        .expect("converts");
    let lines: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.text_bold_drawn_regular")
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].detail,
        serde_json::json!({"strings": 2, "families": ["Built"]})
    );
    let mut plain = Report::default();
    board_with(string(at, Layer::TOP_OVERLAY), &files, &mut plain);
    assert!(
        plain
            .items()
            .iter()
            .all(|i| i.code != "pcb.text_bold_drawn_regular")
    );
}

/// Mirrored and turned 90 degrees: the line runs down from the position,
/// its cap height to the left.
#[test]
fn a_mirrored_and_turned_string_keeps_its_ink_in_place() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::BOTTOM_OVERLAY);
    t.mirrored = true;
    t.rotation = 90.0;
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let base = Frame::for_doc(&doc).world(at);
    let (cap, ink_w) = (1466.0 * unit_mm(), (1317.0 - 161.0) * unit_mm());
    let want = [base.x - cap, base.y, base.x, base.y + ink_w];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// A line of two glyphs: only the first glyph's bearing is taken off, so
/// the ink runs from the position to the second glyph's right edge.
#[test]
fn only_the_first_glyphs_bearing_starts_the_line_at_the_position() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.text = "HH".into();
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let base = Frame::for_doc(&doc).world(at);
    let (cap, ink_w) = (1466.0 * unit_mm(), (1479.0 + 1317.0 - 161.0) * unit_mm());
    let want = [base.x, base.y - cap, base.x + ink_w, base.y];
    assert_near(ink(board.texts[0].clone(), &font), want);
}

/// An inverted string's first ink (not its pen) is on the position
/// (#192), as the source draws it. Signex's knockout (the ink across by
/// the cap height, grown by the margin, signex #4541) then starts the
/// margin left of it.
#[test]
fn an_inverted_strings_box_stands_on_its_baseline() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = string(at, Layer::TOP_OVERLAY);
    t.inverted = true;
    t.inverted_margin = Some(5.0);
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let base = Frame::for_doc(&doc).world(at);
    let (cap, margin) = (1466.0 * unit_mm(), mm(5.0));
    let ink_w = (1317.0 - 161.0) * unit_mm();
    let want = [
        base.x - margin,
        base.y - cap - margin,
        base.x + ink_w + margin,
        base.y + margin,
    ];
    assert_near(ink(board.texts[0].clone(), &font), want);
    let glyphs = [base.x, base.y - cap, base.x + ink_w, base.y];
    assert_near(glyph_ink(&board.texts[0], &font), glyphs);
}

/// The ink of `text`'s glyphs alone, without its knockout.
fn glyph_ink(text: &BoardText, font: &[u8]) -> [f64; 4] {
    let mut plain = text.clone();
    plain.face.inverted = false;
    ink(plain, font)
}

/// An unframed inverted string without a snap point.
fn inverted_at(at: Pt, layer: Layer) -> Text {
    let mut t = string(at, layer);
    t.inverted = true;
    t.inverted_margin = Some(5.0);
    t
}

/// #192: an inverted string with no snap point is anchored by its ink as
/// a plain one is: its first glyph's left edge on the position, not its
/// pen, so it sits where the same string not inverted does.
#[test]
fn an_inverted_string_starts_its_ink_at_its_position() {
    let mut report = Report::default();
    let t = inverted_at(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    assert_at(&doc, &board, h_centre_for_ink_at(1000.0, 2000.0));
}

/// #192, mirrored: the first ink is still on the position, and the line
/// runs to the left of it. Signex's knockout (the ink box grown by the
/// margin, signex #4541) runs from the margin past the line's far ink to
/// the margin right of the position.
#[test]
fn a_mirrored_inverted_string_runs_left_from_its_ink() {
    let font = sans();
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let mut t = inverted_at(at, Layer::BOTTOM_OVERLAY);
    t.mirrored = true;
    let (doc, board) = board_with(t, &[asset(font.clone())], &mut report);
    let base = Frame::for_doc(&doc).world(at);
    let (cap, margin) = (1466.0 * unit_mm(), mm(5.0));
    let ink_w = (1317.0 - 161.0) * unit_mm();
    let want = [
        base.x - ink_w - margin,
        base.y - cap - margin,
        base.x + margin,
        base.y + margin,
    ];
    assert_near(ink(board.texts[0].clone(), &font), want);
    let glyphs = [base.x - ink_w, base.y - cap, base.x, base.y];
    assert_near(glyph_ink(&board.texts[0], &font), glyphs);
}

/// #192, turned 90 degrees: the bearing turns with the text, so the
/// anchor is the ink-anchored centre turned up the board.
#[test]
fn a_turned_inverted_string_turns_its_ink_anchor() {
    let mut report = Report::default();
    let mut t = inverted_at(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    t.rotation = 90.0;
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    let (left, _, advance, cap) = h_mils();
    let along = advance / 2.0 - left;
    assert_at(&doc, &board, Pt::new(1000.0 - cap / 2.0, 2000.0 + along));
}

/// Without an `OS/2` table the cell is the `hhea` ascent and descent, a
/// negative descent taken as 0; a face stating no cap height takes its
/// "H"'s top, and one with no "H" (or one not walked) 0.7 of its em.
#[test]
fn the_metrics_fall_back_as_signex_reads_a_face() {
    let metrics = |bytes: &[u8]| {
        let face = Face::parse(bytes, 0).expect("a face");
        Metrics::of(&face, "H", h_walkable(bytes, 0)).expect("measured")
    };
    let clamped = face(None, (1900, 100), true);
    assert_eq!(metrics(&clamped).cell, 1900.0);
    let unwalked = face(Some(os2(1, 0)), (1900, -500), true);
    let parsed = Face::parse(&unwalked, 0).expect("a face");
    assert_eq!(
        Metrics::of(&parsed, "H", false).expect("measured").cap,
        2048.0 * 0.7
    );
    let hhea_only = face(None, (1900, -500), true);
    assert_eq!(metrics(&hhea_only).cell, 2400.0);
    assert_eq!(metrics(&hhea_only).cap, 1466.0);
    let version_1 = face(Some(os2(1, 0)), (1900, -500), true);
    let m = metrics(&version_1);
    assert_eq!((m.cell, m.cap, m.advance), (CELL, 1466.0, 1479.0));
    assert_eq!(m.lead, 161.0);
    let no_h = face(Some(os2(1, 0)), (1900, -500), false);
    assert_eq!(metrics(&no_h).cap, 2048.0 * 0.7);
    // The first glyph has no outline: its ink starts at the pen.
    assert_eq!(metrics(&no_h).lead, 0.0);
    let stated = face(Some(os2(4, 1500)), (1900, -500), true);
    assert_eq!(metrics(&stated).cap, 1500.0);
}

/// A symbol font (Signex #4535) has no Unicode character map: it keeps its
/// "H" at U+F048 in its Windows symbol map, where Signex finds it, so the
/// "H" is measured from there; a character the map lacks is still glyph 0.
#[test]
fn a_symbol_fonts_glyphs_are_found_at_f000_plus_their_code() {
    let symbol = face_with(Some(os2(1, 0)), (1854, -434), cmap_in(0, 0xF000, 0x48));
    let parsed = Face::parse(&symbol, 0).expect("a face");
    let m = Metrics::of(&parsed, "H", true).expect("measured");
    assert_eq!(
        (m.cap, m.advance, m.lead, m.inked),
        (1466.0, 1479.0, 161.0, true)
    );
    let lacking = Metrics::of(&parsed, "A", true).expect("measured");
    assert_eq!((lacking.advance, lacking.inked), (1024.0, false));
}

/// A framed "H" in a symbol font sits in its frame by its ink, as the same
/// "H" in a Unicode face does: left-bottom and right-top.
#[test]
fn a_symbol_fonts_framed_string_sits_by_its_ink() {
    let symbol = face_with(Some(os2(4, 1466)), (1854, -434), cmap_in(0, 0xF000, 0x48));
    let (left, right, _, cap) = h_mils();
    let right_top = (1395.0 - (right - left), 2095.0 - cap);
    for (justification, (x, y)) in [(3u8, (1005.0, 2005.0)), (7, right_top)] {
        let mut report = Report::default();
        let t = framed(Pt::new(1000.0, 2000.0), justification, false);
        let (doc, board) = board_with(t, &[asset(symbol.clone())], &mut report);
        assert_at(&doc, &board, h_centre_for_ink_at(x, y));
    }
}

/// Mils of `v` mm.
fn mils(v: f64) -> f64 {
    v / mm(1.0)
}

/// #190, the centred, mirrored, inverted string of the spec: its box is
/// the ink (0 .. 44.046 mm across, -0.694 .. 3.967 mm up) grown by the
/// 0.381 mm margin, and its snap point is 2.040 mm left of its position
/// and 2.034 mm above. It is drawn from the snap point less the mirrored
/// offset to the box's centre: its knockout runs from 24.44 mm left of the
/// stored x to 20.36 mm right of it, not leftwards from it.
#[test]
fn a_justified_mirrored_string_is_placed_from_its_snap_point() {
    let at = Pt::new(1000.0, 2000.0);
    let t = Text {
        text: ".X".into(),
        position: at,
        rotation: 360.0,
        mirrored: true,
        inverted: true,
        inverted_margin: Some(mils(0.381)),
        anchor: altium_format::pcb::TextAnchor {
            frame: None,
            justification: 5,
            snap: Some(Pt::new(at.x - mils(2.040), at.y + mils(2.034))),
        },
        ..Default::default()
    };
    // One mil per font unit, the ink starting at the pen.
    let metrics = Metrics {
        cell: 1.0,
        cap: mils(3.967),
        advance: mils(44.046),
        lead: 0.0,
        drift: 0.0,
        trail: 0.0,
        inked: true,
        span: (0.0, mils(44.046)),
        rise: (mils(-0.694), mils(3.967)),
    };
    let (l, b, w, h) = text_box(&t, &metrics, 1.0);
    let box_mm = [l, b, w, h].map(mm);
    let want = [-0.381, -1.075, 44.808, 5.423];
    assert!(
        box_mm.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9),
        "{box_mm:?}"
    );
    let origin = snapped_origin(&t, &metrics, 1.0).expect("a snap point");
    assert!((mm(origin.x - at.x) - 19.983).abs() < 0.001, "{origin:?}");
    assert!((mm(origin.y - at.y) - 0.397).abs() < 0.001, "{origin:?}");
    // Mirrored: the box runs from origin - (l + w) to origin - l.
    let (from, to) = (mm(origin.x - (l + w) - at.x), mm(origin.x - l - at.x));
    assert!(
        (from + 24.44).abs() < 0.01 && (to - 20.36).abs() < 0.01,
        "{from} .. {to}"
    );
}

/// A built "H" in the board frame, centred (5) on snap point `snap` and
/// turned by `rotation`.
fn snapped(snap: Pt, rotation: f64) -> Text {
    let mut t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    t.rotation = rotation;
    t.inverted_margin = Some(5.0);
    t.anchor.justification = 5;
    t.anchor.snap = Some(snap);
    t
}

fn assert_close_at(doc: &PcbDoc, board: &PcbBoard, want: Pt) {
    let want = Frame::for_doc(doc).world(want);
    let got = board.texts[0].position;
    let near = (got.x - want.x).abs() < 1e-5 && (got.y - want.y).abs() < 1e-5;
    assert!(near, "at {got:?}, expected {want:?}");
}

/// #190, unmirrored at 0 degrees: a centred string's box centre (its ink
/// grown by the margin) sits on the snap point, not at its position, so
/// Signex's anchor, the centre of the advance by the cap height, is half
/// a font unit right of it (the "H"'s side bearings differ by one unit).
#[test]
fn a_centred_string_sits_its_box_centre_on_its_snap_point() {
    let snap = Pt::new(1300.0, 2400.0);
    let mut report = Report::default();
    let (doc, board) = board_with(snapped(snap, 0.0), &[asset(sans())], &mut report);
    let unit = HEIGHT / CELL;
    assert_close_at(&doc, &board, Pt::new(snap.x + unit / 2.0, snap.y));
}

/// #190, turned 90 degrees: the offset to the snap point turns with the
/// text, so the half unit is now up the board.
#[test]
fn a_turned_justified_string_turns_its_offset_to_the_snap_point() {
    let snap = Pt::new(1300.0, 2400.0);
    let mut report = Report::default();
    let (doc, board) = board_with(snapped(snap, 90.0), &[asset(sans())], &mut report);
    let unit = HEIGHT / CELL;
    assert_close_at(&doc, &board, Pt::new(snap.x, snap.y + unit / 2.0));
}

/// #190: without a snap point (the justification not marked valid) a
/// justified string is placed from its position, as before.
#[test]
fn a_string_without_a_snap_point_is_placed_from_its_position() {
    let mut t = snapped(Pt::new(1300.0, 2400.0), 0.0);
    t.anchor.snap = None;
    let mut report = Report::default();
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    assert_at(&doc, &board, h_centre_for_ink_at(1000.0, 2000.0));
}

/// A line one mil per font unit, its ink from the pen to 100.00005 mils
/// across and -10 to 50 up, with a 5 mil margin, turned and mirrored as
/// given and justified `j` on snap point (1000, 2000): its box is -5, -15,
/// 110.00005 by 70, so half its width floors to 55 in internal units and
/// the whole width to 110.
fn snapped_line(j: u8, rotation: f64, mirrored: bool) -> (Text, Metrics) {
    let t = Text {
        text: "X".into(),
        rotation,
        mirrored,
        inverted_margin: Some(5.0),
        anchor: altium_format::pcb::TextAnchor {
            frame: None,
            justification: j,
            snap: Some(Pt::new(1000.0, 2000.0)),
        },
        ..Default::default()
    };
    let metrics = Metrics {
        cell: 1.0,
        cap: 50.0,
        advance: 100.00005,
        lead: 0.0,
        drift: 0.0,
        trail: 0.0,
        inked: true,
        span: (0.0, 100.00005),
        rise: (-10.0, 50.0),
    };
    (t, metrics)
}

fn assert_origin(j: u8, rotation: f64, mirrored: bool, want: Pt) {
    let (t, metrics) = snapped_line(j, rotation, mirrored);
    let got = snapped_origin(&t, &metrics, 1.0).expect("a snap point");
    let near = (got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9;
    assert!(
        near,
        "j {j} at {rotation} mirrored {mirrored}: {got:?}, expected {want:?}"
    );
}

/// #190: the offset J to the justification's point is (l + floor(w a /
/// 2), b + floor(h u / 2)), a across and u up in halves: left-bottom (3)
/// is the box's own corner, right-top (7) its far corner, with the width
/// floored in internal units.
#[test]
fn the_snap_offset_is_the_justifications_point_on_the_box() {
    let (t, metrics) = snapped_line(3, 0.0, false);
    let (l, b, w, h) = text_box(&t, &metrics, 1.0);
    let near = |g: f64, w: f64| (g - w).abs() < 1e-9;
    assert!(near(l, -5.0) && near(b, -15.0) && near(w, 110.00005) && near(h, 70.0));
    // Left-bottom: J = (-5, -15).
    assert_origin(3, 0.0, false, Pt::new(1005.0, 2015.0));
    // Right-top: J = (-5 + 110, -15 + 70).
    assert_origin(7, 0.0, false, Pt::new(895.0, 1945.0));
    // Left-top and right-bottom, so a row taken the wrong way up shows.
    assert_origin(1, 0.0, false, Pt::new(1005.0, 1945.0));
    assert_origin(9, 0.0, false, Pt::new(895.0, 2015.0));
    // Centre: half the width floors to 55.
    assert_origin(5, 0.0, false, Pt::new(950.0, 1980.0));
}

/// #190, turned 90 degrees: J turns with the text. Right-middle (8), J =
/// (105, 20) turns to (-20, 105); mirrored, right-top (7), J = (105, 55)
/// goes to (-55, -105), local (x, y) to (-y, -x).
#[test]
fn the_snap_offset_turns_and_mirrors_with_the_text() {
    assert_origin(8, 90.0, false, Pt::new(1020.0, 1895.0));
    assert_origin(7, 90.0, true, Pt::new(1055.0, 2105.0));
    // Mirrored at 0 degrees, left-bottom: J = (-5, -15) goes to (5, -15).
    assert_origin(3, 0.0, true, Pt::new(995.0, 2015.0));
}

/// #190, a mirrored built "H" justified left-bottom on its snap point: the
/// box's corner (the first ink less the margin, the baseline less the
/// margin) sits on the snap point, and the line runs to the left of it, so
/// Signex's anchor is the centre of the advance box that far left and up.
#[test]
fn a_mirrored_justified_string_runs_left_from_its_snap_point() {
    let snap = Pt::new(1300.0, 2400.0);
    let mut t = snapped(snap, 0.0);
    t.mirrored = true;
    t.anchor.justification = 3;
    let mut report = Report::default();
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    let (left, _, advance, cap) = h_mils();
    let along = advance / 2.0 - left;
    let want = Pt::new(snap.x - 5.0 - along, snap.y + 5.0 + cap / 2.0);
    assert_close_at(&doc, &board, want);
}

/// #190: a justification the format does not define is not placed from
/// the snap point: it sits where the same string with no snap point does.
#[test]
fn an_undefined_justification_keeps_the_stored_position() {
    let place = |snap: Option<Pt>| {
        let mut t = snapped(Pt::new(1300.0, 2400.0), 0.0);
        t.anchor.justification = 10;
        t.anchor.snap = snap;
        let mut report = Report::default();
        let (_, board) = board_with(t, &[asset(sans())], &mut report);
        let at = board.texts[0].position;
        (at.x, at.y)
    };
    assert_eq!(place(Some(Pt::new(1300.0, 2400.0))), place(None));
}

/// #190, framed right-top on its snap point: the box is the frame from its
/// corner, so the corner is the snap point less the frame's size, and the
/// line sits in the frame from there as any framed line does.
#[test]
fn a_framed_justified_string_sits_in_its_frame_from_its_snap_point() {
    let mut t = framed(Pt::new(1000.0, 2000.0), 7, false);
    t.anchor.snap = Some(Pt::new(1300.0, 2400.0));
    let mut report = Report::default();
    let (doc, board) = board_with(t, &[asset(sans())], &mut report);
    // The corner is (1300 - 400, 2400 - 100); right-top, the ink ends the
    // margin in from the frame's right and the cap height reaches the
    // margin down from its top.
    let (left, right, _, cap) = h_mils();
    let (x, y) = (900.0 + 395.0 - (right - left), 2300.0 + 95.0 - cap);
    assert_close_at(&doc, &board, h_centre_for_ink_at(x, y));
}

/// `t` on the one-pad board whose component is on `side` with params
/// `params`, converted with the built face.
fn on_side(side: Layer, params: &[(&str, &str)], t: Text, report: &mut Report) -> PcbBoard {
    let mut doc = one_pad_board(side, 0.0);
    doc.components[0].params = Params::from_pairs(params.iter().copied());
    doc.primitives.texts = vec![t];
    let files = [asset(sans())];
    crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &BTreeSet::new(), &files, report)
        .expect("converts")
}

/// `t` as component 0's `field` text.
fn of_component(mut t: Text, field: BoardTextField) -> Text {
    t.common.component = Some(0);
    t.is_designator = field == BoardTextField::Designator;
    t.is_comment = field == BoardTextField::Comment;
    t
}

/// Assert that `placed`'s designator is sized and placed as `free`'s one
/// board string: the same cap height, anchor and family, centred.
fn assert_placed_as_string(free: &PcbBoard, placed: &PcbBoard) {
    let fp = &placed.footprints[0];
    let property = (fp.properties.iter())
        .find(|p| p.key == BoardTextField::Designator.key())
        .expect("carried");
    assert_eq!(property.face.font.as_deref(), Some("Built"));
    assert_eq!(property.justify, HAlign::Center);
    let want = &free.texts[0];
    let got_size = property.font_size.expect("a size");
    assert!((got_size - want.font_size).abs() < 1e-9, "{got_size}");
    let text = footprint_text(fp, BoardTextField::Designator)
        .expect("the property")
        .expect("placed");
    let anchor = text.placement.anchor.to_mm();
    let off = (anchor.x - want.position.x).hypot(anchor.y - want.position.y);
    assert!(off < 1e-4, "{anchor:?} vs {:?}", want.position);
}

/// #203: a TrueType designator in a face at hand is sized by its cap
/// height and centred on its anchor as the same free board string is, so
/// its ink falls where the source's does, and it keeps its family.
#[test]
fn a_truetype_designator_is_sized_and_placed_as_a_board_string() {
    let at = Pt::new(1100.0, 2000.0);
    let mut report = Report::default();
    let free = on_side(Layer::TOP, &[], string(at, Layer::TOP_OVERLAY), &mut report);
    let designator = of_component(string(at, Layer::TOP_OVERLAY), BoardTextField::Designator);
    let placed = on_side(Layer::TOP, &[], designator, &mut report);
    assert_placed_as_string(&free, &placed);
    let items = report.items();
    assert!(
        !items
            .iter()
            .any(|i| i.code == "pcb.text_truetype_unmeasured")
    );
}

/// #203: turned, and mirrored on a bottom-side footprint, a measured
/// designator still lands where the same board string does.
#[test]
fn a_turned_or_bottom_designator_is_placed_as_a_board_string() {
    let at = Pt::new(1100.0, 2000.0);
    let cases = [
        (Layer::TOP, Layer::TOP_OVERLAY, 30.0, false),
        (Layer::BOTTOM, Layer::BOTTOM_OVERLAY, 90.0, true),
    ];
    for (side, layer, rotation, mirrored) in cases {
        let mut t = string(at, layer);
        (t.rotation, t.mirrored) = (rotation, mirrored);
        let mut report = Report::default();
        let free = on_side(side, &[], t.clone(), &mut report);
        let designator = of_component(t, BoardTextField::Designator);
        assert_placed_as_string(&free, &on_side(side, &[], designator, &mut report));
    }
}

/// #203: Signex draws the component's source designator, not the
/// record's text, so that is what is measured: the property lands where a
/// board string of the drawn value does.
#[test]
fn a_designator_is_measured_by_the_value_drawn() {
    let at = Pt::new(1100.0, 2000.0);
    let mut report = Report::default();
    let mut drawn = string(at, Layer::TOP_OVERLAY);
    drawn.text = "R1".into();
    let free = on_side(Layer::TOP, &[], drawn, &mut report);
    let mut record = string(at, Layer::TOP_OVERLAY);
    record.text = "R1_CH1".into();
    let designator = of_component(record, BoardTextField::Designator);
    let params = [("SOURCEDESIGNATOR", "R1")];
    let placed = on_side(Layer::TOP, &params, designator, &mut report);
    assert_eq!(placed.footprints[0].reference, "R1");
    assert_placed_as_string(&free, &placed);
}

/// #203: a measured designator placed by a snap point with a
/// justification the format does not define is counted among the
/// designators drawn otherwise, as a stroke one is, and not in the
/// TrueType line.
#[test]
fn a_measured_designators_unknown_justification_is_counted() {
    let mut t = of_component(
        string(Pt::new(1100.0, 2000.0), Layer::TOP_OVERLAY),
        BoardTextField::Designator,
    );
    t.anchor = TextAnchor {
        frame: None,
        justification: 12,
        snap: Some(Pt::new(1200.0, 2100.0)),
    };
    let mut report = Report::default();
    on_side(Layer::TOP, &[], t, &mut report);
    let items = report.items();
    let line = (items.iter())
        .find(|i| i.code == "pcb.footprint_text_approximated")
        .expect("the approximated line");
    assert_eq!(line.detail["unknown_justification"], 1);
    assert!(
        !items
            .iter()
            .any(|i| i.code == "pcb.text_truetype_unmeasured")
    );
}

/// #203: a bold designator with no bold face at hand is said to be drawn
/// regular, named as a designator or comment text; a hidden bold comment
/// is not drawn, so it is not counted.
#[test]
fn only_a_shown_bold_designator_is_said_to_be_drawn_regular() {
    let at = Pt::new(1100.0, 2000.0);
    let mut shown = of_component(string(at, Layer::TOP_OVERLAY), BoardTextField::Designator);
    shown.bold = true;
    let mut hidden = of_component(string(at, Layer::TOP_OVERLAY), BoardTextField::Comment);
    hidden.bold = true;
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.texts = vec![shown, hidden];
    let mut report = Report::default();
    let files = [asset(sans())];
    crate::pcb::convert_document_carrying(&doc, "B.PcbDoc", &BTreeSet::new(), &files, &mut report)
        .expect("converts");
    let items = report.items();
    let line = (items.iter())
        .find(|i| i.code == "pcb.text_bold_drawn_regular")
        .expect("the bold line");
    assert!(
        line.message
            .starts_with("1 bold TrueType designator or comment texts"),
        "{}",
        line.message
    );
}
