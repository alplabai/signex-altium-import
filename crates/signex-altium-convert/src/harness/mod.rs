//! Signal harnesses of a sheet. How Signex joins them, and why a flat design
//! needs labels: `docs/CONVERSION.md`, "Signal harnesses".

mod bundles;
mod connector;
mod definitions;
mod names;

use std::collections::BTreeSet;

use altium_format::sch::{Pt, SchDoc};
use signex_types::schematic::{
    FALLBACK_HARNESS_TYPE, HAlign, Label, LabelType, SCHEMATIC_TEXT_MM, SchematicSheet, VAlign,
};
use uuid::Uuid;

use crate::report::Report;
use crate::sch::{Frame, PortScope, SchOptions};
use bundles::{Bundles, near, on_run};

pub use definitions::definitions;
pub use names::port_signal_names;

/// Fill `sheet.harness`, and join a flat design's harness ports. The sheet's
/// child sheets must be converted already, in the order of `doc`'s.
pub(crate) fn convert(
    doc: &SchDoc,
    opts: &SchOptions,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    if let Some(why) = &doc.additional_unreadable {
        report.warn(
            "sch.additional_unreadable",
            format!("harnesses not imported, their stream cannot be read: {why}"),
        );
    }
    let typed = doc.ports.iter().any(|p| p.harness_type.is_some())
        || doc
            .sheet_symbols
            .iter()
            .flat_map(|s| &s.entries)
            .any(|e| e.harness_type.is_some());
    if doc.harness.is_empty() && !typed {
        return;
    }
    let bundles = Bundles::new(doc);
    connectors(doc, frame, sheet, report);
    for run in &doc.harness.wires {
        for s in run.windows(2) {
            sheet
                .harness
                .wires
                .push(connector::wire(frame.world(s[0]), frame.world(s[1])));
        }
    }
    sheet_entries(&bundles, sheet, report);
    ports(doc, &bundles, frame, sheet, report);
    if opts.port_scope == PortScope::Global {
        global_signals(doc, opts, &bundles, frame, sheet, report);
    }
}

fn connectors(doc: &SchDoc, frame: &Frame, sheet: &mut SchematicSheet, report: &mut Report) {
    for c in &doc.harness.connectors {
        let harness_type = if c.harness_type.is_empty() {
            report.warn(
                "sch.harness_type_missing",
                format!("harness object without a type imported as {FALLBACK_HARNESS_TYPE}"),
            );
            FALLBACK_HARNESS_TYPE
        } else {
            c.harness_type.as_str()
        };
        let (connectors, wires) = connector::convert(c, harness_type, frame);
        if connectors.len() > 1 {
            report.warn_detail(
                "sch.harness_connector_split",
                format!(
                    "harness connector {harness_type} with unevenly spaced entries imported as several connectors on one harness"
                ),
                serde_json::json!({ "harness": harness_type, "connectors": connectors.len() }),
            );
        }
        sheet.harness.connectors.extend(connectors);
        sheet.harness.wires.extend(wires);
    }
}

/// Sheet entries keep their type; one on a harness that does not say its type
/// takes the harness's, or Signex would not join it.
fn sheet_entries(bundles: &Bundles<'_>, sheet: &mut SchematicSheet, report: &mut Report) {
    for (i, e) in bundles.entries.iter().enumerate() {
        let class = bundles.entry_class(i);
        if !bundles.is_harness(class) {
            continue;
        }
        let Some(pin) = sheet
            .child_sheets
            .get(e.symbol)
            .and_then(|s| s.pins.get(e.entry))
            .map(|p| p.uuid)
        else {
            continue;
        };
        let harness_type = bundles.entry_type(i).or_else(|| bundles.type_of(class));
        if harness_type.is_none() {
            report.warn(
                "sch.harness_type_missing",
                format!("harness object without a type imported as {FALLBACK_HARNESS_TYPE}"),
            );
        }
        sheet.harness.entry_types.insert(
            pin,
            harness_type.unwrap_or(FALLBACK_HARNESS_TYPE).to_string(),
        );
    }
}

/// Signex has no type on a port: the port is a label on a harness wire, and
/// its type is that of the connectors and sheet entries on the same harness.
fn ports(
    doc: &SchDoc,
    bundles: &Bundles<'_>,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    for (i, port) in doc.ports.iter().enumerate() {
        let class = bundles.port_class(i);
        if !bundles.is_harness(class) {
            continue;
        }
        let at = bundles.ports[i];
        // A port dropped straight on a tip or a sheet entry needs a wire to
        // lie on; a zero-length one leaves the drawing as it was.
        if bundles.port_is_joined(i) && !doc.harness.wires.iter().any(|run| on_run(at, run)) {
            let p = frame.world(at);
            sheet.harness.wires.push(connector::wire(p, p));
        }
        let Some(wanted) = port.harness_type.as_deref() else {
            continue;
        };
        let mut kept: BTreeSet<&str> = bundles.connector_types(class);
        for k in 0..bundles.entries.len() {
            if bundles.entry_class(k) == class {
                // An untyped entry took the bundle's type above.
                kept.extend(bundles.entry_type(k).or_else(|| bundles.type_of(class)));
            }
        }
        if !kept.contains(wanted) {
            report.warn_detail(
                "sch.harness_port_type_dropped",
                format!("harness type {wanted} of port {} not kept", port.name),
                serde_json::json!({ "port": port.name, "harness": wanted }),
            );
        }
    }
}

/// Signex joins a harness port only with the sheet entry of its parent sheet.
/// Where ports join by name instead, each signal of the port gets a global
/// label at its entry, so its net stays one net across the sheets.
fn global_signals(
    doc: &SchDoc,
    opts: &SchOptions,
    bundles: &Bundles<'_>,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    for (i, port) in doc.ports.iter().enumerate() {
        let class = bundles.port_class(i);
        if !bundles.is_harness(class) || port.name.trim().is_empty() {
            continue;
        }
        let leaves = bundles.leaves(class);
        if leaves.is_empty() || leaves.iter().any(|l| l.through) {
            report.warn_detail(
                "sch.harness_port_unjoined",
                format!(
                    "harness port {}: signals without a connector on this sheet are not joined to the other sheets",
                    port.name
                ),
                serde_json::json!({ "port": port.name }),
            );
        }
        let mut labelled = 0;
        for (path, points) in names::by_path(&leaves) {
            let Some(at) = points.iter().copied().find(|p| names::is_wired(doc, *p)) else {
                continue; // no net here to join
            };
            let key = names::signal_key(&port.name, path);
            let text = opts.harness_net_names.get(&key).cloned().unwrap_or(key);
            sheet.labels.push(signal_label(text, at, doc, frame));
            labelled += 1;
        }
        if labelled > 0 {
            report.warn_detail(
                "sch.harness_port_labels",
                format!(
                    "harness port {}: global labels added at its entries to join them across sheets",
                    port.name
                ),
                serde_json::json!({ "port": port.name, "labels": labelled }),
            );
        }
    }
}

fn signal_label(text: String, at: Pt, doc: &SchDoc, frame: &Frame) -> Label {
    let side = doc
        .harness
        .connectors
        .iter()
        .find(|c| c.entries.iter().any(|e| near(c.entry_point(e), at)))
        .map_or(1, |c| c.side);
    Label {
        font_family: None,
        locked: false,
        uuid: Uuid::new_v4(),
        text,
        position: frame.world(at),
        rotation: connector::label_rotation(side),
        label_type: LabelType::Global,
        shape: "passive".into(),
        font_size: SCHEMATIC_TEXT_MM,
        justify: HAlign::Left,
        justify_v: VAlign::Bottom,
        unknown_columns: Default::default(),
    }
}
