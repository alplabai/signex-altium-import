//! Altium connects anything that merely touches: a power port dropped on a
//! pin, two pins tip to tip, a label on a pin. Signex connects only through
//! wires. Each such bare contact gets a zero-length wire, which keeps the
//! drawing exact and the connection real.

use std::collections::{BTreeMap, HashSet};

use altium_format::sch::Pt;
use signex_types::schematic::{Point, SchematicSheet, SymbolTransform, Wire};
use uuid::Uuid;

use crate::geom::SegmentIndex;

/// Two points this close (mm) are one point of the source. They can still
/// round to two micrometres: a point on the 2.5 mil grid is halfway between.
const SAME: f64 = 2e-4;

/// Add the wires. The objects `on_harness` are joined by their harness instead.
pub(crate) fn bridge(sheet: &mut SchematicSheet, on_harness: &HashSet<Uuid>) {
    // By the whole micrometres Signex joins by: the point and what touches it.
    let mut touches: BTreeMap<(i64, i64), (Point, usize)> = BTreeMap::new();
    let mut touch = |p: Point| touches.entry(p.um_key()).or_insert((p, 0)).1 += 1;
    for sym in &sheet.symbols {
        let Some(lib) = sheet.lib_symbols.get(&sym.lib_id) else {
            continue;
        };
        let t = SymbolTransform::from_symbol(sym);
        for lp in lib
            .pins
            .iter()
            .filter(|p| p.unit == 0 || p.unit == sym.unit)
        {
            touch(t.apply(lp.pin.position));
        }
    }
    let labels = sheet.labels.iter().map(|l| (l.uuid, l.position));
    let sheet_pins = sheet
        .child_sheets
        .iter()
        .flat_map(|c| c.pins.iter().map(|p| (p.uuid, p.position)));
    let harness_entries = sheet.harness.connectors.iter().flat_map(|c| {
        let entries = c.entries.iter().enumerate();
        entries.map(|(i, e)| (e.uuid, c.entry_point(i)))
    });
    labels
        .chain(sheet_pins)
        .chain(harness_entries)
        .filter(|(id, _)| !on_harness.contains(id))
        .for_each(|(_, p)| touch(p));
    // A wire that ends at such an object joins it only on its micrometre.
    for p in sheet.wires.iter().flat_map(|w| [w.start, w.end]) {
        touches.entry(p.um_key()).or_insert((p, 0));
    }

    let wires = sheet.wires.iter().enumerate();
    let wires = wires.map(|(i, w)| (i, (pt(w.start), pt(w.end))));
    let wires = SegmentIndex::with_reach(wires, 1e-4);
    let mut bridges = Vec::new();
    for (key, (p, n)) in &touches {
        if *n >= 2 && wires.at(pt(*p)).is_empty() {
            let at = saved_at(*p, *key);
            bridges.push((at, at));
        }
        // The neighbours after `key`, so that each pair is seen once.
        for (dx, dy) in [(0, 1), (1, -1), (1, 0), (1, 1)] {
            let next = (key.0 + dx, key.1 + dy);
            let same = |(q, m): &(Point, usize)| n + m > 0 && (p.x - q.x).hypot(p.y - q.y) < SAME;
            if touches.get(&next).is_some_and(same) {
                bridges.push((middle(*key), middle(next)));
            }
        }
    }
    bridges.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    for (start, end) in bridges {
        sheet.wires.push(Wire {
            uuid: Uuid::new_v4(),
            start,
            end,
            ..Default::default()
        });
    }
}

fn middle(key: (i64, i64)) -> Point {
    Point::new(key.0 as f64 / 1000.0, key.1 as f64 / 1000.0)
}

/// `p`, or the middle of its micrometre `key` when saving `p`, in whole
/// nanometres, would move it into the next one.
fn saved_at(p: Point, key: (i64, i64)) -> Point {
    let nm = |v: f64| (v * 1e6).round() / 1e6;
    if Point::new(nm(p.x), nm(p.y)).um_key() == key {
        p
    } else {
        middle(key)
    }
}

fn pt(p: Point) -> Pt {
    Pt::new(p.x, p.y)
}
