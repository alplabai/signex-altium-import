//! The net names a harness port's signals get when the port joins sheets by
//! name. Signex joins a harness across sheets only through a sheet entry, so
//! on a flat design each signal of a port needs a global label of its own. The
//! label takes the name the sheets already give the net when that is safe, so
//! the nets keep matching the board.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use altium_format::sch::{Pin, Pt, SchDoc};

use super::bundles::{Bundles, Leaf, near, on_run, on_segment};

/// `PORT.ENTRY` (`PORT.ENTRY.ENTRY` when nested): the name a signal gets when
/// nothing else claims it.
pub(super) fn fallback(port: &str, path: &[String]) -> String {
    format!("{}.{}", port.trim(), path.join("."))
}

/// As [`fallback`], with the dots inside a name escaped: port `P.X` and entry
/// `A` are not port `P` and entry `X.A`.
pub(super) fn signal_key(port: &str, path: &[String]) -> String {
    let escape = |s: &str| s.replace('\\', "\\\\").replace('.', "\\.");
    let path: Vec<String> = path.iter().map(|p| escape(p)).collect();
    format!("{}.{}", escape(port.trim()), path.join("."))
}

/// Whether `text` is `fallback` with the number a clash adds.
pub(super) fn is_numbered(text: &str, fallback: &str) -> bool {
    let number = text
        .strip_prefix(fallback)
        .and_then(|r| r.strip_prefix('_'));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The leaves by path, with every point of each.
pub(super) fn by_path(leaves: &[Leaf]) -> BTreeMap<&[String], Vec<Pt>> {
    let mut out: BTreeMap<&[String], Vec<Pt>> = BTreeMap::new();
    for leaf in leaves.iter().filter(|l| !l.through) {
        out.entry(leaf.path.as_slice()).or_default().push(leaf.at);
    }
    out
}

/// Whether anything that makes a net touches the connector entry at `at`.
pub(super) fn is_wired(doc: &SchDoc, bundles: &Bundles<'_>, at: Pt) -> bool {
    let connectors = doc.harness.connectors.iter();
    let entries = connectors.flat_map(|c| c.entries.iter().map(|e| c.entry_point(e)));
    doc.wires.iter().any(|run| on_run(at, run))
        || doc.net_labels.iter().any(|l| near(l.location, at))
        || bundles.ports.iter().any(|p| near(*p, at))
        || bundles.entries.iter().any(|e| near(e.at, at))
        || entries.filter(|p| near(*p, at)).count() > 1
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

/// One signal of a harness port, on every sheet that has the port.
struct Signal {
    fallback: String,
    seen: Vec<Seen>,
}

/// For a project whose ports are global: the net name of each harness port
/// signal that does not become `PORT.ENTRY`. That is the one its net labels
/// give it, where no other net could claim it, or a numbered `PORT.ENTRY`
/// where another net has the plain one. The keys are `PORT.ENTRY` too, with a
/// `\` before each dot that belongs to a name.
pub fn port_signal_names<'a>(
    docs: impl IntoIterator<Item = &'a SchDoc>,
) -> HashMap<String, String> {
    names(&docs.into_iter().collect::<Vec<_>>(), true)
}

/// As [`port_signal_names`], for a sheet converted alone. Its net labels name
/// no signal: another sheet may call the same net something else.
pub(super) fn sheet_signal_names(doc: &SchDoc) -> HashMap<String, String> {
    names(&[doc], false)
}

fn names(docs: &[&SchDoc], from_labels: bool) -> HashMap<String, String> {
    let mut signals: BTreeMap<String, Signal> = BTreeMap::new();
    let mut global_names: HashSet<&str> = HashSet::new();
    let mut net_labels: Vec<HashSet<&str>> = Vec::new();
    for (sheet, &doc) in docs.iter().enumerate() {
        global_names.extend(doc.ports.iter().map(|p| p.name.trim()));
        global_names.extend(doc.power_ports.iter().map(|p| p.text.trim()));
        net_labels.push(doc.net_labels.iter().map(|l| l.text.trim()).collect());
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
                let signal = signals.entry(signal_key(&port.name, path));
                let signal = signal.or_insert_with(|| Signal {
                    fallback: fallback(&port.name, path),
                    seen: Vec::new(),
                });
                signal.seen.push(Seen {
                    sheet,
                    labels: labels_at(doc, &segments, &points),
                });
            }
        }
    }

    let mut out: HashMap<String, String> = HashMap::new();
    if from_labels {
        out = label_names(&signals, &net_labels, &global_names);
    }
    let mut used: HashSet<String> = out.values().cloned().collect();
    for (key, signal) in &signals {
        if out.contains_key(key) {
            continue;
        }
        // A net label is this signal's own on a sheet where its net has it.
        let on_another_net = |name: &str| {
            let mut sheets = net_labels.iter().enumerate();
            sheets.any(|(sheet, labels)| {
                let mut seen = signal.seen.iter();
                labels.contains(name) && !seen.any(|s| s.sheet == sheet && s.labels.contains(name))
            })
        };
        let mut name = signal.fallback.clone();
        let mut number = 2;
        while global_names.contains(name.as_str()) || used.contains(&name) || on_another_net(&name)
        {
            name = format!("{}_{number}", signal.fallback);
            number += 1;
        }
        used.insert(name.clone());
        if name != signal.fallback {
            out.insert(key.clone(), name);
        }
    }
    out
}

/// The signals that can take the name their net labels agree on.
fn label_names(
    signals: &BTreeMap<String, Signal>,
    net_labels: &[HashSet<&str>],
    global_names: &HashSet<&str>,
) -> HashMap<String, String> {
    // Which signals use a name: one shared by two would short them.
    let mut users: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (key, signal) in signals {
        for label in signal.seen.iter().flat_map(|s| &s.labels) {
            users.entry(label).or_default().insert(key);
        }
    }
    signals
        .iter()
        .filter_map(|(key, Signal { seen, .. })| {
            let names: BTreeSet<&String> = seen.iter().flat_map(|s| &s.labels).collect();
            let mut names = names.into_iter();
            let (Some(name), None) = (names.next(), names.next()) else {
                return None;
            };
            // On a sheet where this signal's net has no such label, the same
            // name on another net would join it.
            let mut sheets = seen.iter();
            let taken = sheets
                .any(|s| !s.labels.contains(name) && net_labels[s.sheet].contains(name.as_str()));
            let shared = users.get(name.as_str()).is_none_or(|u| u.len() != 1);
            // Brackets and braces would make the label a bus.
            let plain = !name.contains(['[', '{']);
            (plain && !taken && !shared && !global_names.contains(name.as_str()))
                .then(|| (key.clone(), name.clone()))
        })
        .collect()
}
