//! The `.Harness` files of a project: the ones it lists, and the one beside
//! each sheet.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use altium_format::error::Error;
use altium_format::harness_file::HarnessFile;
use altium_format::prj::Project;
use signex_altium_convert::Report;

/// Each file with its name. One that cannot be read is reported and left out:
/// the connectors on the sheets still give its types.
pub fn read<'a>(
    prj: &Project,
    project_dir: &Path,
    sheets: impl IntoIterator<Item = &'a Path>,
    report: &mut Report,
) -> Vec<(String, HarnessFile)> {
    let listed = prj.documents_with_ext(project_dir, "Harness");
    let beside = sheets
        .into_iter()
        .map(|s| s.with_extension("Harness"))
        .filter(|p| p.is_file());
    let paths: Vec<PathBuf> = listed.into_iter().chain(beside).collect();
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for path in paths {
        if !seen.insert(path.to_string_lossy().to_lowercase()) {
            continue;
        }
        let name = crate::file_name(&path);
        match HarnessFile::open(&path) {
            Ok(f) => files.push((name, f)),
            Err(e) => {
                let why = match &e {
                    Error::Malformed(why) => format!(": {why}"),
                    _ => String::new(),
                };
                report.warn_detail(
                    "project.harness_file_unreadable",
                    format!("{name}: harness definitions not read{why}"),
                    serde_json::json!({ "file": name, "error": e.to_string() }),
                );
            }
        }
    }
    files
}
