//! #206: a board string in a CFF face is measured as a TrueType one is. The
//! face is the built one of the parent tests with its "H" box as a CFF
//! charstring in place of its glyf outline: the same cell, advances and
//! cap height, built table by table. No font file is added.

use super::*;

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

/// A name-keyed CFF table of glyph 0 (empty), glyph 1 (the "H" box from
/// (161, 0) to (1317, 1466)) and glyph 2 (the space, empty), its Private
/// DICT naming empty local subroutines right after it.
fn cff() -> Vec<u8> {
    let h = [
        op(&[161, 0], 21),
        op(&[1156, 0, 0, 1466, -1156, 0], 5),
        vec![14],
    ]
    .concat();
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

/// The built face with CFF outlines (or none, when `with_cff` is false) in
/// place of its glyf and loca tables; `os2` is its `OS/2` table.
fn cff_face(os2: Vec<u8>, with_cff: bool) -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&2048u16.to_be_bytes());
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&1854i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-434i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&3u16.to_be_bytes());
    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend(3u16.to_be_bytes());
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    if with_cff {
        tables.push((b"CFF ", cff()));
    }
    tables.extend([
        (b"OS/2", os2),
        (b"cmap", cmap(true)),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[1024, 0, 1479, 161, 569, 0])),
        (b"maxp", maxp),
        (b"name", name()),
    ]);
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
        let font = cff_face(table, true);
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
