//! `signex-altium-import` -- one-way converter from Altium Designer files
//! to Signex native files.
//!
//! ```text
//! signex-altium-import Board.PrjPcb            # whole project -> .snxprj + siblings
//! signex-altium-import Sheet.SchDoc -o out/    # one sheet
//! signex-altium-import Board.PcbDoc --json     # machine-readable summary on stdout
//! ```
//!
//! Signex's File > Import > Altium Project runs this binary and reads the
//! `--json` summary; `docs/APP_INTEGRATION.md` is that contract.

mod contract;
mod harness_files;
mod ledger;
mod library_cmd;
mod library_db;
mod library_run;
mod output_guard;
mod progress;
mod report_doc;
mod update_merge;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use altium_format::pcb::{PcbDoc, PcbLib};
use altium_format::prj::Project;
use altium_format::sch::{SchDoc, SchLib};
use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use signex_altium_convert::Report;
use signex_altium_convert::board_fonts::{FontAsset, ProjectFonts};
use signex_altium_convert::check::{EndCheck, track_ends};
use signex_altium_convert::harness;
use signex_altium_convert::part_links::{PartIndex, SheetSource, link_parts};
use signex_altium_convert::sch::{
    ImageAsset, ImageNames, PortScope, SchOptions, base_name, part_values, snx_sheet_name,
};
use signex_types::format::{SnxPcb, SnxSchematic};
use signex_types::project::{
    DrcRuleSet, ProjectData, ProjectRules, SchematicDesignSettings, SheetEntry,
};

#[derive(Parser, Debug)]
#[command(
    name = "signex-altium-import",
    version,
    about = "Convert Altium Designer files (.PrjPcb / .SchDoc / .PcbDoc / .SchLib / .PcbLib) to Signex native files",
    after_help = "Library converter commands (see docs/APP_INTEGRATION.md):\n  describe --json                         describe this converter\n  library <input>... --output <dir> ...   convert libraries into one Signex library"
)]
struct Cli {
    /// A .PrjPcb, .SchDoc, .PcbDoc, .SchLib or .PcbLib file.
    input: PathBuf,

    /// Output directory. Defaults to the input file's directory.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Replace output files that already exist.
    #[arg(long)]
    force: bool,

    /// How Altium ports become Signex labels.
    #[arg(long, value_enum, default_value_t = Ports::Auto)]
    ports: Ports,

    /// Print a JSON summary on stdout instead of human-readable progress.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Ports {
    /// Hierarchical when the design has sheet symbols, global otherwise.
    Auto,
    Hierarchical,
    Global,
}

/// What a run produced; also the `--json` contract with the app.
#[derive(Default)]
struct Summary {
    project: Option<PathBuf>,
    files: Vec<PathBuf>,
    /// The files of `files` that were already there with the same bytes.
    kept: Vec<PathBuf>,
    report: Report,
    /// The track-end self-check of a single converted board.
    track_ends: Option<EndCheck>,
}

fn main() {
    // `describe` and `library` are the library converter contract
    // (docs/APP_INTEGRATION.md); anything else is the single-file importer.
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // An existing file or folder of that name is an input, not a command.
    let is_path = args.get(1).is_some_and(|a| Path::new(a).exists());
    match args.get(1).and_then(|a| a.to_str()).filter(|_| !is_path) {
        Some("describe") => std::process::exit(contract::describe_main(&args[2..])),
        Some("library") => std::process::exit(library_cmd::main(&args[2..])),
        _ => {}
    }
    let cli = Cli::parse();
    match run(&cli) {
        Ok(summary) if cli.json => println!("{}", summary_json(&summary, None)),
        Ok(summary) => print_summary(&summary),
        Err(e) => {
            if cli.json {
                println!(
                    "{}",
                    summary_json(&Summary::default(), Some(&format!("{e:#}")))
                );
            } else {
                eprintln!("error: {e:#}");
            }
            std::process::exit(1);
        }
    }
}

fn run(cli: &Cli) -> Result<Summary> {
    let input = signex_altium_convert::paths::canonical(&cli.input)
        .with_context(|| format!("input not found: {}", cli.input.display()))?;
    let dir = match &cli.output {
        Some(o) => {
            std::fs::create_dir_all(o)
                .with_context(|| format!("creating output directory {}", o.display()))?;
            signex_altium_convert::paths::canonical(o)?
        }
        None => input.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    let mut out = Output {
        dir,
        force: cli.force,
        written: Vec::new(),
        kept: Vec::new(),
    };
    let mut summary = Summary::default();
    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "prjpcb" => {
            summary.project = Some(convert_project(
                &input,
                cli.ports,
                &mut out,
                &mut summary.report,
            )?);
        }
        "schdoc" => {
            let doc = SchDoc::open(&input)?;
            let opts = SchOptions {
                port_scope: port_scope(cli.ports, !doc.sheet_symbols.is_empty()),
                sheet_name: stem(&input),
                // Opened alone: keyed by its file name (ids, CONVERSION.md).
                document: file_name(&input),
                ..Default::default()
            };
            let name = snx_sheet_name(&file_name(&input));
            out.check_free(std::slice::from_ref(&name))?;
            let (sheet, assets) = signex_altium_convert::sch::convert_with_images(
                &doc,
                &opts,
                &mut ImageNames::default(),
                &mut summary.report,
            );
            out.check_assets(&assets)?;
            let text = SnxSchematic::new(sheet).write_string()?;
            let before = out.written.len();
            out.write_assets(&assets)?;
            out.write(&name, &text)?;
            // The sheet stays the first file listed: the app opens it.
            out.written[before..].rotate_right(1);
        }
        "pcbdoc" => {
            let doc = PcbDoc::open(&input)?;
            let name = format!("{}.snxpcb", stem(&input));
            out.check_free(std::slice::from_ref(&name))?;
            let board = signex_altium_convert::pcb::convert_document(
                &doc,
                &file_name(&input),
                &mut summary.report,
            )?;
            signex_altium_convert::pcb::report_outline_rule_without_project(
                &doc,
                &mut summary.report,
            );
            signex_altium_convert::pcb::report_clearance_rules_without_project(
                &doc,
                &mut summary.report,
            );
            signex_altium_convert::board_fonts::report_without_project(
                &doc,
                &file_name(&input),
                &mut summary.report,
            );
            summary.track_ends = Some(track_ends(&board));
            out.write(&name, &SnxPcb::new(board).write_string()?)?;
        }
        "schlib" => {
            let lib = SchLib::open(&input)?;
            let name = format!("{}.snxsym", stem(&input));
            out.check_free(std::slice::from_ref(&name))?;
            write_symbols(&lib, &stem(&input), &name, &mut out, &mut summary.report)?;
        }
        "pcblib" => {
            let lib = PcbLib::open(&input)?;
            let name = format!("{}.snxfpt", stem(&input));
            out.check_free(std::slice::from_ref(&name))?;
            write_footprints(&lib, &stem(&input), &name, &mut out, &mut summary.report)?;
        }
        "" => bail!("input has no extension; expected {SUPPORTED}"),
        other => bail!("unsupported input .{other}; expected {SUPPORTED}"),
    }
    summary.files = out.written;
    summary.kept = out.kept;
    Ok(summary)
}

const SUPPORTED: &str = ".PrjPcb, .SchDoc, .PcbDoc, .SchLib or .PcbLib";

fn write_symbols(
    lib: &SchLib,
    display: &str,
    name: &str,
    out: &mut Output,
    report: &mut Report,
) -> Result<()> {
    // The symbols' pictures go under the library's folder, by content (#108).
    let (file, assets) =
        signex_altium_convert::library::symbol_file_with_images(lib, display, report);
    let text = file.to_toml_string()?;
    out.check_assets(&assets)?;
    let before = out.written.len();
    out.write_assets(&assets)?;
    out.write(name, &text)?;
    // The library stays listed before its pictures, as a sheet does.
    out.written[before..].rotate_right(1);
    Ok(())
}

fn write_footprints(
    lib: &PcbLib,
    display: &str,
    name: &str,
    out: &mut Output,
    report: &mut Report,
) -> Result<()> {
    // Every footprint refused: no file (the report names each and why).
    let Some(file) = signex_altium_convert::library::footprint_file(lib, display, report) else {
        return Ok(());
    };
    out.write(name, &file.to_toml_string()?)
}

/// `path` is a file holding exactly `bytes` (its size is checked first).
fn same_file(path: &Path, bytes: &[u8]) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
        && std::fs::read(path).is_ok_and(|b| b == bytes)
}

fn port_scope(ports: Ports, has_sheet_symbols: bool) -> PortScope {
    match ports {
        Ports::Hierarchical => PortScope::Hierarchical,
        Ports::Global => PortScope::Global,
        Ports::Auto if has_sheet_symbols => PortScope::Hierarchical,
        Ports::Auto => PortScope::Global,
    }
}

/// A file written under the project root at its own relative path: a
/// sheet's picture or a board's font file.
trait AssetFile {
    fn path(&self) -> &str;
    fn bytes(&self) -> &[u8];
}

impl AssetFile for ImageAsset {
    fn path(&self) -> &str {
        &self.path
    }
    fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl AssetFile for FontAsset {
    fn path(&self) -> &str {
        &self.path
    }
    fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Writes outputs, refusing to replace existing files unless `--force`.
struct Output {
    dir: PathBuf,
    force: bool,
    written: Vec<PathBuf>,
    /// Image files already there with the same bytes, left as they are
    /// (also in `written`).
    kept: Vec<PathBuf>,
}

impl Output {
    /// Fail before anything is written if any target already exists.
    fn check_free(&self, names: &[String]) -> Result<()> {
        if self.force {
            return Ok(());
        }
        if let Some(p) = names.iter().map(|n| self.dir.join(n)).find(|p| p.exists()) {
            bail!("{} already exists; pass --force to replace it", p.display());
        }
        Ok(())
    }

    /// Fail before anything is written if an image file the sheets refer to
    /// (#92) or a board's font file (#168) is already there with other
    /// bytes, unless `--force`.
    fn check_assets<A: AssetFile>(&self, assets: &[A]) -> Result<()> {
        if assets.is_empty() {
            return Ok(());
        }
        // Never write through a link, `--force` or not.
        for dir in [
            self.dir.join("assets"),
            self.dir.join("assets").join("images"),
            self.dir.join(signex_types::project::PROJECT_FONTS_DIR),
        ] {
            if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
                bail!(
                    "{} is a symbolic link; asset files are not written through it",
                    dir.display()
                );
            }
        }
        if self.force {
            return Ok(());
        }
        for a in assets {
            let path = self.dir.join(a.path());
            if path.exists() && !same_file(&path, a.bytes()) {
                bail!(
                    "{} already exists; pass --force to replace it",
                    path.display()
                );
            }
        }
        Ok(())
    }

    /// Write each image file once; one already there with the same bytes
    /// is kept, and listed as written and as kept.
    fn write_assets<A: AssetFile>(&mut self, assets: &[A]) -> Result<()> {
        for a in assets {
            let path = self.dir.join(a.path());
            if self.written.contains(&path) {
                continue;
            }
            if same_file(&path, a.bytes()) {
                self.kept.push(path.clone());
                self.written.push(path);
                continue;
            }
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            signex_types::atomic_io::atomic_write(&path, a.bytes())
                .with_context(|| format!("writing {}", path.display()))?;
            self.written.push(path);
        }
        Ok(())
    }

    fn write(&mut self, name: &str, text: &str) -> Result<()> {
        let path = self.dir.join(name);
        signex_types::atomic_io::atomic_write(&path, text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
        self.written.push(path);
        Ok(())
    }
}

fn convert_project(
    input: &Path,
    ports: Ports,
    out: &mut Output,
    report: &mut Report,
) -> Result<PathBuf> {
    let project_dir = input.parent().unwrap_or(Path::new("."));
    let prj = Project::open(input)?;

    // Read every document before writing anything.
    let mut sheets = Vec::new();
    for p in prj.documents_with_ext(project_dir, "SchDoc") {
        let doc = SchDoc::open(&p).with_context(|| format!("reading {}", p.display()))?;
        sheets.push((p, doc));
    }
    let mut boards = Vec::new();
    for p in prj.documents_with_ext(project_dir, "PcbDoc") {
        let doc = PcbDoc::open(&p).with_context(|| format!("reading {}", p.display()))?;
        boards.push((p, doc));
    }
    let mut sym_libs = Vec::new();
    for p in prj.documents_with_ext(project_dir, "SchLib") {
        let lib = SchLib::open(&p).with_context(|| format!("reading {}", p.display()))?;
        sym_libs.push((p, lib));
    }
    let mut fp_libs = Vec::new();
    for p in prj.documents_with_ext(project_dir, "PcbLib") {
        let lib = PcbLib::open(&p).with_context(|| format!("reading {}", p.display()))?;
        fp_libs.push((p, lib));
    }
    if sheets.is_empty() && boards.is_empty() && sym_libs.is_empty() && fp_libs.is_empty() {
        bail!("{} lists no documents this importer reads", input.display());
    }

    // Output names, unique even when two documents share a stem.
    let mut used = HashSet::new();
    let mut unique = |base: String, ext: &str| {
        let mut name = format!("{base}.{ext}");
        let mut n = 2;
        while !used.insert(name.to_ascii_lowercase()) {
            name = format!("{base}_{n}.{ext}");
            n += 1;
        }
        name
    };
    let sheet_names: Vec<String> = sheets
        .iter()
        .map(|(p, _)| unique(stem(p), "snxsch"))
        .collect();
    let board_names: Vec<String> = boards
        .iter()
        .map(|(p, _)| unique(stem(p), "snxpcb"))
        .collect();
    let sym_names: Vec<String> = sym_libs
        .iter()
        .map(|(p, _)| unique(stem(p), "snxsym"))
        .collect();
    let fp_names: Vec<String> = fp_libs
        .iter()
        .map(|(p, _)| unique(stem(p), "snxfpt"))
        .collect();
    let project_name = unique(stem(input), "snxprj");
    let mut targets: Vec<String> = sheet_names
        .iter()
        .chain(&board_names)
        .chain(&sym_names)
        .chain(&fp_names)
        .cloned()
        .collect();
    targets.push(project_name.clone());
    out.check_free(&targets)?;

    let scope = port_scope(
        ports,
        sheets.iter().any(|(_, d)| !d.sheet_symbols.is_empty()),
    );
    // Global names two sheets write alike (#65), each sheet by the name it
    // is written under: two sheets with one stem stay two.
    let written = sheet_names.iter().map(|n| n.trim_end_matches(".snxsch"));
    let named = written.zip(sheets.iter().map(|(_, d)| d));
    signex_altium_convert::report_project_joins(named, scope == PortScope::Global, report);
    let mut opts = SchOptions {
        port_scope: scope,
        sheet_files: sheets
            .iter()
            .zip(&sheet_names)
            .map(|((p, _), n)| (file_name(p).to_ascii_lowercase(), n.clone()))
            .collect::<HashMap<_, _>>(),
        project_parameters: prj.parameters.clone(),
        harness_entry_names: harness::entry_names(sheets.iter().map(|(_, d)| d)),
        ..Default::default()
    };
    opts.part_values = Some(part_values(sheets.iter().map(|(_, d)| d), &opts));
    let harness_files = harness_files::read(
        &prj,
        project_dir,
        sheets.iter().map(|(p, _)| p.as_path()),
        report,
    );
    let harness_definitions =
        harness::definitions(&harness_files, sheets.iter().map(|(_, d)| d), report);
    // The root sheet is the one no sheet symbol points at.
    let children: HashSet<String> = sheets
        .iter()
        .flat_map(|(_, d)| &d.sheet_symbols)
        .map(|s| base_name(&s.file_name).to_ascii_lowercase())
        .collect();

    // Convert every sheet and board before writing any of them, so a board
    // that is refused (or a document that will not serialise) writes
    // nothing. An I/O error while writing can still leave the files written
    // before it in the output directory.
    let mut entries = Vec::new();
    let mut root = None;
    let mut texts: Vec<(&String, String)> = Vec::new();
    // One set of asset paths for the project: two pictures never share one.
    let mut assets: Vec<ImageAsset> = Vec::new();
    let mut image_names = ImageNames::default();
    for ((path, doc), name) in sheets.iter().zip(&sheet_names) {
        opts.sheet_name = stem(path);
        opts.document = project_path(project_dir, &prj, path);
        let (sheet, images) =
            signex_altium_convert::sch::convert_with_images(doc, &opts, &mut image_names, report);
        // The same path is the same picture: written once.
        for image in images {
            if !assets.iter().any(|a| a.path == image.path) {
                assets.push(image);
            }
        }
        entries.push(SheetEntry {
            name: stem(path),
            filename: name.clone(),
            symbols_count: sheet.symbols.len(),
            wires_count: sheet.wires.len(),
            labels_count: sheet.labels.len(),
            unknown: Default::default(),
        });
        if root.is_none() && !children.contains(&file_name(path).to_ascii_lowercase()) {
            root = Some(name.clone());
        }
        texts.push((name, SnxSchematic::new(sheet).write_string()?));
    }
    if boards.len() > 1 {
        report.warn(
            "project.several_boards",
            "project has several PCB documents; the first is the project's board",
        );
    }
    // Footprints link to their schematic parts by the same sheet ids (#94).
    let parts = PartIndex::build(
        &(sheets.iter())
            .map(|(path, doc)| SheetSource {
                document: project_path(project_dir, &prj, path),
                file_name: file_name(path),
                doc,
            })
            .collect::<Vec<_>>(),
        prj.new_indexing_of_sheet_symbols,
    );
    let mut data = ProjectData {
        name: stem(input),
        dir: out.dir.to_string_lossy().into_owned(),
        schematic_root: root.or_else(|| sheet_names.first().cloned()),
        pcb_file: board_names.first().cloned(),
        sheets: entries,
        variant_definitions: prj.variants.clone(),
        active_variant: None,
        libraries: Vec::new(),
        enable_git: false,
        unknown: Default::default(),
        document_id: None,
        description: None,
        variant_settings: Default::default(),
        // The first board's net classes and its scoped clearance rules
        // (#155) join the outline clearance (#123) as the project's.
        net_classes: boards.first().map_or_else(Vec::new, |(_, doc)| {
            signex_altium_convert::pcb::project_net_classes(doc, report)
        }),
        // The checks the board's rules turn off (#157) go with them.
        rules: boards.first().and_then(|(_, doc)| {
            let dsl = signex_altium_convert::pcb::project_rule_text(doc, report);
            let severity = signex_altium_convert::pcb::project_drc_severity(doc);
            (dsl.is_some() || !severity.is_empty()).then(|| ProjectRules {
                drc: DrcRuleSet {
                    dsl,
                    severity,
                    ..Default::default()
                },
                ..Default::default()
            })
        }),
        annotation: None,
        parameters: Default::default(),
        schematic_defaults: Default::default(),
        project_defaults: Default::default(),
        agent_journal: Default::default(),
        // The board's pair routing rules as pair classes (#157), which the
        // schematic's pair directives name.
        schematic_design: SchematicDesignSettings {
            harness_definitions,
            diff_pair_classes: boards.first().map_or_else(Vec::new, |(_, doc)| {
                signex_altium_convert::pcb::project_diff_pair_classes(doc)
            }),
            ..Default::default()
        },
        fab_outputs: None,
        requirements: Vec::new(),
        bom_alternates: Default::default(),
        router_tool_diameter: None,
        extensions: Default::default(),
        // Modules (signex #3666): an imported project defines none.
        layout: None,
        lib_symbols: Default::default(),
    };
    // The font files every board embeds go into the project's fonts (#168).
    // They are listed before the boards are converted, so a file the list
    // refuses is neither written nor carried, and the boards' families
    // lines leave out only the families the list holds.
    let mut fonts = ProjectFonts::default();
    for (path, doc) in &boards {
        fonts.add_board(doc, &project_path(project_dir, &prj, path), report);
    }
    fonts.list_in(&mut data, report);
    let carried = fonts.carried_families();
    for ((path, doc), name) in boards.iter().zip(&board_names) {
        let document = project_path(project_dir, &prj, path);
        let mut board = signex_altium_convert::pcb::convert_document_carrying(
            doc,
            &document,
            &carried,
            fonts.files(),
            report,
        )
        .with_context(|| format!("converting {}", path.display()))?;
        link_parts(doc, &mut board, &parts, report);
        // The project's edge rule comes from its first board (#128).
        if let Some((_, first)) = boards.first() {
            signex_altium_convert::pcb::follow_project_edge_rule(&mut board, first);
        }
        texts.push((name, SnxPcb::new(board).write_string()?));
    }
    out.check_assets(&assets)?;
    out.check_assets(fonts.files())?;
    out.write_assets(&assets)?;
    out.write_assets(fonts.files())?;
    for (name, text) in &texts {
        out.write(name, text)?;
    }

    // Libraries come along as Signex primitive files beside the design.
    for ((p, lib), name) in sym_libs.iter().zip(&sym_names) {
        write_symbols(lib, &stem(p), name, out, report)?;
    }
    for ((p, lib), name) in fp_libs.iter().zip(&fp_names) {
        write_footprints(lib, &stem(p), name, out, report)?;
    }

    fonts.report(report);
    let path = out.dir.join(&project_name);
    signex_types::project::write_project(&path, &data)
        .with_context(|| format!("writing {}", path.display()))?;
    out.written.push(path.clone());
    Ok(path)
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("untitled")
        .to_string()
}

/// A document's key for its derived ids: its path relative to the project
/// folder; outside it, the project's own listed string for it; its file
/// name only for a document the project does not list.
fn project_path(project_dir: &Path, prj: &Project, p: &Path) -> String {
    if let Some(r) = p.strip_prefix(project_dir).ok().and_then(|r| r.to_str()) {
        return r.to_string();
    }
    // An absolute path in the project: the project's own listed string
    // (already `/`-separated), so same-named copies stay apart and every
    // system gives the same key.
    (prj.documents.iter())
        .find(|d| project_dir.join(d) == p)
        .cloned()
        .unwrap_or_else(|| file_name(p))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

fn print_summary(s: &Summary) {
    for f in &s.files {
        println!("wrote {}", f.display());
    }
    if !s.report.is_empty() {
        println!("approximated or skipped:");
        print!("{}", s.report);
    }
    if let Some(p) = &s.project {
        println!("open {} in Signex", p.display());
    }
}

fn summary_json(s: &Summary, error: Option<&str>) -> String {
    // A message whose items name their object kind also says how many of
    // each (#136), so a corpus run can split a loss by kind.
    let warnings: Vec<serde_json::Value> = (s.report.entries_by_kind().into_iter())
        .map(|(m, n, kinds)| {
            let mut line = serde_json::json!({ "message": m, "count": n });
            if !kinds.is_empty() {
                line["kinds"] = serde_json::json!(kinds);
            }
            line
        })
        .collect();
    let track_ends = s.track_ends.map(|t| {
        serde_json::json!({
            "total": t.ends,
            "on_own_net_pad": t.on_own_net_pad,
            "on_other_net_pad": t.on_other_net_pad,
        })
    });
    let mut summary = serde_json::json!({
        "ok": error.is_none(),
        "error": error,
        "project": s.project,
        "files": s.files,
        "warnings": warnings,
        "track_ends": track_ends,
    });
    // Only when some are (#92), so other runs read as before.
    if !s.kept.is_empty() {
        summary["kept"] = serde_json::json!(s.kept);
    }
    summary.to_string()
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod output_tests;
