//! A library build writes its symbols' pictures beside them, named by
//! content, owns them as it owns its text files, and refuses a file it did
//! not write at such a path (#141).

mod common;
use common::{Tmp, run, sample};
use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const ID: &str = "5b0f3b0e-0000-4000-8000-0000000000aa";

/// The pictures of the sample libraries' symbols (#108): simple.SchLib's
/// two images share one, graphic-mixed.SchLib has one.
const SIMPLE: &str =
    "assets/images/93309844985823b3fafbde5ab18cd7aac8748c89cf4271db0fe372d5120beb0f.png";
const MIXED: &str =
    "assets/images/4a0066f0e6facf548bd1477ed662a8c1903405ef663338f76cbe03b382e49a69.png";

fn run_with(dir: &Path, inputs: &[&str], extra: &[&str]) -> Value {
    let paths: Vec<PathBuf> = inputs.iter().map(|i| sample(i)).collect();
    let mut args: Vec<&OsStr> = vec![OsStr::new("library")];
    args.extend(paths.iter().map(|p| p.as_os_str()));
    args.extend([OsStr::new("--output"), dir.as_os_str()]);
    args.extend(["--json", "--library-id", ID].map(OsStr::new));
    args.extend(extra.iter().map(OsStr::new));
    let o = run(&args);
    let stdout = String::from_utf8(o.stdout).unwrap();
    let last = stdout.lines().last().expect("a summary");
    serde_json::from_str(last).unwrap()
}

/// The picture paths the run's record says it wrote.
fn ledgered_pictures(dir: &Path) -> Vec<String> {
    let report: Value =
        serde_json::from_slice(&std::fs::read(dir.join("import-report.json")).unwrap()).unwrap();
    (report["ledger"]["files"].as_array().unwrap().iter())
        .filter_map(|f| f["path"].as_str())
        .filter(|p| p.starts_with("assets/images/"))
        .map(str::to_string)
        .collect()
}

fn pictures_on_disk(dir: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(dir.join("assets").join("images")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .map(|e| format!("assets/images/{}", e.file_name().to_string_lossy()))
        .collect();
    names.sort();
    names
}

/// The symbol files under `dir` that name `picture`.
fn symbols_naming(dir: &Path, picture: &str) -> usize {
    (std::fs::read_dir(dir.join("symbols")).unwrap().flatten())
        .filter(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains(picture)))
        .count()
}

#[test]
fn a_library_build_writes_each_picture_once_and_owns_it() {
    let out = Tmp::new();
    let dir = out.0.join("lib");
    let s = run_with(&dir, &["simple.SchLib", "graphic-mixed.SchLib"], &[]);
    assert_eq!(s["ok"], true, "{s}");
    let mut want = vec![SIMPLE.to_string(), MIXED.to_string()];
    want.sort();
    assert_eq!(pictures_on_disk(&dir), want);
    let mut owned = ledgered_pictures(&dir);
    owned.sort();
    assert_eq!(owned, want);
    assert!(symbols_naming(&dir, SIMPLE) > 0);
    assert!(symbols_naming(&dir, MIXED) > 0);
    // Both libraries hold their picture at the same row: each names its own.
    let text = |name: &str| std::fs::read_to_string(dir.join("symbols").join(name)).unwrap();
    let (simple, mixed) = (text("simple.snxsym"), text("graphic-mixed.snxsym"));
    assert!(simple.contains(SIMPLE) && !simple.contains(MIXED));
    assert!(mixed.contains(MIXED) && !mixed.contains(SIMPLE));
    let listed = s["files"].to_string();
    assert!(
        listed.contains("93309844985823b3") && listed.contains("4a0066f0e6facf54"),
        "{s}"
    );
}

#[test]
fn an_update_removes_a_picture_whose_symbol_left_the_source() {
    let out = Tmp::new();
    let dir = out.0.join("lib");
    run_with(&dir, &["simple.SchLib", "graphic-mixed.SchLib"], &[]);
    let s = run_with(&dir, &["simple.SchLib"], &["--update"]);
    assert_eq!(s["ok"], true, "{s}");
    assert_eq!(pictures_on_disk(&dir), [SIMPLE]);
    assert_eq!(ledgered_pictures(&dir), [SIMPLE]);
}

#[test]
fn an_update_refuses_a_picture_path_holding_a_file_it_did_not_write() {
    let out = Tmp::new();
    let dir = out.0.join("lib");
    run_with(&dir, &["simple.SchLib"], &[]);
    let taken = dir.join(MIXED);
    std::fs::write(&taken, b"someone else's").unwrap();
    let s = run_with(
        &dir,
        &["simple.SchLib", "graphic-mixed.SchLib"],
        &["--update"],
    );
    assert_eq!(s["ok"], false, "{s}");
    assert!(s["error"].to_string().contains(MIXED), "{s}");
    assert_eq!(std::fs::read(&taken).unwrap(), b"someone else's");
}
