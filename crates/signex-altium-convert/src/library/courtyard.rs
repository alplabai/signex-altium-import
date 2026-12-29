//! The courtyard of a library footprint: the largest closed loop of the
//! lines, arcs, regions and fills on its courtyard layers is the outline
//! (Signex checks one outline per footprint). Everything else there is
//! kept as a drawing on its own courtyard layer, not part of the outline;
//! on a board the courtyard box includes it (#114).

use super::*;

/// A courtyard line: its two ends, footprint mm.
type Seg = ([f64; 2], [f64; 2]);

/// Courtyard lines (tracks, arc chords, and the edges of courtyard regions
/// and fills) past which the loop search is not run and the courtyard is
/// their bounding box, reported: the search grows with the cube of the
/// lines, so one search stays near 1e8 steps.
pub(super) const MAX_COURTYARD_SEGMENTS: usize = 500;

/// What a loop search found.
enum Search {
    /// The largest loop's corners, and the lines that are not its edges.
    Found(Vec<[f64; 2]>, Vec<usize>),
    /// The search ran (or had too few or too many lines) and none closes.
    NoLoop,
    /// The search was not run: its steps are more than the work left.
    OverBudget,
}

/// The steps a loop search over `lines` courtyard lines is counted as
/// (the cube). Every search of a footprint, the first included, takes
/// them off one budget of the size of `super::MAX_WORK` (200 000 000
/// steps), started afresh for the courtyard, not what `check_work` left;
/// once it is spent no further loop is searched for and the lines left
/// are loose (reported in `search_stopped`). The work of `units`,
/// `is_loose` and the `contains` calls is not charged: at most about
/// 1.6e8 steps, the same order.
fn search_steps(lines: usize) -> u128 {
    (lines as u128).pow(3)
}

/// Where one courtyard line came from: its layer and stroke width, and the
/// arc, region or fill it is an edge or chord of.
struct Source {
    layer: Layer,
    width: f64,
    whole: Option<usize>,
}

/// An arc (or circle), region or fill whose edges or chords are courtyard
/// lines: written as itself when none of its lines is in the outline.
struct Whole {
    kind: FpGraphicKind,
    filled: bool,
}

/// One drawing kept: a courtyard line (by index), or a whole arc, region
/// or fill (by index into the wholes).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Line(usize),
    Whole(usize),
}

/// The courtyard lines of one footprint, in the order they were read.
#[derive(Default)]
pub(super) struct Courtyard {
    segs: Vec<Seg>,
    from: Vec<Source>,
    wholes: Vec<Whole>,
}

impl Courtyard {
    pub(super) fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    pub(super) fn add_line(&mut self, layer: Layer, width: f64, seg: Seg) {
        self.segs.push(seg);
        self.from.push(Source {
            layer,
            width,
            whole: None,
        });
    }

    /// An arc or circle (`kind`) drawn as its `chords`.
    pub(super) fn add_arc(
        &mut self,
        layer: Layer,
        width: f64,
        kind: FpGraphicKind,
        chords: Vec<Seg>,
    ) {
        self.add_whole(
            layer,
            width,
            Whole {
                kind,
                filled: false,
            },
            chords,
        );
    }

    /// A filled region or fill, drawn as its edges.
    pub(super) fn add_polygon(&mut self, layer: Layer, width: f64, vertices: &[[f64; 2]]) {
        let n = vertices.len();
        let edges = (0..n).map(|i| (vertices[i], vertices[(i + 1) % n]));
        let kind = FpGraphicKind::Polygon {
            vertices: vertices.to_vec(),
        };
        self.add_whole(layer, width, Whole { kind, filled: true }, edges);
    }

    fn add_whole(
        &mut self,
        layer: Layer,
        width: f64,
        whole: Whole,
        lines: impl IntoIterator<Item = Seg>,
    ) {
        let k = self.wholes.len();
        self.wholes.push(whole);
        for seg in lines {
            self.add_line(layer, width, seg);
            if let Some(source) = self.from.last_mut() {
                source.whole = Some(k);
            }
        }
    }

    /// The footprint's courtyard: the largest closed loop, the rest kept
    /// as drawings; an outline that does not close (or too many lines to
    /// search) is replaced by the bounding box, reported.
    pub(super) fn resolve(&self, fp: &mut Footprint, names: &LayerNames, report: &mut Report) {
        if self.is_empty() {
            return;
        }
        let all: Vec<usize> = (0..self.segs.len()).collect();
        // One budget for every loop search of the footprint, as large as
        // the footprint checks' (not what they left).
        let mut work = super::MAX_WORK;
        match self.take_loop(&all, &mut work) {
            Some((points, rest)) => {
                let outline_box = extent_of(points.iter().copied());
                fp.courtyard = Polygon::new(points);
                self.keep_as_drawings(&rest, outline_box, &mut work, fp, names, report);
            }
            None => self.open_bounding_box(fp, report),
        }
    }

    fn open_bounding_box(&self, fp: &mut Footprint, report: &mut Report) {
        let lines = self.segs.len();
        let message = if lines > MAX_COURTYARD_SEGMENTS {
            format!(
                "courtyard of {lines} lines, more than the {MAX_COURTYARD_SEGMENTS} that are searched for an outline, replaced by its bounding box"
            )
        } else {
            format!("open courtyard outline of {lines} lines replaced by its bounding box")
        };
        report.warn_detail(
            "footprint.courtyard_open_bbox",
            message,
            serde_json::json!({ "lines": lines, "limit": MAX_COURTYARD_SEGMENTS }),
        );
        fp.courtyard = Polygon::new(bounding_box(&self.segs));
    }

    /// The largest closed loop of the lines `among` (indices), and the
    /// lines of `among` that are not its edges. `None` when none closes,
    /// or the search was not run (see [`Self::search`]).
    fn take_loop(&self, among: &[usize], work: &mut u128) -> Option<(Vec<[f64; 2]>, Vec<usize>)> {
        match self.search(among, work) {
            Search::Found(points, left) => Some((points, left)),
            Search::NoLoop | Search::OverBudget => None,
        }
    }

    /// Search `among` for its largest closed loop. A search that runs
    /// takes its steps off `work`; one past the `work` left is not run
    /// (`OverBudget`), as is one past the search limit or of fewer than 3
    /// lines (`NoLoop`).
    fn search(&self, among: &[usize], work: &mut u128) -> Search {
        let steps = search_steps(among.len());
        if among.len() < 3 || among.len() > MAX_COURTYARD_SEGMENTS {
            return Search::NoLoop;
        }
        if steps > *work {
            return Search::OverBudget;
        }
        *work -= steps;
        let segs: Vec<Seg> = among.iter().map(|&i| self.segs[i]).collect();
        let Some(points) = chain(&segs) else {
            return Search::NoLoop;
        };
        let left = left_of_outline(&segs, &points);
        // A loop that took no edge would be found again for ever.
        if left.len() >= segs.len() {
            return Search::NoLoop;
        }
        Search::Found(points, left.into_iter().map(|k| among[k]).collect())
    }

    /// Keep the lines `rest` (not in the outline) as drawings on their
    /// courtyard layers, and say what they were: each further closed
    /// outline and the loose lines, each only when it reaches outside
    /// `outline_box` (the outline's box), with how far. One inside it, such
    /// as a centre cross or a body outline, leaves the board's courtyard
    /// box as it is and is not said (#137).
    fn keep_as_drawings(
        &self,
        rest: &[usize],
        outline_box: Extent,
        work: &mut u128,
        fp: &mut Footprint,
        names: &LayerNames,
        report: &mut Report,
    ) {
        let drawn = self.drawable(rest, names, report);
        let (outlines, loose, stopped) = self.further_outlines(&drawn, work);
        let units = self.units(&drawn);
        for &unit in &units {
            if let Some((layer, g)) = self.graphic(unit)
                && let Ok(board) = other_layer(layer, names)
            {
                fp.layer_graphics.push(FpLayerGraphic::new(board, g));
            }
        }
        let past = |of: &[Unit]| {
            (of.iter())
                .map(|&unit| self.reach(unit).past(&outline_box))
                .fold(0.0, f64::max)
        };
        let further: Vec<Outside> = (outlines.iter().enumerate())
            .map(|(n, (corners, members))| Outside {
                outline: n + 2,
                corners: *corners,
                past_mm: past(&self.units(members)),
            })
            .filter(|o| o.past_mm > EXTENT_TOLERANCE_MM)
            .collect();
        let strays: Vec<Unit> = (units.iter().copied())
            .filter(|&unit| self.is_loose(unit, &loose))
            .filter(|&unit| self.reach(unit).past(&outline_box) > EXTENT_TOLERANCE_MM)
            .collect();
        let lines = (strays.len(), past(&strays));
        report_kept(&fp.name, &further, lines, stopped, report);
    }

    /// The box a unit adds to the board's courtyard box, as Signex takes it
    /// (pcb-geom `courtyard_outline`): its points, an arc or circle as its
    /// centre and radius (the whole circle), the line width left out.
    fn reach(&self, unit: Unit) -> Extent {
        match unit {
            Unit::Line(i) => extent_of([self.segs[i].0, self.segs[i].1]),
            Unit::Whole(k) => match &self.wholes[k].kind {
                FpGraphicKind::Circle { center, radius }
                | FpGraphicKind::Arc { center, radius, .. } => {
                    let [x, y] = *center;
                    let r = radius.abs();
                    extent_of([[x - r, y - r], [x + r, y + r]])
                }
                _ => extent_of(
                    self.lines_of(k)
                        .flat_map(|j| [self.segs[j].0, self.segs[j].1]),
                ),
            },
        }
    }

    /// The closed loops among the lines `drawn`, taken until none closes:
    /// the corner count and lines of each further outline, and the lines
    /// that are in none. A loop made of one circle alone is no outline: its lines stay
    /// with the loose ones, counted as a drawing. The searches take their
    /// steps off `work`; when it is spent the rest stay loose and the last
    /// value says so.
    fn further_outlines(&self, drawn: &[usize], work: &mut u128) -> (Vec<Loop>, Vec<usize>, bool) {
        let mut outlines: Vec<Loop> = Vec::new();
        let mut round: Vec<usize> = Vec::new();
        let mut rest = drawn.to_vec();
        let mut stopped = false;
        loop {
            let (points, left) = match self.search(&rest, work) {
                Search::Found(points, left) => (points, left),
                Search::NoLoop => break,
                Search::OverBudget => {
                    stopped = true;
                    break;
                }
            };
            let members: Vec<usize> = (rest.iter().copied())
                .filter(|i| !left.contains(i))
                .collect();
            if self.is_one_circle(&members) {
                round.extend(members);
            } else {
                outlines.push((points.len(), members));
            }
            rest = left;
        }
        rest.extend(round);
        (outlines, rest, stopped)
    }

    /// Whether every line of `members` is a chord of the same circle.
    fn is_one_circle(&self, members: &[usize]) -> bool {
        let Some(k) = members.first().and_then(|&i| self.from[i].whole) else {
            return false;
        };
        matches!(self.wholes[k].kind, FpGraphicKind::Circle { .. })
            && members.iter().all(|&i| self.from[i].whole == Some(k))
    }

    /// The lines of `rest` whose layer is a drawing layer; a courtyard
    /// layer should be one, and one that is not is said, never silent.
    fn drawable(&self, rest: &[usize], names: &LayerNames, report: &mut Report) -> Vec<usize> {
        let mut said: Vec<usize> = Vec::new();
        let mut kept = Vec::new();
        for &i in rest {
            let layer = self.from[i].layer;
            let Err(why) = other_layer(layer, names) else {
                kept.push(i);
                continue;
            };
            // An arc or region is said once, not once per chord or edge.
            let first = match self.from[i].whole {
                Some(k) if said.contains(&k) => false,
                Some(k) => {
                    said.push(k);
                    true
                }
                None => true,
            };
            if first {
                report.warn_detail(
                    "footprint.graphic_layer_unmapped",
                    format!("graphic on {} dropped: {why}", names.of(layer)),
                    serde_json::json!({ "layer": names.of(layer).to_string() }),
                );
            }
        }
        kept
    }

    /// The indices of the lines of the arc, region or fill `k`.
    fn lines_of(&self, k: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.from.len()).filter(move |&j| self.from[j].whole == Some(k))
    }

    /// What to write for the lines `drawn`: an arc, region or fill all of
    /// whose lines are among them is written whole (a filled region keeps
    /// its fill, a circle stays a circle); the other lines stay lines.
    fn units(&self, drawn: &[usize]) -> Vec<Unit> {
        let mut units = Vec::new();
        let mut seen: Vec<usize> = Vec::new();
        for &i in drawn {
            match self.from[i].whole {
                Some(k) if self.lines_of(k).all(|j| drawn.contains(&j)) => {
                    if !seen.contains(&k) {
                        seen.push(k);
                        units.push(Unit::Whole(k));
                    }
                }
                _ => units.push(Unit::Line(i)),
            }
        }
        units
    }

    /// The layer and graphic of a unit.
    fn graphic(&self, unit: Unit) -> Option<(Layer, FpGraphic)> {
        let (i, kind, filled) = match unit {
            Unit::Line(i) => {
                let (from, to) = self.segs[i];
                (i, FpGraphicKind::Line { from, to }, false)
            }
            Unit::Whole(k) => {
                let whole = &self.wholes[k];
                (self.lines_of(k).next()?, whole.kind.clone(), whole.filled)
            }
        };
        let source = &self.from[i];
        let g = FpGraphic {
            sketch_entity: None,
            kind,
            stroke_width: source.width,
            filled,
        };
        Some((source.layer, g))
    }

    /// Whether every line of `unit` is among `loose`.
    fn is_loose(&self, unit: Unit, loose: &[usize]) -> bool {
        match unit {
            Unit::Line(i) => loose.contains(&i),
            Unit::Whole(k) => self.lines_of(k).all(|j| loose.contains(&j)),
        }
    }
}

/// A further closed outline: its corner count and its lines.
type Loop = (usize, Vec<usize>);

/// A further closed outline that reaches outside the outline's box: its
/// number (the courtyard outline is 1), corner count and how far, mm.
struct Outside {
    outline: usize,
    corners: usize,
    past_mm: f64,
}

/// `mm` to a tenth of a micrometre, as the report gives a distance (a mil
/// is 0.0254 mm).
fn reported_mm(mm: f64) -> f64 {
    (mm * 10_000.0).round() / 10_000.0
}

/// Say what was kept and reaches outside the outline's box: each further
/// closed outline, and `lines` (a count, and the furthest reach in mm)
/// loose lines or arcs.
fn report_kept(
    footprint: &str,
    further: &[Outside],
    (lines, past_mm): (usize, f64),
    stopped: bool,
    report: &mut Report,
) {
    for o in further {
        let outside_mm = reported_mm(o.past_mm);
        report.warn_detail(
            "footprint.courtyard_second_outline",
            format!(
                "a courtyard outline besides the largest kept as a drawing on its courtyard layer, not part of the courtyard outline, reaching {outside_mm} mm past its box; on a board the courtyard box includes it"
            ),
            serde_json::json!({
                "footprint": footprint,
                "outline": o.outline,
                "corners": o.corners,
                "outside_mm": outside_mm,
            }),
        );
    }
    if lines > 0 {
        let outside_mm = reported_mm(past_mm);
        let stop = if stopped {
            "; the search for further closed outlines stopped at the work budget"
        } else {
            ""
        };
        report.warn_detail(
            "footprint.courtyard_lines_drawn",
            format!(
                "{lines} courtyard line(s) or arc(s) outside the closed outline kept as drawings on their courtyard layer, not part of the courtyard outline, reaching up to {outside_mm} mm past its box; on a board the courtyard box includes them{stop}"
            ),
            serde_json::json!({
                "footprint": footprint,
                "segments": lines,
                "outside_mm": outside_mm,
                "search_stopped": stopped,
            }),
        );
    }
}

/// The largest closed loop the segments form, ignoring strays such as a
/// centre cross drawn on the courtyard layer.
fn chain(segs: &[Seg]) -> Option<Vec<[f64; 2]>> {
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
    let mut best: Option<(f64, Vec<[f64; 2]>)> = None;
    for first in 0..segs.len() {
        let mut used = vec![false; segs.len()];
        used[first] = true;
        let (start, mut at) = segs[first];
        let mut points = vec![start];
        let closed = loop {
            if near(at, start) {
                break true;
            }
            let Some(i) =
                (0..segs.len()).find(|&i| !used[i] && (near(segs[i].0, at) || near(segs[i].1, at)))
            else {
                break false;
            };
            used[i] = true;
            points.push(at);
            at = if near(segs[i].0, at) {
                segs[i].1
            } else {
                segs[i].0
            };
        };
        if closed && points.len() >= 3 {
            let area = shoelace(&points).abs();
            if best.as_ref().is_none_or(|(a, _)| area > *a) {
                best = Some((area, points));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// The indices of `segs` that are not an edge of the closed `outline`
/// (its corners in order, the last joined to the first), at `chain`'s
/// tolerance.
fn left_of_outline(segs: &[Seg], outline: &[[f64; 2]]) -> Vec<usize> {
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
    let n = outline.len();
    let mut edges: Vec<Seg> = (0..n).map(|i| (outline[i], outline[(i + 1) % n])).collect();
    let mut left = Vec::new();
    for (i, &(a, b)) in segs.iter().enumerate() {
        // Each outline edge stands for one segment: a repeated line is
        // left over.
        let hit = edges
            .iter()
            .position(|&(p, q)| (near(a, p) && near(b, q)) || (near(a, q) && near(b, p)));
        match hit {
            Some(k) => {
                edges.swap_remove(k);
            }
            None => left.push(i),
        }
    }
    left
}

fn shoelace(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
        .sum::<f64>()
        / 2.0
}

fn bounding_box(segs: &[Seg]) -> Vec<[f64; 2]> {
    let pts = segs.iter().flat_map(|(a, b)| [*a, *b]);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for [x, y] in pts {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// An axis-aligned box, footprint mm: `[x0, y0, x1, y1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Extent([f64; 4]);

/// How far, in mm, a box may pass another and still count as inside it:
/// below the nanometre Signex stores.
const EXTENT_TOLERANCE_MM: f64 = 1e-7;

impl Extent {
    /// How far, in mm, this box reaches past `outer` on its furthest side;
    /// 0 when it lies inside.
    fn past(&self, outer: &Extent) -> f64 {
        let ([x0, y0, x1, y1], [ox0, oy0, ox1, oy1]) = (self.0, outer.0);
        [ox0 - x0, oy0 - y0, x1 - ox1, y1 - oy1]
            .into_iter()
            .fold(0.0, f64::max)
    }
}

/// The box of `points`.
fn extent_of(points: impl IntoIterator<Item = [f64; 2]>) -> Extent {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for [x, y] in points {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    Extent([x0, y0, x1, y1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(o: f64, s: f64) -> [Seg; 4] {
        [
            ([o, o], [o + s, o]),
            ([o + s, o], [o + s, o + s]),
            ([o + s, o + s], [o, o + s]),
            ([o, o + s], [o, o]),
        ]
    }

    fn all(cy: &Courtyard) -> Vec<usize> {
        (0..cy.segs.len()).collect()
    }

    #[test]
    fn chain_closes_a_rectangle_in_any_segment_order() {
        let segs = [
            ([0.0, 0.0], [1.0, 0.0]),
            ([1.0, 1.0], [0.0, 1.0]),
            ([1.0, 0.0], [1.0, 1.0]),
            ([0.0, 0.0], [0.0, 1.0]),
        ];
        let pts = chain(&segs).unwrap();
        assert_eq!(pts.len(), 4);
    }

    #[test]
    fn chain_ignores_a_centre_cross() {
        let segs = [
            ([0.0, 0.0], [2.0, 0.0]),
            ([0.9, 1.0], [1.1, 1.0]),
            ([2.0, 0.0], [2.0, 2.0]),
            ([1.0, 0.9], [1.0, 1.1]),
            ([2.0, 2.0], [0.0, 2.0]),
            ([0.0, 2.0], [0.0, 0.0]),
        ];
        assert_eq!(chain(&segs).unwrap().len(), 4);
    }

    #[test]
    fn chain_rejects_an_open_outline() {
        assert!(chain(&[([0.0, 0.0], [1.0, 0.0]), ([1.0, 0.0], [1.0, 1.0])]).is_none());
    }

    #[test]
    fn the_segments_left_of_two_squares_are_the_second_loop() {
        let mut segs: Vec<Seg> = square(0.0, 4.0).to_vec();
        segs.extend(square(10.0, 1.0));
        segs.push(([1.0, 2.0], [3.0, 2.0]));
        let outline = chain(&segs).expect("a loop");
        let left = left_of_outline(&segs, &outline);
        assert_eq!(left, [4, 5, 6, 7, 8]);
        let rest: Vec<_> = left.iter().map(|&i| segs[i]).collect();
        let second = chain(&rest).expect("a second loop");
        assert_eq!(left_of_outline(&rest, &second), [4]);
    }

    #[test]
    fn loops_are_taken_until_none_closes() {
        let mut cy = Courtyard::default();
        for (o, s) in [(0.0, 4.0), (10.0, 1.0), (20.0, 2.0)] {
            for seg in square(o, s) {
                cy.add_line(Layer(71), 0.1, seg);
            }
        }
        cy.add_line(Layer(71), 0.1, ([1.0, 2.0], [3.0, 2.0]));
        let (outline, rest) = cy.take_loop(&all(&cy), &mut big()).expect("the largest");
        assert_eq!((outline.len(), rest.len()), (4, 9));
        let (second, rest) = cy.take_loop(&rest, &mut big()).expect("the next");
        assert_eq!((second.len(), rest.len()), (4, 5));
        let (third, rest) = cy.take_loop(&rest, &mut big()).expect("the last");
        assert_eq!((third.len(), rest.len()), (4, 1));
        assert!(cy.take_loop(&rest, &mut big()).is_none());
    }

    #[test]
    fn a_region_with_every_edge_left_over_is_one_filled_polygon() {
        let mut cy = Courtyard::default();
        for seg in square(0.0, 4.0) {
            cy.add_line(Layer(71), 0.1, seg);
        }
        let corners = [[10.0, 10.0], [11.0, 10.0], [11.0, 11.0], [10.0, 11.0]];
        cy.add_polygon(Layer(71), 0.0, &corners);
        let (_, rest) = cy.take_loop(&all(&cy), &mut big()).expect("the square");
        assert_eq!(cy.units(&rest), [Unit::Whole(0)]);
        let (_, g) = cy.graphic(Unit::Whole(0)).expect("a graphic");
        assert!(g.filled);
        assert_eq!(
            g.kind,
            FpGraphicKind::Polygon {
                vertices: corners.to_vec()
            }
        );
    }

    #[test]
    fn a_circle_with_every_chord_left_over_stays_a_circle() {
        let mut cy = Courtyard::default();
        let chords = vec![
            ([1.0, 0.0], [-0.5, 0.8]),
            ([-0.5, 0.8], [-0.5, -0.8]),
            ([-0.5, -0.8], [1.0, 0.0]),
        ];
        let circle = FpGraphicKind::Circle {
            center: [0.0, 0.0],
            radius: 1.0,
        };
        cy.add_arc(Layer(71), 0.2, circle.clone(), chords);
        assert_eq!(cy.units(&[0, 1, 2]), [Unit::Whole(0)]);
        let (_, g) = cy.graphic(Unit::Whole(0)).expect("a graphic");
        assert_eq!((g.kind, g.stroke_width, g.filled), (circle, 0.2, false));
        // With a chord in the outline the others stay lines.
        assert_eq!(cy.units(&[1, 2]), [Unit::Line(1), Unit::Line(2)]);
        // A circle alone is no further outline: its lines stay loose.
        let (corners, loose, stopped) = cy.further_outlines(&[0, 1, 2], &mut big());
        assert!(corners.is_empty() && !stopped);
        assert_eq!(loose.len(), 3);
    }

    #[test]
    fn two_half_circles_forming_a_round_loop_are_an_outline() {
        let mut cy = Courtyard::default();
        let half = |start_deg: f64, end_deg: f64| FpGraphicKind::Arc {
            center: [0.0, 0.0],
            radius: 1.0,
            start_deg,
            end_deg,
        };
        let upper = vec![([1.0, 0.0], [0.0, 1.0]), ([0.0, 1.0], [-1.0, 0.0])];
        let lower = vec![([-1.0, 0.0], [0.0, -1.0]), ([0.0, -1.0], [1.0, 0.0])];
        cy.add_arc(Layer(71), 0.2, half(0.0, 180.0), upper);
        cy.add_arc(Layer(71), 0.2, half(180.0, 360.0), lower);
        let (outlines, loose, _) = cy.further_outlines(&[0, 1, 2, 3], &mut big());
        let corners: Vec<usize> = outlines.iter().map(|(n, _)| *n).collect();
        assert_eq!(corners, [4]);
        assert!(loose.is_empty());
    }

    #[test]
    fn a_spent_work_budget_stops_the_search_and_leaves_the_rest_loose() {
        // 100 separate triangles, the last the largest.
        let mut cy = Courtyard::default();
        for i in 0..100 {
            let (o, s) = (10.0 * f64::from(i), 1.0 + 0.001 * f64::from(i));
            cy.add_line(Layer(71), 0.1, ([o, 0.0], [o + s, 0.0]));
            cy.add_line(Layer(71), 0.1, ([o + s, 0.0], [o, s]));
            cy.add_line(Layer(71), 0.1, ([o, s], [o, 0.0]));
        }
        // Enough for the first search (300 lines) and not for a second.
        let mut work = search_steps(300) + search_steps(297) - 1;
        let (outline, rest) = cy.take_loop(&all(&cy), &mut work).expect("a triangle");
        assert_eq!((outline.len(), rest.len()), (3, 297));
        let (corners, loose, stopped) = cy.further_outlines(&rest, &mut work);
        assert!(stopped);
        assert!(corners.is_empty());
        assert_eq!(loose.len(), 297);
        // With the work to spare every triangle is found.
        let (corners, loose, stopped) = cy.further_outlines(&rest, &mut big());
        assert_eq!((corners.len(), loose.len(), stopped), (99, 0, false));
    }

    #[test]
    fn a_search_that_ran_and_found_nothing_is_not_a_stopped_search() {
        // An open chain of 5 lines: no loop closes.
        let mut cy = Courtyard::default();
        for i in 0..5 {
            let x = f64::from(i);
            cy.add_line(Layer(71), 0.1, ([x, 0.0], [x + 1.0, 0.0]));
        }
        let lines: Vec<usize> = all(&cy);
        // Exactly the steps of that one search: it runs, finds none.
        let mut work = search_steps(5);
        let (corners, loose, stopped) = cy.further_outlines(&lines, &mut work);
        assert_eq!((corners.len(), loose.len(), stopped), (0, 5, false));
        assert_eq!(work, 0);
        // One step short: the search is not run.
        let mut work = search_steps(5) - 1;
        let (_, loose, stopped) = cy.further_outlines(&lines, &mut work);
        assert_eq!((loose.len(), stopped), (5, true));
        assert_eq!(work, search_steps(5) - 1);
    }

    fn big() -> u128 {
        u128::MAX
    }
}
