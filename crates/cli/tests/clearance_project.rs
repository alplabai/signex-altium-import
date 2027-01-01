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
    board_file_with(path, &[BOARD_RULE]);
}

/// A copy of the sample board at `path` whose rules are `texts` and whose
/// only class is net class `EMPTY`.
fn board_file_with(path: &Path, texts: &[&str]) {
    std::fs::copy(sample("simple.PcbDoc"), path).unwrap();
    let mut file = cfb::open_rw(path).unwrap();
    let mut rules = Vec::new();
    for text in texts {
        let mut payload = text.as_bytes().to_vec();
        payload.push(0);
        rules.extend(1u16.to_le_bytes());
        rules.extend((payload.len() as u32).to_le_bytes());
        rules.extend(payload);
    }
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

/// A board-wide width rule and a class via rule: the board setup, the
/// project's rule lines and the class's via size.
#[test]
fn a_project_import_writes_the_width_and_via_rules() {
    let width = "|RULEKIND=Width|ENABLED=TRUE|NAME=Board Width|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|MINLIMIT=8mil|PREFEREDWIDTH=12mil|MAXLIMIT=20mil|";
    let vias = "|RULEKIND=RoutingVias|ENABLED=TRUE|NAME=Vias|PRIORITY=1|SCOPE1EXPRESSION=InNetClass('EMPTY')|SCOPE2EXPRESSION=All|MINWIDTH=20mil|WIDTH=24mil|MINHOLEWIDTH=10mil|HOLEWIDTH=12mil|";
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir_all(&src).unwrap();
    board_file_with(&src.join("Board.PcbDoc"), &[BOARD_RULE, width, vias]);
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
            "rule clearance_board_track_via on clearance between track and via require clearance >= 0.508mm then error",
            "rule track_board_width on track require width >= 0.2032mm and width <= 0.508mm then error",
            "rule via_vias on via when class == \"EMPTY\" require diameter >= 0.508mm and drill >= 0.254mm then error",
        ],
        "{dsl}"
    );
    let class = &project.net_classes[0];
    assert!((class.via_diameter - 0.6096).abs() < 1e-9);
    assert!((class.via_drill - 0.3048).abs() < 1e-9);

    let board = std::fs::read_to_string(out.join("Board.snxpcb")).unwrap();
    let setup = SnxPcb::parse(&board).unwrap().board.setup.unwrap();
    assert!((setup.track_min_width - 0.2032).abs() < 1e-9);
    assert!((setup.trace_width - 0.3048).abs() < 1e-9);
    assert!(
        !messages(&stdout)
            .iter()
            .any(|m| m.contains("have no project for their rule lines")),
        "{stdout}"
    );
}

/// A short circuit rule that allows shorts and a differential pair rule
/// (#157): the project's DRC severities turn the short check off, and the
/// project holds the pair class with its width and gap.
#[test]
fn a_project_import_writes_the_check_severities_and_the_pair_classes() {
    let shorts = "|RULEKIND=ShortCircuit|ENABLED=TRUE|NAME=Shorts|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|ALLOWED=TRUE|";
    let pair = "|RULEKIND=DiffPairsRouting|ENABLED=TRUE|NAME=Usb|PRIORITY=1|SCOPE1EXPRESSION=InDifferentialPairClass('USB')|SCOPE2EXPRESSION=All|MOSTFREQGAP=6mil|TOPLAYER_PREFWIDTH=8mil|BOTTOMLAYER_PREFWIDTH=8mil|";
    let dir = Tmp::new();
    let src = dir.0.join("src");
    std::fs::create_dir_all(&src).unwrap();
    board_file_with(&src.join("Board.PcbDoc"), &[BOARD_RULE, shorts, pair]);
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
    let rules = (project.rules.as_ref()).unwrap_or_else(|| panic!("no rules: {stdout}"));
    assert_eq!(
        rules.drc.severity.get("builtin::short").map(String::as_str),
        Some("off"),
        "{stdout}"
    );
    assert!(!rules.drc.severity.contains_key("builtin::unconnected"));
    let classes = &project.schematic_design.diff_pair_classes;
    assert_eq!(classes.len(), 1, "{stdout}");
    assert_eq!(classes[0].name, "USB");
    assert!((classes[0].width_mm.unwrap() - 0.2032).abs() < 1e-9);
    assert!((classes[0].gap_mm.unwrap() - 0.1524).abs() < 1e-9);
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
