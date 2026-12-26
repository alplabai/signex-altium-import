//! Signal harnesses of a sheet. How Signex joins them, and why a flat design
//! needs labels: `docs/CONVERSION.md`, "Signal harnesses".

mod bundles;
mod connector;
mod definitions;
mod entry_names;
mod junctions;
mod labels;
mod lost;
mod members;
mod names;
mod stubs;
mod wiring;

use std::collections::{BTreeSet, HashMap, HashSet};

use altium_format::sch::{Pt, SchDoc};
use signex_types::schematic::{FALLBACK_HARNESS_TYPE, SchematicSheet};

use crate::report::Report;
use crate::sch::{Frame, PortScope, SchOptions, junction};
use bundles::Bundles;
use uuid::Uuid;
use wiring::Wiring;

pub use definitions::definitions;
pub use entry_names::entry_names;
pub use names::port_signal_names;

/// Fill `sheet.harness`, and join a flat design's harness ports. The sheet's
/// child sheets must be converted already, in the order of `doc`'s, and so
/// must its ports: `port_labels`. Returns the labels, sheet pins and connector
/// entries that a harness joins, where no signal wire belongs.
pub(crate) fn convert(
    doc: &SchDoc,
    opts: &SchOptions,
    frame: &Frame,
    port_labels: &[Uuid],
    added: &[Pt],
    sheet: &mut SchematicSheet,
    report: &mut Report,
) -> HashSet<Uuid> {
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
        return HashSet::new();
    }
    // Empty when no entry of the project needs another name, which this sheet
    // then does not either, or when the sheet is alone.
    let own;
    let renamed = if opts.harness_entry_names.is_empty() {
        own = entry_names([doc]);
        &own
    } else {
        &opts.harness_entry_names
    };
    let bundles = Bundles::new(doc, renamed);
    let wiring = Wiring::new(doc, &bundles, added);
    connectors(doc, &bundles, frame, sheet, report);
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
    lost::bundles(doc, opts, &bundles, report);
    lost::contacts(doc, &bundles, &wiring, report);
    lost::lines_over(doc, &bundles, report);
    junctions::crossings(doc, &bundles, &wiring, frame, report);
    let dots = junctions::missing(doc, &bundles, &wiring);
    for at in &dots {
        sheet.junctions.push(junction(frame.world(*at)));
    }
    if opts.port_scope == PortScope::Global {
        // Every junction written besides the source's: the sheet's (#28) and
        // the entries'.
        let written = [added, &dots[..]].concat();
        let placer = labels::Placer::new(doc, &bundles, &wiring, &written, frame, sheet);
        global_signals(doc, opts, &bundles, &wiring, placer, sheet, report);
    }
    members::of(doc, &bundles, port_labels, frame, sheet)
}

fn connectors(
    doc: &SchDoc,
    bundles: &Bundles<'_>,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    for (c, names) in doc.harness.connectors.iter().zip(&bundles.names) {
        let harness_type = if c.harness_type.is_empty() {
            report.warn(
                "sch.harness_type_missing",
                format!("harness object without a type imported as {FALLBACK_HARNESS_TYPE}"),
            );
            FALLBACK_HARNESS_TYPE
        } else {
            c.harness_type.as_str()
        };
        let mut c = c.clone();
        for (e, name) in c.entries.iter_mut().zip(names) {
            if e.name == *name {
                continue;
            }
            report.warn_detail(
                "sch.harness_entry_renamed",
                format!(
                    "entry {:?} of harness connector {harness_type} renamed {name}: Signex would join it to another harness signal",
                    e.name
                ),
                serde_json::json!({
                    "harness": harness_type,
                    "entry": e.name,
                    "written": name,
                }),
            );
            e.name.clone_from(name);
        }
        let (connectors, wires) = connector::convert(&c, harness_type, frame);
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
        let harness_type = bundles
            .entry_type(i)
            .or_else(|| bundles.parts(class).harness_type);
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
    for (_, parts) in bundles.harnesses() {
        let mut kept: BTreeSet<&str> = parts.connector_types.clone();
        for &k in &parts.entries {
            // An untyped entry took the bundle's type above.
            kept.extend(bundles.entry_type(k).or(parts.harness_type));
        }
        for &i in &parts.ports {
            let (port, at) = (&doc.ports[i], bundles.ports[i]);
            // A port dropped straight on a tip or a sheet entry needs a wire
            // to lie on; a zero-length one leaves the drawing as it was.
            if bundles.port_is_joined(i) && !bundles.on_line(at) {
                let p = frame.world(at);
                sheet.harness.wires.push(connector::wire(p, p));
            }
            let Some(wanted) = port.harness_type.as_deref() else {
                continue;
            };
            if !kept.contains(wanted) {
                report.warn_detail(
                    "sch.harness_port_type_dropped",
                    format!("harness type {wanted} of port {} not kept", port.name),
                    serde_json::json!({ "port": port.name, "harness": wanted }),
                );
            }
        }
    }
}

/// The signals of one bundle, for the ports on it.
struct Signals {
    /// Whether some of them have no connector here.
    through: bool,
    too_deep: bool,
    /// Each path that has a net, with its entries on it.
    wired: Vec<(Vec<String>, Vec<Pt>)>,
}

impl Signals {
    fn of(class: usize, bundles: &Bundles<'_>, wiring: &Wiring) -> Self {
        let leaves = bundles.leaves(class);
        let mut wired = Vec::new();
        for (path, mut points) in names::by_path(&leaves) {
            points.retain(|p| wiring.is_wired(*p, bundles));
            if !points.is_empty() {
                wired.push((path.to_vec(), points));
            }
        }
        Self {
            through: leaves.is_empty() || leaves.iter().any(|l| l.through),
            too_deep: leaves.iter().any(|l| l.too_deep),
            wired,
        }
    }
}

/// Signex joins a harness port only with the sheet entry of its parent sheet.
/// Where ports join by name instead, each signal of the port gets a global
/// label, so its net stays one net across the sheets.
fn global_signals(
    doc: &SchDoc,
    opts: &SchOptions,
    bundles: &Bundles<'_>,
    wiring: &Wiring,
    mut placer: labels::Placer<'_>,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    // Empty when nothing in the project needs another name than `PORT.ENTRY`,
    // which this sheet then does not either, or when the sheet is alone.
    let own;
    let signal_names = if opts.harness_net_names.is_empty() {
        own = names::sheet_signal_names(doc);
        &own
    } else {
        &opts.harness_net_names
    };
    let mut by_class: HashMap<usize, Signals> = HashMap::new();
    for (i, port) in doc.ports.iter().enumerate() {
        let class = bundles.port_class(i);
        if !bundles.is_harness(class) || port.name.trim().is_empty() {
            continue;
        }
        let signals = by_class
            .entry(class)
            .or_insert_with(|| Signals::of(class, bundles, wiring));
        if signals.through {
            report.warn_detail(
                "sch.harness_port_unjoined",
                format!(
                    "harness port {}: signals without a connector on this sheet are not joined to the other sheets",
                    port.name
                ),
                serde_json::json!({ "port": port.name }),
            );
        }
        if signals.too_deep {
            report.warn_detail(
                "sch.harness_too_deep",
                format!(
                    "harness port {}: harnesses nested too deep not followed",
                    port.name
                ),
                serde_json::json!({ "port": port.name }),
            );
        }
        for (path, points) in &signals.wired {
            let plain = names::fallback(&port.name, path);
            let name = signal_names.get(&names::signal_key(&port.name, path));
            let text = name.cloned().unwrap_or_else(|| plain.clone());
            if names::is_numbered(&text, &plain) {
                report.warn_detail(
                    "sch.harness_name_changed",
                    format!("harness signal {plain} named {text}: another net has its name"),
                    serde_json::json!({ "port": port.name, "name": plain, "written": text }),
                );
            }
            placer.name_net(text, points, sheet, report);
        }
        if !signals.wired.is_empty() {
            report.warn_detail(
                "sch.harness_port_labels",
                format!(
                    "harness port {}: its signals joined across sheets by global labels",
                    port.name
                ),
                serde_json::json!({ "port": port.name, "labels": signals.wired.len() }),
            );
        }
    }
    placer.label_crossings(report);
}
