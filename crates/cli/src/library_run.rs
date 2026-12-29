//! The phases of a `library` run: read, convert, write (contract 2.2).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use altium_format::intlib::IntLib;
use altium_format::pcb::PcbLib;
use altium_format::sch::SchLib;
use chrono::{DateTime, Utc};
use signex_altium_convert::libset::{
    LibraryOptions, PreviousPrimitive, PreviousRow, SourceBody, SourceLib, build_library,
};
use signex_altium_convert::paths::under;
use signex_altium_convert::report::{Item, ItemKind, Severity};
use signex_altium_convert::sch::ImageAsset;
use signex_library::primitive::symbol::SymbolFile;
use signex_library::{FootprintFile, LibraryFile, LifecycleState};
use uuid::Uuid;

use crate::contract::{Counts, Exit, LibrarySummary};
use crate::ledger::Ledger;
use crate::library_cmd::{LibraryArgs, Models, Source, check_output, classify};
use crate::output_guard::Guard;
use crate::progress::Progress;
use crate::report_doc::{LibraryReport, SourceFile};

fn stem(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("library")
        .to_string()
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn counts(c: signex_altium_convert::libset::Counts) -> Counts {
    Counts {
        symbols: c.symbols,
        footprints: c.footprints,
        parts: c.parts,
        models: c.models,
    }
}

fn library_item(code: &'static str, source: String, message: String) -> Item {
    Item {
        kind: ItemKind::Library,
        source,
        id: None,
        code,
        severity: Severity::Error,
        message,
        detail: serde_json::Value::Null,
    }
}

/// The regular files of the expected form directly in `dir/sub` (`sub` empty
/// for `dir` itself): no symlinks, plain `<name>.<ext>` names, and for
/// footprints a UUID stem. The folder itself must be a real folder. Nothing
/// from a report or an undo log, and nothing outside `dir`.
fn plain_files(dir: &Path, sub: &str, ext: &str, uuid_stem: bool) -> Vec<PathBuf> {
    let folder = if sub.is_empty() {
        dir.to_path_buf()
    } else {
        dir.join(sub)
    };
    if !std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let mut v: Vec<PathBuf> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file() && !t.is_symlink()))
        .map(|e| e.path())
        .filter(|p| {
            let (Some(name), Some(stem)) = (
                p.file_name().and_then(|n| n.to_str()),
                p.file_stem().and_then(|n| n.to_str()),
            ) else {
                return false;
            };
            p.extension().is_some_and(|e| e == ext)
                && !stem.is_empty()
                && !name.contains(['/', '\\'])
                && (!uuid_stem || Uuid::parse_str(stem).is_ok())
        })
        .collect();
    v.sort();
    v
}

/// The `.snxlib` files directly in `dir`.
fn snxlibs(dir: &Path) -> Vec<PathBuf> {
    plain_files(dir, "", "snxlib", false)
}

/// The library an `--update` run refreshes: its path and id.
fn existing_library(dir: &Path) -> Result<(PathBuf, LibraryFile), String> {
    let libs = snxlibs(dir);
    let [path] = libs.as_slice() else {
        return Err(format!(
            "--update: {} holds {} .snxlib files; expected exactly one",
            dir.display(),
            libs.len()
        ));
    };
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("--update: reading {}: {e}", path.display()))?;
    let file = LibraryFile::parse(&text)
        .map_err(|e| format!("--update: {} is not a library: {e}", path.display()))?;
    Ok((path.clone(), file))
}

fn state_of(cell: &str) -> Option<LifecycleState> {
    Some(match cell {
        "Draft" => LifecycleState::Draft,
        "InReview" => LifecycleState::InReview,
        "Released" => LifecycleState::Released,
        "Deprecated" => LifecycleState::Deprecated,
        "Obsolete" => LifecycleState::Obsolete,
        _ => return None,
    })
}

fn hash_of(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// What the library on disk says about each part. A row this converter
/// cannot read back fails the run: an update must not guess a part's state.
pub fn previous_rows(lib: &LibraryFile) -> Result<HashMap<Uuid, PreviousRow>, String> {
    let mut out = HashMap::new();
    for t in lib.tables.values() {
        for row in &t.rows {
            let cell = |c: &str| t.cell(row, c).unwrap_or_default();
            let bad = |what: &str| {
                format!(
                    "--update: part {:?} has an unreadable {what}; fix or remove it first",
                    cell("internal_pn")
                )
            };
            let time = |c: &str| {
                DateTime::parse_from_rfc3339(cell(c))
                    .map(|d| d.with_timezone(&Utc))
                    .map_err(|_| bad(c))
            };
            let id = Uuid::parse_str(cell("row_id")).map_err(|_| bad("row_id"))?;
            out.insert(
                id,
                PreviousRow {
                    state: state_of(cell("state")).ok_or_else(|| bad("state"))?,
                    released: cell("released") == "true",
                    created: time("created")?,
                    updated: time("updated")?,
                    version: cell("version").to_string(),
                    content_hash: hash_of(cell("content_hash"))
                        .ok_or_else(|| bad("content_hash"))?,
                    symbol_version: cell("symbol_version").to_string(),
                    footprint_version: cell("footprint_version").to_string(),
                },
            );
        }
    }
    Ok(out)
}

type Primitives = HashMap<Uuid, PreviousPrimitive>;

/// The symbols and footprints on disk, by id. An envelope that does not
/// read fails the run.
fn previous_primitives(dir: &Path) -> Result<(Primitives, Primitives), String> {
    let mut syms = HashMap::new();
    let mut fps = HashMap::new();
    for p in plain_files(dir, "symbols", "snxsym", false) {
        let text =
            std::fs::read_to_string(&p).map_err(|e| format!("--update: {}: {e}", p.display()))?;
        let f = SymbolFile::from_toml_str(&text)
            .map_err(|e| format!("--update: {} does not read: {e}", p.display()))?;
        for s in &f.symbols {
            syms.insert(
                s.uuid,
                PreviousPrimitive::of_symbol(s)
                    .map_err(|e| format!("--update: {}: {e}", p.display()))?,
            );
        }
    }
    for p in plain_files(dir, "footprints", "snxfpt", true) {
        let text =
            std::fs::read_to_string(&p).map_err(|e| format!("--update: {}: {e}", p.display()))?;
        let f = FootprintFile::from_toml_str(&text)
            .map_err(|e| format!("--update: {} does not read: {e}", p.display()))?;
        for s in &f.footprints {
            fps.insert(
                s.uuid,
                PreviousPrimitive::of_footprint(s)
                    .map_err(|e| format!("--update: {}: {e}", p.display()))?,
            );
        }
    }
    Ok((syms, fps))
}

/// The envelope files on disk by relative path, so an unchanged one keeps
/// its text (and times).
fn previous_files(dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (sub, ext, uuid) in [("symbols", "snxsym", false), ("footprints", "snxfpt", true)] {
        for p in plain_files(dir, sub, ext, uuid) {
            if let (Some(name), Ok(text)) = (p.file_name(), std::fs::read_to_string(&p)) {
                out.insert(format!("{sub}/{}", name.to_string_lossy()), text);
            }
        }
    }
    out
}

/// What a run produced: the summary, and the report when one was written.
pub fn run(args: &LibraryArgs, progress: &Progress) -> LibrarySummary {
    if let Err(e) = args.validate() {
        return LibrarySummary::failed(e);
    }
    let mut kinds = Vec::new();
    for p in &args.inputs {
        match classify(p) {
            Ok(k) => kinds.push(k),
            Err(e) => return LibrarySummary::failed(e),
        }
    }
    if let Err(e) = check_output(args) {
        return LibrarySummary::failed(e);
    }

    let mut doc = LibraryReport::new(now());
    doc.library_id = args.library_id.clone();
    // The previous run's record of what it wrote. It stays in the report of a
    // run that fails or writes nothing, so a retry still knows what is ours.
    if args.update
        && let Ok(canon) = signex_altium_convert::paths::canonical(&args.output)
    {
        doc.ledger = Ledger::read(&canon);
    }

    // Read.
    progress.phase("read", Some(args.inputs.len()));
    // One inflate budget for the whole run (`altium_format::limits`).
    let mut budget = altium_format::limits::Budget::default();
    let mut sources: Vec<SourceLib> = Vec::new();
    let mut unreadable = 0;
    let mut db_identity: Option<String> = None;
    for (i, (path, kind)) in args.inputs.iter().zip(&kinds).enumerate() {
        let name = stem(path);
        progress.progress(i, Some(args.inputs.len()), Some(&name));
        let abs = signex_altium_convert::paths::canonical(path).unwrap_or_else(|_| path.clone());
        if *kind == Source::DbLib {
            match crate::library_db::read_database(
                args,
                &abs,
                &mut budget,
                &mut doc.report,
                progress,
            ) {
                Ok(db) => {
                    sources.extend(db.sources);
                    doc.sources.extend(db.files);
                    doc.mapping = Some(db.mapping.to_toml());
                    db_identity = abs.file_name().map(|n| n.to_string_lossy().into_owned());
                }
                Err(e) => {
                    unreadable += 1;
                    doc.report
                        .push(library_item("library.input_unreadable", name, e));
                }
            }
            continue;
        }
        let read = SourceFile::hash(&abs).and_then(|src| {
            let bodies = match kind {
                Source::SchLib => vec![(name.clone(), SourceBody::Sch(SchLib::open(&abs)?), false)],
                Source::PcbLib => vec![(
                    name.clone(),
                    SourceBody::Pcb(PcbLib::open_with(&abs, &mut budget)?),
                    false,
                )],
                Source::DbLib => unreachable!("handled above"),
                Source::IntLib => {
                    let int = IntLib::open_with(&abs, &mut budget)?;
                    for m in int.cross_ref_mismatches() {
                        doc.report.push(Item {
                            kind: ItemKind::Library,
                            source: name.clone(),
                            id: None,
                            code: "library.crossref_mismatch",
                            severity: Severity::Info,
                            message: m,
                            detail: serde_json::Value::Null,
                        });
                    }
                    // Integrated libraries are published: their parts are released.
                    // Several embedded libraries of one kind are told apart by
                    // their stream, so repeated component names keep distinct ids.
                    let key = |n: usize, stream: &str| -> String {
                        if n > 1 {
                            let s = stream.rsplit('/').next().unwrap_or(stream);
                            let s = s.rsplit_once('.').map_or(s, |x| x.0);
                            format!("{name}/{s}")
                        } else {
                            name.clone()
                        }
                    };
                    let (ns, np) = (int.schlibs.len(), int.pcblibs.len());
                    let mut out = Vec::new();
                    for e in int.schlibs {
                        out.push((key(ns, &e.stream), SourceBody::Sch(e.lib), true));
                    }
                    for e in int.pcblibs {
                        out.push((key(np, &e.stream), SourceBody::Pcb(e.lib), true));
                    }
                    out
                }
            };
            Ok((src, bodies))
        });
        match read {
            Ok((src, bodies)) => {
                for (source_name, body, released) in bodies {
                    sources.push(SourceLib {
                        released,
                        path: abs.to_string_lossy().into_owned(),
                        name: source_name,
                        body,
                    });
                }
                doc.sources.push(src);
            }
            Err(e) => {
                unreadable += 1;
                doc.report.push(library_item(
                    "library.input_unreadable",
                    name,
                    format!("{}: {e:#}", path.display()),
                ));
            }
        }
    }
    progress.progress(args.inputs.len(), Some(args.inputs.len()), None);
    if unreadable > 0 {
        let msg = format!("{unreadable} input(s) could not be read");
        return write_report(args, &doc, Some(msg), Vec::new());
    }

    // `--update`: the library on disk must be the one this source makes.
    let mut options = LibraryOptions::fresh(match &args.name {
        Some(n) => n.clone(),
        None => args.inputs.first().map(|p| stem(p)).unwrap_or_default(),
    });
    options.library_id = args
        .library_id
        .as_deref()
        .and_then(|s| Uuid::parse_str(s).ok())
        // A database library's identity is its own file name, not the many
        // libraries its rows name.
        .or_else(|| {
            db_identity
                .as_ref()
                .map(|n| signex_altium_convert::libset::library_id(std::slice::from_ref(n)))
        });
    options.now = Utc::now();
    options.include_models = args.models == Models::Include;
    options.models_dir = args.models_dir.clone();
    options.external_budget = std::cell::RefCell::new(budget.clone());
    options.models_dir = args.models_dir.clone();
    options.external_budget = std::cell::RefCell::new(budget.clone());
    let mut existing = None;
    let mut usable: Option<Ledger> = None;
    if args.update {
        let canon = signex_altium_convert::paths::canonical(&args.output)
            .unwrap_or_else(|_| args.output.clone());
        match existing_library(&canon) {
            Ok((path, lib)) => {
                let prev = previous_rows(&lib)
                    .and_then(|rows| previous_primitives(&canon).map(|(s, f)| (rows, s, f)));
                match prev {
                    Ok((rows, syms, fps)) => {
                        options.previous = rows;
                        options.previous_symbols = syms;
                        options.previous_footprints = fps;
                        options.previous_files = previous_files(&canon);
                    }
                    Err(e) => return write_report(args, &doc, Some(e), Vec::new()),
                }
                usable = doc
                    .ledger
                    .clone()
                    .filter(|l| l.library_id == Some(lib.manifest.library_id));
                // Only files this converter wrote keep their text; a user's
                // envelope is never reused.
                options
                    .previous_files
                    .retain(|k, _| usable.as_ref().is_some_and(|l| l.files.contains_key(k)));
                existing = Some((path, lib.manifest.library_id));
            }
            Err(e) => return write_report(args, &doc, Some(e), Vec::new()),
        }
    }

    // Convert.
    let total = sources
        .iter()
        .map(|s| match &s.body {
            SourceBody::Sch(l) => l.components.len(),
            SourceBody::Database(d) => d.rows.len(),
            SourceBody::Pcb(l) => l.footprints.len(),
        })
        .sum();
    progress.phase("convert", Some(total));
    let built = build_library(
        &sources,
        &options,
        &mut doc.report,
        &mut |done, total, item| {
            progress.progress(done, Some(total), Some(item));
        },
    );
    let built = match built {
        Ok(b) => b,
        Err(e) => return write_report(args, &doc, Some(format!("{e}")), Vec::new()),
    };
    doc.library_id = Some(built.library_id.to_string());
    doc.source = counts(built.source);
    doc.written = counts(built.written);
    if !doc.is_complete() {
        let msg = format!(
            "internal error: the report does not account for every source item ({:?} unaccounted)",
            doc.unaccounted()
        );
        return write_report(args, &doc, Some(msg), Vec::new());
    }
    if let Some((_, id)) = existing.as_ref().filter(|(_, id)| *id != built.library_id) {
        let msg = format!(
            "--update: the library in {} has id {id}, this source gives {}; pass --library-id to keep the old one",
            args.output.display(),
            built.library_id
        );
        return write_report(args, &doc, Some(msg), Vec::new());
    }

    // An update merges into the library on disk, keeping its file name and
    // whatever a user added; only rows this converter wrote earlier go.
    let mut files = built.files.clone();
    let mut kept_refs = std::collections::BTreeMap::new();
    if let Some((old_path, _)) = &existing {
        let merged = std::fs::read_to_string(old_path)
            .map_err(|e| format!("--update: {}: {e}", old_path.display()))
            .and_then(|old| {
                let at = files
                    .iter()
                    .position(|(p, _)| p.ends_with(".snxlib"))
                    .ok_or("no library file")?;
                let before = usable.as_ref().map(|l| l.rows.clone()).unwrap_or_default();
                let m =
                    crate::update_merge::merge(&old, &files[at].1, &before, args.name.as_deref())?;
                Ok((at, m))
            });
        match merged {
            Ok((at, m)) => {
                files[at].0 = old_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| files[at].0.clone());
                files[at].1 = m.text;
                kept_refs = m.kept_refs;
            }
            Err(e) => return write_report(args, &doc, Some(format!("--update: {e}")), Vec::new()),
        }
        let canon = signex_altium_convert::paths::canonical(&args.output)
            .unwrap_or_else(|_| args.output.clone());
        if let Err(e) = avoid_user_files(&mut files, &canon, usable.as_ref()) {
            return write_report(args, &doc, Some(format!("--update: {e}")), Vec::new());
        }
        if let Err(e) = avoid_user_pictures(&built.pictures, &canon, usable.as_ref()) {
            return write_report(args, &doc, Some(format!("--update: {e}")), Vec::new());
        }
    }

    // Write.
    if args.dry_run {
        // A preview writes nothing but the report.
        return write_report(args, &doc, None, Vec::new());
    }
    let pictures = &built.pictures;
    progress.phase("write", Some(files.len() + pictures.len()));
    let dir = match std::fs::create_dir_all(&args.output)
        .and_then(|()| signex_altium_convert::paths::canonical(&args.output))
    {
        Ok(d) => d,
        Err(e) => {
            let msg = format!("creating {}: {e}", args.output.display());
            return write_report(args, &doc, Some(msg), Vec::new());
        }
    };
    let mut guard = Guard::new(&dir);
    let mut written = Vec::new();
    let mut ledger_files: std::collections::BTreeMap<String, String> = files
        .iter()
        .map(|(p, t)| (p.clone(), crate::ledger::sha256_hex(t.as_bytes())))
        .chain((pictures.iter()).map(|a| (a.path.clone(), crate::ledger::sha256_hex(&a.bytes))))
        .collect();
    // Every path this run writes, for telling a stale file from a written one.
    let written_rels: Vec<String> = (files.iter().map(|(p, _)| p.clone()))
        .chain(pictures.iter().map(|a| a.path.clone()))
        .collect();
    // Stale: only what the (valid) record says this converter wrote, the
    // source no longer has, and that is still byte for byte what it wrote;
    // only plain regular files; nothing a user's row still uses.
    let mut stale: Vec<PathBuf> = Vec::new();
    // Files of footprints refused this run: they did not leave the source,
    // so a kept copy from an earlier run is said at error severity.
    let refused: std::collections::HashSet<String> = built
        .refused_footprint_ids
        .iter()
        .map(|id| format!("footprints/{id}.snxfpt"))
        .collect();
    for (rel, hash) in usable.iter().flat_map(|l| l.files.iter()) {
        if ledger_files.contains_key(rel) || !crate::ledger::expected_path(rel) {
            continue;
        }
        let path = under(&dir, rel);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || names_a_written_file(&path, rel, &written_rels, &dir) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if crate::ledger::sha256_hex(&bytes) != *hash {
            doc.report.push(kept_item(
                rel,
                &refused,
                "library.kept_edited",
                "was edited since it was written",
            ));
            ledger_files.insert(rel.clone(), hash.clone());
            continue;
        }
        if let Some(pn) = referenced_by_kept_row(rel, &bytes, &kept_refs) {
            doc.report.push(kept_item(
                rel,
                &refused,
                "library.kept_referenced",
                &format!("the part {pn:?} you added still uses it"),
            ));
            ledger_files.insert(rel.clone(), hash.clone());
            continue;
        }
        stale.push(path);
    }
    // A picture a symbol file still names stays: one this run writes, or
    // one on disk that is not going (a kept or a user's own).
    keep_named_pictures(&mut stale, &mut ledger_files, &files, &dir);
    let res = write_files(
        &mut guard,
        &dir,
        &files,
        pictures,
        &stale,
        progress,
        &mut written,
    );
    match res {
        Ok(()) => {
            doc.ledger = Some(Ledger {
                library_id: Some(built.library_id),
                rows: built.row_ids.iter().copied().collect(),
                symbols: built.symbol_ids.iter().copied().collect(),
                footprints: built.footprint_ids.iter().copied().collect(),
                files: ledger_files,
            });
            let summary = write_report(args, &doc, None, written);
            if summary.error.is_none() {
                guard.commit();
                summary
            } else {
                let mut msg = summary.error.unwrap_or_default();
                for left in guard.rollback(&dir) {
                    msg.push_str("; ");
                    msg.push_str(&left);
                }
                LibrarySummary {
                    error: Some(msg),
                    ..summary
                }
            }
        }
        Err(e) => {
            let mut msg = format!("{e:#}");
            for left in guard.rollback(&dir) {
                msg.push_str("; ");
                msg.push_str(&left);
            }
            write_report(args, &doc, Some(msg), Vec::new())
        }
    }
}

/// The first `file_uuid` of an envelope text.
fn file_uuid_of(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("file_uuid = \""))
        .and_then(|r| r.strip_suffix('"'))
        .map(str::to_string)
}

/// A target that already holds a file this converter did not write, with
/// other content, is not overwritten: a symbol envelope takes its uuid name
/// instead; any other target (or a taken uuid name) is refused, before
/// anything is written.
fn avoid_user_files(
    files: &mut [(String, String)],
    dir: &Path,
    ledger: Option<&Ledger>,
) -> Result<(), String> {
    let owned = |rel: &str| ledger.is_some_and(|l| l.files.contains_key(rel));
    let clashes = |rel: &str, text: &str| -> bool {
        let p = under(dir, rel);
        std::fs::symlink_metadata(&p).is_ok()
            && !owned(rel)
            && std::fs::read_to_string(&p).map_or(true, |old| old != text)
    };
    for (rel, text) in files.iter_mut() {
        if rel.ends_with(".snxlib") || !clashes(rel, text) {
            continue;
        }
        let alt = rel
            .starts_with("symbols/")
            .then(|| file_uuid_of(text))
            .flatten()
            .map(|u| format!("symbols/{u}.snxsym"));
        match alt {
            Some(alt) if !clashes(&alt, text) => *rel = alt,
            _ => {
                return Err(format!(
                    "{rel} exists and was not written by this converter; move it or rename it first"
                ));
            }
        }
    }
    Ok(())
}

/// The report item for a file an earlier run wrote that this run keeps
/// (`why`: what keeps it). Info `code` for a file that left the source; an
/// error when it is the file of a footprint refused this run, which did not
/// leave the source: the kept copy may be wrong.
fn kept_item(
    rel: &str,
    refused: &std::collections::HashSet<String>,
    code: &'static str,
    why: &str,
) -> Item {
    let (code, severity, message) = if refused.contains(rel) {
        (
            "library.kept_refused",
            Severity::Error,
            format!(
                "{rel} was not written this run (see its footprint.not_written item), but an earlier run wrote it and it is kept ({why}); the kept file may be wrong"
            ),
        )
    } else {
        (
            code,
            Severity::Info,
            format!("{rel} left the source but {why}; kept"),
        )
    };
    Item {
        kind: ItemKind::Library,
        source: rel.to_string(),
        id: None,
        code,
        severity,
        message,
        detail: if severity == Severity::Error {
            serde_json::json!({ "file": rel, "kept": why })
        } else {
            serde_json::Value::Null
        },
    }
}

/// A stale entry that is the same file as one being written: same name in
/// another case (case-insensitive filesystems), or the same inode.
fn names_a_written_file(path: &Path, rel: &str, files: &[String], dir: &Path) -> bool {
    let folded = rel.to_lowercase();
    if files.iter().any(|p| p.to_lowercase() == folded) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(m) = std::fs::metadata(path) {
            return files.iter().any(|p| {
                std::fs::metadata(under(dir, p))
                    .is_ok_and(|w| w.dev() == m.dev() && w.ino() == m.ino())
            });
        }
    }
    let _ = (path, dir);
    false
}

/// A symbol picture this run writes (#141) where a file this converter did
/// not write already holds other bytes: refused, before anything is
/// written. A picture is named by its content, so the same bytes are fine.
fn avoid_user_pictures(
    pictures: &[ImageAsset],
    dir: &Path,
    ledger: Option<&Ledger>,
) -> Result<(), String> {
    let owned = |rel: &str| ledger.is_some_and(|l| l.files.contains_key(rel));
    for a in pictures {
        let p = under(dir, &a.path);
        if std::fs::symlink_metadata(&p).is_ok()
            && !owned(&a.path)
            && !std::fs::read(&p).is_ok_and(|old| old == a.bytes)
        {
            return Err(format!(
                "{} exists and was not written by this converter; move it or rename it first",
                a.path
            ));
        }
    }
    Ok(())
}

/// Keep a stale symbol picture that a symbol file still names: one this run
/// writes, or one on disk that stays (kept, or a user's own). It stays in
/// the record, so a later run can still remove it.
fn keep_named_pictures(
    stale: &mut Vec<PathBuf>,
    ledger_files: &mut std::collections::BTreeMap<String, String>,
    files: &[(String, String)],
    dir: &Path,
) {
    let picture_dir = under(dir, signex_types::image_asset::IMAGE_ASSET_DIR);
    let is_picture = |p: &PathBuf| p.parent() == Some(picture_dir.as_path());
    if !stale.iter().any(is_picture) {
        return;
    }
    let going: std::collections::HashSet<PathBuf> = stale.iter().cloned().collect();
    let mut texts: Vec<String> = files.iter().map(|(_, t)| t.clone()).collect();
    for p in plain_files(dir, "symbols", "snxsym", false) {
        if !going.contains(&p)
            && let Ok(t) = std::fs::read_to_string(&p)
        {
            texts.push(t);
        }
    }
    stale.retain(|p| {
        if !is_picture(p) {
            return true;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            return true;
        };
        let rel = format!("{}/{name}", signex_types::image_asset::IMAGE_ASSET_DIR);
        if !texts.iter().any(|t| t.contains(&rel)) {
            return true;
        }
        if let Ok(bytes) = std::fs::read(p) {
            ledger_files.insert(rel, crate::ledger::sha256_hex(&bytes));
        }
        false
    });
}

/// The part number of a row a user added that still uses a primitive in this
/// ledgered file, if any.
fn referenced_by_kept_row(
    rel: &str,
    bytes: &[u8],
    refs: &std::collections::BTreeMap<Uuid, String>,
) -> Option<String> {
    if refs.is_empty() {
        return None;
    }
    if let Some(stem) = rel
        .strip_prefix("footprints/")
        .and_then(|r| r.strip_suffix(".snxfpt"))
    {
        return refs.get(&Uuid::parse_str(stem).ok()?).cloned();
    }
    if rel.starts_with("symbols/") {
        let f = SymbolFile::from_toml_str(std::str::from_utf8(bytes).ok()?).ok()?;
        return f.symbols.iter().find_map(|s| refs.get(&s.uuid).cloned());
    }
    None
}

/// Write the new files, then delete the stale ones.
fn write_files(
    guard: &mut Guard,
    dir: &Path,
    files: &[(String, String)],
    pictures: &[ImageAsset],
    stale: &[PathBuf],
    progress: &Progress,
    written: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    let all = (files.iter().map(|(rel, text)| (rel, text.as_bytes())))
        .chain(pictures.iter().map(|a| (&a.path, a.bytes.as_slice())));
    let total = files.len() + pictures.len();
    for (i, (rel, bytes)) in all.enumerate() {
        progress.progress(i, Some(total), Some(rel));
        let path = under(dir, rel);
        guard.write(&path, bytes)?;
        written.push(path);
    }
    progress.progress(total, Some(total), None);
    for p in stale {
        guard.remove(p)?;
    }
    Ok(())
}

/// Write the report into `--output`. With `error` the summary is a failed
/// one that still names the report; without, it carries the written files.
fn write_report(
    args: &LibraryArgs,
    doc: &LibraryReport,
    error: Option<String>,
    files: Vec<PathBuf>,
) -> LibrarySummary {
    let dir = &args.output;
    if let Err(e) = std::fs::create_dir_all(dir) {
        return LibrarySummary::failed(format!("creating {}: {e}", dir.display()));
    }
    let dir = signex_altium_convert::paths::canonical(dir).unwrap_or_else(|_| dir.clone());
    let (json, _md) = match doc.write(&dir) {
        Ok(p) => p,
        Err(e) => return LibrarySummary::failed(format!("{e:#}")),
    };
    let exit = if error.is_some() {
        Exit::Failed
    } else {
        Exit::of_report(&doc.report)
    };
    LibrarySummary {
        exit: Some(exit),
        error,
        library: Some(dir),
        report: Some(json),
        files,
        counts: Some(doc.written),
        skipped: doc.skipped(),
        warnings: doc
            .report
            .warnings()
            .into_iter()
            .map(|(m, n)| (m.to_string(), n))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_file_of_a_footprint_refused_this_run_is_an_error() {
        let refused: std::collections::HashSet<String> =
            ["footprints/a.snxfpt".to_string()].into_iter().collect();
        let used = kept_item(
            "footprints/a.snxfpt",
            &refused,
            "library.kept_referenced",
            "the part \"P\" you added still uses it",
        );
        assert_eq!(used.code, "library.kept_refused");
        assert_eq!(used.severity, Severity::Error);
        assert!(
            used.message.contains("not written this run"),
            "{}",
            used.message
        );
        let edited = kept_item(
            "footprints/a.snxfpt",
            &refused,
            "library.kept_edited",
            "was edited since it was written",
        );
        assert_eq!(edited.code, "library.kept_refused");
        // A file that left the source keeps its info item and wording.
        let gone = kept_item(
            "footprints/b.snxfpt",
            &refused,
            "library.kept_edited",
            "was edited since it was written",
        );
        assert_eq!(gone.code, "library.kept_edited");
        assert_eq!(gone.severity, Severity::Info);
        assert_eq!(
            gone.message,
            "footprints/b.snxfpt left the source but was edited since it was written; kept"
        );
    }
}
