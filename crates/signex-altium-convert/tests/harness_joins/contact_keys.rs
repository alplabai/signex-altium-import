//! Objects that touch without a wire, on grids where a point lies halfway
//! between two micrometres.

use altium_format::sch::{Component, Pin, PowerPort, Pt, SchDoc, Text};
use altium_format::sch_harness::{HarnessConnector, HarnessEntry};
use signex_altium_convert::sch::SchOptions;
use signex_types::schematic::{Point, SchematicSheet, SymbolTransform};

use crate::support::*;

/// A part with one pin, whose hot end is at `hot`, the pin pointing to the
/// quarter turn `turns` and the part placed at `orientation`, or mirrored.
fn part(name: &str, hot: Pt, turns: u8, orientation: u8, mirrored: bool) -> Component {
    let (dx, dy) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][usize::from(turns)];
    Component {
        lib_reference: name.into(),
        part_count: 1,
        current_part_id: 1,
        unique_id: name.into(),
        location: Pt::new(hot.x - 300.0 * dx + 70.0, hot.y - 300.0 * dy - 30.0),
        orientation,
        mirrored,
        designator: Some(Text {
            text: name.into(),
            ..Default::default()
        }),
        pins: vec![Pin {
            designator: "1".into(),
            location: Pt::new(hot.x - 200.0 * dx, hot.y - 200.0 * dy),
            length: 200.0,
            rotation: turns,
            owner_part_id: 1,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// The pins of the sheet, where Signex draws them.
fn pins(sheet: &SchematicSheet) -> Vec<Point> {
    let on = |s: &signex_types::schematic::Symbol| {
        let t = SymbolTransform::from_symbol(s);
        let lib = sheet.body_of(s).unwrap();
        let pins = lib.pins.iter().map(|p| t.apply(p.pin.position));
        pins.collect::<Vec<_>>()
    };
    sheet.symbols.iter().flat_map(on).collect()
}

/// Whether a wire ends on the micrometre of `p`. Signex joins a pin only
/// there, and [`Nets`] takes two objects on one micrometre for joined.
fn wire_ends_at(sheet: &SchematicSheet, p: Point) -> bool {
    let key = p.um_key();
    let mut wires = sheet.wires.iter();
    wires.any(|w| w.start.um_key() == key || w.end.um_key() == key)
}

#[test]
fn a_pin_on_an_entry_is_joined_on_every_grid() {
    let mut split = Vec::new();
    for side in 0..4u8 {
        for step in 0..40u8 {
            let offset = f64::from(step) * 2.5;
            let source = |i: u8| HarnessEntry {
                name: format!("E{i}"),
                distance: f64::from(i) * 52.5,
                harness_type: None,
            };
            let c = HarnessConnector {
                location: Pt::new(1000.0 + offset, 5000.0 + offset),
                size: Pt::new(600.0, 600.0),
                side,
                primary: 152.5,
                harness_type: "BUS".into(),
                entries: (1..5).map(source).collect(),
            };
            let points: Vec<Pt> = c.entries.iter().map(|e| c.entry_point(e)).collect();
            let parts = points.iter().enumerate();
            let parts = parts.map(|(i, p)| part(&format!("R{i}"), *p, side, step % 4, step > 20));
            let mut d = SchDoc {
                components: parts.collect(),
                ..Default::default()
            };
            d.harness.connectors.push(c);
            let out = sheet(&d, &SchOptions::default());
            let nets = Nets::of(&[&out]);
            for (i, pin) in pins(&out).into_iter().enumerate() {
                let at = entry(&out, &format!("E{}", i + 1));
                if !nets.joined((0, pin), (0, at)) || !wire_ends_at(&out, pin) {
                    split.push((side, offset, i));
                }
            }
        }
    }
    assert!(split.is_empty(), "{} apart: {split:?}", split.len());
}

#[test]
fn a_wire_that_ends_on_a_pin_is_joined_on_every_grid() {
    let mut split = Vec::new();
    for step in 0..40u8 {
        for turns in 0..4u8 {
            let p = Pt::new(
                3000.0 + f64::from(step) * 2.5,
                4000.0 - f64::from(step) * 7.5,
            );
            let d = SchDoc {
                components: vec![part("A", p, turns, step % 4, step % 3 == 0)],
                wires: vec![vec![p, Pt::new(0.0, 0.0)]],
                ..Default::default()
            };
            let out = sheet(&d, &SchOptions::default());
            let far = out.wires[0].end;
            let pin = pins(&out)[0];
            if !Nets::of(&[&out]).joined((0, pin), (0, far)) || !wire_ends_at(&out, pin) {
                split.push((step, turns));
            }
        }
    }
    assert!(split.is_empty(), "{} apart: {split:?}", split.len());
}

#[test]
fn pins_tip_to_tip_and_a_label_on_a_pin_are_joined_on_every_grid() {
    let mut split = Vec::new();
    for step in 0..40u8 {
        for turns in 0..4u8 {
            let p = Pt::new(
                3000.0 + f64::from(step) * 2.5,
                4000.0 - f64::from(step) * 7.5,
            );
            let other = part("B", p, (turns + 2) % 4, turns, step % 2 == 0);
            let mut d = SchDoc {
                components: vec![part("A", p, turns, step % 4, step % 3 == 0), other],
                ..Default::default()
            };
            let apart = |d: &SchDoc| {
                let out = sheet(d, &SchOptions::default());
                let pins = pins(&out);
                let label = out.labels.first().map(|l| l.position);
                let other = label.unwrap_or(pins[pins.len() - 1]);
                let wired = [pins[0], other].iter().all(|p| wire_ends_at(&out, *p));
                !wired || !Nets::of(&[&out]).joined((0, pins[0]), (0, other))
            };
            if apart(&d) {
                split.push((step, turns, "pin"));
            }
            d.components.pop();
            d.net_labels.push(Text {
                text: "N".into(),
                location: p,
                ..Default::default()
            });
            if apart(&d) {
                split.push((step, turns, "label"));
            }
            d.net_labels.clear();
            d.power_ports.push(PowerPort {
                text: "S".into(),
                location: p,
                unique_id: "PWR1".into(),
                ..Default::default()
            });
            if apart(&d) {
                split.push((step, turns, "power port"));
            }
        }
    }
    assert!(split.is_empty(), "{} apart: {split:?}", split.len());
}
