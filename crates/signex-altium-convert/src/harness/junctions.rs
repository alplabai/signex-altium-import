//! Junctions at connector entries. The source joins an entry to a wire that
//! runs through its point; Signex only to one that ends there, or at a dot.

use altium_format::sch::{Pt, SchDoc};

use super::bundles::{Bundles, near, on_segment};

/// The entry points on the middle of a wire that have no junction. An entry
/// whose harness goes on is not joined to the wires under it.
pub(super) fn missing(doc: &SchDoc, bundles: &Bundles<'_>) -> Vec<Pt> {
    let inside = |p: Pt| {
        let mut segments = doc.wires.iter().flat_map(|run| run.windows(2));
        segments.any(|s| on_segment(p, s[0], s[1]) && !near(p, s[0]) && !near(p, s[1]))
    };
    let mut out: Vec<Pt> = Vec::new();
    for c in &doc.harness.connectors {
        for at in c.entries.iter().map(|e| c.entry_point(e)) {
            let mut dots = doc.junctions.iter().chain(&out);
            if !dots.any(|j| near(*j, at)) && inside(at) && !bundles.harness_ends_at(at) {
                out.push(at);
            }
        }
    }
    out
}
