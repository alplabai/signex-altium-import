//! Lookups by place. A sheet can hold thousands of objects, so finding what
//! touches a point must not go through all of them.

use std::collections::HashMap;

use altium_format::sch::Pt;

/// Points closer than this (mils) are one point: half a micrometre.
pub(crate) const NEAR: f64 = 0.02;

pub(crate) type Segment = (Pt, Pt);

pub(crate) fn near(a: Pt, b: Pt) -> bool {
    (a.x - b.x).hypot(a.y - b.y) < NEAR
}

/// Whether `p` is closer than `reach` to the segment.
fn touches(p: Pt, segment: Segment, reach: f64) -> bool {
    let f = foot_on(p, segment);
    (p.x - f.x).hypot(p.y - f.y) < reach
}

/// The point of `a`..`b` nearest to `p`.
fn foot_on(p: Pt, (a, b): Segment) -> Pt {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Pt::new(a.x + t * dx, a.y + t * dy)
}

/// How many directions `segments` run in; segments along one line count
/// once.
pub(crate) fn directions(segments: impl IntoIterator<Item = Segment>) -> usize {
    let mut seen: Vec<(f64, f64)> = Vec::new();
    for (a, b) in segments {
        let length = (b.x - a.x).hypot(b.y - a.y);
        let d = ((b.x - a.x) / length, (b.y - a.y) / length);
        let along = |o: &(f64, f64)| (o.0 * d.1 - o.1 * d.0).abs() < 1e-6;
        if !seen.iter().any(along) {
            seen.push(d);
        }
    }
    seen.len()
}

/// How many directions `segments` run in; segments along one line count
/// once.
pub(crate) fn directions(segments: impl IntoIterator<Item = Segment>) -> usize {
    let mut seen: Vec<(f64, f64)> = Vec::new();
    for (a, b) in segments {
        let length = (b.x - a.x).hypot(b.y - a.y);
        let d = ((b.x - a.x) / length, (b.y - a.y) / length);
        let along = |o: &(f64, f64)| (o.0 * d.1 - o.1 * d.0).abs() < 1e-6;
        if !seen.iter().any(along) {
            seen.push(d);
        }
    }
    seen.len()
}

/// The segments of every run, each with the place of its run.
pub(crate) fn segments(runs: &[Vec<Pt>]) -> impl Iterator<Item = (usize, Segment)> {
    let runs = runs.iter().enumerate();
    runs.flat_map(|(i, run)| run.windows(2).map(move |s| (i, (s[0], s[1]))))
}

/// The first and the last point of every run, each with the place of its run.
pub(crate) fn run_ends(runs: &[Vec<Pt>]) -> impl Iterator<Item = (Pt, usize)> {
    runs.iter().enumerate().flat_map(|(i, run)| {
        let ends = [run.first(), run.last()].into_iter().flatten();
        ends.map(move |p| (*p, i))
    })
}

fn cell(v: f64) -> i64 {
    v.floor() as i64
}

/// Points with a value each.
pub(crate) struct PointIndex<T> {
    cells: HashMap<(i64, i64), Vec<(Pt, T)>>,
}

impl<T: Copy> PointIndex<T> {
    pub(crate) fn new(items: impl IntoIterator<Item = (Pt, T)>) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<(Pt, T)>> = HashMap::new();
        for (p, value) in items {
            let key = (cell(p.x), cell(p.y));
            cells.entry(key).or_default().push((p, value));
        }
        Self { cells }
    }

    /// The points no further than `reach` from `p` on either axis, and some
    /// beyond.
    pub(crate) fn around(&self, p: Pt, reach: f64) -> impl Iterator<Item = (Pt, T)> {
        let xs = cell(p.x - reach)..=cell(p.x + reach);
        let ys = cell(p.y - reach)..=cell(p.y + reach);
        xs.flat_map(move |x| ys.clone().map(move |y| (x, y)))
            .filter_map(|key| self.cells.get(&key))
            .flatten()
            .copied()
    }

    /// The values of the points that are `p`.
    pub(crate) fn at(&self, p: Pt) -> impl Iterator<Item = T> {
        let found = self.around(p, NEAR).filter(move |(q, _)| near(*q, p));
        found.map(|(_, value)| value)
    }

    pub(crate) fn has(&self, p: Pt) -> bool {
        self.at(p).next().is_some()
    }
}

struct Span {
    segment: Segment,
    id: usize,
    /// Its extent along the axis the list is sorted on.
    from: f64,
    to: f64,
    /// The largest `to` up to here in the list.
    furthest: f64,
}

/// Segments with a number each. Level and upright ones are kept by the line
/// they are on, the others together, and each list is sorted along its axis.
pub(crate) struct SegmentIndex {
    reach: f64,
    level: HashMap<i64, Vec<Span>>,
    upright: HashMap<i64, Vec<Span>>,
    slanted: Vec<Span>,
}

impl SegmentIndex {
    pub(crate) fn new(items: impl IntoIterator<Item = (usize, Segment)>) -> Self {
        Self::with_reach(items, NEAR)
    }

    /// An index whose segments a point touches when closer than `reach`.
    pub(crate) fn with_reach(
        items: impl IntoIterator<Item = (usize, Segment)>,
        reach: f64,
    ) -> Self {
        let mut out = Self {
            reach,
            level: HashMap::new(),
            upright: HashMap::new(),
            slanted: Vec::new(),
        };
        for (id, segment) in items {
            let (a, b) = segment;
            let (list, from, to) = if a.y == b.y {
                (out.level.entry(cell(a.y)).or_default(), a.x, b.x)
            } else if a.x == b.x {
                (out.upright.entry(cell(a.x)).or_default(), a.y, b.y)
            } else {
                (&mut out.slanted, a.x, b.x)
            };
            list.push(Span {
                segment,
                id,
                from: from.min(to),
                to: from.max(to),
                furthest: 0.0,
            });
        }
        let lists = out.level.values_mut().chain(out.upright.values_mut());
        for list in lists.chain([&mut out.slanted]) {
            list.sort_by(|a, b| a.from.total_cmp(&b.from));
            let mut furthest = f64::NEG_INFINITY;
            for span in list {
                furthest = furthest.max(span.to);
                span.furthest = furthest;
            }
        }
        out
    }

    /// The numbers of the segments `p` lies on, in order, each once.
    pub(crate) fn at(&self, p: Pt) -> Vec<usize> {
        let mut out: Vec<usize> = self.touching(p).iter().map(|s| s.id).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The point of a segment `p` lies on nearest to it: `p` moved onto the
    /// line (#31). Ties go to the first segment by number.
    pub(crate) fn foot(&self, p: Pt) -> Option<Pt> {
        let mut spans = self.touching(p);
        spans.sort_by_key(|s| s.id);
        let feet = spans.into_iter().map(|s| foot_on(p, s.segment));
        let distance = |q: &Pt| (q.x - p.x).hypot(q.y - p.y);
        feet.min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    fn touching(&self, p: Pt) -> Vec<&Span> {
        let mut out = Vec::new();
        for (lists, across, along) in [(&self.level, p.y, p.x), (&self.upright, p.x, p.y)] {
            for key in cell(across - self.reach)..=cell(across + self.reach) {
                if let Some(list) = lists.get(&key) {
                    search(list, along, p, self.reach, &mut out);
                }
            }
        }
        search(&self.slanted, p.x, p, self.reach, &mut out);
        out
    }
}

/// The spans of `list`, sorted along the axis `v` is on, that `p` touches.
fn search<'s>(list: &'s [Span], v: f64, p: Pt, reach: f64, out: &mut Vec<&'s Span>) {
    let end = list.partition_point(|s| s.from <= v + reach);
    for s in list[..end].iter().rev() {
        if s.furthest < v - reach {
            break;
        }
        if touches(p, s.segment, reach) {
            out.push(s);
        }
    }
}

/// Sets of numbers that are joined two by two.
pub(crate) struct Sets {
    parent: Vec<usize>,
}

impl Sets {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
        }
    }

    /// The set `i` is in, named by its least number.
    fn find(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.parent[a.max(b)] = a.min(b);
    }

    pub(crate) fn join_all(&mut self, items: &[usize]) {
        for pair in items.windows(2) {
            self.join(pair[0], pair[1]);
        }
    }

    /// The set of each number.
    pub(crate) fn finish(mut self) -> Vec<usize> {
        (0..self.parent.len()).map(|i| self.find(i)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indexes_find_what_a_search_through_all_finds() {
        // Level, upright, slanted and zero-length segments, some on the edge
        // of a cell, some inside longer ones.
        let mut all: Vec<Segment> = Vec::new();
        for i in 0..12 {
            let v = f64::from(i) * 2.5;
            all.push((Pt::new(v, 10.0), Pt::new(30.0 - v, 10.0)));
            all.push((Pt::new(10.0, v), Pt::new(10.0, v + 5.0)));
            all.push((Pt::new(v, 0.0), Pt::new(0.0, v + 1.0)));
            all.push((Pt::new(v, v), Pt::new(v, v)));
        }
        let index = SegmentIndex::new(all.iter().copied().enumerate());
        let points = PointIndex::new(all.iter().enumerate().map(|(i, s)| (s.0, i)));
        for x in 0..61 {
            for y in 0..61 {
                for off in [0.0, 0.015, -0.015, 0.025] {
                    let p = Pt::new(f64::from(x) * 0.5 + off, f64::from(y) * 0.5);
                    let on = |i: &usize| touches(p, all[*i], NEAR);
                    let want: Vec<usize> = (0..all.len()).filter(on).collect();
                    assert_eq!(index.at(p), want, "{p:?}");
                    let mut got: Vec<usize> = points.at(p).collect();
                    got.sort_unstable();
                    let starts = |i: &usize| near(all[*i].0, p);
                    let want: Vec<usize> = (0..all.len()).filter(starts).collect();
                    assert_eq!(got, want, "{p:?}");
                }
            }
        }
    }
}
