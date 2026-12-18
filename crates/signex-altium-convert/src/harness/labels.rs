//! Where the global label of a harness signal goes, so that its text does not
//! cover the entry's name and no net changes. Rules: `docs/CONVERSION.md`,
//! "Signal harnesses".

use std::collections::{HashMap, HashSet};

use altium_format::sch::{Pin, Pt, SchDoc};
use signex_types::schematic::{Label, LabelType, SCHEMATIC_TEXT_MM, SchematicSheet, VAlign};
use uuid::Uuid;

use super::bundles::Bundles;
use super::wiring::Wiring;
use crate::geom::{PointIndex, near};
use crate::sch::Frame;
use crate::sheet_text::flag;

/// A point by the whole micrometres Signex compares.
type Key = (i64, i64);

pub(super) struct Placer<'a> {
    doc: &'a SchDoc,
    frame: &'a Frame,
    wiring: &'a Wiring,
    /// The net of each wire segment as Signex joins them.
    net: Vec<usize>,
    /// The segments, and the source's net labels, of each net.
    segments: HashMap<usize, Vec<usize>>,
    labels: HashMap<usize, Vec<usize>>,
    label_at: PointIndex<usize>,
    /// For each segment's ends, the direction away from its wire when nothing
    /// else is there.
    loose: Vec<[Option<u8>; 2]>,
    /// The net and global labels of the sheet by point, and the points that
    /// have a flag.
    written: HashMap<Key, Vec<usize>>,
    flags: HashSet<Key>,
}

impl<'a> Placer<'a> {
    /// `dots` are the junctions added to the source's.
    pub(super) fn new(
        doc: &'a SchDoc,
        bundles: &Bundles<'_>,
        wiring: &'a Wiring,
        dots: &[Pt],
        frame: &'a Frame,
        sheet: &SchematicSheet,
    ) -> Self {
        let net = wiring.written_nets(&[&doc.junctions[..], dots].concat());
        let mut segments: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, n) in net.iter().enumerate() {
            segments.entry(*n).or_default().push(i);
        }
        let locations = doc.net_labels.iter().map(|l| l.location);
        let mut out = Self {
            doc,
            frame,
            wiring,
            net,
            segments,
            labels: HashMap::new(),
            label_at: PointIndex::new(locations.zip(0..)),
            loose: loose_ends(doc, bundles, wiring),
            written: HashMap::new(),
            flags: HashSet::new(),
        };
        for (i, l) in doc.net_labels.iter().enumerate() {
            for n in out.nets_at(l.location) {
                out.labels.entry(n).or_default().push(i);
            }
        }
        for (i, label) in sheet.labels.iter().enumerate() {
            out.note(label, i);
        }
        out
    }

    /// Remember the label at place `i` of the sheet's.
    fn note(&mut self, label: &Label, i: usize) {
        let key = label.position.um_key();
        if label.label_type != LabelType::Net {
            self.flags.insert(key);
        }
        if matches!(label.label_type, LabelType::Net | LabelType::Global) {
            self.written.entry(key).or_default().push(i);
        }
    }

    /// Give the net at `points`, one signal's entries, the global name `text`.
    /// `points` is not empty.
    pub(super) fn name_net(&mut self, text: String, points: &[Pt], sheet: &mut SchematicSheet) {
        if points.iter().any(|at| self.rename(&text, *at, sheet)) {
            return;
        }
        let free = points.iter().find_map(|at| self.free_end(*at));
        let (at, turns) = free.unwrap_or_else(|| {
            // Outwards from the entry, over the wire and off the connector.
            let turns = match self.wiring.entry_side(points[0]) {
                0 => 2,
                2 => 1,
                3 => 3,
                _ => 0,
            };
            (points[0], turns)
        });
        let label = self.label(text, at, turns);
        self.note(&label, sheet.labels.len());
        sheet.labels.push(label);
    }

    /// The nets at `at`. An entry inside a segment has a junction, so it is
    /// joined to them.
    fn nets_at(&self, at: Pt) -> Vec<usize> {
        let mut nets: Vec<usize> = self.wiring.at(at).iter().map(|s| self.net[*s]).collect();
        nets.sort_unstable();
        nets.dedup();
        nets
    }

    /// Make a net label `text` on the entry at `entry` or its wire global. It
    /// keeps its point, and the label that would have been added carries the
    /// same name, so the nets are the same.
    fn rename(&mut self, text: &str, entry: Pt, sheet: &mut SchematicSheet) -> bool {
        let nets = self.nets_at(entry);
        let on_wires = nets.iter().filter_map(|n| self.labels.get(n)).flatten();
        let mut sources: Vec<usize> = on_wires.copied().collect();
        sources.extend(self.label_at.at(entry));
        sources.sort_unstable();
        for i in sources {
            let source = &self.doc.net_labels[i];
            if source.text.trim() != text {
                continue;
            }
            let key = self.frame.world(source.location).um_key();
            let mut written = self.written.get(&key).into_iter().flatten().copied();
            let found = written.find(|k| sheet.labels[*k].text.trim() == text);
            let Some(label) = found.map(|k| &mut sheet.labels[k]) else {
                continue;
            };
            if label.label_type == LabelType::Net {
                // At a loose end the flag points away from the wire.
                let turns = self.loose_at(source.location);
                let (rotation, justify) = flag(turns.unwrap_or(source.orientation));
                label.label_type = LabelType::Global;
                label.shape = "passive".into();
                label.rotation = rotation;
                label.justify = justify;
                label.justify_v = VAlign::Bottom;
                self.flags.insert(key);
            }
            return true;
        }
        false
    }

    /// The ends of segment `s`, with their [`Self::loose`] directions.
    fn ends(&self, s: usize) -> [(Pt, Option<u8>); 2] {
        let (a, b) = self.wiring.segments[s];
        [(a, self.loose[s][0]), (b, self.loose[s][1])]
    }

    fn loose_at(&self, p: Pt) -> Option<u8> {
        let mut ends = self.wiring.at(p).into_iter().flat_map(|s| self.ends(s));
        ends.find_map(|(end, turns)| turns.filter(|_| near(end, p)))
    }

    /// The loose wire end of the net at `at` that is nearest and has no flag
    /// yet, and the direction away from its wire.
    fn free_end(&self, at: Pt) -> Option<(Pt, u8)> {
        let distance = |p: Pt| (p.x - at.x).hypot(p.y - at.y);
        let nets = self.nets_at(at);
        let on_net = nets.iter().filter_map(|n| self.segments.get(n)).flatten();
        on_net
            .flat_map(|s| self.ends(*s))
            .filter_map(|(p, turns)| Some((p, turns?)))
            .filter(|(p, _)| !self.flags.contains(&self.frame.world(*p).um_key()))
            .min_by(|a, b| distance(a.0).total_cmp(&distance(b.0)))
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

/// For each segment's ends that touch nothing else, the quarter turns of the
/// direction the wire points out of it.
fn loose_ends(doc: &SchDoc, bundles: &Bundles<'_>, wiring: &Wiring) -> Vec<[Option<u8>; 2]> {
    let pins = doc.components.iter().flat_map(|c| &c.pins);
    let connectors = &doc.harness.connectors;
    let entries = connectors
        .iter()
        .flat_map(|c| c.entries.iter().map(|e| c.entry_point(e)));
    let taken = pins
        .map(Pin::hot_end)
        .chain(doc.power_ports.iter().map(|p| p.location))
        .chain(doc.bus_entries.iter().flat_map(|(a, b)| [*a, *b]))
        .chain(bundles.ports.iter().copied())
        .chain(bundles.entries.iter().map(|e| e.at))
        .chain(entries);
    let taken = PointIndex::new(taken.map(|p| (p, ())));
    let end = |p: Pt, from: Pt| {
        let pieces = wiring.at(p).into_iter().map(|s| wiring.segments[s]);
        let alone = pieces.filter(|s| !near(s.0, s.1)).count() == 1;
        if near(p, from) || !alone || taken.has(p) {
            return None;
        }
        let on_connector = connectors.iter().any(|c| {
            let (x, y) = (p.x - c.location.x, c.location.y - p.y);
            (0.0..=c.size.x).contains(&x) && (0.0..=c.size.y).contains(&y)
        });
        if on_connector {
            return None;
        }
        let (dx, dy) = (p.x - from.x, p.y - from.y);
        Some(match (dx.abs() >= dy.abs(), dx > 0.0, dy > 0.0) {
            (true, true, _) => 0,
            (true, false, _) => 2,
            (false, _, true) => 1,
            (false, _, false) => 3,
        })
    };
    let segments = wiring.segments.iter();
    segments.map(|&(a, b)| [end(a, b), end(b, a)]).collect()
}
