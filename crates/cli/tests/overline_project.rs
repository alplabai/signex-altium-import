//! Overlined global names written alike across a project's sheets are
//! reported once, naming the sheets (#65).

mod common;
use common::{Tmp, run};
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;

const SHEET: &str = "|RECORD=31|UseCustomSheet=T|CustomX=1000|CustomY=1000|";

/// A schematic file at `path` holding `records` after the sheet's own.
fn sheet_file(path: &Path, records: &[&str]) {
    let mut stream = Vec::new();
    for rec in ["|HEADER=test|", SHEET].iter().chain(records) {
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

/// The `--json` warnings of converting a project of sheets A and B.
fn warnings(a: &[&str], b: &[&str]) -> Vec<(String, u64)> {
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir(&src).unwrap();
    sheet_file(&src.join("A.SchDoc"), a);
    sheet_file(&src.join("B.SchDoc"), b);
    std::fs::write(
        src.join("P.PrjPcb"),
        "[Document1]\r\nDocumentPath=A.SchDoc\r\n[Document2]\r\nDocumentPath=B.SchDoc\r\n",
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
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let warnings = summary["warnings"].as_array().unwrap().iter();
    let pair = |w: &serde_json::Value| {
        let message = w["message"].as_str().unwrap().to_string();
        (message, w["count"].as_u64().unwrap())
    };
    warnings.map(pair).collect()
}

fn joined(warnings: &[(String, u64)]) -> Vec<(String, u64)> {
    let across = warnings.iter().filter(|(m, _)| m.contains("across sheets"));
    across.cloned().collect()
}

/// `N\` on a power port of sheet A and `N\\` on one of sheet B are both
/// `_~N~_`: one report, naming both sheets.
#[test]
fn power_ports_written_alike_on_two_sheets_are_reported_once() {
    let a = ["|RECORD=17|Text=N\\|Location.X=100|Location.Y=100|"];
    let b = ["|RECORD=17|Text=N\\\\|Location.X=100|Location.Y=100|"];
    let found = joined(&warnings(&a, &b));
    let want = "names N\\ (A), N\\\\ (B) are all written _~N~_ across sheets, so Signex joins nets the source keeps apart";
    assert_eq!(found, [(want.to_string(), 1)]);
}

/// A flat project's ports are global, so they are checked too.
#[test]
fn global_ports_written_alike_on_two_sheets_are_reported_once() {
    let a = ["|RECORD=18|Name=P\\|Location.X=100|Location.Y=100|Width=50|"];
    let b = ["|RECORD=18|Name=P\\\\|Location.X=100|Location.Y=100|Width=50|"];
    let found = joined(&warnings(&a, &b));
    let want = "names P\\ (A), P\\\\ (B) are all written _~P~_ across sheets, so Signex joins nets the source keeps apart";
    assert_eq!(found, [(want.to_string(), 1)]);
}
