//! Which harness objects of a sheet are joined, in the source's own
//! coordinates. The rules are the ones Signex joins a harness by: lines end to
//! end or ending on each other, and connector tips, ports and sheet entries
//! that touch one.

use std::collections::{BTreeSet, HashSet};

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_harness::side_point;

use crate::sch::{connection_points, port_end};

/// Points closer than this (mils) are one point: half a micrometre.
pub(super) const NEAR: f64 = 0.02;

pub(super) fn near(a: Pt, b: Pt) -> bool {
    (a.x - b.x).hypot(a.y - b.y) < NEAR
}

pub(super) fn on_segment(p: Pt, a: Pt, b: Pt) -> bool {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    near(p, Pt::new(a.x + t * dx, a.y + t * dy))
}

pub(super) fn on_run(p: Pt, run: &[Pt]) -> bool {
    run.windows(2).any(|s| on_segment(p, s[0], s[1]))
}

/// A harness-typed or harness-touching sheet entry: its sheet symbol, its
/// place there and its point.
pub(super) struct EntryAt {
    pub symbol: usize,
    pub entry: usize,
    pub at: Pt,
}

/// One signal a bundle carries.
pub(super) struct Leaf {
    /// Entry names from the connector down.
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

pub(super) struct Bundles<'a> {
    doc: &'a SchDoc,
    /// Each port's connected end.
    pub ports: Vec<Pt>,
    pub entries: Vec<EntryAt>,
    /// Node -> its bundle. Nodes are the lines, then the connectors, the
    /// ports and the sheet entries.
    class: Vec<usize>,
    harness: HashSet<usize>,
}

fn find(parent: &[usize], mut i: usize) -> usize {
    while parent[i] != i {
        i = parent[i];
    }
    i
}

fn union(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (find(parent, a), find(parent, b));
    parent[a.max(b)] = a.min(b);
}

impl<'a> Bundles<'a> {
    pub(super) fn new(doc: &'a SchDoc) -> Self {
        let ends = connection_points(doc);
        let ports: Vec<Pt> = doc.ports.iter().map(|p| port_end(p, &ends).0).collect();
        let mut entries = Vec::new();
        for (symbol, s) in doc.sheet_symbols.iter().enumerate() {
            for (entry, e) in s.entries.iter().enumerate() {
                entries.push(EntryAt {
                    symbol,
                    entry,
                    at: side_point(s.location, s.size, e.side, e.distance),
                });
            }
        }

        let wires = &doc.harness.wires;
        let mut points: Vec<(usize, Pt)> = Vec::new();
        for (i, run) in wires.iter().enumerate() {
            points.extend(run.first().map(|p| (i, *p)));
            points.extend(run.last().map(|p| (i, *p)));
        }
        let singles = doc
            .harness
            .connectors
            .iter()
            .map(|c| c.tip())
            .chain(ports.iter().copied())
            .chain(entries.iter().map(|e| e.at));
        let first_single = points.len();
        points.extend(singles.enumerate().map(|(i, p)| (wires.len() + i, p)));
        let nodes = wires.len() + points.len() - first_single;

        let mut parent: Vec<usize> = (0..nodes).collect();
        for (k, &(node, p)) in points.iter().enumerate() {
            for (w, run) in wires.iter().enumerate() {
                if on_run(p, run) {
                    union(&mut parent, node, w);
                }
            }
            if k >= first_single {
                for &(other, q) in &points[first_single..k] {
                    if near(p, q) {
                        union(&mut parent, node, other);
                    }
                }
            }
        }
        let class: Vec<usize> = (0..nodes).map(|i| find(&parent, i)).collect();

        let mut b = Self {
            doc,
            ports,
            entries,
            class,
            harness: HashSet::new(),
        };
        let carriers = (0..wires.len() + doc.harness.connectors.len()).map(|n| b.class[n]);
        let typed_ports = (0..b.ports.len())
            .filter(|&i| doc.ports[i].harness_type.is_some())
            .map(|i| b.port_class(i));
        let typed_entries = (0..b.entries.len())
            .filter(|&i| b.entry_type(i).is_some())
            .map(|i| b.entry_class(i));
        let harness = carriers.chain(typed_ports).chain(typed_entries).collect();
        b.harness = harness;
        b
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

    /// Whether the bundle holds a harness object, and not only ordinary ports
    /// and sheet entries.
    pub(super) fn is_harness(&self, class: usize) -> bool {
        self.harness.contains(&class)
    }

    /// Every bundle that holds a harness object, in sheet order.
    pub(super) fn harness_classes(&self) -> BTreeSet<usize> {
        self.harness.iter().copied().collect()
    }

    /// The types the bundle's connectors carry.
    pub(super) fn connector_types(&self, class: usize) -> BTreeSet<&'a str> {
        (0..self.doc.harness.connectors.len())
            .filter(|&i| self.connector_class(i) == class)
            .map(|i| self.doc.harness.connectors[i].harness_type.as_str())
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// The bundle's type: from its connectors, else its sheet entries, else
    /// its ports.
    pub(super) fn type_of(&self, class: usize) -> Option<&'a str> {
        let entries = (0..self.entries.len())
            .filter(|&i| self.entry_class(i) == class)
            .filter_map(|i| self.entry_type(i));
        let ports = (0..self.ports.len())
            .filter(|&i| self.port_class(i) == class)
            .filter_map(|i| self.doc.ports[i].harness_type.as_deref());
        self.connector_types(class)
            .into_iter()
            .next()
            .or_else(|| entries.min())
            .or_else(|| ports.min())
    }

    /// Whether port `i` touches another object of its bundle.
    pub(super) fn port_is_joined(&self, i: usize) -> bool {
        let class = self.port_class(i);
        self.class.iter().filter(|c| **c == class).count() > 1
    }

    /// The bundle that continues at `at`, an entry of a connector of `own`.
    pub(super) fn nested_at(&self, at: Pt, own: usize) -> Option<usize> {
        let wires = self.doc.harness.wires.iter().enumerate();
        let on_wire = wires
            .filter(|(_, run)| on_run(at, run))
            .map(|(i, _)| self.class[i]);
        let tips = self.doc.harness.connectors.iter().enumerate();
        let on_tip = tips
            .filter(|(_, c)| near(c.tip(), at))
            .map(|(i, _)| self.connector_class(i));
        let on_port = (0..self.ports.len())
            .filter(|&i| near(self.ports[i], at))
            .map(|i| self.port_class(i));
        let on_entry = (0..self.entries.len())
            .filter(|&i| near(self.entries[i].at, at))
            .map(|i| self.entry_class(i));
        on_wire
            .chain(on_tip)
            .chain(on_port)
            .chain(on_entry)
            .find(|c| *c != own && self.is_harness(*c))
    }

    /// Whether a harness ends at `at`: a line, a connector, a typed port or a
    /// typed sheet entry. A line that only runs over `at` joins nothing there.
    pub(super) fn harness_ends_at(&self, at: Pt) -> bool {
        let wires = self.doc.harness.wires.iter();
        let mut ends = wires.flat_map(|run| [run.first(), run.last()]).flatten();
        let mut tips = self.doc.harness.connectors.iter().map(|c| c.tip());
        ends.any(|p| near(*p, at))
            || tips.any(|p| near(p, at))
            || (0..self.ports.len())
                .any(|i| self.doc.ports[i].harness_type.is_some() && near(self.ports[i], at))
            || (0..self.entries.len())
                .any(|i| self.entry_type(i).is_some() && near(self.entries[i].at, at))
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
        for (i, c) in self.doc.harness.connectors.iter().enumerate() {
            if self.connector_class(i) != class {
                continue;
            }
            for e in &c.entries {
                let at = c.entry_point(e);
                let nested = self.nested_at(at, class);
                path.push(e.name.clone());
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
