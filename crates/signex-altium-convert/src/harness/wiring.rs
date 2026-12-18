//! The signal wires of a sheet around its connector entries.

use altium_format::sch::{Pin, Pt, SchDoc};

use super::bundles::Bundles;
use crate::geom::{PointIndex, Segment, SegmentIndex, Sets, near, segments};

pub(super) struct Wiring {
    /// Every wire, piece by piece.
    pub segments: Vec<Segment>,
    index: SegmentIndex,
    dots: PointIndex<()>,
    /// Whatever else makes a net: labels, ports, sheet entries and pins.
    contacts: PointIndex<()>,
    /// The entries of connectors, with the side they are on.
    entries: PointIndex<u8>,
}

impl Wiring {
    pub(super) fn new(doc: &SchDoc, bundles: &Bundles<'_>) -> Self {
        let pieces: Vec<Segment> = segments(&doc.wires).map(|(_, s)| s).collect();
        let pins = doc.components.iter().flat_map(|c| &c.pins);
        let contacts = pins
            .map(Pin::hot_end)
            .chain(doc.net_labels.iter().map(|l| l.location))
            .chain(doc.power_ports.iter().map(|p| p.location))
            .chain(bundles.ports.iter().copied())
            .chain(bundles.entries.iter().map(|e| e.at));
        let connectors = doc.harness.connectors.iter();
        let entries =
            connectors.flat_map(|c| c.entries.iter().map(|e| (c.entry_point(e), c.side ^ 1)));
        Self {
            index: SegmentIndex::new(pieces.iter().copied().enumerate()),
            segments: pieces,
            dots: PointIndex::new(doc.junctions.iter().map(|p| (*p, ()))),
            contacts: PointIndex::new(contacts.map(|p| (p, ()))),
            entries: PointIndex::new(entries),
        }
    }

    /// The segments at `p`, by place in [`Self::segments`].
    pub(super) fn at(&self, p: Pt) -> Vec<usize> {
        self.index.at(p)
    }

    /// Whether segment `s` has an end at `p`.
    pub(super) fn has_end(&self, s: usize, p: Pt) -> bool {
        let (a, b) = self.segments[s];
        near(a, p) || near(b, p)
    }

    /// Whether a wire ends at `p`.
    pub(super) fn ends_at(&self, p: Pt) -> bool {
        self.at(p).into_iter().any(|s| self.has_end(s, p))
    }

    /// The side of its connector the entry at `at` is on.
    pub(super) fn entry_side(&self, at: Pt) -> u8 {
        self.entries.at(at).next().unwrap_or(0)
    }

    /// How many wires run through `at` without a junction. Wires along one
    /// line count as one.
    fn through(&self, at: Pt) -> usize {
        if self.dots.has(at) {
            return 0;
        }
        let mut directions: Vec<(f64, f64)> = Vec::new();
        for i in self.at(at) {
            if self.has_end(i, at) {
                continue;
            }
            let (a, b) = self.segments[i];
            let length = (b.x - a.x).hypot(b.y - a.y);
            let d = ((b.x - a.x) / length, (b.y - a.y) / length);
            let along = |o: &(f64, f64)| (o.0 * d.1 - o.1 * d.0).abs() < 1e-6;
            if !directions.iter().any(along) {
                directions.push(d);
            }
        }
        directions.len()
    }

    /// Whether the entry at `at` needs a junction: the source joins it to a
    /// wire that runs through it, Signex only to one that ends there.
    pub(super) fn needs_dot(&self, at: Pt, bundles: &Bundles<'_>) -> bool {
        !bundles.harness_ends_at(at) && self.through(at) == 1
    }

    /// Whether wires cross at the entry at `at` without a junction. Whether
    /// the source joins them there is not known, and a junction would.
    pub(super) fn crossed(&self, at: Pt, bundles: &Bundles<'_>) -> bool {
        !bundles.harness_ends_at(at) && self.crossing(at)
    }

    /// Whether wires cross at `at` without a junction.
    pub(super) fn crossing(&self, at: Pt) -> bool {
        self.through(at) > 1
    }

    /// Whether anything that makes a net is joined to the entry at `at`.
    pub(super) fn is_wired(&self, at: Pt, bundles: &Bundles<'_>) -> bool {
        let touched = self.contacts.has(at)
            || !self.at(at).is_empty()
            || self.entries.at(at).nth(1).is_some();
        touched && !self.crossed(at, bundles)
    }

    /// The net of each segment as the source joins wires: an end on another
    /// wire, or a junction.
    pub(super) fn source_nets(&self, doc: &SchDoc) -> Vec<usize> {
        let mut sets = Sets::new(self.segments.len());
        let ends = self.segments.iter().flat_map(|s| [s.0, s.1]);
        for p in ends.chain(doc.junctions.iter().copied()) {
            sets.join_all(&self.at(p));
        }
        sets.finish()
    }

    /// The net of each segment as Signex joins wires: end to end, or at one of
    /// the junctions `dots`.
    pub(super) fn written_nets(&self, dots: &[Pt]) -> Vec<usize> {
        let mut sets = Sets::new(self.segments.len());
        let ends = self.segments.iter().enumerate();
        let ends: Vec<(Pt, usize)> = ends.flat_map(|(i, s)| [(s.0, i), (s.1, i)]).collect();
        let index = PointIndex::new(ends.iter().copied());
        for (p, i) in ends {
            if let Some(first) = index.at(p).min() {
                sets.join(i, first);
            }
        }
        for p in dots {
            sets.join_all(&self.at(*p));
        }
        sets.finish()
    }
}
