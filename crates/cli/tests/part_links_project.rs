//! A project's footprints link to their schematic parts by the saved
//! part path (#94). There is no synced sample pair, so the sample board's
//! components are given saved paths and a sheet is built with those parts.

mod common;
use common::{Tmp, run, sample};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::Path;

use signex_types::format::{SnxPcb, SnxSchematic};

const SHEET: &str = "|RECORD=31|UseCustomSheet=T|CustomX=1000|CustomY=1000|";

/// A schematic file at `path` holding `records` after the sheet's own.
fn sheet_file(path: &Path, records: &[String]) {
    let mut stream = Vec::new();
    let head = ["|HEADER=test|".to_string(), SHEET.to_string()];
    for rec in head.iter().chain(records) {
        let mut payload = rec.as_bytes().to_vec();
        payload.push(0);
        stream.extend((payload.len() as u32).to_le_bytes());
        stream.extend(payload);
    }
    let mut file = cfb::create(path).unwrap();
    file.create_stream("/FileHeader")
        .unwrap()
        .write_all(&stream)
        .unwrap();
    file.flush().unwrap();
}

/// A part with unique id `uid` and designator `designator`; the sheet is
/// record 0, so the part placed `n`-th is record `2n + 1`.
fn part(n: usize, uid: &str, designator: &str) -> [String; 2] {
    let owner = 2 * n + 1;
    [
        format!(
            "|RECORD=1|LibReference=RES|UniqueID={uid}|CurrentPartId=1|PartCount=2|Location.X=100|Location.Y=100|"
        ),
        format!(
            "|RECORD=34|OwnerIndex={owner}|Name=Designator|Text={designator}|Location.X=100|Location.Y=120|"
        ),
    ]
}

/// A copy of the sample board at `path` whose components carry `paths`
/// as their saved part paths, in order.
fn board_file(path: &Path, paths: &[&str]) {
    std::fs::copy(sample("simple.PcbDoc"), path).unwrap();
    let mut file = cfb::open_rw(path).unwrap();
    let mut data = Vec::new();
    file.open_stream("/Components6/Data")
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    let mut out = Vec::new();
    let mut at = 0;
    let mut i = 0;
    while at + 4 <= data.len() {
        let len = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let mut payload = data[at + 4..at + 4 + len].to_vec();
        at += 4 + len;
        while payload.last() == Some(&0) {
            payload.pop();
        }
        if payload.last() != Some(&b'|') {
            payload.push(b'|');
        }
        if let Some(p) = paths.get(i) {
            payload.extend(format!("SOURCEUNIQUEID={p}|").as_bytes());
        }
        payload.push(0);
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
        i += 1;
    }
    assert_eq!(i, paths.len(), "the sample has one component per path");
    let mut stream = file.create_stream("/Components6/Data").unwrap();
    stream.write_all(&out).unwrap();
    drop(stream);
    file.flush().unwrap();
}

#[test]
fn footprints_link_to_their_parts_in_a_project() {
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let records: Vec<String> = [
        part(0, "AAAAAAAA", "R1"),
        part(1, "BBBBBBBB", "R2"),
        part(2, "CCCCCCCC", "R3"),
    ]
    .concat();
    sheet_file(&src.join("Main.SchDoc"), &records);
    // The second path differs in case only; the third is stale above its
    // part's own id.
    board_file(
        &src.join("Board.PcbDoc"),
        &["\\AAAAAAAA", "\\bbbbbbbb", "\\GONEGONE\\CCCCCCCC"],
    );
    let prj =
        "[Document1]\r\nDocumentPath=Main.SchDoc\r\n[Document2]\r\nDocumentPath=Board.PcbDoc\r\n";
    std::fs::write(src.join("P.PrjPcb"), prj).unwrap();
    let out = dir.0.join("out");
    let o = run(&[
        src.join("P.PrjPcb").as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("--json"),
    ]);
    let stdout = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{stdout}");
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    // The JSON summary carries message and count only (no code or detail),
    // so the part-link lines are told by their wording; each names the
    // third footprint (its footprint name: the sample has no designators).
    let messages: Vec<&str> = (summary["warnings"].as_array().unwrap().iter())
        .filter_map(|w| w["message"].as_str())
        .filter(|m| m.contains("schematic part") || m.contains("saved part path"))
        .collect();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages
            .iter()
            .any(|m| m
                .starts_with("1 footprint(s) linked to their schematic part by its own id only")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.starts_with("1 footprint(s) have a saved part path that names no part")),
        "{messages:?}"
    );
    assert!(
        messages.iter().all(|m| m.ends_with("(CAPC1608X09L)")),
        "{messages:?}"
    );

    let sheet = std::fs::read_to_string(out.join("Main.snxsch")).unwrap();
    let sheet = SnxSchematic::parse(&sheet).unwrap().sheet;
    let uuid_of = |r: &str| {
        (sheet.symbols.iter())
            .find(|s| s.reference == r)
            .unwrap_or_else(|| panic!("symbol {r}"))
            .uuid
    };
    let board = std::fs::read_to_string(out.join("Board.snxpcb")).unwrap();
    let board = SnxPcb::parse(&board).unwrap().board;
    for (fp, r) in board.footprints.iter().zip(["R1", "R2", "R3"]) {
        let link = fp
            .schematic_link
            .as_ref()
            .unwrap_or_else(|| panic!("{r} linked"));
        assert!(link.sheet.is_root(), "{r}");
        assert_eq!(link.units, [uuid_of(r)], "{r}");
    }
}
