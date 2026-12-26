//! Which end of a port connects. A source port connects at either end of its
//! body; a Signex label has one point.

use altium_format::sch::{Pin, Port, Pt, SchDoc};

use crate::geom::{PointIndex, SegmentIndex, run_ends, segments};
use crate::report::Report;
use crate::sch::Frame;

/// How close (mils, on each axis) a port end must be to a point to touch it
/// on a sheet in imperial units.
const BOX_MIL: f64 = 0.5;

/// The same on a sheet in metric units: the source's own 2 mil (#31).
const METRIC_BOX_MIL: f64 = 2.0;

/// A port that touches nothing is reported when an end is this near (mils)
/// to a point it could have touched.
const NEAR_MISS_MIL: f64 = 10.0;

/// What a port of a sheet can attach to.
pub(crate) struct Contacts {
    /// Wire ends and pin hot ends (`false`), and the ends of harness lines,
    /// connectors and their entries (`true`).
    points: PointIndex<bool>,
    wires: SegmentIndex,
    harness_lines: SegmentIndex,
    /// The match box of the sheet's units ([`BOX_MIL`], [`METRIC_BOX_MIL`]).
    reach: f64,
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
        let reach = if doc.setup.metric {
            METRIC_BOX_MIL
        } else {
            BOX_MIL
        };
        Self {
            points: PointIndex::new(points),
            wires: SegmentIndex::with_reach(segments(&doc.wires), reach),
            harness_lines: SegmentIndex::with_reach(segments(&doc.harness.wires), reach),
            reach,
        }
    }

    /// The connected end of `port` and the direction (quarter turns) its body
    /// runs from there. The default is the port's location. The point is the
    /// one the end touches, where it touches one, else its foot on the wire
    /// or harness line whose middle it touches, so the label lies on it.
    pub(crate) fn end_of(&self, port: &Port) -> (Pt, u8) {
        let (vertical, far) = (port.style >= 4, far_end(port));
        let use_far = self.at_far(port, far);
        let end = if use_far { far } else { port.location };
        let at = self
            .matched(end)
            .or_else(|| self.on_line(end))
            .unwrap_or(end);
        let turns = match (vertical, use_far) {
            (false, false) => 0,
            (false, true) => 2,
            (true, false) => 1,
            (true, true) => 3,
        };
        (at, turns)
    }

    /// The nearest point of kind `harness` in the match box around `end`.
    fn on_point(&self, end: Pt, harness: bool) -> Option<Pt> {
        let r = self.reach;
        let inside = |p: Pt| (p.x - end.x).abs() < r && (p.y - end.y).abs() < r;
        let found = self.points.around(end, r);
        let found = found
            .filter(|&(p, h)| h == harness && inside(p))
            .map(|(p, _)| p);
        found.min_by(|a, b| distance(*a, end).total_cmp(&distance(*b, end)))
    }

    /// The point `end` touches: a wire or pin end, else a harness point.
    fn matched(&self, end: Pt) -> Option<Pt> {
        self.on_point(end, false)
            .or_else(|| self.on_point(end, true))
    }

    /// `end` moved onto the wire, else the harness line, whose middle it
    /// touches (#31): the point `Bundles` and the label then meet.
    fn on_line(&self, end: Pt) -> Option<Pt> {
        self.wires
            .foot(end)
            .or_else(|| self.harness_lines.foot(end))
    }

    /// For a port that touches nothing, at either end, also not through a
    /// wire or harness line it lies on: the end nearest a point it could
    /// have touched within [`NEAR_MISS_MIL`], and how far that point is.
    fn near_miss(&self, port: &Port) -> Option<(Pt, f64)> {
        let ends = [port.location, far_end(port)];
        if ends
            .iter()
            .any(|&e| self.matched(e).or_else(|| self.on_line(e)).is_some())
        {
            return None;
        }
        let near = ends.into_iter().flat_map(|e| {
            let found = self.points.around(e, NEAR_MISS_MIL);
            found.map(move |(p, _)| (e, distance(p, e)))
        });
        let near = near.filter(|&(_, d)| d <= NEAR_MISS_MIL);
        near.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn at_far(&self, port: &Port, far: Pt) -> bool {
        let on_point = |end: Pt, harness: bool| self.on_point(end, harness).is_some();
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

/// The other end of `port`'s body: along x for the horizontal styles, along
/// y for 4 and up.
fn far_end(port: &Port) -> Pt {
    if port.style >= 4 {
        Pt::new(port.location.x, port.location.y + port.width)
    } else {
        Pt::new(port.location.x + port.width, port.location.y)
    }
}

fn distance(a: Pt, b: Pt) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Report `port` when it touches nothing but an end lies near a point it
/// could have touched (#31), so the next such case is found.
pub(crate) fn report_miss(port: &Port, contacts: &Contacts, frame: &Frame, report: &mut Report) {
    let Some((end, d)) = contacts.near_miss(port) else {
        return;
    };
    let place = frame.world(end);
    report.warn_detail(
        "sch.port_end_unmatched",
        format!(
            "port {} touches nothing; an end is {d:.3} mil from a wire end, pin end or harness point, at x {} y {} mm",
            port.name, place.x, place.y
        ),
        serde_json::json!({ "port": port.name, "distance_mil": d, "x": place.x, "y": place.y }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A horizontal port at (1000, 2000) of `width`, `style` 0.
    fn port(width: f64, style: i64) -> Port {
        Port {
            name: "P".into(),
            location: Pt::new(1000.0, 2000.0),
            width,
            style,
            ..Default::default()
        }
    }

    /// A sheet with one wire from `end` away, in `metric` units or not.
    fn sheet(end: Pt, metric: bool) -> SchDoc {
        let mut doc = SchDoc {
            wires: vec![vec![end, Pt::new(end.x + 1000.0, end.y + 3000.0)]],
            ..Default::default()
        };
        doc.setup.metric = metric;
        doc
    }

    #[test]
    fn a_fractional_far_end_lands_on_the_wire_end_it_touches() {
        let wire_end = Pt::new(1500.0, 2000.0);
        let c = Contacts::new(&sheet(wire_end, false));
        assert_eq!(c.end_of(&port(499.9999, 0)), (wire_end, 2));
    }

    #[test]
    fn the_imperial_box_is_half_a_mil_on_each_axis() {
        for (end, touches) in [
            (Pt::new(1500.47, 2000.0), true),
            (Pt::new(1500.47, 2000.47), true),
            (Pt::new(1500.6, 2000.0), false),
        ] {
            let c = Contacts::new(&sheet(end, false));
            let got = c.end_of(&port(500.0, 0));
            let want = if touches {
                (end, 2)
            } else {
                (Pt::new(1000.0, 2000.0), 0)
            };
            assert_eq!(got, want, "{end:?}");
            assert_eq!(c.near_miss(&port(500.0, 0)).is_some(), !touches, "{end:?}");
        }
        let c = Contacts::new(&sheet(Pt::new(1500.6, 2000.0), false));
        let (_, d) = c.near_miss(&port(500.0, 0)).unwrap();
        assert!((d - 0.6).abs() < 1e-9, "{d}");
        let mut report = Report::default();
        let frame = Frame { height: 10000.0 };
        report_miss(&port(500.0, 0), &c, &frame, &mut report);
        let items = report.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].code, "sch.port_end_unmatched");
        assert_eq!(items[0].detail["port"], "P");
    }

    #[test]
    fn the_metric_box_is_two_mil() {
        for (dx, touches) in [(0.6, true), (1.9, true), (2.1, false)] {
            let end = Pt::new(1500.0 + dx, 2000.0);
            let c = Contacts::new(&sheet(end, true));
            assert_eq!(c.end_of(&port(500.0, 0)).1 == 2, touches, "{dx}");
            assert_eq!(c.near_miss(&port(500.0, 0)).is_some(), !touches, "{dx}");
        }
    }

    /// A vertical port's far end is above its location.
    #[test]
    fn a_vertical_port_lands_on_the_wire_end_above_it() {
        let wire_end = Pt::new(1000.0, 2300.0);
        let c = Contacts::new(&sheet(wire_end, false));
        assert_eq!(c.end_of(&port(299.99999, 5)), (wire_end, 3));
    }

    #[test]
    fn a_location_on_a_wire_end_is_unchanged() {
        let at = Pt::new(1000.0, 2000.0);
        let c = Contacts::new(&sheet(at, false));
        assert_eq!(c.end_of(&port(500.0, 0)), (at, 0));
        assert!(c.near_miss(&port(500.0, 0)).is_none());
    }

    /// A harness port's far end in the box of a harness line's end.
    #[test]
    fn a_harness_port_lands_on_its_harness_lines_end() {
        let line_end = Pt::new(1500.3, 2000.0);
        let mut doc = SchDoc::default();
        doc.harness.wires = vec![vec![line_end, Pt::new(1800.0, 2000.0)]];
        let p = Port {
            harness_type: Some("BUS".into()),
            ..port(500.0, 0)
        };
        assert_eq!(Contacts::new(&doc).end_of(&p), (line_end, 2));
    }

    /// #31: a far end 0.3 mil off a harness line's middle is moved onto
    /// the line, so the bundle point and the label lie on it.
    #[test]
    fn a_far_end_off_a_harness_lines_middle_lands_on_the_line() {
        let mut doc = SchDoc::default();
        let line = vec![Pt::new(1500.3, 1800.0), Pt::new(1500.3, 2200.0)];
        doc.harness.wires = vec![line];
        let p = Port {
            harness_type: Some("BUS".into()),
            ..port(500.0, 0)
        };
        let c = Contacts::new(&doc);
        assert_eq!(c.end_of(&p), (Pt::new(1500.3, 2000.0), 2));
        assert!(c.near_miss(&p).is_none());
    }

    /// #31: a location 0.3 mil off a wire's middle is moved onto the wire.
    #[test]
    fn a_location_off_a_wire_middle_lands_on_the_wire() {
        let doc = SchDoc {
            wires: vec![vec![Pt::new(900.0, 2000.3), Pt::new(1100.0, 2000.3)]],
            ..Default::default()
        };
        let c = Contacts::new(&doc);
        assert_eq!(c.end_of(&port(500.0, 0)), (Pt::new(1000.0, 2000.3), 0));
    }

    /// A far end 0.3 mil off a wire's end keeps that end, though its own
    /// wire, running back past it, has a nearer point: the end match comes
    /// before any projection.
    #[test]
    fn a_far_end_off_a_wire_end_keeps_the_end() {
        let end = Pt::new(1500.3, 2000.0);
        let doc = SchDoc {
            wires: vec![vec![end, Pt::new(1400.0, 1900.0)]],
            ..Default::default()
        };
        let c = Contacts::new(&doc);
        assert_eq!(c.end_of(&port(500.0, 0)), (end, 2));
    }

    /// A far end in the box of a wire end that also lies by another wire's
    /// middle keeps the wire end: the end is matched before any middle.
    #[test]
    fn a_wire_end_in_the_box_wins_over_a_middle() {
        let end = Pt::new(1500.3, 2000.0);
        let doc = SchDoc {
            wires: vec![
                vec![end, Pt::new(1500.3, 2500.0)],
                vec![Pt::new(1400.0, 2000.2), Pt::new(1600.0, 2000.2)],
            ],
            ..Default::default()
        };
        let c = Contacts::new(&doc);
        assert_eq!(c.end_of(&port(500.0, 0)), (end, 2));
    }
}
