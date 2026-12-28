//! Where the global label of a harness signal goes, so that its text does not
//! cover the entry's name and no net changes. Rules: `docs/CONVERSION.md`,
//! "Signal harnesses".

use std::collections::{HashMap, HashSet};

use altium_format::sch::{Pin, Pt, SchDoc};
use altium_format::sch_harness::HarnessConnector;
use signex_types::schematic::{
    Label, LabelType, Point, SCHEMATIC_TEXT_MM, SchematicSheet, VAlign, Wire,
};
use uuid::Uuid;

use super::bundles::Bundles;
use super::stubs::{Clearance, STUB_MIL};
use super::wiring::Wiring;
use crate::geom::{PointIndex, SegmentIndex, near};
use crate::report::Report;
use crate::sch::{Frame, junction};
use crate::sheet_text::flag;

const STUB_LABEL: &str =
    "harness signal flag placed at the end of an added 100 mil stub: its net has no loose end";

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
    /// The nets that got a label of their own, with its text.
    added: HashSet<(usize, String)>,
    /// What a flag's stub must keep clear of (#31).
    clearance: Clearance,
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
            added: HashSet::new(),
            clearance: Clearance::of(doc, sheet, frame),
        };
        for (i, l) in doc.net_labels.iter().enumerate() {
            if let Some(n) = out.net_at(l.location) {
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

    /// Give the net at `points`, one signal's entries, the global name `text`:
    /// at a loose end of the net, else at the end of a stub from it (#31),
    /// else on the entry. `points` is not empty.
    pub(super) fn name_net(
        &mut self,
        text: String,
        points: &[Pt],
        sheet: &mut SchematicSheet,
        report: &mut Report,
    ) {
        if points.iter().any(|at| self.rename(&text, *at, sheet)) {
            return;
        }
        let free = points.iter().find_map(|at| self.free_end(*at));
        // `on` is a point of the net the flag is on.
        let (label, on) = if let Some((at, turns)) = free {
            (self.label(text.clone(), at, turns), at)
        } else if let Some((from, to, turns)) = points.iter().find_map(|p| self.stub_end(*p)) {
            self.write_stub(from, to, sheet);
            let detail = serde_json::json!({ "name": text, "x": to.x, "y": to.y });
            report.warn_detail("sch.harness_label_stub", STUB_LABEL, detail);
            let mut label = self.label(text.clone(), from, turns);
            label.position = to;
            (label, from)
        } else {
            // Outwards from the entry, over the wire and off the connector.
            let at = points[0];
            // Over its wire only where the entry has one.
            if self.net_at(at).is_some() {
                self.report_on_wire(&text, at, report);
            }
            (self.label(text.clone(), at, self.outward(at)), at)
        };
        self.added.extend(self.net_at(on).map(|net| (net, text)));
        self.clearance.add_point(label.position);
        self.note(&label, sheet.labels.len());
        sheet.labels.push(label);
    }

    /// The quarter turns pointing away from the connector at entry `at`.
    fn outward(&self, at: Pt) -> u8 {
        match self.wiring.entry_side(at) {
            0 => 2,
            2 => 1,
            3 => 3,
            _ => 0,
        }
    }

    /// A clear stub for the net at entry `at`: its start (a wire end or
    /// bend point of the net, the nearest first, ties by x then y), its far
    /// end on the sheet, and its direction, tried away from the connector
    /// first, then across, then toward it.
    fn stub_end(&self, at: Pt) -> Option<(Pt, Point, u8)> {
        let net = self.net_at(at)?;
        let ends = self
            .segments
            .get(&net)?
            .iter()
            .map(|s| self.wiring.segments[*s]);
        let mut starts: Vec<Pt> = ends.flat_map(|(a, b)| [a, b]).collect();
        let distance = |p: &Pt| (p.x - at.x).hypot(p.y - at.y);
        starts.sort_by(|a, b| {
            let by_place = a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y));
            distance(a).total_cmp(&distance(b)).then(by_place)
        });
        starts.dedup_by(|a, b| near(*a, *b));
        let out = self.outward(at);
        let order = [out, (out + 1) % 4, (out + 3) % 4, (out + 2) % 4];
        for p in starts {
            let from = self.frame.world(p);
            if self.flags.contains(&from.um_key()) {
                continue;
            }
            for turns in order {
                // In source mils, then on the sheet as everything else is.
                let (dx, dy) =
                    [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][usize::from(turns)];
                let end = Pt::new(p.x + dx * STUB_MIL, p.y + dy * STUB_MIL);
                let to = self.frame.world(end);
                if !self.flags.contains(&to.um_key()) && self.clearance.clear(from, to) {
                    return Some((p, to, turns));
                }
            }
        }
        None
    }

    /// Write the stub from `from` (source) to `to`, with a junction at its
    /// start when three or more wire ends then meet there.
    fn write_stub(&mut self, from: Pt, to: Point, sheet: &mut SchematicSheet) {
        let start = self.frame.world(from);
        sheet.wires.push(Wire {
            uuid: Uuid::new_v4(),
            start,
            end: to,
            ..Default::default()
        });
        self.clearance.add_line(start, to);
        let key = start.um_key();
        let ends = sheet.wires.iter().flat_map(|w| [w.start, w.end]);
        let has_dot = sheet.junctions.iter().any(|j| j.position.um_key() == key);
        if !has_dot && ends.filter(|p| p.um_key() == key).count() >= 3 {
            sheet.junctions.push(junction(start));
        }
    }

    /// Report a flag put on the entry at `at`, over its wire.
    fn report_on_wire(&self, text: &str, at: Pt, report: &mut Report) {
        let connectors = self.doc.harness.connectors.iter();
        let mut entries = connectors.flat_map(|c| c.entries.iter().map(move |e| (c, e)));
        let entry = entries.find(|(c, e)| near(c.entry_point(e), at));
        let (harness, name) = entry.map_or(("", ""), |(c, e)| {
            (c.harness_type.as_str(), e.name.as_str())
        });
        let place = self.frame.world(at);
        report.warn_detail(
            "sch.harness_label_on_wire",
            format!(
                "harness signal {text} labelled on entry {name} of {harness}, over its wire: its net has no loose end and no clear stub"
            ),
            serde_json::json!({
                "name": text,
                "harness": harness,
                "entry": name,
                "x": place.x,
                "y": place.y,
            }),
        );
    }

    /// Report each net label of the source on crossing wires when the wire
    /// Signex does not give it to got a global label of the same name.
    pub(super) fn label_crossings(&self, report: &mut Report) {
        for l in &self.doc.net_labels {
            // As written (#30), as the added names are.
            let name = crate::overline::name(l.text.trim());
            if !self.wiring.crossing(l.location) {
                continue;
            }
            let own = self.net_at(l.location);
            let wires = self.wiring.at(l.location);
            let mut others = wires.iter().map(|s| self.net[*s]);
            if !others.any(|n| Some(n) != own && self.added.contains(&(n, name.to_string()))) {
                continue;
            }
            let place = self.frame.world(l.location);
            report.warn_detail(
                "sch.harness_label_crossing",
                format!(
                    "net label {name} is where wires cross without a junction, at x {} y {} mm; both wires now carry the name and are one net",
                    place.x, place.y
                ),
                serde_json::json!({ "label": name, "x": place.x, "y": place.y }),
            );
        }
    }

    /// The one net Signex gives an object at `at`: that of a wire ending
    /// there, else of the wire through it whose ends come first. An entry
    /// inside a segment has a junction, so its wires are one net.
    fn net_at(&self, at: Pt) -> Option<usize> {
        let ends = |s: &usize| {
            let (a, b) = self.wiring.segments[*s];
            let (a, b) = (self.frame.world(a).um_key(), self.frame.world(b).um_key());
            (a.min(b), a.max(b))
        };
        let on = self.wiring.at(at);
        let ending = on.iter().find(|s| self.wiring.has_end(**s, at));
        let anchor = ending.or_else(|| on.iter().min_by_key(|s| ends(s)));
        anchor.map(|s| self.net[*s])
    }

    /// Make a net label `text` on the entry at `entry` or its wire global. It
    /// keeps its point, and the label that would have been added carries the
    /// same name, so the nets are the same.
    fn rename(&mut self, text: &str, entry: Pt, sheet: &mut SchematicSheet) -> bool {
        let net = self.net_at(entry);
        let on_wires = net.iter().filter_map(|n| self.labels.get(n)).flatten();
        let mut sources: Vec<usize> = on_wires.copied().collect();
        sources.extend(self.label_at.at(entry));
        sources.sort_unstable();
        for i in sources {
            let source = &self.doc.net_labels[i];
            // Signal names are as written (#30), the labels' too.
            if crate::overline::name(source.text.trim()) != text {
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
        let net = self.net_at(at);
        let on_net = net.iter().filter_map(|n| self.segments.get(n)).flatten();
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
            style: Default::default(),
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

/// The bodies of the connectors by place: the middle line of each, in units of
/// the tallest, so that a point in a body is at most half a unit from its line.
pub(super) struct Bodies<'a> {
    connectors: &'a [HarnessConnector],
    unit: f64,
    middles: SegmentIndex,
}

impl<'a> Bodies<'a> {
    /// A connector's body, source frame: its top left and bottom right.
    pub(super) fn corners(c: &HarnessConnector) -> (Pt, Pt) {
        let far = Pt::new(c.location.x + c.size.x, c.location.y - c.size.y);
        (c.location, far)
    }

    fn new(connectors: &'a [HarnessConnector]) -> Self {
        let unit = connectors.iter().map(|c| c.size.y).fold(1.0, f64::max);
        let middle = |c: &HarnessConnector| {
            let y = (c.location.y - c.size.y / 2.0) / unit;
            let (from, to) = (c.location.x, c.location.x + c.size.x);
            (Pt::new(from / unit, y), Pt::new(to / unit, y))
        };
        let middles = connectors.iter().map(middle).enumerate();
        Self {
            connectors,
            unit,
            middles: SegmentIndex::with_reach(middles, 0.51),
        }
    }

    fn cover(&self, p: Pt) -> bool {
        let near = Pt::new(p.x / self.unit, p.y / self.unit);
        self.middles.at(near).into_iter().any(|i| {
            let (a, b) = Self::corners(&self.connectors[i]);
            (a.x..=b.x).contains(&p.x) && (b.y..=a.y).contains(&p.y)
        })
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
    let bodies = Bodies::new(connectors);
    let end = |p: Pt, from: Pt| {
        let pieces = wiring.at(p).into_iter().map(|s| wiring.segments[s]);
        let alone = pieces.filter(|s| !near(s.0, s.1)).count() == 1;
        if near(p, from) || !alone || taken.has(p) {
            return None;
        }
        if bodies.cover(p) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bodies_cover_what_a_search_through_all_finds() {
        let body = |i: u32| HarnessConnector {
            location: Pt::new(f64::from(i % 5) * 130.0, f64::from(i / 5) * 90.0 + 40.0),
            size: Pt::new(
                f64::from(i % 3) * 50.0 + 20.0,
                f64::from(i % 4) * 60.0 + 20.0,
            ),
            side: 1,
            primary: 10.0,
            harness_type: "BUS".into(),
            entries: Vec::new(),
        };
        let all: Vec<HarnessConnector> = (0..20).map(body).collect();
        let bodies = Bodies::new(&all);
        for x in -10..80 {
            for y in -30..50 {
                let p = Pt::new(f64::from(x) * 10.0, f64::from(y) * 10.0);
                let covers = |c: &HarnessConnector| {
                    let right = c.location.x + c.size.x;
                    let bottom = c.location.y - c.size.y;
                    (c.location.x..=right).contains(&p.x) && (bottom..=c.location.y).contains(&p.y)
                };
                assert_eq!(bodies.cover(p), all.iter().any(covers), "{p:?}");
            }
        }
        assert!(!Bodies::new(&[]).cover(Pt::new(0.0, 0.0)));
    }
}
