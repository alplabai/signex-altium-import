//! A via's span when an end is on a placeholder byte (#86): the bytes 31
//! and 54 stand for Mid 30 and Plane 16 or any layer past them, so the
//! span is resolved against the board's drill pairs.

use std::collections::BTreeMap;

use altium_format::pcb::{self as apcb, DrillPair, Layer, ViaSpan, resolve_via};

use crate::report::Report;

/// The vias resolved so far, grouped for the report.
#[derive(Default)]
pub(super) struct ViaSpans {
    /// Resolved to a pair other than the bytes: pair index -> (pair, count).
    provisional: BTreeMap<u32, (DrillPair, usize)>,
    /// Ambiguous vias: (their bytes, the candidate pair indexes) -> count.
    ambiguous: BTreeMap<((Layer, Layer), Vec<u32>), usize>,
}

impl ViaSpans {
    /// The span of via `v`: a drill pair's ends, in the via's own order,
    /// when exactly one reading fits its placeholder ends (`stack`: the
    /// board's copper layers, whose Mid 30 / Plane 16 make the bytes a
    /// reading too); else its bytes. A resolution is reported
    /// (provisional), and so is an ambiguous via.
    pub(super) fn resolve(
        &mut self,
        v: &apcb::Via,
        pairs: &[DrillPair],
        stack: &[Layer],
    ) -> (Layer, Layer) {
        let bytes = (v.start_layer, v.end_layer);
        match resolve_via(v.start_layer, v.end_layer, pairs, stack) {
            ViaSpan::Bytes | ViaSpan::Unmatched => bytes,
            ViaSpan::Resolved { pair, span } => {
                self.provisional.entry(pair.index).or_insert((pair, 0)).1 += 1;
                span
            }
            ViaSpan::Ambiguous(fits) => {
                let key: Vec<u32> = fits.iter().map(|d| d.index).collect();
                *self.ambiguous.entry((bytes, key)).or_default() += 1;
                bytes
            }
        }
    }

    /// One line per drill pair vias were resolved to, and per set of pairs
    /// that left vias ambiguous.
    pub(super) fn report(&self, report: &mut Report) {
        for (d, count) in self.provisional.values() {
            let (low, high) = (d.low.named(), d.high.named());
            report.warn_detail(
                "pcb.via_span_provisional",
                format!(
                    "{count} via(s) on a placeholder layer byte read as drill pair {low} - {high}, the one pair that fits; check them"
                ),
                serde_json::json!({ "pair": d.index, "low": low, "high": high, "count": count }),
            );
        }
        for (((a, b), pairs), count) in &self.ambiguous {
            let (a, b) = (a.named(), b.named());
            report.warn_detail(
                "pcb.via_span_ambiguous",
                format!(
                    "{count} via(s) from {a} to {b} fit {} drill pair(s) besides or other than their own layers, so which layers they span is not known; they are kept from {a} to {b}",
                    pairs.len()
                ),
                serde_json::json!({ "pairs": pairs, "from": a, "to": b, "count": count }),
            );
        }
    }
}
