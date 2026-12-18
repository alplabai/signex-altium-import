//! Entry names that Signex can tell apart. It joins the signals of a bundle by
//! their names with dots between, so entry `X.A` and entry `A` of a harness
//! under entry `X` would be one net, and so would two entries without a name.

use std::collections::{BTreeSet, HashMap, HashSet};

use altium_format::sch::SchDoc;
use altium_format::sch_harness::HarnessConnector;

use super::bundles::Bundles;

/// The entries of the project that need another name, with that name. Of `X.A`
/// and `X`, `A` the name with the dot changes, and on every sheet: changed on
/// one only, it would no longer match the other side of its harness.
pub fn entry_names<'a>(docs: impl IntoIterator<Item = &'a SchDoc>) -> HashMap<String, String> {
    let mut taken: HashSet<String> = HashSet::new();
    let mut dotted: BTreeSet<String> = BTreeSet::new();
    for doc in docs {
        let connectors = doc.harness.connectors.iter();
        let names: Vec<&String> = connectors
            .flat_map(|c| c.entries.iter().map(|e| &e.name))
            .collect();
        taken.extend(names.iter().map(|n| n.to_string()));
        if !names.iter().any(|n| n.contains('.')) {
            continue;
        }
        let bundles = Bundles::new(doc, &HashMap::new());
        for (class, _) in bundles.harnesses() {
            let mut joined: HashMap<String, Vec<String>> = HashMap::new();
            for leaf in bundles.leaves(class) {
                let path = leaf.path;
                let first = joined.entry(path.join(".")).or_insert_with(|| path.clone());
                if *first != path {
                    let names = first.iter().chain(&path);
                    dotted.extend(names.filter(|n| n.contains('.')).cloned());
                }
            }
        }
    }
    let rename = |name: String| {
        let plain = name.replace('.', "_");
        let mut new = plain.clone();
        let mut number = 2;
        while !taken.insert(new.clone()) {
            new = format!("{plain}_{number}");
            number += 1;
        }
        (name, new)
    };
    dotted.into_iter().map(rename).collect()
}

/// The names the entries of `c` are written with. The first entry without a
/// name, from the top or the left, stays so; the next ones are numbered.
pub(super) fn written(c: &HarnessConnector, renamed: &HashMap<String, String>) -> Vec<String> {
    let names = c.entries.iter().map(|e| &e.name);
    let names = names.map(|n| renamed.get(n).unwrap_or(n).clone());
    let mut names: Vec<String> = names.collect();
    let mut blank: Vec<usize> = (0..names.len()).filter(|i| names[*i].is_empty()).collect();
    if blank.len() < 2 {
        return names;
    }
    blank.sort_by(|a, b| c.entries[*a].distance.total_cmp(&c.entries[*b].distance));
    let taken: HashSet<&String> = c.entries.iter().map(|e| &e.name).collect();
    let numbered = (2..).map(|n| format!("UNNAMED_{n}"));
    let numbered = numbered.filter(|name| !taken.contains(name));
    for (i, name) in blank.into_iter().skip(1).zip(numbered) {
        names[i] = name;
    }
    names
}
