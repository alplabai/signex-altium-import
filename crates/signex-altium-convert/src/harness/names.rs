//! The net names a harness port's signals get when the port joins sheets by
//! name. Signex joins a harness across sheets only through a sheet entry, so
//! on a flat design each signal of a port needs a global label of its own. The
//! label takes the name the sheets already give the net when that is safe, so
//! the nets keep matching the board.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use altium_format::sch::{Pin, Pt, SchDoc};

use super::bundles::{Bundles, Leaf, near, on_run, on_segment};

/// `PORT.ENTRY` (`PORT.ENTRY.ENTRY` when nested).
pub(super) fn signal_key(port: &str, path: &[String]) -> String {
    format!("{}.{}", port.trim(), path.join("."))
}

/// The leaves by path, with every point of each.
pub(super) fn by_path(leaves: &[Leaf]) -> BTreeMap<&[String], Vec<Pt>> {
    let mut out: BTreeMap<&[String], Vec<Pt>> = BTreeMap::new();
    for leaf in leaves.iter().filter(|l| !l.through) {
        out.entry(leaf.path.as_slice()).or_default().push(leaf.at);
    }
    out
}

/// Whether anything that makes a net touches `at`.
pub(super) fn is_wired(doc: &SchDoc, at: Pt) -> bool {
    doc.wires.iter().any(|run| on_run(at, run))
        || doc.power_ports.iter().any(|p| near(p.location, at))
        || doc
            .components
            .iter()
            .flat_map(|c| c.pins.iter().map(Pin::hot_end))
            .any(|p| near(p, at))
}

/// The net labels on the wires reached from `points`.
fn labels_at(doc: &SchDoc, segments: &[(Pt, Pt)], points: &[Pt]) -> BTreeSet<String> {
    let mut reached = vec![false; segments.len()];
    let mut todo: Vec<usize> = Vec::new();
    for (i, s) in segments.iter().enumerate() {
        if points.iter().any(|p| on_segment(*p, s.0, s.1)) {
            reached[i] = true;
            todo.push(i);
        }
    }
    while let Some(i) = todo.pop() {
        let a = segments[i];
        let dots: Vec<Pt> = doc
            .junctions
            .iter()
            .copied()
            .filter(|j| on_segment(*j, a.0, a.1))
            .collect();
        for (k, b) in segments.iter().enumerate() {
            let joined = !reached[k]
                && (on_segment(a.0, b.0, b.1)
                    || on_segment(a.1, b.0, b.1)
                    || on_segment(b.0, a.0, a.1)
                    || on_segment(b.1, a.0, a.1)
                    || dots.iter().any(|j| on_segment(*j, b.0, b.1)));
            if joined {
                reached[k] = true;
                todo.push(k);
            }
        }
    }
    let on_net = |p: Pt| {
        points.iter().any(|q| near(*q, p))
            || segments
                .iter()
                .zip(&reached)
                .any(|(s, r)| *r && on_segment(p, s.0, s.1))
    };
    doc.net_labels
        .iter()
        .filter(|l| on_net(l.location))
        .map(|l| l.text.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

/// One sheet's part of a port signal.
struct Seen {
    sheet: usize,
    labels: BTreeSet<String>,
}

/// For a project whose ports are global: the net name of each harness port
/// signal (`PORT.ENTRY`) that can keep the one its net labels give it. Only a
/// name that no other net could claim qualifies; the rest are left out and
/// become `PORT.ENTRY`.
pub fn port_signal_names<'a>(
    docs: impl IntoIterator<Item = &'a SchDoc>,
) -> HashMap<String, String> {
    let docs: Vec<&SchDoc> = docs.into_iter().collect();
    let mut signals: BTreeMap<String, Vec<Seen>> = BTreeMap::new();
    let mut global_names: HashSet<&str> = HashSet::new();
    for (sheet, &doc) in docs.iter().enumerate() {
        global_names.extend(doc.ports.iter().map(|p| p.name.trim()));
        global_names.extend(doc.power_ports.iter().map(|p| p.text.trim()));
        let bundles = Bundles::new(doc);
        let segments: Vec<(Pt, Pt)> = doc
            .wires
            .iter()
            .flat_map(|run| run.windows(2).map(|s| (s[0], s[1])))
            .collect();
        for (i, port) in doc.ports.iter().enumerate() {
            let class = bundles.port_class(i);
            if !bundles.is_harness(class) {
                continue;
            }
            for (path, points) in by_path(&bundles.leaves(class)) {
                signals
                    .entry(signal_key(&port.name, path))
                    .or_default()
                    .push(Seen {
                        sheet,
                        labels: labels_at(doc, &segments, &points),
                    });
            }
        }
    }

    // Which signals use a name: one shared by two would short them.
    let mut users: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (key, seen) in &signals {
        for label in seen.iter().flat_map(|s| &s.labels) {
            users.entry(label).or_default().insert(key);
        }
    }
    signals
        .iter()
        .filter_map(|(key, seen)| {
            let names: BTreeSet<&String> = seen.iter().flat_map(|s| &s.labels).collect();
            let mut names = names.into_iter();
            let (Some(name), None) = (names.next(), names.next()) else {
                return None;
            };
            // On a sheet where this signal's net has no such label, the same
            // name on another net would join it.
            let taken = seen.iter().any(|s| {
                !s.labels.contains(name)
                    && docs[s.sheet]
                        .net_labels
                        .iter()
                        .any(|l| l.text.trim() == name.as_str())
            });
            let shared = users.get(name.as_str()).is_none_or(|u| u.len() != 1);
            // Brackets and braces would make the label a bus.
            let plain = !name.contains(['[', '{']);
            (plain && !taken && !shared && !global_names.contains(name.as_str()))
                .then(|| (key.clone(), name.clone()))
        })
        .collect()
}
