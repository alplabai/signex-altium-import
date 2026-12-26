//! Entries on the middle of a wire. The source joins an entry to a wire that
//! runs through its point; Signex only to one that ends there, or at a dot.

use altium_format::sch::{Pt, SchDoc};

use super::bundles::Bundles;
use super::wiring::Wiring;
use crate::geom::PointIndex;
use crate::report::Report;
use crate::sch::Frame;

/// The entry points that need a junction, each once.
pub(super) fn missing(doc: &SchDoc, bundles: &Bundles<'_>, wiring: &Wiring) -> Vec<Pt> {
    let connectors = doc.harness.connectors.iter();
    let points = connectors.flat_map(|c| c.entries.iter().map(|e| c.entry_point(e)));
    let wanted: Vec<Pt> = points.filter(|at| wiring.needs_dot(*at, bundles)).collect();
    let index = PointIndex::new(wanted.iter().copied().zip(0..));
    let first = |i: &usize| index.at(wanted[*i]).min() == Some(*i);
    let firsts = (0..wanted.len()).filter(first);
    firsts.map(|i| wanted[i]).collect()
}

/// Report each entry where wires cross: it is joined to none of them. A wire
/// that ends there gets a junction first (`wire_joins`, #28), so the entry
/// is then no crossing; the "ends there" wording and `wire_ends` stay for
/// it, though no such entry reaches them now.
pub(super) fn crossings(
    doc: &SchDoc,
    bundles: &Bundles<'_>,
    wiring: &Wiring,
    frame: &Frame,
    report: &mut Report,
) {
    for c in &doc.harness.connectors {
        for e in &c.entries {
            let at = c.entry_point(e);
            if !wiring.crossed(at, bundles) {
                continue;
            }
            let place = frame.world(at);
            let joined = if wiring.ends_at(at) {
                "joined only to the wire that ends there"
            } else {
                "not joined to them"
            };
            report.warn_detail(
                "sch.harness_entry_crossing",
                format!(
                    "wires cross at entry {} of harness connector {}, at x {} y {} mm; the entry is {joined}",
                    e.name, c.harness_type, place.x, place.y
                ),
                serde_json::json!({
                    "harness": c.harness_type,
                    "entry": e.name,
                    "wire_ends": wiring.ends_at(at),
                    "x": place.x,
                    "y": place.y,
                }),
            );
        }
    }
}
