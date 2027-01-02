//! #206: a board string in a CFF face is measured as a TrueType one is. The
//! face is the built one of the parent tests with its "H" box as a CFF
//! charstring in place of its glyf outline: the same cell, advances and
//! cap height, built table by table. No font file is added.

use pcb_geom::{
    GlyphFault, MAX_BOARD_GLYPH_POINTS, MAX_GLYPH_POINTS, draw_glyphs_counted, glyph_charge,
};
use signex_types::pcb_text_face::GlyphSource;

use super::*;
use crate::pcb::text_sizes::cff::CffCache;

/// A charstring number: one byte in the short range, else a 16-bit one.
fn num(n: i32) -> Vec<u8> {
    match n {
        -107..=107 => vec![(n + 139) as u8],
        _ => {
            let [hi, lo] = (n as i16).to_be_bytes();
            vec![28, hi, lo]
        }
    }
}

/// `args` as charstring numbers, then operator `op`.
fn op(args: &[i32], op: u8) -> Vec<u8> {
    let mut bytes: Vec<u8> = args.iter().flat_map(|n| num(*n)).collect();
    bytes.push(op);
    bytes
}

/// A DICT integer of five bytes, so a DICT's size does not hang on it.
fn dict_int(n: usize) -> Vec<u8> {
    let mut bytes = vec![29];
    bytes.extend_from_slice(&(n as i32).to_be_bytes());
    bytes
}

/// A CFF INDEX of `items`, with four-byte offsets.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return bytes;
    }
    bytes.push(4);
    let mut offset = 1u32;
    bytes.extend_from_slice(&offset.to_be_bytes());
    for item in items {
        offset += item.len() as u32;
        bytes.extend_from_slice(&offset.to_be_bytes());
    }
    items.iter().for_each(|item| bytes.extend_from_slice(item));
    bytes
}

/// The "H" box from (161, 0) to (1317, 1466), as a charstring.
fn h_box() -> Vec<u8> {
    let outline = [op(&[161, 0], 21), op(&[1156, 0, 0, 1466, -1156, 0], 5)];
    [outline.concat(), vec![14]].concat()
}

/// An "O" ring of four curves through (161, 733), (739, 1466), (1317, 733)
/// and (739, 0), as a charstring: its ink is the "H" box's, reached only at
/// the curves' ends, where they run along its edges.
fn o_ring() -> Vec<u8> {
    let curves = [
        [0, 405, 253, 328, 325, 0],
        [325, 0, 253, -328, 0, -405],
        [0, -405, -253, -328, -325, 0],
        [-325, 0, -253, 328, 0, 405],
    ];
    let curves: Vec<i32> = curves.concat();
    [op(&[161, 733], 21), op(&curves, 8), vec![14]].concat()
}

/// A name-keyed CFF table of glyph 0 (empty), glyph 1 (mapped to "H") and
/// glyph 2 (the space, empty), its Private
/// DICT naming empty local subroutines right after it. `h` is glyph 1's
/// charstring ([`h_box`], [`o_ring`]).
fn cff(h: Vec<u8>) -> Vec<u8> {
    let glyphs = [vec![14], h, vec![14]];
    let (header, name, strings, gsubrs) = (
        vec![1, 0, 4, 4],
        index(&[b"T".to_vec()]),
        index(&[]),
        index(&[]),
    );
    // The Top DICT is 17 bytes, its INDEX 28.
    let char_strings_at = header.len() + name.len() + 28 + strings.len() + gsubrs.len();
    let char_strings = index(&glyphs);
    let private_at = char_strings_at + char_strings.len();
    let private = [dict_int(6), vec![19]].concat();
    let top = [
        dict_int(char_strings_at),
        vec![17],
        dict_int(private.len()),
        dict_int(private_at),
        vec![18],
    ]
    .concat();
    let top = index(&[top]);
    assert_eq!(top.len(), 28);
    let subrs = index(&[]);
    [
        header,
        name,
        top,
        strings,
        gsubrs,
        char_strings,
        private,
        subrs,
    ]
    .concat()
}

/// The built face with its "H" box as CFF outlines (or none, when
/// `with_cff` is false) in place of its glyf and loca tables; `os2` is its
/// `OS/2` table.
fn cff_face(os2: Vec<u8>, with_cff: bool) -> Vec<u8> {
    face_of(os2, with_cff.then(|| cff(h_box())), false)
}

/// The built face with `cff` as its CFF table, if any, and with its glyf
/// and loca tables when `with_glyf`; `os2` is its `OS/2` table. Its box is
/// the "H" box's.
fn face_of(os2: Vec<u8>, cff: Option<Vec<u8>>, with_glyf: bool) -> Vec<u8> {
    face_boxed(os2, cff, with_glyf, 161)
}

/// [`face_of`] with its box starting at `x_min`, font units.
fn face_boxed(os2: Vec<u8>, cff: Option<Vec<u8>>, with_glyf: bool, x_min: i16) -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&2048u16.to_be_bytes());
    for (at, v) in [(36, x_min), (38, 0), (40, 1317), (42, 1466)] {
        head[at..at + 2].copy_from_slice(&v.to_be_bytes());
    }
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&1854i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-434i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&3u16.to_be_bytes());
    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend(3u16.to_be_bytes());
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if let Some(cff) = cff {
        tables.push((b"CFF ", cff));
    }
    tables.extend([(b"OS/2", os2), (b"cmap", cmap(true))]);
    let (glyf, loca) = glyf_loca();
    if with_glyf {
        tables.push((b"glyf", glyf));
    }
    tables.extend([
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[1024, 0, 1479, 161, 569, 0])),
    ]);
    if with_glyf {
        tables.push((b"loca", loca));
    }
    tables.extend([(b"maxp", maxp), (b"name", name())]);
    font_of(&tables)
}

/// The unmeasured line's reasons, if the board has the line.
fn why_unmeasured(report: &Report) -> Option<serde_json::Value> {
    let line = (report.items().iter()).find(|i| i.code == "pcb.text_truetype_unmeasured");
    line.map(|l| l.detail["why"].clone())
}

/// The case of #180 in a CFF face: an "H" at 1.524 mm draws 0.98 mm tall
/// from the baseline, its left edge on the position, as in the TrueType
/// face, whether the face states its cap height or Signex measures its "H".
#[test]
fn a_cff_h_is_sized_and_placed_as_a_truetype_one() {
    for table in [os2(4, 1466), os2(1, 0)] {
        assert_sized_as_the_truetype_h(face_of(table, Some(cff(h_box())), false));
    }
}

/// An "H" in `font`, whose glyph's ink is the "H" box, draws 0.98 mm tall
/// from the baseline, its left edge on the position, unreported.
fn assert_sized_as_the_truetype_h(font: Vec<u8>) {
    let mut report = Report::default();
    let at = Pt::new(1000.0, 2000.0);
    let (doc, board) = board_with(
        string(at, Layer::TOP_OVERLAY),
        &[asset(font.clone())],
        &mut report,
    );
    let text = board.texts[0].clone();
    let cap = mm(1466.0 * HEIGHT / CELL);
    assert!((text.font_size - cap).abs() < 1e-6, "{}", text.font_size);
    let base = Frame::for_doc(&doc).world(at);
    let ink_w = (1317.0 - 161.0) * unit_mm();
    assert_near(
        ink(text, &font),
        [base.x, base.y - cap, base.x + ink_w, base.y],
    );
    assert_eq!(why_unmeasured(&report), None);
}

/// A curved glyph is measured by the ink Signex walks it to: an "O" ring
/// with the "H" box's extremes sits and draws as the "H" does, with its cap
/// height stated or measured from the ring.
#[test]
fn a_curved_cff_glyph_is_measured_by_its_walked_ink() {
    for table in [os2(4, 1466), os2(1, 0)] {
        assert_sized_as_the_truetype_h(face_of(table, Some(cff(o_ring())), false));
    }
}

/// A face with both TrueType and CFF outlines is measured by its TrueType
/// ones, as Signex draws it: its CFF "H", shifted right, moves nothing.
#[test]
fn a_face_with_both_outline_kinds_is_measured_by_its_truetype_ones() {
    let shifted = [
        op(&[400, 0], 21),
        op(&[917, 0, 0, 1466, -917, 0], 5),
        vec![14],
    ]
    .concat();
    let placed = |font: Vec<u8>| {
        let mut report = Report::default();
        let t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
        let (_, board) = board_with(t, &[asset(font)], &mut report);
        assert_eq!(why_unmeasured(&report), None);
        (board.texts[0].font_size, board.texts[0].position)
    };
    let both = face_of(os2(4, 1466), Some(cff(shifted.clone())), true);
    let (truetype, both) = (placed(sans()), placed(both));
    assert!((truetype.0 - both.0).abs() < 1e-9, "{truetype:?} {both:?}");
    let off = (truetype.1.x - both.1.x).hypot(truetype.1.y - both.1.y);
    assert!(off < 1e-9, "{truetype:?} {both:?}");
    // The CFF face alone is placed elsewhere: the check can see the shift.
    // Its box starts at the shifted "H" (400), as a face's box starts at
    // its glyphs; with the "H" box's 161 the drift (#208) would undo the
    // shift exactly.
    let cff_only = face_boxed(os2(4, 1466), Some(cff(shifted)), false, 400);
    let cff_only = placed(cff_only);
    let off = (truetype.1.x - cff_only.1.x).hypot(truetype.1.y - cff_only.1.y);
    assert!(off > 1e-3, "{truetype:?} {cff_only:?}");
}

/// A line whose characters each draw at the measuring size but which, at
/// the size it is drawn at, walks past Signex's bounds (500 rings at about
/// 195 mm) keeps its saved height (`outlines_refused`).
#[test]
fn a_line_past_the_bounds_at_its_drawn_size_keeps_the_saved_height() {
    let font = face_of(os2(4, 1466), Some(cff(o_ring())), false);
    let mut t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    t.text = "H".repeat(500);
    t.height = 12_000.0;
    let mut report = Report::default();
    let (_, board) = board_with(t, &[asset(font)], &mut report);
    assert_eq!(board.texts[0].font_size, mm(12_000.0));
    let want = serde_json::json!({"outlines_refused": 1});
    assert_eq!(why_unmeasured(&report), Some(want));
}

/// The sizes of a board with the CFF "H" face, and an "H" string.
fn cff_sizes() -> (TrueTypeSizes, Text) {
    let font = cff_face(os2(4, 1466), true);
    let t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
    (TrueTypeSizes::of(&[asset(font)]), t)
}

/// Past the board's glyph bound no more CFF texts are measured: the string
/// keeps its saved height and is counted `outlines_refused`.
#[test]
fn a_spent_glyph_bound_leaves_a_cff_string_unmeasured() {
    let (mut sizes, t) = cff_sizes();
    *sizes.cff.borrow_mut() = CffCache::spent(MAX_BOARD_GLYPH_POINTS);
    let measured = sizes.measure(&t);
    assert!(measured.placed().is_none());
    assert!(matches!(measured.placed, Err(Unmeasured::OutlinesRefused)));
    sizes.count(&t, &measured);
    let mut report = Report::default();
    sizes.report(&mut report);
    let want = serde_json::json!({"outlines_refused": 1});
    assert_eq!(why_unmeasured(&report), Some(want));
}

/// A string measured before the bound was spent is measured again from
/// what was drawn, at no charge.
#[test]
fn a_string_measured_before_the_bound_is_spent_costs_nothing_again() {
    let (mut sizes, t) = cff_sizes();
    let first = sizes.measure(&t).placed().expect("measured");
    sizes.cff.borrow_mut().spend_all();
    let spent = sizes.cff.borrow().points();
    assert_eq!(sizes.measure(&t).placed(), Some(first));
    assert_eq!(sizes.cff.borrow().points(), spent);
}

/// The board strings and the footprint texts spend one bound: once the
/// board strings spent it, a footprint text is not measured.
#[test]
fn the_footprint_texts_share_the_board_strings_glyph_bound() {
    let (sizes, t) = cff_sizes();
    let mut footprint = sizes.for_kind(TextKind::DesignatorOrComment);
    sizes.cff.borrow_mut().spend_all();
    let measured = footprint.measure(&t);
    assert!(matches!(measured.placed, Err(Unmeasured::OutlinesRefused)));
}

/// A CFF face measures a line as a TrueType one does: a framed "H H" sits
/// in its frame by its ink in both, so its spaces and pen are read alike.
#[test]
fn a_cff_line_with_a_space_is_placed_as_in_the_truetype_face() {
    let placed = |font: Vec<u8>| {
        let mut t = framed(Pt::new(1000.0, 2000.0), 5, false);
        t.text = "H H".into();
        let mut report = Report::default();
        let (_, board) = board_with(t, &[asset(font)], &mut report);
        assert_eq!(why_unmeasured(&report), None);
        let text = &board.texts[0];
        (text.font_size, text.position)
    };
    let (truetype, cff) = (placed(sans()), placed(cff_face(os2(4, 1466), true)));
    assert!((truetype.0 - cff.0).abs() < 1e-6, "{truetype:?} {cff:?}");
    let off = (truetype.1.x - cff.1.x).hypot(truetype.1.y - cff.1.y);
    assert!(off < 1e-6, "{truetype:?} {cff:?}");
}

/// The "H" string `t` in the CFF face whose box starts at `x_min`: the
/// board text made from it, the board's document and the font.
fn drawn_in_box(t: &Text, x_min: i16) -> (PcbDoc, BoardText, Vec<u8>) {
    let font = face_boxed(os2(4, 1466), Some(cff(h_box())), false, x_min);
    let mut report = Report::default();
    let (doc, board) = board_with(t.clone(), &[asset(font.clone())], &mut report);
    assert_eq!(why_unmeasured(&report), None);
    (doc, board.texts[0].clone(), font)
}

/// The strings of #208's cases, each with the way its line runs in x: plain,
/// framed left-bottom, centred and right-bottom, snapped unframed, snapped
/// framed left-middle and inverted, and mirrored.
fn drift_cases() -> Vec<(Text, f64)> {
    let at = Pt::new(1000.0, 2000.0);
    let snap = Some(Pt::new(1200.0, 2100.0));
    let mut snapped = string(at, Layer::TOP_OVERLAY);
    (snapped.anchor.justification, snapped.anchor.snap) = (5, snap);
    let mut framed_snapped = framed(at, 2, true);
    framed_snapped.anchor.snap = snap;
    let mut mirrored = string(at, Layer::BOTTOM_OVERLAY);
    mirrored.mirrored = true;
    let framed_in = |j| (framed(at, j, false), 1.0);
    vec![
        (string(at, Layer::TOP_OVERLAY), 1.0),
        framed_in(3),
        framed_in(5),
        framed_in(9),
        (snapped, 1.0),
        (framed_snapped, 1.0),
        (mirrored, -1.0),
    ]
}

/// #208: the source lays a CFF line out as a TrueType one (box, frame, snap
/// point), then draws its ink as if the pen stood at the face's box left
/// edge. A face whose box starts 270 units before the pen, the "H" inked
/// 161 units past it, draws the line 431 units further along than a face
/// whose box starts at the "H": in every column, snapped or not, mirrored
/// (the other way) or not.
#[test]
fn a_cff_line_is_drawn_from_its_faces_box() {
    for (t, way) in drift_cases() {
        let (at_ink, before) = (drawn_in_box(&t, 161).1, drawn_in_box(&t, -270).1);
        let (at_ink, before) = (at_ink.position, before.position);
        let want = way * 431.0 * unit_mm();
        assert!(
            (before.x - at_ink.x - want).abs() < NEAR,
            "{:?}: {at_ink:?} {before:?}",
            t.anchor
        );
        assert!((before.y - at_ink.y).abs() < NEAR, "{at_ink:?} {before:?}");
    }
}

/// On the face whose box starts 270 units before the pen, a plain "H"
/// draws its first ink 431 units (its left side bearing less the box's
/// edge) past its position, on its baseline.
#[test]
fn a_cff_lines_first_ink_is_its_drift_past_its_position() {
    let at = Pt::new(1000.0, 2000.0);
    let (doc, text, font) = drawn_in_box(&string(at, Layer::TOP_OVERLAY), -270);
    let base = Frame::for_doc(&doc).world(at);
    let got = ink(text, &font);
    assert!(
        (got[0] - (base.x + 431.0 * unit_mm())).abs() < NEAR,
        "{got:?} {base:?}"
    );
    assert!((got[3] - base.y).abs() < NEAR, "{got:?} {base:?}");
}

/// A line with no ink (a space) is not moved by its face's box, framed or
/// not.
#[test]
fn a_cff_line_with_no_ink_is_not_moved_by_its_faces_box() {
    let at = Pt::new(1000.0, 2000.0);
    for mut t in [string(at, Layer::TOP_OVERLAY), framed(at, 3, false)] {
        t.text = " ".into();
        let (at_ink, before) = (drawn_in_box(&t, 161).1, drawn_in_box(&t, -270).1);
        let (at_ink, before) = (at_ink.position, before.position);
        assert!((before.x - at_ink.x).abs() < NEAR, "{at_ink:?} {before:?}");
    }
}

/// A face with neither TrueType nor CFF outlines keeps the saved height
/// (`no_outlines`); a CFF face lacking one of the string's characters, which
/// Signex then draws in the stroke font, keeps it too (`outlines_refused`).
#[test]
fn a_face_signex_draws_no_glyphs_from_keeps_the_saved_height() {
    let cases = [
        (cff_face(os2(4, 1466), false), "H", "no_outlines"),
        (cff_face(os2(4, 1466), true), "HA", "outlines_refused"),
    ];
    for (font, content, why) in cases {
        let mut t = string(Pt::new(1000.0, 2000.0), Layer::TOP_OVERLAY);
        t.text = content.into();
        let mut report = Report::default();
        let (_, board) = board_with(t, &[asset(font)], &mut report);
        assert_eq!(board.texts[0].font_size, mm(HEIGHT), "{why}");
        assert_eq!(
            why_unmeasured(&report),
            Some(serde_json::json!({ (why): 1 }))
        );
    }
}

/// A dense board is measured whole: 600 four-character strings, each
/// checked at its own size (a line draw apiece), stay well inside both of
/// the board's bounds.
#[test]
fn six_hundred_cff_strings_on_one_board_are_all_measured() {
    let (mut sizes, mut t) = cff_sizes();
    t.text = "HHHH".into();
    for i in 0..600 {
        t.height = HEIGHT + f64::from(i) * 0.5;
        assert!(sizes.measure(&t).placed().is_some(), "string {i}");
    }
    assert_eq!(sizes.cff.borrow().draws(), 601);
}

/// `content` at cap height `size_mm` as Signex draws it in face 0 of
/// `font`, within a whole string's bound.
fn counted(font: &[u8], content: &str, size_mm: f64) -> (Option<GlyphFault>, usize) {
    let source = GlyphSource {
        content: content.into(),
        family: String::new(),
        bold: false,
        italic: false,
        size_mm,
    };
    let (drawn, charged) = draw_glyphs_counted(font, 0, source, MAX_GLYPH_POINTS);
    (drawn.err(), charged)
}

/// #212: a drawn string is charged the points Signex's counted draw walked
/// for it, the charge of the board's own bound; a curved "O" ring walks
/// points along its curves, a missing character walks none. This pins the
/// wiring to the counted draw; that the counted draw equals the board bound's
/// charge is pinned upstream in pcb-geom, whose tests do not run here.
#[test]
fn a_drawn_cff_string_is_charged_as_signex_counts_it() {
    let ring = face_of(os2(4, 1466), Some(cff(o_ring())), false);
    let boxed = cff_face(os2(4, 1466), true);
    for (font, content) in [(&ring, "H"), (&ring, "HH H"), (&boxed, "H"), (&boxed, "HA")] {
        let (fault, walked) = counted(font, content, 1.0);
        assert_eq!(fault, None, "{content}");
        let charged = CffCache::default().charge_of(font, 0, content, 1.0);
        assert_eq!(charged, walked, "{content}");
    }
    assert!(CffCache::default().charge_of(&ring, 0, "H", 1.0) > 0);
    assert_eq!(CffCache::default().charge_of(&boxed, 0, "HA", 1.0), 0);
}

/// #212: a refused string is charged what Signex's board bound charges the
/// refusal: a line walked past a string's bound (500 rings at 195 mm) the
/// whole bound, one longer than the 512 characters Signex draws a string
/// with the whole bound too, and a face with no outlines nothing, as no
/// glyph was walked.
#[test]
fn a_refused_cff_string_is_charged_as_signex_counts_it() {
    let ring = face_of(os2(4, 1466), Some(cff(o_ring())), false);
    let bare = cff_face(os2(4, 1466), false);
    let (rings, long) = ("H".repeat(500), "H".repeat(513));
    let cases = [
        (&ring, rings.as_str(), 195.0, GlyphFault::TooComplex),
        (&ring, long.as_str(), 1.0, GlyphFault::TooComplex),
        (&bare, "H", 1.0, GlyphFault::NoOutlines),
    ];
    for (font, content, size, fault) in cases {
        let (refused, walked) = counted(font, content, size);
        assert_eq!(refused.as_ref(), Some(&fault), "{fault:?}");
        assert_eq!(walked, glyph_charge(&fault, MAX_GLYPH_POINTS), "{fault:?}");
        let charged = CffCache::default().charge_of(font, 0, content, size);
        assert_eq!(charged, walked, "{fault:?}");
    }
    let charged =
        |font: &[u8], content: &str, size| CffCache::default().charge_of(font, 0, content, size);
    assert_eq!(charged(&ring, &rings, 195.0), MAX_GLYPH_POINTS);
    assert_eq!(charged(&bare, "H", 1.0), 0);
}

/// Past the board's draw count no more CFF texts are measured, however few
/// points the draws gave; a string already checked still is.
#[test]
fn the_draw_count_bounds_a_boards_cff_texts() {
    let (mut sizes, mut t) = cff_sizes();
    assert!(sizes.measure(&t).placed().is_some());
    sizes.cff.borrow_mut().use_all_draws();
    assert!(sizes.measure(&t).placed().is_some());
    t.height = HEIGHT * 2.0;
    let measured = sizes.measure(&t);
    assert!(matches!(measured.placed, Err(Unmeasured::OutlinesRefused)));
}
