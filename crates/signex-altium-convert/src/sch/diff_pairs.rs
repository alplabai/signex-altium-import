//! The Differential Pair directives of a sheet's pair sets (#78). The
//! source puts one pair set on each half of a pair, and Signex lists a pair
//! once per directive, so two sets are merged into one directive at the
//! positive half's set, but only when both nets are named and are the two
//! halves of one pair. Any other pair set stays a directive of its own: a
//! pair listed twice is harmless, a pair lost is not.

use altium_format::sch::{Pt, SchDoc};
use signex_types::schematic::{Point, SchDirective, diff_pair_halves};
use uuid::Uuid;

use super::Frame;
use super::blankets::on_outline;
use super::directives::child_text;
use crate::report::Report;

const PAIR_MERGED: &str = "differential pair set on the other half of a pair merged into the \
     pair's one directive";
const PAIR_CLASS_MISMATCH: &str = "the two sets of a differential pair name different pair \
     classes: the positive half's is kept";
const PAIR_UNMERGED: &str = "differential pair set kept as a directive of its own: its net's \
     name does not match it with the other half's set, so Signex may list the pair twice";

/// One Differential Pair directive per merged pair and per other set of the
/// pair sets `pairs` (indexes into `doc.parameter_sets`), keyed by the
/// index of the set it stands at.
pub(super) fn pair_directives(
    doc: &SchDoc,
    pairs: &[usize],
    frame: &Frame,
    report: &mut Report,
) -> Vec<(usize, SchDirective)> {
    let sets = &doc.parameter_sets;
    let nets = NetNames::of(doc);
    // (set, the pair's name, whether it is the positive half).
    let halves: Vec<(usize, Option<(String, bool)>)> = (pairs.iter())
        .map(|&i| {
            let net = nets.at(doc, sets[i].location);
            let half = net.and_then(|n| {
                let h = diff_pair_halves(&n, true)?;
                Some((h.name, h.positive == n))
            });
            (i, half)
        })
        .collect();
    let mut used = vec![false; halves.len()];
    let mut out = Vec::new();
    // Each positive half's set with the first unmatched negative half's set
    // of the same pair.
    for (a, (i, half)) in halves.iter().enumerate() {
        let Some((name, true)) = half else { continue };
        let negative = Some((name.clone(), false));
        let Some(b) = (0..halves.len()).find(|&b| !used[b] && halves[b].1 == negative) else {
            continue;
        };
        used[a] = true;
        used[b] = true;
        out.push((*i, merged(doc, *i, halves[b].0, frame, report)));
    }
    let unmerged = halves.iter().zip(&used).filter(|(_, used)| !**used);
    for &(i, _) in unmerged.map(|(h, _)| h) {
        let position = frame.world(sets[i].location);
        let detail = serde_json::json!({ "position": xy(position) });
        report.warn_detail("sch.diff_pair_unmerged", PAIR_UNMERGED, detail);
        let class = child_text(&sets[i], "DifferentialPairClassName");
        out.push((i, pair(position, class)));
    }
    out
}

/// The one directive of the positive half's set `i` and the negative
/// half's `j`, reported.
fn merged(doc: &SchDoc, i: usize, j: usize, frame: &Frame, report: &mut Report) -> SchDirective {
    let sets = &doc.parameter_sets;
    let (kept, other) = (frame.world(sets[i].location), frame.world(sets[j].location));
    let detail = serde_json::json!({ "kept": xy(kept), "merged": xy(other) });
    report.warn_detail("sch.diff_pair_merged", PAIR_MERGED, detail);
    let mut class = child_text(&sets[i], "DifferentialPairClassName");
    match (&class, child_text(&sets[j], "DifferentialPairClassName")) {
        (Some(kept), Some(dropped)) if *kept != dropped => {
            let detail = serde_json::json!({ "kept": kept, "dropped": dropped });
            report.warn_detail("sch.diff_pair_class_mismatch", PAIR_CLASS_MISMATCH, detail);
        }
        (None, Some(named)) => class = Some(named),
        _ => {}
    }
    pair(kept, class)
}

fn pair(position: Point, class: Option<String>) -> SchDirective {
    SchDirective::DiffPair {
        uuid: Uuid::new_v4(),
        position,
        class,
    }
}

pub(super) fn xy(p: Point) -> [f64; 2] {
    [p.x, p.y]
}

/// Net names by wire run: runs that meet (a vertex of one on the other, or
/// a junction on both) are one net, named by a net label on any of them.
struct NetNames {
    /// The net of each run of `doc.wires`.
    net: Vec<usize>,
    /// The name of each net, when a label names it.
    names: Vec<Option<String>>,
}

impl NetNames {
    fn of(doc: &SchDoc) -> Self {
        let runs = &doc.wires;
        let mut parent: Vec<usize> = (0..runs.len()).collect();
        for a in 0..runs.len() {
            for b in 0..runs.len() {
                if a != b && runs[a].iter().any(|&p| on_run(&runs[b], p)) {
                    join(a, b, &mut parent);
                }
            }
        }
        for &j in &doc.junctions {
            let on: Vec<usize> = (0..runs.len()).filter(|&r| on_run(&runs[r], j)).collect();
            for pair in on.windows(2) {
                join(pair[0], pair[1], &mut parent);
            }
        }
        let net: Vec<usize> = (0..runs.len()).map(|r| root(&mut parent, r)).collect();
        let mut names: Vec<Option<String>> = vec![None; runs.len()];
        for label in &doc.net_labels {
            let text = label.text.trim();
            let Some(r) = (0..runs.len()).find(|&r| on_run(&runs[r], label.location)) else {
                continue;
            };
            if !text.is_empty() && names[net[r]].is_none() {
                names[net[r]] = Some(text.to_string());
            }
        }
        Self { net, names }
    }

    /// The name of the net whose wire `p` lies on.
    fn at(&self, doc: &SchDoc, p: Pt) -> Option<String> {
        let r = (0..doc.wires.len()).find(|&r| on_run(&doc.wires[r], p))?;
        self.names[self.net[r]].clone()
    }
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn join(a: usize, b: usize, parent: &mut [usize]) {
    let (ra, rb) = (root(parent, a), root(parent, b));
    parent[ra] = rb;
}

/// Whether `p` lies on one of the run's segments (a two-point outline is
/// its segment).
pub(super) fn on_run(run: &[Pt], p: Pt) -> bool {
    run.windows(2).any(|s| on_outline(&[s[0], s[1]], p))
}
