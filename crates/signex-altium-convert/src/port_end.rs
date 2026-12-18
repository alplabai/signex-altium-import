//! Which end of a port connects. A source port connects at either end of its
//! body; a Signex label has one point.

use altium_format::sch::{Pin, Port, Pt, SchDoc};

use crate::geom::{PointIndex, SegmentIndex, run_ends, segments};

/// What a port of a sheet can attach to.
pub(crate) struct Contacts {
    /// Wire ends and pin hot ends (`false`), and the ends of harness lines,
    /// connectors and their entries (`true`).
    points: PointIndex<bool>,
    wires: SegmentIndex,
    harness_lines: SegmentIndex,
}

impl Contacts {
    pub(crate) fn new(doc: &SchDoc) -> Self {
        let wire_ends = run_ends(&doc.wires).map(|(p, _)| p);
        let pins = doc.components.iter().flat_map(|c| &c.pins);
        let signal = wire_ends.chain(pins.map(Pin::hot_end));
        let connectors = doc.harness.connectors.iter().flat_map(|c| {
            let entries = c.entries.iter().map(|e| c.entry_point(e));
            entries.chain([c.tip()])
        });
        let line_ends = run_ends(&doc.harness.wires).map(|(p, _)| p);
        let harness = line_ends.chain(connectors);
        let points = signal.map(|p| (p, false)).chain(harness.map(|p| (p, true)));
        Self {
            points: PointIndex::new(points),
            wires: SegmentIndex::new(segments(&doc.wires)),
            harness_lines: SegmentIndex::new(segments(&doc.harness.wires)),
        }
    }

    /// The connected end of `port` and the direction (quarter turns) its body
    /// runs from there. The default is the port's location.
    pub(crate) fn end_of(&self, port: &Port) -> (Pt, u8) {
        let vertical = port.style >= 4;
        let far = if vertical {
            Pt::new(port.location.x, port.location.y + port.width)
        } else {
            Pt::new(port.location.x + port.width, port.location.y)
        };
        match (vertical, self.at_far(port, far)) {
            (false, false) => (port.location, 0),
            (false, true) => (far, 2),
            (true, false) => (port.location, 1),
            (true, true) => (far, 3),
        }
    }

    fn at_far(&self, port: &Port, far: Pt) -> bool {
        let on_point = |end: Pt, harness: bool| {
            let mut found = self.points.around(end, 0.5);
            found.any(|(p, h)| {
                h == harness && (p.x - end.x).abs() < 0.5 && (p.y - end.y).abs() < 0.5
            })
        };
        let at = port.location;
        if on_point(at, false) || on_point(at, true) {
            return false;
        }
        if on_point(far, false) {
            return true;
        }
        // A harness port belongs to the harness that ends at its far end, also
        // when its body starts over a wire. Any other location on the middle
        // of a wire is attached there, whatever harness the far end is on.
        let typed = port.harness_type.is_some();
        let far_on_harness = on_point(far, true);
        if typed && far_on_harness {
            return true;
        }
        if !self.wires.at(at).is_empty() {
            return false;
        }
        let on_line = |end: Pt| !self.harness_lines.at(end).is_empty();
        far_on_harness || (typed && !on_line(at) && on_line(far))
    }
}
