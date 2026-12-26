//! A short stub for a harness signal's flag (#31). When the net has no
//! loose end, the flag goes at the end of a 100 mil stub wire from a point
//! of the net, in a direction where the stub touches nothing; only else on
//! the entry, over its wire. What the stub must keep clear of is read from
//! the sheet as written, in its millimetres. Rules: `docs/CONVERSION.md`,
//! "Signal harnesses".

use std::collections::{HashMap, HashSet};

use altium_format::sch::SchDoc;
use signex_types::schematic::{
    Aabb, Point, SchematicSheet, body_bounds, pin_tips, segment_crosses_interior,
};

use crate::sch::Frame;
use crate::units::MM_PER_MIL;

/// The stub's length, mm (100 mil).
pub(super) const STUB_MM: f64 = 100.0 * MM_PER_MIL;

/// Closer than this (mm) is touching: half a micrometre.
const TOUCH_MM: f64 = 0.0005;

/// Grid cell, mm: a stub spans two or three.
const CELL_MM: f64 = STUB_MM;

type Cell = (i64, i64);

fn cells(b: &Aabb) -> impl Iterator<Item = Cell> {
    let at = |v: f64| (v / CELL_MM).floor() as i64;
    let (x0, x1, y0, y1) = (at(b.min_x), at(b.max_x), at(b.min_y), at(b.max_y));
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

fn bounds(a: Point, b: Point) -> Aabb {
    Aabb::new(a.x, a.y, b.x, b.y)
}

/// Things of the sheet by the grid cells their boxes cover.
struct Grid<T> {
    items: Vec<T>,
    cells: HashMap<Cell, Vec<usize>>,
}

impl<T> Default for Grid<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cells: HashMap::new(),
        }
    }
}

impl<T> Grid<T> {
    fn add(&mut self, b: &Aabb, item: T) {
        let i = self.items.len();
        self.items.push(item);
        for c in cells(b) {
            self.cells.entry(c).or_default().push(i);
        }
    }

    /// The things whose boxes may meet `b`, each once.
    fn near(&self, b: &Aabb) -> impl Iterator<Item = &T> {
        let mut seen = HashSet::new();
        let found = cells(b).flat_map(|c| self.cells.get(&c).into_iter().flatten());
        let found: Vec<usize> = found.copied().filter(|i| seen.insert(*i)).collect();
        found.into_iter().map(|i| &self.items[i])
    }
}

/// What a stub must not touch: lines (wires, buses, harness lines), points
/// (pin ends, junctions, labels, sheet pins, entries, bus entry ends) and
/// bodies (of symbols and connectors).
#[derive(Default)]
pub(super) struct Clearance {
    lines: Grid<(Point, Point)>,
    points: Grid<Point>,
    bodies: Grid<Aabb>,
}

impl Clearance {
    pub(super) fn of(doc: &SchDoc, sheet: &SchematicSheet, frame: &Frame) -> Self {
        let mut out = Self::default();
        let wires = sheet.wires.iter().map(|w| (w.start, w.end));
        let buses = sheet.buses.iter().map(|b| (b.start, b.end));
        let harness = sheet.harness.wires.iter().map(|w| (w.start, w.end));
        for line in wires.chain(buses).chain(harness) {
            out.add_line(line.0, line.1);
        }
        let mut points: Vec<Point> = Vec::new();
        for sym in &sheet.symbols {
            let Some(lib) = sheet.resolve_lib_symbol(sym) else {
                continue;
            };
            points.extend(pin_tips(&lib, sym).map(|(_, tip)| tip));
            if let Some(b) = body_bounds(&lib, sym) {
                out.bodies.add(&b, b);
            }
        }
        points.extend(sheet.junctions.iter().map(|j| j.position));
        points.extend(sheet.labels.iter().map(|l| l.position));
        let child_pins = sheet.child_sheets.iter().flat_map(|c| &c.pins);
        points.extend(child_pins.map(|p| p.position));
        for c in &sheet.harness.connectors {
            points.extend((0..c.entries.len()).map(|i| c.entry_point(i)));
        }
        for e in &sheet.bus_entries {
            let end = Point::new(e.position.x + e.size.0, e.position.y + e.size.1);
            points.extend([e.position, end]);
        }
        for p in points {
            out.add_point(p);
        }
        for c in &doc.harness.connectors {
            let a = frame.world(c.location);
            let b = frame.world(altium_format::sch::Pt::new(
                c.location.x + c.size.x,
                c.location.y - c.size.y,
            ));
            // Its edges too: a stub along a connector would cover it.
            let body = bounds(a, b).expand(TOUCH_MM);
            out.bodies.add(&body, body);
        }
        out
    }

    pub(super) fn add_line(&mut self, a: Point, b: Point) {
        self.lines.add(&bounds(a, b), (a, b));
    }

    pub(super) fn add_point(&mut self, p: Point) {
        self.points.add(&bounds(p, p), p);
    }

    /// Whether the stub `from`..`to` touches nothing but at `from`.
    pub(super) fn clear(&self, from: Point, to: Point) -> bool {
        // The stub without its first micrometre: what meets it at `from`
        // only is on its own net there.
        let (dx, dy) = ((to.x - from.x) / STUB_MM, (to.y - from.y) / STUB_MM);
        let skip = 2.0 * TOUCH_MM;
        let start = Point::new(from.x + dx * skip, from.y + dy * skip);
        let reach = bounds(start, to).expand(TOUCH_MM);
        let line_meets = |&(a, b): &(Point, Point)| segments_meet(start, to, a, b);
        if self.lines.near(&reach).any(line_meets) {
            return false;
        }
        if self.points.near(&reach).any(|&p| point_on(p, start, to)) {
            return false;
        }
        let crosses = |b: &Aabb| segment_crosses_interior(b, start, to);
        !self.bodies.near(&reach).any(crosses)
    }
}

/// The distance from `p` to the segment `a`..`b`.
fn to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
}

fn point_on(p: Point, a: Point, b: Point) -> bool {
    to_segment(p, a, b) < TOUCH_MM
}

/// Whether two segments cross or come closer than [`TOUCH_MM`].
fn segments_meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let cross =
        |o: Point, p: Point, q: Point| (p.x - o.x) * (q.y - o.y) - (p.y - o.y) * (q.x - o.x);
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    let proper = (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0);
    proper || point_on(a, c, d) || point_on(b, c, d) || point_on(c, a, b) || point_on(d, a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_meet_when_they_cross_or_touch() {
        let p = Point::new;
        assert!(segments_meet(
            p(0.0, 0.0),
            p(2.0, 0.0),
            p(1.0, -1.0),
            p(1.0, 1.0)
        ));
        assert!(segments_meet(
            p(0.0, 0.0),
            p(2.0, 0.0),
            p(2.0, 0.0),
            p(3.0, 1.0)
        ));
        assert!(!segments_meet(
            p(0.0, 0.0),
            p(2.0, 0.0),
            p(3.0, -1.0),
            p(3.0, 1.0)
        ));
        assert!(!segments_meet(
            p(0.0, 0.0),
            p(2.0, 0.0),
            p(0.0, 1.0),
            p(2.0, 1.0)
        ));
    }

    #[test]
    fn a_stub_is_clear_of_what_meets_it_at_its_start_only() {
        let p = Point::new;
        let mut c = Clearance::default();
        // A wire through the start, across the stub.
        c.add_line(p(0.0, -1.0), p(0.0, 1.0));
        assert!(c.clear(p(0.0, 0.0), p(STUB_MM, 0.0)));
        // A wire along the stub, from its start: not clear.
        c.add_line(p(0.0, 0.0), p(1.0, 0.0));
        assert!(!c.clear(p(0.0, 0.0), p(STUB_MM, 0.0)));
        // A point on the stub's far end: not clear.
        let mut c = Clearance::default();
        c.add_point(p(0.0, STUB_MM));
        assert!(!c.clear(p(0.0, 0.0), p(0.0, STUB_MM)));
        assert!(c.clear(p(0.0, 0.0), p(STUB_MM, 0.0)));
    }
}
