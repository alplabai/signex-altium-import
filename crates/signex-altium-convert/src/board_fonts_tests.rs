//! #168: a board's embedded fonts carried into the project's fonts. The
//! font files are stubs built here (an sfnt directory with a `head` table
//! and, where it matters, an `OS/2` table): their bytes must arrive
//! byte-exact, which is all the importer does with them. No font from a
//! sample board is used.

use std::io::Write;
use std::path::Path;

use altium_format::pcb_embedded_fonts::{EmbeddedFonts, FontsCutShort};
use signex_types::project::{is_project_font_asset_path, parse_project_bytes};

use super::*;

/// An sfnt file with `magic` and `tables` (tags in sorted order).
fn sfnt(magic: &[u8; 4], tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = magic.to_vec();
    out.extend((tables.len() as u16).to_be_bytes());
    out.extend([0u8; 6]);
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in tables {
        out.extend(*tag);
        out.extend([0u8; 4]);
        out.extend((offset as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        offset += data.len();
    }
    for (_, data) in tables {
        out.extend(data);
    }
    out
}

/// A version 4 `OS/2` table whose `fsType` is `fs_type`.
fn os2(fs_type: u16) -> Vec<u8> {
    let mut t = vec![0u8; 96];
    t[..2].copy_from_slice(&4u16.to_be_bytes());
    t[8..10].copy_from_slice(&fs_type.to_be_bytes());
    t
}

/// A TrueType stub with no `OS/2` table; `seed` makes its bytes its own.
fn ttf(seed: u8) -> Vec<u8> {
    sfnt(&[0, 1, 0, 0], &[(b"head", vec![seed; 54])])
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes).unwrap();
    z.finish().unwrap()
}

fn font(index: usize, family: &str, style: &str, payload: FontPayload) -> EmbeddedFont {
    EmbeddedFont {
        index,
        full_name: format!("{family} {style}").trim().to_string(),
        family: family.into(),
        style: style.into(),
        bold: style == "Bold",
        italic: false,
        charset: 1,
        payload,
    }
}

fn stored(file: &[u8]) -> FontPayload {
    FontPayload::Stored(zlib(file))
}

fn board(fonts: Vec<EmbeddedFont>) -> PcbDoc {
    PcbDoc {
        embedded_fonts: EmbeddedFonts {
            header_count: Some(fonts.len() as u32),
            fonts,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn details(report: &Report, code: &str) -> Vec<Value> {
    let items = report.items().iter().filter(|i| i.code == code);
    items.map(|i| i.detail.clone()).collect()
}

fn whys(report: &Report) -> Vec<String> {
    (details(report, "pcb.embedded_font_skipped").iter())
        .map(|d| d["why"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn project() -> ProjectData {
    let text = r#"{"name": "p", "dir": "", "schematic_root": null, "pcb_file": null}"#;
    parse_project_bytes(Path::new("/p/p.snxprj"), text.as_bytes(), |_| false).expect("a project")
}

#[test]
fn every_font_is_copied_byte_exact_listed_and_named_in_one_line() {
    let regular = ttf(1);
    let bold = sfnt(b"OTTO", &[(b"OS/2", os2(8)), (b"head", vec![2; 54])]);
    let doc = board(vec![
        font(0, "Arial", "Regular", stored(&regular)),
        font(1, "Arial", "Bold", stored(&bold)),
    ]);
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();

    fonts.add_board(&doc, "Board.PcbDoc", &mut report);

    let files = fonts.files().to_vec();
    assert_eq!(files.len(), 2);
    assert_eq!(*files[0].bytes, regular, "byte-exact");
    assert_eq!(*files[1].bytes, bold, "byte-exact");
    assert_eq!(
        files[0].path,
        format!("assets/fonts/{}.ttf", content_hash(&regular))
    );
    assert_eq!(
        files[1].path,
        format!("assets/fonts/{}.otf", content_hash(&bold))
    );
    assert!(files.iter().all(|f| is_project_font_asset_path(&f.path)));
    assert_eq!(
        (files[0].embedding, files[1].embedding),
        (FontEmbedding::Installable, FontEmbedding::Editable)
    );

    fonts.report(&mut report);
    let line = details(&report, "pcb.embedded_fonts");
    assert_eq!(line.len(), 1, "one line");
    let listed: Vec<(&str, &str, &str)> = (line[0]["fonts"].as_array().unwrap().iter())
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap();
            (s("family"), s("style"), s("file"))
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("Arial", "Regular", files[0].path.as_str()),
            ("Arial", "Bold", files[1].path.as_str()),
        ]
    );
    assert!(whys(&report).is_empty());

    let mut data = project();
    fonts.list_in(&mut data, &mut report);
    let families = data.project_fonts().unwrap();
    assert_eq!(families.len(), 1);
    assert_eq!(families[0].family, "Arial");
    let styles: Vec<(&str, &str)> = (families[0].files.iter())
        .map(|f| (f.path.as_str(), f.style.as_str()))
        .collect();
    assert_eq!(
        styles,
        [
            (files[0].path.as_str(), "Regular"),
            (files[1].path.as_str(), "Bold")
        ]
    );
}

#[test]
fn duplicate_names_get_distinct_files_and_the_same_file_is_written_once() {
    let (a, b) = (ttf(1), ttf(2));
    let first = board(vec![
        font(0, "Fire", "Regular", stored(&a)),
        font(1, "Fire", "Regular", stored(&b)),
        font(2, "Fire", "Regular", stored(&a)),
    ]);
    let second = board(vec![font(0, "Fire", "Regular", stored(&a))]);
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();

    fonts.add_board(&first, "A.PcbDoc", &mut report);
    fonts.add_board(&second, "B.PcbDoc", &mut report);

    let paths: Vec<&str> = fonts.files().iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert_ne!(paths[0], paths[1]);
    fonts.report(&mut report);
    assert_eq!(
        details(&report, "pcb.embedded_fonts")[0]["fonts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(whys(&report).is_empty());
}

#[test]
fn a_bad_record_is_reported_and_skipped_and_the_import_goes_on() {
    let good = ttf(3);
    let cut = zlib(&ttf(4));
    let collection = sfnt(b"ttcf", &[(b"head", vec![0; 54])]);
    let locked = sfnt(&[0, 1, 0, 0], &[(b"OS/2", os2(2)), (b"head", vec![6; 54])]);
    let mut full_name_only = font(7, "", "", stored(&ttf(7)));
    full_name_only.full_name = "Seven".into();
    let doc = board(vec![
        font(0, "Bad", "", FontPayload::Stored(b"not zlib".to_vec())),
        font(
            1,
            "Cut",
            "",
            FontPayload::Stored(cut[..cut.len() / 2].to_vec()),
        ),
        font(2, "Big", "", FontPayload::OverCap(65 * 1024 * 1024)),
        font(3, "Text", "", stored(b"plain text, not a font")),
        font(4, "Short", "", stored(&ttf(5)[..20])),
        font(5, "Many", "", stored(&collection)),
        font(6, "Locked", "", stored(&locked)),
        full_name_only,
        font(8, "Good", "Regular", stored(&good)),
    ]);
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();

    fonts.add_board(&doc, "Board.PcbDoc", &mut report);

    assert_eq!(
        whys(&report),
        [
            "not_zlib",
            "payload_cut_short",
            "payload_over_cap",
            "not_a_font",
            "not_a_font",
            "not_a_font",
            "restricted",
        ]
    );
    let records: Vec<u64> = (details(&report, "pcb.embedded_font_skipped").iter())
        .map(|d| d["record"].as_u64().unwrap())
        .collect();
    assert_eq!(records, [0, 1, 2, 3, 4, 5, 6]);
    // A record with no family is listed under its full name.
    let files = fonts.files();
    assert_eq!(files.len(), 2, "the two good ones");
    assert_eq!(files[0].faces[0].family, "Seven");
    assert_eq!(*files[1].bytes, good);
}

#[test]
fn a_record_with_no_name_at_all_is_skipped() {
    let mut nameless = font(0, "", "", stored(&ttf(8)));
    nameless.full_name.clear();
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&board(vec![nameless]), "Board.PcbDoc", &mut report);
    assert_eq!(whys(&report), ["no_family"]);
    assert!(fonts.files().is_empty());
}

#[test]
fn a_storage_cut_short_or_past_its_count_says_so_once() {
    let mut doc = board(vec![font(0, "Fire", "Regular", stored(&ttf(9)))]);
    doc.embedded_fonts.header_count = Some(3);
    doc.embedded_fonts.cut_short = Some(FontsCutShort {
        index: 1,
        offset: 120,
        what: "name".into(),
    });
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&doc, "Board.PcbDoc", &mut report);
    let unread = details(&report, "pcb.embedded_fonts_unread");
    assert_eq!(unread.len(), 1);
    assert_eq!(unread[0]["cut_at_record"], 1);
    assert_eq!(fonts.files().len(), 1, "the record before is copied");

    let mut doc = board(vec![]);
    doc.embedded_fonts.past_count = 40;
    let mut report = Report::default();
    ProjectFonts::default().add_board(&doc, "Board.PcbDoc", &mut report);
    assert_eq!(
        details(&report, "pcb.embedded_fonts_unread")[0]["past_count_bytes"],
        40
    );
}

#[test]
fn a_board_with_no_embedded_fonts_says_nothing() {
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&PcbDoc::default(), "Board.PcbDoc", &mut report);
    fonts.report(&mut report);
    let mut data = project();
    fonts.list_in(&mut data, &mut report);
    assert!(report.is_empty());
    assert!(data.project_fonts_raw().is_none());
    report_without_project(&PcbDoc::default(), "Board.PcbDoc", &mut report);
    assert!(report.is_empty());
}

/// A font that forbids embedding: its line names the family and says the
/// user can install it themselves.
#[test]
fn a_restricted_font_is_named_with_its_family_for_the_user_to_install() {
    let locked = sfnt(&[0, 1, 0, 0], &[(b"OS/2", os2(2)), (b"head", vec![4; 54])]);
    let mut record = font(0, "Helvetica", "Bold", stored(&locked));
    record.full_name = "Helvetica-Bold".into();
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&board(vec![record]), "Board.PcbDoc", &mut report);
    assert!(fonts.files().is_empty());
    assert_eq!(whys(&report), ["restricted"]);
    let message = &report.items()[0].message;
    assert!(message.contains("family Helvetica "), "{message}");
    assert!(message.contains("forbids embedding"), "{message}");
    assert!(message.contains("install the font yourself"), "{message}");
}

/// A board imported alone: one line counts its embedded fonts, with their
/// families each once, as not copied for want of a project.
#[test]
fn a_board_imported_alone_says_its_fonts_are_not_copied() {
    let doc = board(vec![
        font(0, "Arial", "Regular", stored(&ttf(1))),
        font(1, "Arial", "Bold", stored(&ttf(2))),
        font(2, "OldMan", "Regular", stored(&ttf(3))),
    ]);
    let mut report = Report::default();
    report_without_project(&doc, "Board.PcbDoc", &mut report);
    let line = details(&report, "pcb.embedded_fonts_no_project");
    assert_eq!(
        line,
        [json!({ "document": "Board.PcbDoc", "fonts": 3, "families": ["Arial", "OldMan"] })]
    );
    let message = &report.items()[0].message;
    assert!(message.contains("embeds 3 font(s)"), "{message}");
    assert!(message.contains("no project"), "{message}");
}

#[test]
fn the_carried_families_are_those_listed_trimmed_and_lower_case() {
    let doc = board(vec![
        font(0, " OldMan ", "Regular", stored(&ttf(1))),
        font(1, "Arial", "Bold", stored(&ttf(2))),
        font(2, "Broken", "", FontPayload::Stored(b"no".to_vec())),
    ]);
    let mut fonts = ProjectFonts::default();
    fonts.add_board(&doc, "Board.PcbDoc", &mut Report::default());
    let carried: Vec<String> = fonts.carried_families().into_iter().collect();
    assert_eq!(carried, ["arial", "oldman"]);
}

/// Past the project's file count the next records are refused without
/// being inflated, and the line says copying would pass the limit: payloads
/// that are not zlib or are cut short, which an inflate would say instead.
#[test]
fn a_record_past_the_projects_font_files_is_refused() {
    let mut records: Vec<EmbeddedFont> = (0..MAX_PROJECT_FONT_FILES)
        .map(|i| font(i, &format!("F{i}"), "Regular", stored(&ttf(i as u8))))
        .collect();
    let cut = zlib(&ttf(200));
    let past = MAX_PROJECT_FONT_FILES;
    records.push(font(
        past,
        "Bad",
        "",
        FontPayload::Stored(b"not zlib".to_vec()),
    ));
    records.push(font(
        past + 1,
        "Cut",
        "",
        FontPayload::Stored(cut[..cut.len() / 2].to_vec()),
    ));
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&board(records), "Board.PcbDoc", &mut report);
    assert_eq!(fonts.files().len(), MAX_PROJECT_FONT_FILES);
    assert_eq!(whys(&report), ["project_limit", "project_limit"]);
    let message = &report.items()[0].message;
    assert!(
        message.contains("would pass the 64 font files or 64 MiB"),
        "{message}"
    );
}

/// A file the project's font list refuses (here the list already there
/// does not read) is reported, and is neither written, named nor carried.
#[test]
fn a_file_the_font_list_refuses_is_dropped() {
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    let doc = board(vec![font(0, "Fire", "Regular", stored(&ttf(1)))]);
    fonts.add_board(&doc, "Board.PcbDoc", &mut report);
    let text = r#"{"name": "p", "dir": "", "schematic_root": null, "pcb_file": null, "fonts": 5}"#;
    let mut data =
        parse_project_bytes(Path::new("/p/p.snxprj"), text.as_bytes(), |_| false).unwrap();
    fonts.list_in(&mut data, &mut report);
    assert_eq!(whys(&report), ["not_listed"]);
    assert!(fonts.files().is_empty());
    assert!(fonts.carried_families().is_empty());
    fonts.report(&mut report);
    assert!(details(&report, "pcb.embedded_fonts").is_empty());
}

/// An `OS/2` table that does not read, or flags no version defines, is
/// skipped as unreadable, worded apart from a font that forbids embedding.
#[test]
fn an_unreadable_embedding_permission_is_skipped_with_its_own_wording() {
    let mixed = sfnt(&[0, 1, 0, 0], &[(b"OS/2", os2(6)), (b"head", vec![1; 54])]);
    let short = sfnt(
        &[0, 1, 0, 0],
        &[(b"OS/2", vec![0; 10]), (b"head", vec![2; 54])],
    );
    let doc = board(vec![
        font(0, "Mixed", "", stored(&mixed)),
        font(1, "Short", "", stored(&short)),
    ]);
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&doc, "Board.PcbDoc", &mut report);
    assert!(fonts.files().is_empty());
    assert_eq!(whys(&report), ["permission_unread", "permission_unread"]);
    let message = &report.items()[0].message;
    assert!(message.contains("family Mixed "), "{message}");
    assert!(message.contains("does not read"), "{message}");
    assert!(!message.contains("forbids embedding"), "{message}");
}

/// A file with no sfnt magic is refused from its first bytes: the payload
/// here is cut short after them, which a whole inflate would say instead.
#[test]
fn a_payload_with_no_sfnt_magic_is_not_a_font() {
    let whole = zlib(&vec![0u8; 1 << 20]);
    let cut = whole[..whole.len() / 2].to_vec();
    assert_eq!(
        inflate_font_prefix(&cut, 4),
        Ok(vec![0u8; 4]),
        "its head reads"
    );
    assert_eq!(
        inflate_font(&cut, usize::MAX),
        Err(FontInflateProblem::CutShort),
        "the payload is cut short"
    );
    let doc = board(vec![font(0, "Zeros", "", FontPayload::Stored(cut))]);
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(&doc, "Board.PcbDoc", &mut report);
    assert_eq!(whys(&report), ["not_a_font"]);
}

/// A record whose bytes are a file already copied is listed under it when
/// the project has bytes left, though fewer than the file: it costs none.
#[test]
fn a_copied_file_again_is_listed_when_fewer_bytes_are_left_than_it() {
    let file = ttf(1);
    let mut fonts = ProjectFonts::default();
    let mut report = Report::default();
    fonts.add_board(
        &board(vec![font(0, "Fire", "Regular", stored(&file))]),
        "A.PcbDoc",
        &mut report,
    );
    // The project's other fonts, as a byte count: 10 bytes are left.
    fonts.total_bytes = MAX_PROJECT_FONT_TOTAL_BYTES - 10;
    assert!(file.len() > 10);
    let doc = board(vec![
        font(0, "Fire Copy", "Regular", stored(&file)),
        font(1, "New", "Regular", stored(&ttf(2))),
    ]);
    fonts.add_board(&doc, "B.PcbDoc", &mut report);
    assert_eq!(whys(&report), ["project_limit"], "only the new file");
    let files = fonts.files();
    assert_eq!(files.len(), 1);
    let families: Vec<&str> = files[0].faces.iter().map(|f| f.family.as_str()).collect();
    assert_eq!(families, ["Fire", "Fire Copy"]);
}

/// A header that counts more records than the data holds, with no record
/// cut short, is named in the storage line.
#[test]
fn a_header_counting_more_records_than_the_data_holds_says_so() {
    let mut doc = board(vec![font(0, "Fire", "Regular", stored(&ttf(1)))]);
    doc.embedded_fonts.header_count = Some(3);
    let mut report = Report::default();
    ProjectFonts::default().add_board(&doc, "Board.PcbDoc", &mut report);
    let item = (report.items().iter()).find(|i| i.code == "pcb.embedded_fonts_unread");
    let message = &item.expect("the line").message;
    assert!(
        message.contains("the header counts 3 records, the data holds 1"),
        "{message}"
    );
}
