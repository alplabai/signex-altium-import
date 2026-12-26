//! One source harness connector to Signex connectors.
//!
//! Signex spaces a connector's entries one pitch apart and puts the harness's
//! point in the middle, [`HARNESS_TIP_MM`] past the body. The source places
//! both freely, so a connector with uneven gaps becomes several, and a harness
//! wire runs from each Signex tip to the point the source used.

use std::collections::VecDeque;

use altium_format::sch_harness::{HarnessConnector as Source, HarnessEntry as SourceEntry};
use signex_types::schematic::{
    DEFAULT_HARNESS_ENTRY_PITCH_MM, HARNESS_TIP_MM, HarnessConnector, HarnessEntry, HarnessWire,
    Point,
};
use uuid::Uuid;

use crate::geom::NEAR;
use crate::sch::Frame;
use crate::units::MM_PER_MIL;

/// The narrowest body written, for a source connector shorter than the tip.
const MIN_WIDTH_MM: f64 = 1.27;

/// Drop float noise; a length off the 10 nm grid keeps its exact value, since
/// a rounded pitch would add up along the entries.
fn tidy(v: f64) -> f64 {
    let rounded = (v * 1e5).round() / 1e5;
    if (rounded - v).abs() < 1e-9 {
        rounded
    } else {
        v
    }
}

pub(super) fn wire(start: Point, end: Point) -> HarnessWire {
    HarnessWire {
        uuid: Uuid::new_v4(),
        start,
        end,
        locked: false,
    }
}

/// The entries sorted along the side and cut into evenly spaced runs.
fn even_runs(entries: &[SourceEntry]) -> Vec<Vec<&SourceEntry>> {
    let mut sorted: Vec<&SourceEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    let extends = |run: &[&SourceEntry], e: &SourceEntry| {
        let gap = e.distance - run[run.len() - 1].distance;
        gap > NEAR && (run.len() == 1 || (gap - (run[1].distance - run[0].distance)).abs() < NEAR)
    };
    let mut runs: Vec<Vec<&SourceEntry>> = Vec::new();
    for e in sorted {
        match runs.last_mut() {
            Some(run) => {
                if extends(run.as_slice(), e) {
                    run.push(e);
                } else {
                    runs.push(vec![e]);
                }
            }
            None => runs.push(vec![e]),
        }
    }
    runs
}

/// Place `out` so that its point `at`, taken at the origin, comes to `want`
/// and every entry to its one of `points` (in reverse when `backwards`), by
/// the whole micrometres Signex joins by. A point halfway between two can
/// round either way, so a tenth more or less is tried too. Returns whether all
/// of them fit.
fn settle(
    out: &mut HarnessConnector,
    at: Point,
    want: Point,
    points: &[Point],
    backwards: bool,
) -> bool {
    const NUDGES: [f64; 3] = [0.0, 1e-4, -1e-4];
    for dx in NUDGES {
        for dy in NUDGES {
            out.position = Point::new(tidy(want.x - at.x) + dx, tidy(want.y - at.y) + dy);
            let fits = points.iter().enumerate().all(|(i, p)| {
                let entry = if backwards { points.len() - 1 - i } else { i };
                out.entry_point(entry).um_key() == p.um_key()
            });
            if fits {
                return true;
            }
        }
    }
    false
}

/// The Signex connectors of `c`, and the harness wires that tie their tips to
/// the point where the source's harness leaves.
pub(super) fn convert(
    c: &Source,
    harness_type: &str,
    frame: &Frame,
) -> (Vec<HarnessConnector>, Vec<HarnessWire>) {
    // Signex turns counter-clockwise from "tip right"; on the two turns that
    // swap the flat side's ends the entries are listed backwards.
    let (rotation, backwards) = match c.side {
        0 => (180.0, true),
        2 => (90.0, false),
        3 => (270.0, true),
        _ => (0.0, false),
    };
    let sideways = c.side < 2;
    let depth = if sideways { c.size.x } else { c.size.y };
    let width = tidy((depth * MM_PER_MIL - HARNESS_TIP_MM).max(MIN_WIDTH_MM));
    let source_tip = frame.world(c.tip());

    let mut connectors = Vec::new();
    let mut wires = Vec::new();
    let mut runs = VecDeque::from(even_runs(&c.entries));
    if runs.is_empty() {
        runs.push_back(Vec::new());
    }
    while let Some(run) = runs.pop_front() {
        let pitch = match (run.first(), run.last()) {
            (Some(a), Some(b)) if run.len() > 1 => {
                tidy((b.distance - a.distance) / (run.len() - 1) as f64 * MM_PER_MIL)
            }
            _ => DEFAULT_HARNESS_ENTRY_PITCH_MM,
        };
        let mut entries: Vec<HarnessEntry> = run
            .iter()
            .map(|e| HarnessEntry {
                uuid: Uuid::new_v4(),
                name: crate::overline::name(&e.name),
            })
            .collect();
        if backwards {
            entries.reverse();
        }
        let first = if backwards {
            entries.len().saturating_sub(1)
        } else {
            0
        };
        let mut out = HarnessConnector {
            uuid: Uuid::new_v4(),
            harness_type: harness_type.to_string(),
            position: Point::ZERO,
            width,
            entry_pitch: pitch,
            rotation,
            entries,
            locked: false,
        };
        // Placed by its first entry, so every entry point is where the
        // source's signal wire ends; by its tip when it has none.
        let (at, want) = match run.first() {
            Some(e) => (out.entry_point(first), frame.world(c.entry_point(e))),
            None => (out.tip_point(), source_tip),
        };
        let points: Vec<Point> = run.iter().map(|e| frame.world(c.entry_point(e))).collect();
        if !settle(&mut out, at, want, &points, backwards) {
            if run.len() > 1 {
                for e in run.into_iter().rev() {
                    runs.push_front(vec![e]);
                }
                continue;
            }
            // Alone, it can sit in the middle of its micrometre.
            let (x, y) = want.um_key();
            let middle = Point::new(x as f64 / 1000.0, y as f64 / 1000.0);
            out.position = Point::new(middle.x - at.x, middle.y - at.y);
        }

        let tip = out.tip_point();
        let corner = if sideways {
            Point::new(source_tip.x, tip.y)
        } else {
            Point::new(tip.x, source_tip.y)
        };
        for (a, b) in [(tip, corner), (corner, source_tip)] {
            if a.um_key() != b.um_key() {
                wires.push(wire(a, b));
            }
        }
        connectors.push(out);
    }
    (connectors, wires)
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::sch::Pt;

    fn entry(distance: f64) -> SourceEntry {
        SourceEntry {
            name: format!("E{distance}"),
            distance,
            harness_type: None,
        }
    }

    #[test]
    fn runs_split_where_the_gap_changes() {
        let e: Vec<_> = [150.0, 50.0, 250.0, 450.0, 550.0].map(entry).to_vec();
        let lens: Vec<usize> = even_runs(&e).iter().map(Vec::len).collect();
        assert_eq!(lens, [3, 2]);
        // Two entries at one place never share a run.
        assert_eq!(even_runs(&[entry(50.0), entry(50.0)]).len(), 2);
        assert!(even_runs(&[]).is_empty());
    }

    #[test]
    fn a_narrow_connector_still_ties_its_tip_to_the_source_point() {
        let c = Source {
            location: Pt::new(1000.0, 1000.0),
            size: Pt::new(100.0, 100.0),
            side: 1,
            primary: 50.0,
            harness_type: "T".into(),
            entries: vec![entry(50.0)],
        };
        let frame = Frame { height: 2000.0 };
        let (cs, ws) = convert(&c, "T", &frame);
        assert_eq!(cs[0].width, MIN_WIDTH_MM);
        assert_eq!(ws.len(), 1);
        let end = ws[0].end;
        assert!((end.x - 27.94).abs() < 1e-9 && (end.y - 26.67).abs() < 1e-9);
    }
}
