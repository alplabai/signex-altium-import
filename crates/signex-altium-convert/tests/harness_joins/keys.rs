//! Signex joins points by whole micrometres.

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_harness::{HarnessConnector, HarnessEntry};
use signex_altium_convert::sch::SchOptions;

use crate::support::*;

/// A connector `offset` mils off the 100 mil grid, a wire to each entry and a
/// harness line to its point.
fn offset_sheet(side: u8, offset: f64) -> SchDoc {
    let entry = |i: u8| HarnessEntry {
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
        entries: (1..5).map(entry).collect(),
    };
    let away = Pt::new(0.0, 0.0);
    let wires = c.entries.iter().map(|e| vec![away, c.entry_point(e)]);
    let mut d = SchDoc {
        wires: wires.collect(),
        ..Default::default()
    };
    d.harness.wires.push(vec![away, c.tip()]);
    d.harness.connectors.push(c);
    d
}

#[test]
fn entries_and_tips_are_where_their_lines_end() {
    // Steps of 2.5 mil fall halfway between two micrometres.
    let mut missed = 0;
    for side in 0..4u8 {
        for step in 0..40u8 {
            let d = offset_sheet(side, f64::from(step) * 2.5);
            let out = sheet(&d, &SchOptions::default());
            let connectors = &out.harness.connectors;
            let points: Vec<_> = connectors
                .iter()
                .flat_map(|c| (0..c.entries.len()).map(|i| c.entry_point(i).um_key()))
                .collect();
            assert_eq!(points.len(), 4);
            let loose = |w: &&signex_types::schematic::Wire| !points.contains(&w.end.um_key());
            missed += out.wires.iter().filter(loose).count();
            for c in connectors {
                let tip = c.tip_point().um_key();
                let ends = |w: &signex_types::schematic::HarnessWire| {
                    w.start.um_key() == tip || w.end.um_key() == tip
                };
                missed += usize::from(!out.harness.wires.iter().any(ends));
            }
        }
    }
    assert_eq!(missed, 0, "entries or tips beside their lines");
}
