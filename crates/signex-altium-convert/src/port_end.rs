//! Which end of a port connects. A source port connects at either end of its
//! body; a Signex label has one point.

use altium_format::sch::{Pin, Port, Pt, SchDoc};

use crate::harness::on_run;

/// What a port of a sheet can attach to.
pub(crate) struct Contacts<'a> {
    /// Wire ends, pin hot ends, and the ends of harness lines, connectors and
    /// their entries.
    points: Vec<Pt>,
    harness_lines: &'a [Vec<Pt>],
}

impl<'a> Contacts<'a> {
    pub(crate) fn new(doc: &'a SchDoc) -> Self {
        let runs = doc.wires.iter().chain(&doc.harness.wires);
        let ends = runs.flat_map(|w| [w.first().copied(), w.last().copied()]);
        let mut points: Vec<Pt> = ends.flatten().collect();
        points.extend(
            doc.components
                .iter()
                .flat_map(|c| c.pins.iter().map(Pin::hot_end)),
        );
        for c in &doc.harness.connectors {
            points.push(c.tip());
            points.extend(c.entries.iter().map(|e| c.entry_point(e)));
        }
        Self {
            points,
            harness_lines: &doc.harness.wires,
        }
    }

    /// The connected end of `port` and the direction (quarter turns) its body
    /// runs from there. An end on a point comes before one that lies on the
    /// middle of a harness line; the default is the port's location.
    pub(crate) fn end_of(&self, port: &Port) -> (Pt, u8) {
        let vertical = port.style >= 4;
        let far = if vertical {
            Pt::new(port.location.x, port.location.y + port.width)
        } else {
            Pt::new(port.location.x + port.width, port.location.y)
        };
        let near = |a: Pt, b: Pt| (a.x - b.x).abs() < 0.5 && (a.y - b.y).abs() < 0.5;
        let on_point = |end: Pt| self.points.iter().any(|p| near(*p, end));
        let on_line = |end: Pt| self.harness_lines.iter().any(|run| on_run(end, run));
        let at_far = !on_point(port.location)
            && (on_point(far) || (!on_line(port.location) && on_line(far)));
        match (vertical, at_far) {
            (false, false) => (port.location, 0),
            (false, true) => (far, 2),
            (true, false) => (port.location, 1),
            (true, true) => (far, 3),
        }
    }
}
