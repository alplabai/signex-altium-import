//! The net names a harness port's signals get when the port joins sheets by
//! name. Signex joins a harness across sheets only through a sheet entry, so
//! on a flat design each signal of a port needs a global label of its own. The
//! label takes the name the sheets already give the net when that is safe, so
//! the nets keep matching the board.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use altium_format::sch::{Pt, SchDoc};

use super::bundles::{Bundles, Leaf};
use super::entry_names::entry_names;
use super::wiring::Wiring;
use crate::geom::PointIndex;
use crate::overline::name;

/// `PORT.ENTRY` (`PORT.ENTRY.ENTRY` when nested): the name a signal gets when
/// nothing else claims it, each part read with its overbars (#30) and the
/// joined text checked to read back (`overline::join`).
pub(super) fn fallback(port: &str, path: &[String]) -> String {
    let parts: Vec<&str> = [port.trim()]
        .into_iter()
        .chain(path.iter().map(String::as_str))
        .collect();
    crate::overline::join(&parts)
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

/// The net labels of a sheet by the net they name, each as written (#30).
struct NetLabels {
    wiring: Wiring,
    /// The net of each of the wiring's segments.
    net: Vec<usize>,
    /// The written text of each label, by place in the sheet's labels.
    texts: Vec<String>,
    on_net: HashMap<usize, BTreeSet<usize>>,
    by_place: PointIndex<usize>,
}

impl NetLabels {
    fn new(doc: &SchDoc, bundles: &Bundles<'_>) -> Self {
        // The junctions the sheet gets on the middle of wires (#28), so an
        // entry is crossed here exactly where the written sheet has it so.
        let added: Vec<Pt> = (crate::wire_joins::needed(doc).into_iter())
            .map(|j| j.at)
            .collect();
        let wiring = Wiring::new(doc, bundles, &added);
        let net = wiring.source_nets(doc);
        let labels = doc.net_labels.iter();
        let labels = labels.map(|l| (l.location, name(l.text.trim())));
        let (places, texts): (Vec<Pt>, Vec<String>) =
            labels.filter(|(_, text)| !text.is_empty()).unzip();
        let mut on_net: HashMap<usize, BTreeSet<usize>> = HashMap::new();
        for (i, at) in places.iter().enumerate() {
            for segment in wiring.at(*at) {
                on_net.entry(net[segment]).or_default().insert(i);
            }
        }
        Self {
            wiring,
            net,
            texts,
            on_net,
            by_place: PointIndex::new(places.into_iter().zip(0..)),
        }
    }

    /// The labels on the nets joined to the entries at `points`.
    fn at(&self, points: &[Pt], bundles: &Bundles<'_>) -> BTreeSet<String> {
        let mut out: BTreeSet<usize> = BTreeSet::new();
        for p in points {
            if self.wiring.crossed(*p, bundles) {
                continue;
            }
            out.extend(self.by_place.at(*p));
            for segment in self.wiring.at(*p) {
                out.extend(self.on_net.get(&self.net[segment]).into_iter().flatten());
            }
        }
        out.into_iter().map(|i| self.texts[i].clone()).collect()
    }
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
    let renamed = entry_names(docs.iter().copied());
    let mut signals: BTreeMap<String, Signal> = BTreeMap::new();
    // Every name as written (#30), so two that are one when written are one.
    let mut global_names: HashSet<String> = HashSet::new();
    let mut net_labels: Vec<HashSet<String>> = Vec::new();
    for (sheet, &doc) in docs.iter().enumerate() {
        global_names.extend(doc.ports.iter().map(|p| name(p.name.trim())));
        global_names.extend(doc.power_ports.iter().map(|p| name(p.text.trim())));
        net_labels.push(doc.net_labels.iter().map(|l| name(l.text.trim())).collect());
        let bundles = Bundles::new(doc, &renamed);
        let on_nets = NetLabels::new(doc, &bundles);
        for (_, parts) in bundles.harnesses() {
            let Some(&first) = parts.ports.first() else {
                continue;
            };
            let leaves = bundles.leaves(bundles.port_class(first));
            for (path, points) in by_path(&leaves) {
                let labels = on_nets.at(&points, &bundles);
                for &i in &parts.ports {
                    let port = &doc.ports[i].name;
                    let signal = signals.entry(signal_key(port, path));
                    let signal = signal.or_insert_with(|| Signal {
                        fallback: fallback(port, path),
                        seen: Vec::new(),
                    });
                    let labels = labels.clone();
                    signal.seen.push(Seen { sheet, labels });
                }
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
    net_labels: &[HashSet<String>],
    global_names: &HashSet<String>,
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
