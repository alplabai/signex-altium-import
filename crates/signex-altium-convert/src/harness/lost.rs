//! Harness connections the source makes and Signex does not. Signex carries a
//! harness only through a connector, or from one sheet's port to a typed sheet
//! entry: `docs/CONVERSION.md`, "Signal harnesses".

use std::collections::HashSet;

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_harness::side_point;
use signex_types::schematic::FALLBACK_HARNESS_TYPE;

use super::bundles::{Bundles, near, on_run};
use super::names::is_wired;
use crate::report::Report;
use crate::sch::{PortScope, SchOptions};

/// Report each entry that a bus ends on or runs over: a Signex entry is one net.
pub(super) fn buses(doc: &SchDoc, report: &mut Report) {
    for c in &doc.harness.connectors {
        for e in &c.entries {
            let at = c.entry_point(e);
            if doc.buses.iter().any(|run| on_run(at, run)) {
                report.warn_detail(
                    "sch.harness_bus_dropped",
                    format!(
                        "bus on entry {} of harness connector {} not joined to it",
                        e.name, c.harness_type
                    ),
                    serde_json::json!({ "harness": c.harness_type, "entry": e.name }),
                );
            }
        }
    }
}

/// Report each entry that touches nothing while a wire ends straight across
/// the connector: only connectors leaving right are confirmed by a real file,
/// so the side of the others' entries may be read wrongly.
pub(super) fn sides(doc: &SchDoc, bundles: &Bundles<'_>, report: &mut Report) {
    let ends_at = |p: Pt| {
        let runs = doc.wires.iter();
        let mut ends = runs.flat_map(|run| [run.first(), run.last()]).flatten();
        ends.any(|end| near(*end, p))
    };
    for (i, c) in doc.harness.connectors.iter().enumerate() {
        for e in &c.entries {
            let at = c.entry_point(e);
            let touched = is_wired(doc, bundles, at)
                || bundles.nested_at(at, bundles.connector_class(i)).is_some()
                || doc.buses.iter().any(|run| on_run(at, run));
            let across = side_point(c.location, c.size, c.side, e.distance);
            if touched || !ends_at(across) {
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
}

/// Report each harness without a connector that joins two or more objects and
/// is not one that passes from a port to a sheet entry.
pub(super) fn bundles(doc: &SchDoc, opts: &SchOptions, bundles: &Bundles<'_>, report: &mut Report) {
    let connectors = &doc.harness.connectors;
    let with_connector: HashSet<usize> = (0..connectors.len())
        .map(|i| bundles.connector_class(i))
        .collect();
    let nested: HashSet<usize> = connectors
        .iter()
        .enumerate()
        .flat_map(|(i, c)| {
            let own = bundles.connector_class(i);
            let points = c.entries.iter().map(|e| c.entry_point(e));
            points.filter_map(move |at| bundles.nested_at(at, own))
        })
        .collect();
    for class in bundles.harness_classes() {
        if with_connector.contains(&class) {
            continue;
        }
        let ports = (0..bundles.ports.len()).filter(|&i| bundles.port_class(i) == class);
        let ports: Vec<&str> = ports.map(|i| doc.ports[i].name.trim()).collect();
        let entries = bundles.entries.iter().enumerate();
        let entries: Vec<&str> = entries
            .filter(|(i, _)| bundles.entry_class(*i) == class)
            .map(|(_, e)| doc.sheet_symbols[e.symbol].entries[e.entry].name.trim())
            .collect();
        // Where ports join by name, a port is reported on its own.
        let told = opts.port_scope == PortScope::Global && !ports.is_empty();
        let nested = nested.contains(&class);
        let passes = !nested && !ports.is_empty() && !entries.is_empty();
        let joined = ports.len() + entries.len() + usize::from(nested);
        if joined < 2 || passes || told {
            continue;
        }
        let harness = bundles.type_of(class).unwrap_or(FALLBACK_HARNESS_TYPE);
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
