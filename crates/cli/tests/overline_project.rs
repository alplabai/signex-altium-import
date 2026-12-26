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
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = cfb::create(path).unwrap();
    file.create_stream("/FileHeader")
        .unwrap()
        .write_all(&stream)
        .unwrap();
    file.flush().unwrap();
}

/// The `--json` warnings of converting a project of `sheets`: each one's
/// path in the project and its records.
fn warnings(sheets: &[(&str, &[&str])]) -> Vec<(String, u64)> {
    let dir = Tmp::new();
    let src = dir.0.join("src");
    let mut prj = String::new();
    for (i, (path, records)) in sheets.iter().enumerate() {
        sheet_file(&src.join(path), records);
        let listed = path.replace('/', "\\");
        prj.push_str(&format!("[Document{}]\r\nDocumentPath={listed}\r\n", i + 1));
    }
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
    let warnings = summary["warnings"].as_array().unwrap().iter();
    let pair = |w: &serde_json::Value| {
        let message = w["message"].as_str().unwrap().to_string();
        (message, w["count"].as_u64().unwrap())
    };
    warnings.map(pair).collect()
}

/// The warnings that name a join across sheets.
fn joined(sheets: &[(&str, &[&str])]) -> Vec<(String, u64)> {
    let all = warnings(sheets);
    let across = all.iter().filter(|(m, _)| m.contains("across sheets"));
    across.cloned().collect()
}

/// The one warning for `names` (each with its sheet) written `as_written`.
fn once(names: &str, as_written: &str) -> Vec<(String, u64)> {
    let message = format!(
        "names {names} are all written {as_written} across sheets, so Signex joins nets the source keeps apart"
    );
    vec![(message, 1)]
}

fn power(text: &str) -> String {
    format!("|RECORD=17|Text={text}|Location.X=100|Location.Y=100|")
}

fn off_sheet(text: &str) -> String {
    format!("|RECORD=17|Text={text}|IsCrossSheetConnector=T|Location.X=100|Location.Y=100|")
}

fn port(name: &str) -> String {
    format!("|RECORD=18|Name={name}|Location.X=100|Location.Y=100|Width=50|")
}

/// `N\` on a power port of sheet A and `N\\` on one of sheet B are both
/// `_~N~_`: one report, naming both sheets.
#[test]
fn power_ports_written_alike_on_two_sheets_are_reported_once() {
    let (a, b) = (power("N\\"), power("N\\\\"));
    let found = joined(&[("A.SchDoc", &[&a]), ("B.SchDoc", &[&b])]);
    assert_eq!(found, once("N\\ (A), N\\\\ (B)", "_~N~_"));
}

/// A flat project's ports are global, so they are checked too.
#[test]
fn global_ports_written_alike_on_two_sheets_are_reported_once() {
    let (a, b) = (port("P\\"), port("P\\\\"));
    let found = joined(&[("A.SchDoc", &[&a]), ("B.SchDoc", &[&b])]);
    assert_eq!(found, once("P\\ (A), P\\\\ (B)", "_~P~_"));
}

/// Off-sheet connectors are power ports that join sheets by name.
#[test]
fn off_sheet_connectors_written_alike_are_reported_once() {
    let (a, b) = (off_sheet("N\\"), off_sheet("N\\\\"));
    let found = joined(&[("A.SchDoc", &[&a]), ("B.SchDoc", &[&b])]);
    assert_eq!(found, once("N\\ (A), N\\\\ (B)", "_~N~_"));
}

/// A power port on one sheet and a global port on another join by name too.
#[test]
fn a_power_port_and_a_global_port_written_alike_are_reported_once() {
    let (a, b) = (power("N\\"), port("N\\\\"));
    let found = joined(&[("A.SchDoc", &[&a]), ("B.SchDoc", &[&b])]);
    assert_eq!(found, once("N\\ (A), N\\\\ (B)", "_~N~_"));
}

/// Two sheets with one stem are two sheets, named as they are written.
#[test]
fn sheets_with_one_stem_are_named_as_written() {
    let (a, b) = (power("N\\"), power("N\\\\"));
    let found = joined(&[("Sub1/Power.SchDoc", &[&a]), ("Sub2/Power.SchDoc", &[&b])]);
    assert_eq!(found, once("N\\ (Power), N\\\\ (Power_2)", "_~N~_"));
}

/// With a sheet symbol the ports are hierarchical: they do not join
/// sheets by name, so nothing is said of them.
#[test]
fn hierarchical_ports_are_not_checked_across_sheets() {
    let symbol = "|RECORD=15|Location.X=500|Location.Y=500|XSize=50|YSize=50|";
    let (a, b) = (port("P\\"), port("P\\\\"));
    let found = joined(&[("A.SchDoc", &[&a, symbol]), ("B.SchDoc", &[&b])]);
    assert!(found.is_empty(), "{found:?}");
}
