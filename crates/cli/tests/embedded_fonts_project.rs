//! A board's embedded fonts (#168): a project import writes each font file
//! into the project's fonts folder, lists it in the `.snxprj` and names it
//! in one line; a record that gives no font is reported and the import goes
//! on. The sample board is given an `EmbeddedFonts6` storage of stub font
//! files built here; no font from a sample board is used.

mod common;
use common::{Tmp, run, sample};
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;

use signex_types::image_asset::content_hash;

/// A TrueType stub: a table directory with one `head` table.
fn stub_font(seed: u8) -> Vec<u8> {
    let mut out = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    out.extend(b"head");
    out.extend([0u8; 4]);
    out.extend(28u32.to_be_bytes());
    out.extend(54u32.to_be_bytes());
    out.extend([seed; 54]);
    out
}

fn name_field(text: &str) -> Vec<u8> {
    let mut units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    units.extend([0, 0]);
    let mut out = (units.len() as u32).to_le_bytes().to_vec();
    out.extend(units);
    out
}

fn record(family: &str, style: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = name_field(&format!("{family} {style}"));
    out.extend(name_field(family));
    out.extend(name_field(style));
    out.extend([0, 0, 1]);
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes).unwrap();
    z.finish().unwrap()
}

/// A copy of the sample board at `path` embedding `records`.
fn board_file(path: &Path, records: &[Vec<u8>]) {
    std::fs::copy(sample("simple.PcbDoc"), path).unwrap();
    let mut file = cfb::open_rw(path).unwrap();
    file.create_storage_all("/EmbeddedFonts6").unwrap();
    let count = (records.len() as u32).to_le_bytes().to_vec();
    for (name, data) in [("Header", count), ("Data", records.concat())] {
        let mut stream = file
            .create_stream(format!("/EmbeddedFonts6/{name}"))
            .unwrap();
        stream.write_all(&data).unwrap();
    }
    file.flush().unwrap();
}

#[test]
fn a_project_import_carries_the_boards_fonts_into_the_project() {
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let font = stub_font(9);
    board_file(
        &src.join("Board.PcbDoc"),
        &[
            record("Broken", "Regular", b"not zlib"),
            record("OldMan", "Regular", &zlib(&font)),
        ],
    );
    std::fs::write(
        src.join("P.PrjPcb"),
        "[Document1]\r\nDocumentPath=Board.PcbDoc\r\n",
    )
    .unwrap();
    let out = dir.0.join("out");
    let o = run(&[
        src.join("P.PrjPcb").as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("--json"),
    ]);
    let stdout = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{stdout}");

    let rel = format!("assets/fonts/{}.ttf", content_hash(&font));
    assert_eq!(std::fs::read(out.join(&rel)).unwrap(), font, "byte-exact");
    let fonts_dir: Vec<_> = std::fs::read_dir(out.join("assets/fonts"))
        .unwrap()
        .collect();
    assert_eq!(fonts_dir.len(), 1, "only the good record is written");

    let project = signex_types::project::parse_project(&out.join("P.snxprj")).unwrap();
    let family = project.project_font_family("OldMan").expect("listed");
    assert_eq!(family.files.len(), 1);
    assert_eq!(
        (
            family.files[0].path.as_str(),
            family.files[0].style.as_str()
        ),
        (rel.as_str(), "Regular")
    );

    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let messages: Vec<&str> = (summary["warnings"].as_array().unwrap().iter())
        .filter_map(|w| w["message"].as_str())
        .collect();
    let copied: Vec<&&str> = messages
        .iter()
        .filter(|m| m.contains("copied into the project's fonts"))
        .collect();
    assert_eq!(copied.len(), 1, "{messages:?}");
    assert!(
        copied[0].contains("OldMan Regular") && copied[0].contains(&rel),
        "{}",
        copied[0]
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("Broken Regular") && m.contains("not copied")),
        "{messages:?}"
    );
    let files = summary["files"].as_array().unwrap();
    assert!(
        files
            .iter()
            .any(|f| f.as_str().is_some_and(|f| f.ends_with(".ttf"))),
        "{stdout}"
    );
}

#[test]
fn a_board_imported_alone_says_its_fonts_are_not_copied() {
    let dir = Tmp::new();
    let board = dir.0.join("Board.PcbDoc");
    board_file(
        &board,
        &[
            record("OldMan", "Regular", &zlib(&stub_font(1))),
            record("Fire", "Regular", &zlib(&stub_font(2))),
        ],
    );
    let out = dir.0.join("out");
    let o = run(&[
        board.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("--json"),
    ]);
    let stdout = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{stdout}");
    assert!(!out.join("assets").exists(), "no font file is written");
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let lines: Vec<&str> = (summary["warnings"].as_array().unwrap().iter())
        .filter_map(|w| w["message"].as_str())
        .filter(|m| m.contains("embeds 2 font(s)"))
        .collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    assert!(lines[0].contains("Fire, OldMan"), "{}", lines[0]);
}
