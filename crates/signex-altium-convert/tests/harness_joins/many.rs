//! Large inputs take time in proportion to their size. Each test compares a
//! large input with a small one on the same machine, so a slow or loaded one
//! changes both times. A search of everything for everything takes the square
//! of the growth.

use std::time::{Duration, Instant};

use altium_format::harness_file::{HarnessDef, HarnessFile};
use altium_format::sch::{Port, Pt, SchDoc};
use altium_format::sch_harness::{HarnessConnector, HarnessEntry};
use signex_altium_convert::Report;
use signex_altium_convert::harness::definitions;
use signex_altium_convert::sch::{SchOptions, convert};

use crate::support::flat;

/// How often the two are measured before the large one counts as too slow.
const TRIES: usize = 5;

/// Check that `run(large)`, `growth` times the work of `run(small)`, takes
/// less than three times `growth` times as long. The least times are compared,
/// since other work on the machine only adds to one.
fn in_proportion(small: u32, large: u32, growth: u32, run: impl Fn(u32) -> Duration) {
    let (mut short, mut long) = (Duration::MAX, Duration::MAX);
    for _ in 0..TRIES {
        for _ in 0..3 {
            short = short.min(run(small));
        }
        long = long.min(run(large));
        if long < short * growth * 3 {
            return;
        }
    }
    panic!("{growth} times the work took {long:?}, once {short:?}");
}

#[test]
fn a_definition_with_many_entries() {
    in_proportion(12_500, 100_000, 8, |count| {
        let entries: Vec<String> = (0..count).map(|i| format!("E{i}")).collect();
        let file = HarnessFile {
            definitions: vec![HarnessDef {
                name: "BUS".into(),
                entries,
            }],
            unread: 0,
        };
        let files = [("S".to_string(), file)];
        let start = Instant::now();
        let defs = definitions(&files, [], &mut Report::default());
        let time = start.elapsed();
        assert_eq!(defs[0].entries.len(), count as usize);
        time
    });
}

#[test]
fn a_sheet_with_many_harness_lines() {
    in_proportion(3_750, 30_000, 8, |count| {
        let line = |i: u32| {
            let p = Pt::new(f64::from(i % 200) * 10.0, f64::from(i / 200) * 10.0);
            vec![p, Pt::new(p.x + 5.0, p.y)]
        };
        let mut d = SchDoc::default();
        d.harness.wires = (0..count).map(line).collect();
        let start = Instant::now();
        let out = convert(&d, &SchOptions::default(), &mut Report::default());
        let time = start.elapsed();
        assert_eq!(out.harness.wires.len(), count as usize);
        time
    });
}

#[test]
fn many_ports_on_a_harness_with_many_entries() {
    // Eight times the ports and the entries: 64 times the labels.
    in_proportion(25, 200, 64, |count| {
        let entry = |i: u32| HarnessEntry {
            name: format!("E{i}"),
            distance: f64::from(i) * 10.0 + 10.0,
            harness_type: None,
        };
        let c = HarnessConnector {
            location: Pt::new(1000.0, 5000.0),
            size: Pt::new(600.0, f64::from(count) * 10.0 + 20.0),
            side: 1,
            primary: 100.0,
            harness_type: "BUS".into(),
            entries: (0..count).map(entry).collect(),
        };
        let port = |i: u32| Port {
            name: format!("P{i}"),
            location: c.tip(),
            width: 500.0,
            harness_type: Some("BUS".into()),
            ..Default::default()
        };
        let points = c.entries.iter().map(|e| c.entry_point(e));
        let mut d = SchDoc {
            wires: points.map(|p| vec![Pt::new(800.0, p.y), p]).collect(),
            ports: (0..count).map(port).collect(),
            ..Default::default()
        };
        d.harness.connectors.push(c);
        let start = Instant::now();
        let out = convert(&d, &flat(), &mut Report::default());
        let time = start.elapsed();
        // One label for each port, and one for each of its signals.
        let count = count as usize;
        assert_eq!(out.labels.len(), count + count * count);
        time
    });
}
