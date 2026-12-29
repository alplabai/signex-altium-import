//! The Differential Pair directives of a sheet's pair sets (#78). The
//! source puts one pair set on each half of a pair, and Signex lists a pair
//! once per directive, so two sets are merged into one directive at the
//! positive half's set, but only when both nets are named and are the two
//! halves of one pair. Any other pair set stays a directive of its own: a
//! pair listed twice is harmless, a pair lost is not.

use altium_format::sch::{Pt, SchDoc};
use signex_types::schematic::{Point, SchDirective, diff_pair_halves};
use signex_types::theme::Color;
use uuid::Uuid;

use super::Frame;
use super::blankets::on_outline;
use super::directives::{DEFAULT_COLOUR, child_text, flag_colour};
use super::notes::hex;
use crate::geom::{SegmentIndex, Sets, segments};
use crate::report::Report;

const PAIR_MERGED: &str = "differential pair set on the other half of a pair merged into the \
     pair's one directive";
const PAIR_CLASS_MISMATCH: &str = "the two sets of a differential pair name different pair \
     classes: the positive half's is kept";
const PAIR_COLOUR_DROPPED: &str = "parameter set's flag colour not carried: the two sets of \
     a differential pair have different colours, and the merged directive keeps the positive \
     half's";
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
    if pairs.is_empty() {
        return Vec::new();
    }
    let sets = &doc.parameter_sets;
    let nets = NetNames::of(doc);
    // (set, the pair's name, whether it is the positive half).
    let halves: Vec<(usize, Option<(String, bool)>)> = (pairs.iter())
        .map(|&i| {
            let net = nets.at(sets[i].location);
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
        out.push((i, pair(position, class, flag_colour(&sets[i]))));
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
    // The one directive draws in the positive half's colour (#147); a
    // negative half in another colour of its own loses it, said here.
    let (kept_colour, other_colour) = (sets[i].color, sets[j].color);
    if other_colour != kept_colour && other_colour != DEFAULT_COLOUR {
        let detail = serde_json::json!({
            "look": "colour",
            "value": hex(other_colour),
            "position": xy(other),
            "became": "diff_pair",
        });
        report.warn_detail(
            "sch.directive_look_not_carried",
            PAIR_COLOUR_DROPPED,
            detail,
        );
    }
    pair(kept, class, flag_colour(&sets[i]))
}

fn pair(position: Point, class: Option<String>, color: Option<Color>) -> SchDirective {
    SchDirective::DiffPair {
        uuid: Uuid::new_v4(),
        position,
        class,
        display: Default::default(),
        // The set's own flag colour, `None` for the theme's (#147).
        color,
    }
}

pub(super) fn xy(p: Point) -> [f64; 2] {
    [p.x, p.y]
}

/// Net names by wire run: runs that meet (a vertex of one on the other, or
/// a junction on both) are one net, named by a net label on any of them.
/// The meeting is the wire joins' own (`geom::SegmentIndex`, `NEAR`).
struct NetNames {
    /// The runs' segments, each numbered by its run.
    index: SegmentIndex,
    /// The net of each run of `doc.wires`.
    net: Vec<usize>,
    /// The name of each net, when a label names it.
    names: Vec<Option<String>>,
}

impl NetNames {
    fn of(doc: &SchDoc) -> Self {
        let runs = &doc.wires;
        let index = SegmentIndex::new(segments(runs));
        let mut sets = Sets::new(runs.len());
        for (r, run) in runs.iter().enumerate() {
            for &p in run {
                for other in index.at(p) {
                    sets.join(r, other);
                }
            }
        }
        for &j in &doc.junctions {
            sets.join_all(&index.at(j));
        }
        let net = sets.finish();
        let mut names: Vec<Option<String>> = vec![None; runs.len()];
        for label in &doc.net_labels {
            let text = label.text.trim();
            let Some(&r) = index.at(label.location).first() else {
                continue;
            };
            if !text.is_empty() && names[net[r]].is_none() {
                names[net[r]] = Some(text.to_string());
            }
        }
        Self { index, net, names }
    }

    /// The name of the net whose wire `p` lies on.
    fn at(&self, p: Pt) -> Option<String> {
        let r = *self.index.at(p).first()?;
        self.names[self.net[r]].clone()
    }
}

/// Whether `p` lies on one of the run's segments (a two-point outline is
/// its segment).
pub(super) fn on_run(run: &[Pt], p: Pt) -> bool {
    run.windows(2).any(|s| on_outline(&[s[0], s[1]], p))
}
