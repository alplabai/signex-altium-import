//! The board's clearance rules and net classes (#155): a project import
//! writes the project's rule text and net classes, a board imported alone
//! keeps the board-wide value and says what no project holds. The sample
//! board is given its own rules and one net class.

mod common;
use common::{Tmp, run, sample};
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;

use signex_types::format::SnxPcb;

/// The board-wide rule: 12 mil, 20 mil between tracks (arcs too) and vias.
const BOARD_RULE: &str = "|RULEKIND=Clearance|ENABLED=TRUE|NAME=Board|PRIORITY=1|NETSCOPE=DifferentNets|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=12mil|IGNOREPADTOPADCLEARANCEINFOOTPRINT=FALSE|OBJECTCLEARANCES=ClearanceObj_Track-ClearanceObj_Via:200000;ClearanceObj_Arc-ClearanceObj_Via:200000|";

/// A copy of the sample board at `path` whose only rule is [`BOARD_RULE`]
/// and whose only class is net class `EMPTY`.
fn board_file(path: &Path) {
    std::fs::copy(sample("simple.PcbDoc"), path).unwrap();
    let mut file = cfb::open_rw(path).unwrap();
    let mut rules = Vec::new();
    let mut payload = BOARD_RULE.as_bytes().to_vec();
    payload.push(0);
    rules.extend(1u16.to_le_bytes());
    rules.extend((payload.len() as u32).to_le_bytes());
    rules.extend(payload);
    let mut classes = Vec::new();
    let mut payload = b"|NAME=EMPTY|KIND=0|SUPERCLASS=FALSE|".to_vec();
    payload.push(0);
    classes.extend((payload.len() as u32).to_le_bytes());
    classes.extend(payload);
    for (storage, data) in [("/Rules6", rules), ("/Classes6", classes)] {
        file.create_storage_all(storage).unwrap();
        let mut stream = file.create_stream(format!("{storage}/Data")).unwrap();
        stream.write_all(&data).unwrap();
    }
    file.flush().unwrap();
}

fn messages(stdout: &str) -> Vec<String> {
    let summary: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    (summary["warnings"].as_array().unwrap().iter())
        .filter_map(|w| w["message"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_project_import_writes_the_rule_text_and_the_net_classes() {
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir_all(&src).unwrap();
    board_file(&src.join("Board.PcbDoc"));
    let prj = "[Document1]\r\nDocumentPath=Board.PcbDoc\r\n";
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

    let project = signex_types::project::parse_project(&out.join("P.snxprj")).unwrap();
    let dsl = (project.rules.as_ref())
        .and_then(|r| r.drc.dsl.as_deref())
        .unwrap_or_else(|| panic!("no rule text: {stdout}"));
    assert_eq!(
        dsl.lines().collect::<Vec<_>>(),
        [
            "rule clearance_board_track_via on clearance between track and via require clearance >= 0.508mm then error"
        ],
        "{dsl}"
    );
    let classes: Vec<&str> = (project.net_classes.iter())
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(classes, ["EMPTY"]);

    let board = std::fs::read_to_string(out.join("Board.snxpcb")).unwrap();
    let board = SnxPcb::parse(&board).unwrap().board;
    assert!((board.setup.unwrap().clearance - 0.3048).abs() < 1e-9);
    assert!(
        !messages(&stdout)
            .iter()
            .any(|m| m.contains("no project to hold them")),
        "{stdout}"
    );
}

#[test]
fn a_board_imported_alone_keeps_the_board_wide_value_and_says_the_rest() {
    let dir = Tmp::new();
    let board_path = dir.0.join("Board.PcbDoc");
    board_file(&board_path);
    let out = dir.0.join("out");
    let o = run(&[
        board_path.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("--json"),
    ]);
    let stdout = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{stdout}");

    let board = std::fs::read_to_string(out.join("Board.snxpcb")).unwrap();
    let board = SnxPcb::parse(&board).unwrap().board;
    assert!((board.setup.unwrap().clearance - 0.3048).abs() < 1e-9);
    let said: Vec<String> = (messages(&stdout).into_iter())
        .filter(|m| m.contains("no project to hold them"))
        .collect();
    assert_eq!(said.len(), 1, "{stdout}");
}
