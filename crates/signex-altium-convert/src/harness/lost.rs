//! Harness connections the source makes and Signex does not. Signex carries a
//! harness only through a connector, or from one sheet's port to a typed sheet
//! entry: `docs/CONVERSION.md`, "Signal harnesses".

use std::collections::HashSet;

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_harness::{HarnessConnector, HarnessEntry, side_point};
use signex_types::schematic::FALLBACK_HARNESS_TYPE;

use super::bundles::Bundles;
use super::wiring::Wiring;
use crate::geom::{PointIndex, SegmentIndex, run_ends, segments};
use crate::report::Report;
use crate::sch::{PortScope, SchOptions};

/// Every connector entry of the sheet with its connector, that one's place and
/// its own point.
fn entries(doc: &SchDoc) -> impl Iterator<Item = (usize, &HarnessConnector, &HarnessEntry, Pt)> {
    let connectors = doc.harness.connectors.iter().enumerate();
    connectors.flat_map(|(i, c)| c.entries.iter().map(move |e| (i, c, e, c.entry_point(e))))
}

/// Report each entry that a bus ends on or runs over, since a Signex entry is
/// one net, and each that touches nothing while a wire ends straight across
/// the connector: only connectors leaving right have been observed, so the
/// side of the others' entries may be read wrongly.
pub(super) fn contacts(doc: &SchDoc, bundles: &Bundles<'_>, wiring: &Wiring, report: &mut Report) {
    let buses = SegmentIndex::new(segments(&doc.buses));
    let wire_ends = PointIndex::new(run_ends(&doc.wires));
    for (i, c, e, at) in entries(doc) {
        let on_bus = !buses.at(at).is_empty();
        if on_bus {
            report.warn_detail(
                "sch.harness_bus_dropped",
                format!(
                    "bus on entry {} of harness connector {} not joined to it",
                    e.name, c.harness_type
                ),
                serde_json::json!({ "harness": c.harness_type, "entry": e.name }),
            );
        }
        let touched = on_bus
            || wiring.is_wired(at, bundles)
            || wiring.crossed(at, bundles)
            || bundles.nested_at(at, bundles.connector_class(i)).is_some();
        let across = side_point(c.location, c.size, c.side, e.distance);
        if touched || !wire_ends.has(across) {
            continue;
        }
        report.warn_detail(
            "sch.harness_entry_side",
            format!(
                "entry {} of harness connector {} touches nothing, and a wire ends on the connector's other side",
                e.name, c.harness_type
            ),
            serde_json::json!({
                "harness": c.harness_type,
                "entry": e.name,
                "side": c.side,
            }),
        );
    }
}

/// Report each entry under a line of another harness that does not end there.
/// Signex reads that harness as the one the entry goes on as, and a line moved
/// clear of the point would be drawn elsewhere.
pub(super) fn lines_over(doc: &SchDoc, bundles: &Bundles<'_>, report: &mut Report) {
    for (i, c, e, at) in entries(doc) {
        let Some(class) = bundles.passes_over(at, bundles.connector_class(i)) else {
            continue;
        };
        let over = bundles.parts(class).harness_type;
        report.warn_detail(
            "sch.harness_line_over_entry",
            format!(
                "a harness line runs over entry {} of harness connector {}; Signex joins the entry to that harness",
                e.name, c.harness_type
            ),
            serde_json::json!({
                "harness": c.harness_type,
                "entry": e.name,
                "line": over.unwrap_or(FALLBACK_HARNESS_TYPE),
            }),
        );
    }
}

/// Report each harness without a connector that joins two or more objects and
/// is not one that passes from a port to a sheet entry.
pub(super) fn bundles(doc: &SchDoc, opts: &SchOptions, bundles: &Bundles<'_>, report: &mut Report) {
    let nested: HashSet<usize> = entries(doc)
        .filter_map(|(i, _, _, at)| bundles.nested_at(at, bundles.connector_class(i)))
        .collect();
    for (class, parts) in bundles.harnesses() {
        if !parts.connectors.is_empty() {
            continue;
        }
        let ports = parts.ports.iter().map(|&i| doc.ports[i].name.trim());
        let ports: Vec<&str> = ports.collect();
        let entries = parts.entries.iter().map(|&i| &bundles.entries[i]);
        let entries: Vec<&str> = entries
            .map(|e| doc.sheet_symbols[e.symbol].entries[e.entry].name.trim())
            .collect();
        // Where ports join by name, Signex's own design check reports a port
        // that joins nothing (`harness_port_unjoined`, signex #4374).
        let told = opts.port_scope == PortScope::Global && !ports.is_empty();
        let nested = nested.contains(&class);
        let passes = !nested && !ports.is_empty() && !entries.is_empty();
        let joined = ports.len() + entries.len() + usize::from(nested);
        if joined < 2 || passes || told {
            continue;
        }
        let harness = parts.harness_type.unwrap_or(FALLBACK_HARNESS_TYPE);
        let names: Vec<&str> = entries.into_iter().chain(ports).collect();
        report.warn_detail(
            "sch.harness_not_carried",
            format!(
                "harness {harness} on sheet {} joins {} without a connector; Signex does not carry its signals",
                opts.sheet_name,
                names.join(", ")
            ),
            serde_json::json!({
                "sheet": opts.sheet_name,
                "harness": harness,
                "names": names,
            }),
        );
    }
}
