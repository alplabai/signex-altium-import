//! The project's harness definitions, from the `.Harness` files and the
//! connectors placed on the sheets.

use std::collections::{BTreeSet, HashMap};

use altium_format::harness_file::HarnessFile;
use altium_format::sch::SchDoc;
use signex_types::schematic::{HarnessDefinition, HarnessDefinitionEntry};

use super::bundles::Bundles;
use super::entry_names::entry_names;
use crate::report::Report;

#[derive(Default)]
struct Definitions {
    list: Vec<HarnessDefinition>,
    /// Type name -> its place in `list`.
    at: HashMap<String, usize>,
    /// For each of `list`, entry name -> its place there.
    entries: Vec<HashMap<String, usize>>,
}

impl Definitions {
    /// The place of type `name`, added when new.
    fn get(&mut self, name: &str) -> usize {
        if let Some(i) = self.at.get(name) {
            return *i;
        }
        let i = self.list.len();
        self.at.insert(name.to_string(), i);
        self.entries.push(HashMap::new());
        self.list.push(HarnessDefinition {
            name: name.to_string(),
            description: String::new(),
            entries: Vec::new(),
        });
        i
    }

    /// Add entry `name` to the type at `def`, unless it is there.
    fn add_entry(&mut self, def: usize, name: &str, harness: Option<&str>) {
        let entries = &mut self.list[def].entries;
        if let Some(i) = self.entries[def].get(name) {
            let e = &mut entries[*i];
            if e.harness.is_none() {
                e.harness = harness.map(str::to_string);
            }
            return;
        }
        self.entries[def].insert(name.to_string(), entries.len());
        entries.push(HarnessDefinitionEntry {
            name: name.to_string(),
            harness: harness.map(str::to_string),
        });
    }
}

/// One definition per harness type, in first-seen order: the files (each with
/// the name to report it by) first, then the connectors of `docs`. The source
/// defines a type per sheet and Signex once per project, so files that differ
/// on one are merged, and reported. Entries have the names they are written
/// with.
pub fn definitions<'a>(
    files: &[(String, HarnessFile)],
    docs: impl IntoIterator<Item = &'a SchDoc>,
    report: &mut Report,
) -> Vec<HarnessDefinition> {
    let docs: Vec<&SchDoc> = docs.into_iter().collect();
    let renamed = entry_names(docs.iter().copied());
    let mut defs = Definitions::default();
    let mut sets: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    let mut differing: BTreeSet<&str> = BTreeSet::new();
    for (file, harness) in files {
        if harness.unread > 0 {
            report.warn_detail(
                "project.harness_line_unread",
                format!("{file}: line that defines no harness type skipped"),
                serde_json::json!({ "file": file, "lines": harness.unread }),
            );
        }
        for d in &harness.definitions {
            let set: BTreeSet<&str> = d.entries.iter().map(String::as_str).collect();
            let first = sets.entry(&d.name).or_insert_with(|| set.clone());
            if *first != set {
                differing.insert(&d.name);
            }
            let def = defs.get(&d.name);
            for e in &d.entries {
                defs.add_entry(def, renamed.get(e).unwrap_or(e), None);
            }
        }
    }
    for name in differing {
        report.warn_detail(
            "project.harness_definition_merged",
            format!("harness type {name} is defined differently by several files; entries merged"),
            serde_json::json!({ "harness": name }),
        );
    }
    for doc in docs {
        if doc.harness.connectors.is_empty() {
            continue;
        }
        let bundles = Bundles::new(doc, &renamed);
        for (i, c) in doc.harness.connectors.iter().enumerate() {
            if c.harness_type.is_empty() {
                continue;
            }
            let own = bundles.connector_class(i);
            let def = defs.get(&c.harness_type);
            for (e, name) in c.entries.iter().zip(&bundles.names[i]) {
                let nested = e.harness_type.as_deref().or_else(|| {
                    let nested = bundles.nested_at(c.entry_point(e), own)?;
                    bundles.parts(nested).harness_type
                });
                defs.add_entry(def, name, nested);
            }
        }
    }
    defs.list
}
