//! Harnesses nested without end.

use altium_format::sch::{Port, Pt, SchDoc};
use altium_format::sch_harness::{HarnessConnector, HarnessEntry};
use signex_altium_convert::Report;
use signex_altium_convert::sch::convert;

use crate::support::*;

/// `n` connectors, each on the only entry of the next, and a port at the end.
fn chain(n: usize) -> SchDoc {
    let mut d = SchDoc::default();
    let link = |i: usize| HarnessConnector {
        location: Pt::new(i as f64 * 200.0, 1000.0),
        size: Pt::new(200.0, 200.0),
        side: 1,
        primary: 100.0,
        harness_type: "BUS".into(),
        entries: vec![HarnessEntry {
            name: "A".into(),
            distance: 100.0,
            harness_type: None,
        }],
    };
    d.harness.connectors = (0..n).map(link).collect();
    d.ports.push(Port {
        name: "P".into(),
        location: d.harness.connectors[n - 1].tip(),
        width: 500.0,
        harness_type: Some("BUS".into()),
        ..Default::default()
    });
    // A wire at the first connector's entry.
    d.wires
        .push(vec![Pt::new(-100.0, 900.0), Pt::new(0.0, 900.0)]);
    d
}

#[test]
fn a_long_chain_is_cut_and_reported() {
    let mut report = Report::default();
    convert(&chain(4000), &flat(), &mut report);
    assert!(codes(&report).contains(&"sch.harness_too_deep"));
}

#[test]
fn a_real_depth_is_not_cut() {
    let (out, report) = run(&chain(10), &flat());
    let name = format!("P{}", ".A".repeat(10));
    assert!(out.labels.iter().any(|l| l.text == name));
    assert_eq!(codes(&report), ["sch.harness_port_labels"]);
}
