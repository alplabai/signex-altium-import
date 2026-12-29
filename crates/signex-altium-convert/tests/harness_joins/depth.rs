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

/// The walk over nested harnesses stops at its depth limit, so a chain far
/// past it converts and the cut is reported; nothing is added for the port
/// on a flat design (#119).
#[test]
fn a_long_chain_converts() {
    let mut report = Report::default();
    let sheet = convert(&chain(4000), &flat(), &mut report);
    assert!(codes(&report).contains(&"sch.harness_too_deep"));
    assert_eq!(sheet.labels.len(), 1);
    assert_eq!(sheet.labels[0].text, "P");
}

/// #119: a port at the end of a real nesting depth stays the one label of
/// the sheet; Signex joins its signals by the entry path itself.
#[test]
fn a_real_depth_adds_no_label() {
    let (out, report) = run(&chain(10), &flat());
    let texts: Vec<&str> = out.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["P"]);
    assert!(codes(&report).is_empty(), "{report}");
}
