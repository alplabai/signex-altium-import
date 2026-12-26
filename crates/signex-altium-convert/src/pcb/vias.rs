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
    /// Two or more pairs fit: the candidate pair indexes -> (bytes, count).
    ambiguous: BTreeMap<Vec<u32>, ((Layer, Layer), usize)>,
}

impl ViaSpans {
    /// The span of via `v`: a drill pair's ends when exactly one fits its
    /// placeholder ends, else its bytes. Only a resolution that changes
    /// the bytes is reported (provisional); so is an ambiguous one.
    pub(super) fn resolve(&mut self, v: &apcb::Via, pairs: &[DrillPair]) -> (Layer, Layer) {
        let bytes = (v.start_layer, v.end_layer);
        match resolve_via(v.start_layer, v.end_layer, pairs) {
            ViaSpan::Bytes | ViaSpan::Unmatched => bytes,
            ViaSpan::Resolved(d) => {
                // Keep the via's own direction.
                let span = if v.start_layer == d.low || v.end_layer == d.high {
                    (d.low, d.high)
                } else {
                    (d.high, d.low)
                };
                let same = span == bytes || (span.1, span.0) == bytes;
                if !same {
                    self.provisional.entry(d.index).or_insert((d, 0)).1 += 1;
                }
                span
            }
            ViaSpan::Ambiguous(fits) => {
                let key: Vec<u32> = fits.iter().map(|d| d.index).collect();
                self.ambiguous.entry(key).or_insert((bytes, 0)).1 += 1;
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
        for (pairs, ((a, b), count)) in &self.ambiguous {
            let (a, b) = (a.named(), b.named());
            report.warn_detail(
                "pcb.via_span_ambiguous",
                format!(
                    "{count} via(s) from {a} to {b} fit {} drill pairs, so which layers they span is not known; they are kept from {a} to {b}",
                    pairs.len()
                ),
                serde_json::json!({ "pairs": pairs, "from": a, "to": b, "count": count }),
            );
        }
    }
}
