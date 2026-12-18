//! The ports, sheet pins and connector entries that a harness joins, so that
//! no signal wire is added where they touch.

use std::collections::HashSet;

use altium_format::sch::SchDoc;
use signex_types::schematic::SchematicSheet;
use uuid::Uuid;

use super::bundles::Bundles;
use crate::sch::Frame;

/// `port_labels` holds the label of each of `doc`'s ports.
pub(super) fn of(
    doc: &SchDoc,
    bundles: &Bundles<'_>,
    port_labels: &[Uuid],
    frame: &Frame,
    sheet: &SchematicSheet,
) -> HashSet<Uuid> {
    let ports = port_labels.iter().enumerate();
    let ports = ports.filter(|(i, _)| bundles.harness_ends_at(bundles.ports[*i]));
    let mut out: HashSet<Uuid> = ports.map(|(_, id)| *id).collect();
    for e in &bundles.entries {
        let symbol = sheet.child_sheets.get(e.symbol);
        let pin = symbol.and_then(|s| s.pins.get(e.entry));
        if let Some(pin) = pin.filter(|_| bundles.harness_ends_at(e.at)) {
            out.insert(pin.uuid);
        }
    }
    let connectors = doc.harness.connectors.iter();
    let nested: HashSet<(i64, i64)> = connectors
        .flat_map(|c| c.entries.iter().map(|e| c.entry_point(e)))
        .filter(|at| bundles.harness_ends_at(*at))
        .map(|at| frame.world(at).um_key())
        .collect();
    for c in &sheet.harness.connectors {
        let entries = c.entries.iter().enumerate();
        let entries = entries.filter(|(i, _)| nested.contains(&c.entry_point(*i).um_key()));
        out.extend(entries.map(|(_, e)| e.uuid));
    }
    out
}
