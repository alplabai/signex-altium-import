//! Removed pad and via rings (#125): the copper layers on which the source
//! took the ring off a via or a through-hole pad (unused pad shapes). They
//! become the item's `removed_rings` copper tokens, with every internal
//! plane of another net the item passes, on which the source has no land
//! (#181). Mapping
//! and limits: `docs/CONVERSION.md`, "Removed pad and via rings".

use std::collections::BTreeMap;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};

use super::layers::LayerNames;
use crate::report::Report;

/// The source layer of legacy copper index `i` (0 top, 1..30 Mid 1..30,
/// 31 bottom): its layer id is `i + 1`.
fn legacy_layer(i: usize) -> Layer {
    Layer(i as u32 + 1)
}

/// What the board's rings came to, for one report per board.
#[derive(Debug, Default)]
pub(super) struct Rings {
    vias: usize,
    via_rings: usize,
    pads: usize,
    pad_rings: usize,
    /// Rings on a layer the board's copper stack does not hold, outside
    /// the via's span, or on a surface or unplated pad.
    off_stack: usize,
    /// Pads whose outer ring the source removed: a Signex pad keeps both.
    outer_pads: usize,
    /// Plated top-middle-bottom pads with a 0 x 0 mid size: no inner
    /// copper, so every inner ring is removed (#161).
    no_inner_pads: usize,
    /// Vias and pads given the ring of an internal plane of another net
    /// they pass, which the source never lands on (#181).
    plane_vias: usize,
    plane_pads: usize,
    /// Each internal plane's token and net.
    plane_nets: BTreeMap<String, Option<u16>>,
}

impl Rings {
    /// The board's rings, its planes' nets read from `doc`.
    pub(super) fn of(doc: &PcbDoc, names: &LayerNames) -> Self {
        let plane_nets = (names.planes.iter())
            .map(|(n, token)| (token.clone(), super::planes::plane_net(doc, *n)))
            .collect();
        Self {
            plane_nets,
            ..Self::default()
        }
    }

    /// Adds to `out` the token of every internal plane at a stack place in
    /// `span` that `out` lacks and whose net is not `net`, the item's: an
    /// item of another net, or of none, has no land on a plane (#181). The
    /// plane's own net keeps its ring: Signex restores a removed ring its
    /// net's copper meets, the plane's pour included, and a relief is
    /// drawn round the ring. True when one was added.
    fn with_planes(
        &self,
        out: &mut Vec<String>,
        names: &LayerNames,
        span: std::ops::RangeInclusive<usize>,
        net: Option<u16>,
    ) -> bool {
        let before = out.len();
        for (p, (token, is_plane)) in names.stack.iter().enumerate() {
            let plane_net = self.plane_nets.get(token).copied().flatten();
            let own = net.is_some() && plane_net == net;
            if *is_plane && !own && span.contains(&p) && !out.contains(token) {
                out.push(token.clone());
            }
        }
        out.len() > before
    }

    /// The removed rings of via `v` spanning `start` to `end`, as copper
    /// tokens in stack order.
    pub(super) fn via(
        &mut self,
        v: &apcb::Via,
        start: Layer,
        end: Layer,
        names: &LayerNames,
    ) -> Vec<String> {
        let tokens: Vec<&str> = names.stack.iter().map(|(t, _)| t.as_str()).collect();
        let at = |l: Layer| {
            names
                .copper_of(l)
                .and_then(|t| tokens.iter().position(|s| *s == t))
        };
        // None when an end is off the stack: then no ring is in the span.
        let span = match (at(start), at(end)) {
            (Some(a), Some(b)) => Some(a.min(b)..=a.max(b)),
            _ => None,
        };
        let mut out = Vec::new();
        for i in (0..32).filter(|i| v.removed_rings[*i]) {
            match at(legacy_layer(i)) {
                Some(p) if span.as_ref().is_some_and(|r| r.contains(&p)) => {
                    out.push(tokens[p].to_string())
                }
                _ => self.off_stack += 1,
            }
        }
        if !out.is_empty() {
            self.vias += 1;
            self.via_rings += out.len();
        }
        if let Some(span) = span
            && self.with_planes(&mut out, names, span, v.common.net)
        {
            self.plane_vias += 1;
        }
        out.sort_by_key(|t| tokens.iter().position(|s| s == t));
        out
    }

    /// The removed inner rings of plated through-hole pad `pad`. Inner
    /// bytes name absolute board layers on either side of the board (#176);
    /// a pad keeps its outer rings in Signex, so those are counted.
    pub(super) fn pad(&mut self, pad: &apcb::Pad, names: &LayerNames) -> Vec<String> {
        let removed: Vec<usize> = (0..32).filter(|i| pad.removed_rings[*i]).collect();
        // A pad with no inner copper (#161) has every inner ring removed,
        // on either side, whatever its own map says of inner layers.
        let last = names.stack.len().saturating_sub(1);
        if last > 1 && crate::pad_layer_sizes::no_inner_copper(pad) {
            self.no_inner_pads += 1;
            if removed.iter().any(|i| *i == 0 || *i == 31) {
                self.outer_pads += 1;
            }
            return (names.stack[1..last].iter())
                .map(|(t, _)| t.clone())
                .collect();
        }
        // A surface or unplated pad has no ring to remove: counted with the
        // rings that land nowhere.
        if pad.hole <= 0.0 || !pad.plated {
            self.off_stack += removed.len();
            return Vec::new();
        }
        if removed.iter().any(|i| *i == 0 || *i == 31) {
            self.outer_pads += 1;
        }
        let tokens: Vec<&str> = names.stack.iter().map(|(t, _)| t.as_str()).collect();
        let mut out = Vec::new();
        for i in removed.into_iter().filter(|i| *i != 0 && *i != 31) {
            match names.copper_of(legacy_layer(i)) {
                Some(t) => out.push(t.to_string()),
                None => self.off_stack += 1,
            }
        }
        if !out.is_empty() {
            self.pads += 1;
            self.pad_rings += out.len();
        }
        // A plated pad passes every layer, so every plane, on either side
        // of the board: plane tokens are absolute stack places.
        if self.with_planes(&mut out, names, 0..=last, pad.common.net) {
            self.plane_pads += 1;
        }
        out.sort_by_key(|t| tokens.iter().position(|s| s == t));
        out
    }

    /// One line for what was carried, and one per kind of ring left out.
    pub(super) fn report(&self, report: &mut Report) {
        if self.vias + self.pads > 0 {
            report.warn_detail(
                "pcb.removed_rings",
                format!(
                    "{} via ring(s) on {} via(s) and {} pad ring(s) on {} pad(s) removed in the source are removed in Signex too",
                    self.via_rings, self.vias, self.pad_rings, self.pads
                ),
                serde_json::json!({
                    "vias": self.vias, "via_rings": self.via_rings,
                    "pads": self.pads, "pad_rings": self.pad_rings,
                }),
            );
        }
        if self.off_stack > 0 {
            report.warn_detail(
                "pcb.removed_ring_off_stack",
                format!(
                    "{} removed ring(s) on a layer the board's copper stack lacks, outside a via's layers, or on a surface or unplated pad, not carried",
                    self.off_stack
                ),
                serde_json::json!({ "rings": self.off_stack }),
            );
        }
        if self.outer_pads > 0 {
            report.warn_detail(
                "pcb.removed_ring_outer_pad",
                format!(
                    "{} pad(s) with an outer ring removed in the source keep it: a Signex pad keeps its outer rings; their inner rings are carried",
                    self.outer_pads
                ),
                serde_json::json!({ "pads": self.outer_pads }),
            );
        }
        if self.plane_vias + self.plane_pads > 0 {
            report.warn_detail(
                "pcb.plane_lands_removed",
                format!(
                    "{} via(s) and {} pad(s) through an internal plane of another net have no land on it, as in the source: their ring there is removed, so the plane clears from the barrel",
                    self.plane_vias, self.plane_pads
                ),
                serde_json::json!({ "vias": self.plane_vias, "pads": self.plane_pads }),
            );
        }
        if self.no_inner_pads > 0 {
            report.warn_detail(
                "pcb.pad_no_inner_copper",
                format!(
                    "{} pad(s) with a 0 x 0 mid size in the top-middle-bottom stack mode have no inner copper: every inner ring is removed",
                    self.no_inner_pads
                ),
                serde_json::json!({ "pads": self.no_inner_pads }),
            );
        }
    }
}

#[cfg(test)]
#[path = "removed_rings_tests.rs"]
mod tests;
