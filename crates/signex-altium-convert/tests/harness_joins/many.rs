//! Large inputs take time in proportion to their size. The limits are far
//! above what an unoptimised build needs, and far below what a search of
//! everything for everything takes.

use std::time::{Duration, Instant};

use altium_format::harness_file::{HarnessDef, HarnessFile};
use altium_format::sch::{Port, Pt, SchDoc};
use altium_format::sch_harness::{HarnessConnector, HarnessEntry};
use signex_altium_convert::Report;
use signex_altium_convert::harness::definitions;
use signex_altium_convert::sch::{SchOptions, convert};

use crate::support::flat;

const LIMIT: Duration = Duration::from_secs(20);

#[test]
fn a_definition_with_many_entries() {
    let start = Instant::now();
    let entries: Vec<String> = (0..100_000).map(|i| format!("E{i}")).collect();
    let file = HarnessFile {
        definitions: vec![HarnessDef {
            name: "BUS".into(),
            entries,
        }],
        unread: 0,
    };
    let files = [("S".to_string(), file)];
    let defs = definitions(&files, [], &mut Report::default());
    assert_eq!(defs[0].entries.len(), 100_000);
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
}

#[test]
fn a_sheet_with_many_harness_lines() {
    let start = Instant::now();
    let line = |i: u32| {
        let p = Pt::new(f64::from(i % 200) * 10.0, f64::from(i / 200) * 10.0);
        vec![p, Pt::new(p.x + 5.0, p.y)]
    };
    let mut d = SchDoc::default();
    d.harness.wires = (0..30_000).map(line).collect();
    let out = convert(&d, &SchOptions::default(), &mut Report::default());
    assert_eq!(out.harness.wires.len(), 30_000);
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
}

#[test]
fn many_ports_on_a_harness_with_many_entries() {
    let start = Instant::now();
    let entry = |i: u32| HarnessEntry {
        name: format!("E{i}"),
        distance: f64::from(i) * 10.0 + 10.0,
        harness_type: None,
    };
    let c = HarnessConnector {
        location: Pt::new(1000.0, 5000.0),
        size: Pt::new(600.0, 2020.0),
        side: 1,
        primary: 100.0,
        harness_type: "BUS".into(),
        entries: (0..200).map(entry).collect(),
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
        ports: (0..200).map(port).collect(),
        ..Default::default()
    };
    d.harness.connectors.push(c);
    let out = convert(&d, &flat(), &mut Report::default());
    // One label for each port, and one for each of its signals.
    assert_eq!(out.labels.len(), 200 + 200 * 200);
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
}
