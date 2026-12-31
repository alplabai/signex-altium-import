//! The `--json` summary splits a warning's count by the object kind its
//! items name, and leaves `kinds` out of a warning whose items name none
//! (#136).

mod common;
use common::{Tmp, run};
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;

/// A sheet with two fonts: 1 is underlined, 2 is plain.
const SHEET: &str = "|RECORD=31|UseCustomSheet=T|CustomX=1000|CustomY=1000|FontIdCount=2|\
    Size1=10|FontName1=Arial|Underline1=T|Size2=10|FontName2=Arial|";

/// A schematic file at `path` holding `records` after the sheet's own.
fn sheet_file(path: &Path, records: &[&str]) {
    let mut stream = Vec::new();
    for rec in ["|HEADER=test|", SHEET].iter().chain(records) {
        let mut payload = rec.as_bytes().to_vec();
        payload.push(0);
        stream.extend((payload.len() as u32).to_le_bytes());
        stream.extend(payload);
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = cfb::create(path).unwrap();
    file.create_stream("/FileHeader")
        .unwrap()
        .write_all(&stream)
        .unwrap();
    file.flush().unwrap();
}

/// The `--json` warnings of converting one sheet of `records`.
fn warnings(records: &[&str]) -> Vec<serde_json::Value> {
    let dir = Tmp::new();
    let sheet = dir.0.join("src").join("S.SchDoc");
    sheet_file(&sheet, records);
    let out = dir.0.join("out");
    let o = run(&[
        sheet.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("--json"),
    ]);
    let stdout = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{stdout}");
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    summary["warnings"].as_array().unwrap().clone()
}

/// An underlined net label and port each lose their underline: the text
/// style lines name those kinds, and each line's kinds add up to its count.
/// The note's line, whose item names no kind, has no `kinds`.
#[test]
fn a_loss_count_is_split_by_object_kind() {
    let all = warnings(&[
        "|RECORD=25|Location.X=100|Location.Y=100|Text=A|FontID=1|",
        "|RECORD=18|Name=P|Location.X=300|Location.Y=300|Width=50|FontID=1|",
        "|RECORD=209|Location.X=600|Location.Y=100|Corner.X=500|Corner.Y=200|Text=Hi|FontID=2|",
    ]);
    let message = |w: &serde_json::Value| w["message"].as_str().unwrap().to_string();
    let style: Vec<_> = (all.iter())
        .filter(|w| message(w).starts_with("text style not carried"))
        .collect();
    assert!(!style.is_empty(), "{all:?}");
    let mut kinds = std::collections::BTreeMap::new();
    for w in &style {
        let split = w["kinds"].as_object().unwrap_or_else(|| panic!("{w}"));
        let sum: u64 = split.values().map(|n| n.as_u64().unwrap()).sum();
        assert_eq!(Some(sum), w["count"].as_u64(), "{w}");
        for (kind, n) in split {
            *kinds.entry(kind.clone()).or_insert(0) += n.as_u64().unwrap();
        }
    }
    let want = [("net label".to_string(), 1), ("port".to_string(), 1)];
    assert_eq!(kinds, want.into_iter().collect(), "{all:?}");
    let note = (all.iter())
        .find(|w| message(w).starts_with("note imported as a framed text note"))
        .unwrap_or_else(|| panic!("{all:?}"));
    assert!(note.get("kinds").is_none(), "{note}");
}
