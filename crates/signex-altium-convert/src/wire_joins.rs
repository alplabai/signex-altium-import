//! Joins on the middle of a wire (#28). The source joins a wire's end or
//! bend point, a shown pin's electrical end and a power port's point to any
//! wire that runs through it, with or without a junction; Signex joins
//! wires only end to end or at a junction. Each such point the source has
//! no junction at gets one. A plain crossing, where neither wire has a
//! point, gets none. Rules: `docs/CONVERSION.md`, "Schematic".

use altium_format::sch::{Pt, SchDoc};
use signex_types::schematic::SchematicSheet;

use crate::geom::{PointIndex, Segment, SegmentIndex, directions, near, segments};
use crate::report::Report;
use crate::sch::{Frame, junction};

/// A point that needs a junction, and what lies there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Join {
    pub(crate) at: Pt,
    /// Any of `pin`, `power_port`, `wire`, sorted, each once.
    pub(crate) objects: Vec<&'static str>,
    /// How many directions the wires through it run in.
    pub(crate) wires: usize,
}

/// The electrical ends of the pins the converted symbols show: in the
/// component's display mode, of its placed unit or of every unit.
fn shown_pins(doc: &SchDoc) -> impl Iterator<Item = Pt> + '_ {
    doc.components.iter().flat_map(|c| {
        // As the symbol's unit: the placed one, 1 when none is stated.
        let unit = c.current_part_id.max(1);
        let shown = move |p: &&altium_format::sch::Pin| {
            p.display_mode == c.display_mode && (p.owner_part_id <= 0 || p.owner_part_id == unit)
        };
        c.pins.iter().filter(shown).map(|p| p.hot_end())
    })
}

/// The points of `doc` the source joins to the middle of a wire and
/// Signex would not: each once, by x then y.
pub(crate) fn needed(doc: &SchDoc) -> Vec<Join> {
    let pieces: Vec<Segment> = segments(&doc.wires).map(|(_, s)| s).collect();
    let index = SegmentIndex::new(pieces.iter().copied().enumerate());
    let dots = PointIndex::new(doc.junctions.iter().map(|p| (*p, ())));
    let wire_points = doc.wires.iter().flatten().map(|p| (*p, "wire"));
    let pins = shown_pins(doc).map(|p| (p, "pin"));
    let ports = doc.power_ports.iter().map(|p| (p.location, "power_port"));
    let mut found: Vec<(Pt, &'static str, usize)> = Vec::new();
    for (p, what) in wire_points.chain(pins).chain(ports) {
        if dots.has(p) {
            continue;
        }
        // The segments `p` lies strictly inside: a segment that ends at `p`,
        // as a bend point's own do, is joined there already.
        let inside = |s: &Segment| !near(s.0, p) && !near(s.1, p);
        let through: Vec<Segment> = index.at(p).into_iter().map(|i| pieces[i]).collect();
        let through: Vec<Segment> = through.into_iter().filter(inside).collect();
        if !through.is_empty() {
            found.push((p, what, directions(through)));
        }
    }
    // One junction per point: the first found there stands for the rest.
    let places = PointIndex::new(found.iter().enumerate().map(|(i, f)| (f.0, i)));
    let mut out = Vec::new();
    for (i, &(at, _, wires)) in found.iter().enumerate() {
        if places.at(at).min() != Some(i) {
            continue;
        }
        let mut objects: Vec<&'static str> = places.at(at).map(|j| found[j].1).collect();
        objects.sort_unstable();
        objects.dedup();
        out.push(Join { at, objects, wires });
    }
    out.sort_by(|a, b| a.at.x.total_cmp(&b.at.x).then(a.at.y.total_cmp(&b.at.y)));
    out
}

/// Write a junction at each point [`needed`] gives, reported; the points,
/// for the harness step, which must see them.
pub(crate) fn add(
    doc: &SchDoc,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) -> Vec<Pt> {
    let joins = needed(doc);
    for j in &joins {
        let place = frame.world(j.at);
        sheet.junctions.push(junction(place));
        report.warn_detail(
            "sch.junction_added",
            format!(
                "junction added at x {} y {} mm, where a wire end, pin or power port lies on the middle of a wire; the source joins them there",
                place.x, place.y
            ),
            serde_json::json!({
                "x": place.x,
                "y": place.y,
                "objects": j.objects,
                "wires": j.wires,
                "crossing": j.wires > 1,
            }),
        );
    }
    joins.into_iter().map(|j| j.at).collect()
}
