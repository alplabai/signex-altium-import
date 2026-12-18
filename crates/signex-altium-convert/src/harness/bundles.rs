//! Which harness objects of a sheet are joined, in the source's own
//! coordinates. The rules are the ones Signex joins a harness by: lines end to
//! end or ending on each other, and connector tips, ports and sheet entries
//! that touch one.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_harness::side_point;

use super::entry_names;
use crate::geom::{PointIndex, SegmentIndex, Sets, run_ends, segments};
use crate::port_end::Contacts;

/// A sheet entry: its sheet symbol, its place there and its point.
pub(super) struct EntryAt {
    pub symbol: usize,
    pub entry: usize,
    pub at: Pt,
}

/// One signal a bundle carries.
pub(super) struct Leaf {
    /// Entry names from the connector down, as written.
    pub path: Vec<String>,
    pub at: Pt,
    /// Another harness continues here whose signals this sheet does not show.
    pub through: bool,
    /// That harness is not followed because of [`MAX_DEPTH`].
    pub too_deep: bool,
}

/// Harnesses nested deeper than this are not followed. Real ones nest two or
/// three deep; a damaged or hostile file could exhaust the stack.
const MAX_DEPTH: usize = 64;

/// What one bundle holds, by place in the sheet.
#[derive(Default)]
pub(super) struct Parts<'a> {
    pub connectors: Vec<usize>,
    pub ports: Vec<usize>,
    pub entries: Vec<usize>,
    lines: usize,
    /// The types the connectors carry.
    pub connector_types: BTreeSet<&'a str>,
    /// The bundle's type: from its connectors, else its sheet entries, else
    /// its ports.
    pub harness_type: Option<&'a str>,
    /// Whether it holds a harness object, and not only ordinary ports and
    /// sheet entries.
    is_harness: bool,
}

pub(super) struct Bundles<'a> {
    doc: &'a SchDoc,
    /// Each port's connected end.
    pub ports: Vec<Pt>,
    pub entries: Vec<EntryAt>,
    /// Each connector's entry names, as written.
    pub names: Vec<Vec<String>>,
    /// Node -> its bundle. Nodes are the lines, then the connectors, the
    /// ports and the sheet entries.
    class: Vec<usize>,
    parts: BTreeMap<usize, Parts<'a>>,
    lines: SegmentIndex,
    /// Where a harness ends, with its node: line ends, tips, typed ports and
    /// typed sheet entries.
    ends: PointIndex<usize>,
}

impl<'a> Bundles<'a> {
    /// `renamed` holds the entries written with another name
    /// ([`entry_names::entry_names`]).
    pub(super) fn new(doc: &'a SchDoc, renamed: &HashMap<String, String>) -> Self {
        let contacts = Contacts::new(doc);
        let ports: Vec<Pt> = doc.ports.iter().map(|p| contacts.end_of(p).0).collect();
        let mut entries = Vec::new();
        for (symbol, s) in doc.sheet_symbols.iter().enumerate() {
            for (entry, e) in s.entries.iter().enumerate() {
                let at = side_point(s.location, s.size, e.side, e.distance);
                entries.push(EntryAt { symbol, entry, at });
            }
        }

        let wires = &doc.harness.wires;
        let connectors = &doc.harness.connectors;
        let singles: Vec<(Pt, usize)> = connectors
            .iter()
            .map(|c| c.tip())
            .chain(ports.iter().copied())
            .chain(entries.iter().map(|e| e.at))
            .zip(wires.len()..)
            .collect();
        let lines = SegmentIndex::new(segments(wires));
        let touching = PointIndex::new(singles.iter().copied());
        let mut sets = Sets::new(wires.len() + singles.len());
        for (p, node) in run_ends(wires).chain(singles.iter().copied()) {
            for line in lines.at(p) {
                sets.join(node, line);
            }
        }
        for &(p, node) in &singles {
            if let Some(first) = touching.at(p).min() {
                sets.join(node, first);
            }
        }

        let mut out = Self {
            doc,
            names: connectors
                .iter()
                .map(|c| entry_names::written(c, renamed))
                .collect(),
            ports,
            entries,
            class: sets.finish(),
            parts: BTreeMap::new(),
            lines,
            ends: PointIndex::new([]),
        };
        let typed = singles.into_iter().filter(|(_, node)| out.is_typed(*node));
        let ends = PointIndex::new(run_ends(wires).chain(typed));
        out.ends = ends;
        out.parts = out.collect_parts();
        out
    }

    /// Whether a connector, port or sheet entry carries a harness.
    fn is_typed(&self, node: usize) -> bool {
        let harness = &self.doc.harness;
        let Some(i) = node.checked_sub(harness.wires.len() + harness.connectors.len()) else {
            return true;
        };
        match i.checked_sub(self.ports.len()) {
            None => self.doc.ports[i].harness_type.is_some(),
            Some(entry) => self.entry_type(entry).is_some(),
        }
    }

    fn collect_parts(&self) -> BTreeMap<usize, Parts<'a>> {
        let doc = self.doc;
        let mut out: BTreeMap<usize, Parts<'a>> = BTreeMap::new();
        for class in &self.class[..doc.harness.wires.len()] {
            let parts = out.entry(*class).or_default();
            parts.lines += 1;
            parts.is_harness = true;
        }
        for (i, c) in doc.harness.connectors.iter().enumerate() {
            let parts = out.entry(self.connector_class(i)).or_default();
            parts.connectors.push(i);
            parts.is_harness = true;
            if !c.harness_type.is_empty() {
                parts.connector_types.insert(&c.harness_type);
            }
        }
        for (i, port) in doc.ports.iter().enumerate() {
            let parts = out.entry(self.port_class(i)).or_default();
            parts.ports.push(i);
            parts.is_harness |= port.harness_type.is_some();
        }
        for i in 0..self.entries.len() {
            let parts = out.entry(self.entry_class(i)).or_default();
            parts.entries.push(i);
            parts.is_harness |= self.entry_type(i).is_some();
        }
        for parts in out.values_mut() {
            let ports = parts.ports.iter();
            let ports = ports.filter_map(|&i| doc.ports[i].harness_type.as_deref());
            let entries = parts.entries.iter().filter_map(|&i| self.entry_type(i));
            let first = parts.connector_types.first().copied();
            parts.harness_type = first.or_else(|| entries.min()).or_else(|| ports.min());
        }
        out
    }

    pub(super) fn connector_class(&self, i: usize) -> usize {
        self.class[self.doc.harness.wires.len() + i]
    }

    pub(super) fn port_class(&self, i: usize) -> usize {
        self.class[self.doc.harness.wires.len() + self.doc.harness.connectors.len() + i]
    }

    pub(super) fn entry_class(&self, i: usize) -> usize {
        let ports = self.doc.harness.wires.len() + self.doc.harness.connectors.len();
        self.class[ports + self.ports.len() + i]
    }

    /// The harness type sheet entry `i` is saved with.
    pub(super) fn entry_type(&self, i: usize) -> Option<&'a str> {
        let e = &self.entries[i];
        self.doc.sheet_symbols[e.symbol].entries[e.entry]
            .harness_type
            .as_deref()
    }

    pub(super) fn parts(&self, class: usize) -> &Parts<'a> {
        &self.parts[&class]
    }

    pub(super) fn is_harness(&self, class: usize) -> bool {
        self.parts(class).is_harness
    }

    /// Every bundle that holds a harness object, in sheet order.
    pub(super) fn harnesses(&self) -> impl Iterator<Item = (usize, &Parts<'a>)> {
        let parts = self.parts.iter().map(|(class, parts)| (*class, parts));
        parts.filter(|(_, p)| p.is_harness)
    }

    /// Whether port `i` touches another object of its bundle.
    pub(super) fn port_is_joined(&self, i: usize) -> bool {
        let p = self.parts(self.port_class(i));
        p.lines + p.connectors.len() + p.ports.len() + p.entries.len() > 1
    }

    /// Whether `at` is on a harness line.
    pub(super) fn on_line(&self, at: Pt) -> bool {
        !self.lines.at(at).is_empty()
    }

    /// The bundle that continues at `at`, an entry of a connector of `own`.
    pub(super) fn nested_at(&self, at: Pt, own: usize) -> Option<usize> {
        let nodes = self.ends.at(at).filter(|node| self.class[*node] != own);
        nodes.min().map(|node| self.class[node])
    }

    /// Whether a harness ends at `at`: a line, a connector, a typed port or a
    /// typed sheet entry. A line that only runs over `at` joins nothing there.
    pub(super) fn harness_ends_at(&self, at: Pt) -> bool {
        self.ends.has(at)
    }

    /// The bundle, other than `own`, with a line that only runs over `at`.
    pub(super) fn passes_over(&self, at: Pt, own: usize) -> Option<usize> {
        if self.harness_ends_at(at) {
            return None;
        }
        let lines = self.lines.at(at).into_iter();
        lines.map(|l| self.class[l]).find(|class| *class != own)
    }

    /// Every signal of the bundle, nested harnesses expanded.
    pub(super) fn leaves(&self, class: usize) -> Vec<Leaf> {
        let mut out = Vec::new();
        self.leaves_under(class, &mut HashSet::new(), &mut Vec::new(), &mut out);
        out
    }

    /// Add the leaves of `class`, which the entries of `path` lead to.
    fn leaves_under(
        &self,
        class: usize,
        seen: &mut HashSet<usize>,
        path: &mut Vec<String>,
        out: &mut Vec<Leaf>,
    ) {
        if !seen.insert(class) {
            return;
        }
        for &i in &self.parts(class).connectors {
            let c = &self.doc.harness.connectors[i];
            for (e, name) in c.entries.iter().zip(&self.names[i]) {
                let at = c.entry_point(e);
                let nested = self.nested_at(at, class);
                path.push(name.clone());
                let too_deep = nested.is_some() && path.len() >= MAX_DEPTH;
                let before = out.len();
                if let (Some(n), false) = (nested, too_deep) {
                    self.leaves_under(n, seen, path, out);
                }
                if out.len() == before {
                    out.push(Leaf {
                        path: path.clone(),
                        at,
                        through: nested.is_some(),
                        too_deep,
                    });
                }
                path.pop();
            }
        }
    }
}
