//! Keepouts as Signex keepout zones (`fill_type = "keepout"`).
//!
//! A keepout fill or region keeps its whole area clear. A keepout track or
//! arc keeps copper clear only along the line itself, so each of its
//! segments becomes a thin keepout at the line's width: a closed loop of
//! keepout lines fences nothing inside it.

use std::f64::consts::{FRAC_PI_2, PI};

use altium_format::pcb::{Arc, Common, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::{Point, Zone};
use signex_types::pcb_pad_shape::outline_fault;
use uuid::Uuid;

use crate::board_areas::component_slot;
use crate::pcb::{LayerNames, arc_polyline, is_full};
use crate::report::Report;
use crate::units::mm;

/// The `fill_type` Signex reads as a keepout zone.
pub(crate) const KEEPOUT_FILL: &str = "keepout";

/// Chords per round end of a keepout line.
const CAP_STEPS: usize = 8;

pub(crate) const KEEPOUT_LINE_NO_WIDTH: &str = "keepout line or arc with no width not imported";

pub(crate) const KEEPOUT_NON_COPPER: &str = "keepout on a non-copper layer not imported";

pub(crate) const FOOTPRINT_KEEPOUT: &str =
    "footprint keepout imported as a board keepout: it does not move with the footprint";

pub(crate) const KEEPOUT_RESTRICTIONS: &str =
    "keepout imported as a keepout of all copper: per-object keepout restrictions not kept";

/// A keepout area (fill or region) as keepout zones on the copper it keeps
/// clear.
pub(crate) fn keepout_area(
    doc: &PcbDoc,
    c: &Common,
    outline: &[Point],
    names: &LayerNames,
    copper: &[String],
    report: &mut Report,
) -> Vec<Zone> {
    let Some(layers) = keepout_layers(doc, c, names, copper, report) else {
        return Vec::new();
    };
    zones_on(&layers, outline)
}

/// A keepout track or arc (as a polyline) as one thin keepout per segment,
/// `width` wide, with round ends so the segments join.
pub(crate) fn keepout_line(
    doc: &PcbDoc,
    c: &Common,
    points: &[Point],
    width: f64,
    names: &LayerNames,
    copper: &[String],
    report: &mut Report,
) -> Vec<Zone> {
    if points.len() < 2 || !width.is_finite() || width <= 0.0 {
        report.warn("pcb.keepout_line_no_width", KEEPOUT_LINE_NO_WIDTH);
        return Vec::new();
    }
    let Some(layers) = keepout_layers(doc, c, names, copper, report) else {
        return Vec::new();
    };
    points
        .windows(2)
        .flat_map(|w| zones_on(&layers, &capsule(w[0], w[1], width / 2.0)))
        .collect()
}

/// A keepout arc as one keepout per layer (#3): the band `width` wide about
/// the arc with round ends, or for a full circle a ring (the inner circle a
/// hole) or a disk. `to_board` places a source point on the board. An arc
/// whose band would not be one simple outline (its inner edge collapsed,
/// or its ends meeting) is kept as one thin keepout per 10 degree chord.
pub(crate) fn keepout_arc(
    doc: &PcbDoc,
    a: &Arc,
    to_board: &dyn Fn(Pt) -> Point,
    names: &LayerNames,
    copper: &[String],
    report: &mut Report,
) -> Vec<Zone> {
    let chords = |report: &mut Report| {
        let line: Vec<Point> = arc_polyline(a.center, a.radius, a.start, a.end)
            .into_iter()
            .map(to_board)
            .collect();
        keepout_line(doc, &a.common, &line, mm(a.width), names, copper, report)
    };
    let Some((outline, hole)) = band(a, to_board) else {
        return chords(report);
    };
    let Some(layers) = keepout_layers(doc, &a.common, names, copper, report) else {
        return Vec::new();
    };
    let mut zones = zones_on(&layers, &outline);
    for z in &mut zones {
        z.holes.extend(hole.clone());
    }
    zones
}

/// The board outline of arc `a`'s keepout band and, for a full circle, the
/// hole inside it; `None` when it is no simple outline.
fn band(a: &Arc, to_board: &dyn Fn(Pt) -> Point) -> Option<(Vec<Point>, Option<Vec<Point>>)> {
    let half = a.width / 2.0;
    if !half.is_finite() || half <= 0.0 || !a.radius.is_finite() {
        return None;
    }
    let (outer, inner) = (a.radius + half, a.radius - half);
    let placed = |pts: Vec<Pt>| -> Vec<Point> { pts.into_iter().map(to_board).collect() };
    if is_full(a.start, a.end) {
        let circle = |r: f64| {
            let mut pts = arc_polyline(a.center, r, 0.0, 360.0);
            pts.pop();
            placed(pts)
        };
        let hole = (inner > 0.0).then(|| circle(inner));
        return Some((circle(outer), hole));
    }
    if inner <= 0.0 {
        return None;
    }
    let on = |angle: f64| {
        let t = angle.to_radians();
        Pt::new(
            a.center.x + a.radius * t.cos(),
            a.center.y + a.radius * t.sin(),
        )
    };
    let end = a.start + (a.end - a.start).rem_euclid(360.0);
    let mut pts = arc_polyline(a.center, outer, a.start, end);
    pts.extend(
        arc_polyline(on(end), half, end, end + 180.0)
            .into_iter()
            .skip(1),
    );
    let mut back = arc_polyline(a.center, inner, a.start, end);
    back.reverse();
    pts.extend(back.into_iter().skip(1));
    let start_cap = arc_polyline(on(a.start), half, a.start + 180.0, a.start + 360.0);
    pts.extend(start_cap.into_iter().skip(1));
    pts.pop();
    let outline = placed(pts);
    outline_fault(&outline).is_none().then_some((outline, None))
}

/// A void in an internal plane's pour: a keepout on that plane only.
pub(crate) fn plane_void(layer: String, outline: Vec<Point>) -> Zone {
    keepout_zone(layer, outline)
}

/// The copper layers a keepout keeps clear: every copper layer for the
/// keep-out layer and for the multi-layer (#73), which the source keeps
/// clear on all copper, the item's own layer for a keepout on copper, none
/// (reported) for any other layer. Also reports what Signex cannot carry.
fn keepout_layers(
    doc: &PcbDoc,
    c: &Common,
    names: &LayerNames,
    copper: &[String],
    report: &mut Report,
) -> Option<Vec<String>> {
    let layers = if c.layer == Layer::KEEP_OUT || c.layer == Layer::MULTI_LAYER {
        copper.to_vec()
    } else if c.layer.is_copper() {
        vec![names.of(c.layer)]
    } else {
        report.warn("pcb.keepout_non_copper", KEEPOUT_NON_COPPER);
        return None;
    };
    // A component index past the board's list is no owner.
    if component_slot(doc, c.component).is_some() {
        report.warn("pcb.footprint_keepout_moved", FOOTPRINT_KEEPOUT);
    }
    report.warn("pcb.keepout_restrictions_merged", KEEPOUT_RESTRICTIONS);
    Some(layers)
}

fn zones_on(layers: &[String], outline: &[Point]) -> Vec<Zone> {
    layers
        .iter()
        .map(|layer| keepout_zone(layer.clone(), outline.to_vec()))
        .collect()
}

fn keepout_zone(layer: String, outline: Vec<Point>) -> Zone {
    Zone {
        min_island_area: 0.0,
        remove_dead_islands: false,
        shelved: false,
        unfilled: false,
        uuid: Uuid::new_v4(),
        net: 0,
        net_name: String::new(),
        layer,
        outline,
        holes: Vec::new(),
        priority: 0,
        fill_type: KEEPOUT_FILL.into(),
        thermal_relief: false,
        thermal_gap: 0.0,
        thermal_width: 0.0,
        clearance: 0.0,
        min_thickness: 0.0,
        corners: Default::default(),
        corner_size: 0.0,
        fill_mode: Default::default(),
        hatch_width: 0.0,
        hatch_gap: 0.0,
        blanket: None,
        locked: false,
        unknown: Default::default(),
    }
}

/// The area a line of half-width `r` from `a` to `b` covers: a stadium
/// whose round ends are chords inside the true arc.
pub(crate) fn capsule(a: Point, b: Point, r: f64) -> Vec<Point> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let base = if dx.hypot(dy) > 1e-9 {
        dy.atan2(dx)
    } else {
        0.0
    };
    let mut pts = Vec::with_capacity(2 * (CAP_STEPS + 1));
    // The end around `b` turns through the forward direction, the end
    // around `a` through the backward one.
    for (centre, from) in [(b, base - FRAC_PI_2), (a, base + FRAC_PI_2)] {
        for i in 0..=CAP_STEPS {
            let t = from + PI * i as f64 / CAP_STEPS as f64;
            pts.push(Point::new(centre.x + r * t.cos(), centre.y + r * t.sin()));
        }
    }
    pts
}

#[cfg(test)]
mod tests {
    use altium_format::pcb::{self as apcb, PcbDoc};
    use altium_format::sch::Pt;
    use signex_sketch::geom::{Point2, point_in_polygon};

    use super::*;
    use crate::pcb::convert;

    fn stacked(stack: &[Layer]) -> PcbDoc {
        let mut doc = PcbDoc::default();
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        doc
    }

    fn covers(zone: &Zone, p: Point) -> bool {
        let ring: Vec<Point2> = zone.outline.iter().map(|q| Point2::new(q.x, q.y)).collect();
        point_in_polygon(Point2::new(p.x, p.y), &ring)
    }

    /// A 100 x 100 mil square of keepout tracks 10 mil wide on `layer`.
    fn keepout_square(doc: &mut PcbDoc, layer: Layer, keepout: bool) {
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            doc.primitives.tracks.push(apcb::Track {
                common: apcb::Common {
                    layer,
                    keepout,
                    ..Default::default()
                },
                a: Pt::new(a.0, a.1),
                b: Pt::new(b.0, b.1),
                width: 10.0,
            });
        }
    }

    #[test]
    fn a_closed_loop_of_keepout_lines_keeps_only_the_lines_clear() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        keepout_square(&mut doc, Layer::KEEP_OUT, false);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let keepouts: Vec<&Zone> = board
            .zones
            .iter()
            .filter(|z| z.fill_type == KEEPOUT_FILL)
            .collect();
        // Four segments on each of the two copper layers.
        assert_eq!(keepouts.len(), 8);
        // The board frame puts the square's corners at (0, 0) and
        // (2.54, 2.54) mm; its middle is free, its edge is not.
        let middle = Point::new(1.27, 1.27);
        assert!(
            keepouts.iter().all(|z| !covers(z, middle)),
            "the loop's interior is not a keepout"
        );
        let on_edge = Point::new(1.27, 0.0);
        for layer in ["TopCopper", "BottomCopper"] {
            assert!(
                keepouts
                    .iter()
                    .any(|z| z.layer == layer && covers(z, on_edge)),
                "{layer}: the line itself is a keepout"
            );
        }
        // Half the 10 mil width each side of the line, and no further.
        let inside_width = Point::new(1.27, 0.1);
        let past_width = Point::new(1.27, 0.2);
        assert!(keepouts.iter().any(|z| covers(z, inside_width)));
        assert!(keepouts.iter().all(|z| !covers(z, past_width)));
    }

    /// #73: a keepout on the multi-layer keeps every copper layer of the
    /// board clear, inner ones too, as one on the keep-out layer does.
    #[test]
    fn a_keepout_on_the_multi_layer_keeps_all_copper_clear() {
        let mut doc = stacked(&[Layer::TOP, Layer(2), Layer::BOTTOM]);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::MULTI_LAYER,
                keepout: true,
                ..Default::default()
            },
            outline: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
            ],
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let layers: Vec<&str> = (board.zones.iter())
            .filter(|z| z.fill_type == KEEPOUT_FILL)
            .map(|z| z.layer.as_str())
            .collect();
        assert_eq!(layers, ["TopCopper", "Inner1Copper", "BottomCopper"]);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(!messages.contains(&KEEPOUT_NON_COPPER), "{messages:?}");
        assert!(messages.contains(&KEEPOUT_RESTRICTIONS));
    }

    #[test]
    fn a_keepout_line_on_copper_keeps_its_own_layer_clear() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        keepout_square(&mut doc, Layer::TOP, true);
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let layers: Vec<&str> = board
            .zones
            .iter()
            .filter(|z| z.fill_type == KEEPOUT_FILL)
            .map(|z| z.layer.as_str())
            .collect();
        assert_eq!(layers, ["TopCopper"; 4]);
        assert!(board.segments.is_empty());
    }

    /// A keepout arc on the keep-out layer of a two-layer board.
    fn keepout_arcs(arc: (f64, f64, f64, f64)) -> Vec<Zone> {
        let (radius, start, end, width) = arc;
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.primitives.arcs.push(apcb::Arc {
            common: apcb::Common {
                layer: Layer::KEEP_OUT,
                ..Default::default()
            },
            center: Pt::new(500.0, 500.0),
            radius,
            start,
            end,
            width,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let keepouts = board
            .zones
            .into_iter()
            .filter(|z| z.fill_type == KEEPOUT_FILL);
        keepouts.filter(|z| z.layer == "TopCopper").collect()
    }

    /// A board point of the arc about (500, 500) mil at `r` mil, `deg`.
    fn about(r: f64, deg: f64) -> Point {
        let t = deg.to_radians();
        Point::new(
            (500.0 + r * t.cos()) * 0.0254,
            -(500.0 + r * t.sin()) * 0.0254,
        )
    }

    fn in_hole(z: &Zone, p: Point) -> bool {
        let ring = |h: &Vec<Point>| h.iter().map(|q| Point2::new(q.x, q.y)).collect::<Vec<_>>();
        z.holes
            .iter()
            .any(|h| point_in_polygon(Point2::new(p.x, p.y), &ring(h)))
    }

    /// #3: a keepout arc is one band per layer, not a zone per chord: it
    /// covers the arc across its width, and not its centre or past it.
    #[test]
    fn a_keepout_arc_is_one_band_per_layer() {
        let zones = keepout_arcs((50.0, 0.0, 90.0, 10.0));
        assert_eq!(zones.len(), 1);
        let band = &zones[0];
        assert!(covers(band, about(50.0, 45.0)));
        assert!(covers(band, about(54.0, 45.0)));
        assert!(!covers(band, about(57.0, 45.0)));
        assert!(!covers(band, about(0.0, 0.0)));
        // Its round end reaches past the arc's last point.
        assert!(covers(band, about(50.0, 93.0)));
    }

    /// #3: a full keepout circle is one ring: the band, its middle a hole.
    #[test]
    fn a_keepout_circle_is_one_ring() {
        let zones = keepout_arcs((50.0, 0.0, 360.0, 10.0));
        assert_eq!(zones.len(), 1);
        let ring = &zones[0];
        assert_eq!(ring.holes.len(), 1);
        assert!(covers(ring, about(50.0, 200.0)) && !in_hole(ring, about(50.0, 200.0)));
        assert!(in_hole(ring, about(0.0, 0.0)));
        // A circle wider than it is round is a disk.
        let disk = keepout_arcs((5.0, 0.0, 360.0, 20.0));
        assert_eq!(disk.len(), 1);
        assert!(disk[0].holes.is_empty() && covers(&disk[0], about(0.0, 0.0)));
    }

    /// An arc wider than its radius has no inner edge: one thin keepout
    /// per 10 degree chord, as before.
    #[test]
    fn a_keepout_arc_with_no_inner_edge_keeps_its_chords() {
        assert_eq!(keepout_arcs((5.0, 0.0, 90.0, 20.0)).len(), 9);
    }

    #[test]
    fn a_keepout_line_with_no_width_is_reported() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer::KEEP_OUT,
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 0.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.zones.is_empty());
        assert!(
            report
                .entries()
                .any(|(m, n)| m == KEEPOUT_LINE_NO_WIDTH && n == 1)
        );
    }

    #[test]
    fn a_footprint_keepout_and_its_restrictions_are_reported() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.components.push(apcb::Component::default());
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                keepout: true,
                component: Some(0),
                ..Default::default()
            },
            outline: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
            ],
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(
            board
                .zones
                .iter()
                .filter(|z| z.fill_type == KEEPOUT_FILL)
                .count(),
            1
        );
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&FOOTPRINT_KEEPOUT));
        assert!(messages.contains(&KEEPOUT_RESTRICTIONS));
    }

    /// A keepout whose component index is past the board's list is no
    /// footprint's (#58): a board keepout, not said to stay behind.
    #[test]
    fn a_keepout_of_a_component_the_board_lacks_is_the_boards() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.components.push(apcb::Component::default());
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                keepout: true,
                component: Some(3),
                ..Default::default()
            },
            outline: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
            ],
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let keepouts = board.zones.iter().filter(|z| z.fill_type == KEEPOUT_FILL);
        assert_eq!(keepouts.count(), 1);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(!messages.contains(&FOOTPRINT_KEEPOUT), "{messages:?}");
        assert!(messages.contains(&KEEPOUT_RESTRICTIONS));
    }

    #[test]
    fn a_capsule_covers_its_line_and_round_ends() {
        let ring: Vec<Point2> = capsule(Point::new(0.0, 0.0), Point::new(10.0, 0.0), 1.0)
            .iter()
            .map(|p| Point2::new(p.x, p.y))
            .collect();
        assert_eq!(ring.len(), 2 * (CAP_STEPS + 1));
        for (x, y, inside) in [
            (5.0, 0.0, true),
            (5.0, 0.9, true),
            (5.0, 1.1, false),
            (10.9, 0.0, true),
            (-0.9, 0.0, true),
            (11.1, 0.0, false),
        ] {
            assert_eq!(
                point_in_polygon(Point2::new(x, y), &ring),
                inside,
                "({x}, {y})"
            );
        }
    }
}
