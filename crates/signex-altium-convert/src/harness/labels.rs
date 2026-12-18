//! Where the global label of a harness signal goes, so that its text does not
//! cover the entry's name and no net changes. Rules: `docs/CONVERSION.md`,
//! "Signal harnesses".

use altium_format::sch::{Pin, Pt, SchDoc};
use signex_types::schematic::{Label, LabelType, Point, SCHEMATIC_TEXT_MM, SchematicSheet, VAlign};
use uuid::Uuid;

use super::bundles::{Bundles, near, on_segment};
use super::junctions;
use crate::sch::Frame;
use crate::sheet_text::flag;

type Segment = (Pt, Pt);

pub(super) struct Placer<'a> {
    doc: &'a SchDoc,
    frame: &'a Frame,
    segments: Vec<Segment>,
    /// The junctions written.
    dots: Vec<Pt>,
    /// Points other than wire ends that something connects at.
    taken: Vec<Pt>,
}

impl<'a> Placer<'a> {
    pub(super) fn new(doc: &'a SchDoc, bundles: &Bundles<'_>, frame: &'a Frame) -> Self {
        let segments = doc
            .wires
            .iter()
            .flat_map(|run| run.windows(2).map(|s| (s[0], s[1])))
            .collect();
        let pins = doc.components.iter().flat_map(|c| &c.pins);
        let harness_entries = doc
            .harness
            .connectors
            .iter()
            .flat_map(|c| c.entries.iter().map(|e| c.entry_point(e)));
        let taken = pins
            .map(Pin::hot_end)
            .chain(doc.power_ports.iter().map(|p| p.location))
            .chain(doc.bus_entries.iter().flat_map(|(a, b)| [*a, *b]))
            .chain(bundles.ports.iter().copied())
            .chain(bundles.entries.iter().map(|e| e.at))
            .chain(harness_entries)
            .collect();
        Self {
            doc,
            frame,
            segments,
            dots: [&doc.junctions[..], &junctions::missing(doc, bundles)].concat(),
            taken,
        }
    }

    /// Give the net at `points`, one signal's entries, the global name `text`.
    /// `points` is not empty.
    pub(super) fn name_net(&self, text: String, points: &[Pt], sheet: &mut SchematicSheet) {
        for at in points {
            if self.rename(&text, *at, &self.run_from(*at), sheet) {
                return;
            }
        }
        for at in points {
            if let Some((end, turns)) = self.free_end(*at, &self.run_from(*at), sheet) {
                sheet.labels.push(self.label(text, end, turns));
                return;
            }
        }
        // Outwards from the entry, over the wire and off the connector.
        let at = points[0];
        let turns = match self.entry_side(at) {
            0 => 2,
            2 => 1,
            3 => 3,
            _ => 0,
        };
        sheet.labels.push(self.label(text, at, turns));
    }

    /// The side of its connector the entry at `at` is on.
    fn entry_side(&self, at: Pt) -> u8 {
        self.doc
            .harness
            .connectors
            .iter()
            .find(|c| c.entries.iter().any(|e| near(c.entry_point(e), at)))
            .map_or(0, |c| c.side ^ 1)
    }

    /// The wire segments joined to the entry at `at` the way Signex joins
    /// wires: by their ends, or where a junction lies on both. An entry inside
    /// a segment has a junction.
    fn run_from(&self, at: Pt) -> Vec<Segment> {
        let ends_at = |s: &Segment, p: Pt| near(s.0, p) || near(s.1, p);
        let mut reached = vec![false; self.segments.len()];
        let mut todo = Vec::new();
        for (i, s) in self.segments.iter().enumerate() {
            if on_segment(at, s.0, s.1) {
                reached[i] = true;
                todo.push(i);
            }
        }
        while let Some(i) = todo.pop() {
            let a = self.segments[i];
            let dots = self.dots.iter().copied();
            let dots: Vec<Pt> = dots.filter(|j| on_segment(*j, a.0, a.1)).collect();
            for (k, b) in self.segments.iter().enumerate() {
                let joined = ends_at(b, a.0)
                    || ends_at(b, a.1)
                    || dots.iter().any(|j| on_segment(*j, b.0, b.1));
                if joined && !reached[k] {
                    reached[k] = true;
                    todo.push(k);
                }
            }
        }
        let all = self.segments.iter().zip(reached);
        all.filter(|(_, r)| *r).map(|(s, _)| *s).collect()
    }

    /// Make a net label `text` on the entry at `entry` or its `run` global. It
    /// keeps its point, and the label that would have been added carries the
    /// same name, so the nets are the same.
    fn rename(&self, text: &str, entry: Pt, run: &[Segment], sheet: &mut SchematicSheet) -> bool {
        for source in &self.doc.net_labels {
            let at = source.location;
            let on_net = near(at, entry) || run.iter().any(|s| on_segment(at, s.0, s.1));
            if source.text.trim() != text || !on_net {
                continue;
            }
            let world = self.frame.world(at);
            let found = sheet.labels.iter_mut().find(|l| {
                let named = l.text.trim() == text && same(l.position, world);
                named && matches!(l.label_type, LabelType::Net | LabelType::Global)
            });
            let Some(label) = found else { continue };
            if label.label_type == LabelType::Net {
                // At a loose end the flag points away from the wire.
                let turns = self.loose(at).unwrap_or(source.orientation);
                let (rotation, justify) = flag(turns);
                label.label_type = LabelType::Global;
                label.shape = "passive".into();
                label.rotation = rotation;
                label.justify = justify;
                label.justify_v = VAlign::Bottom;
            }
            return true;
        }
        false
    }

    /// The loose wire end of `run` nearest to `at` that no flag is on yet, and
    /// the direction away from its wire.
    fn free_end(&self, at: Pt, run: &[Segment], sheet: &SchematicSheet) -> Option<(Pt, u8)> {
        let distance = |p: Pt| (p.x - at.x).hypot(p.y - at.y);
        run.iter()
            .flat_map(|s| [s.0, s.1])
            .filter_map(|p| Some((p, self.loose(p)?)))
            .filter(|(p, _)| {
                let world = self.frame.world(*p);
                !sheet
                    .labels
                    .iter()
                    .any(|l| l.label_type != LabelType::Net && same(l.position, world))
            })
            .min_by(|a, b| distance(a.0).total_cmp(&distance(b.0)))
    }

    /// For a wire end that touches nothing else, the quarter turns of the
    /// direction the wire points out of it.
    fn loose(&self, p: Pt) -> Option<u8> {
        let mut on = self
            .segments
            .iter()
            .filter(|s| on_segment(p, s.0, s.1) && !near(s.0, s.1));
        let (Some(s), None) = (on.next(), on.next()) else {
            return None;
        };
        let from = if near(p, s.0) {
            s.1
        } else if near(p, s.1) {
            s.0
        } else {
            return None;
        };
        let mut connectors = self.doc.harness.connectors.iter();
        let on_connector = connectors.any(|c| {
            let (x, y) = (p.x - c.location.x, c.location.y - p.y);
            (0.0..=c.size.x).contains(&x) && (0.0..=c.size.y).contains(&y)
        });
        if on_connector || self.taken.iter().any(|t| near(*t, p)) {
            return None;
        }
        let (dx, dy) = (p.x - from.x, p.y - from.y);
        Some(match (dx.abs() >= dy.abs(), dx > 0.0, dy > 0.0) {
            (true, true, _) => 0,
            (true, false, _) => 2,
            (false, _, true) => 1,
            (false, _, false) => 3,
        })
    }

    fn label(&self, text: String, at: Pt, turns: u8) -> Label {
        let (rotation, justify) = flag(turns);
        Label {
            font_family: None,
            locked: false,
            uuid: Uuid::new_v4(),
            text,
            position: self.frame.world(at),
            rotation,
            label_type: LabelType::Global,
            shape: "passive".into(),
            font_size: SCHEMATIC_TEXT_MM,
            justify,
            justify_v: VAlign::Bottom,
            unknown_columns: Default::default(),
        }
    }
}

fn same(a: Point, b: Point) -> bool {
    a.um_key() == b.um_key()
}
