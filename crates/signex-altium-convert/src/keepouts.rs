//! Keepouts as Signex keepout zones (`fill_type = "keepout"`).
//!
//! A keepout fill or region keeps its whole area clear. A keepout track or
//! arc keeps copper clear only along the line itself, so each of its
//! segments becomes a thin keepout at the line's width: a closed loop of
//! keepout lines fences nothing inside it.

use std::f64::consts::{FRAC_PI_2, PI};

use altium_format::pcb::{ALL_RESTRICTIONS, Arc, Common, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::{Point, Zone};
use signex_types::pcb_pad_shape::outline_fault;
use uuid::Uuid;

use crate::board_areas::component_slot;
use crate::pcb::{ARC_STEP_DEG, LayerNames, arc_polyline, is_full};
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
/// the arc with round ends; a full circle two overlapping half rings, as a
/// keepout zone has no holes, or a disk when the width reaches the centre.
/// The edges are drawn outside the true arcs, so the band covers at least
/// the width. `to_board` places a source point on the board. An arc whose
/// band would not be simple outlines (its inner edge collapsed, or its
/// ends meeting) is kept as one thin keepout per 10 degree chord.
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
    let Some(outlines) = band(a, to_board) else {
        return chords(report);
    };
    let Some(layers) = keepout_layers(doc, &a.common, names, copper, report) else {
        return Vec::new();
    };
    outlines.iter().flat_map(|o| zones_on(&layers, o)).collect()
}

/// `sweep` degrees in chords of at most [`ARC_STEP_DEG`]: their count,
/// and by how much a radius grows so the chords lie outside its circle.
fn steps(sweep: f64) -> (usize, f64) {
    let n = (sweep / ARC_STEP_DEG).ceil().max(1.0);
    (n as usize, 1.0 / (sweep / n / 2.0).to_radians().cos())
}

/// Corners at radius `r` about `c`, from `from` through `sweep` degrees
/// counter-clockwise in `n` equal steps, both ends included.
fn arc_at(c: Pt, r: f64, from: f64, sweep: f64, n: usize) -> Vec<Pt> {
    let at = |k: usize| {
        let t = (from + sweep * k as f64 / n as f64).to_radians();
        Pt::new(c.x + r * t.cos(), c.y + r * t.sin())
    };
    (0..=n).map(at).collect()
}

/// The board outlines of arc `a`'s keepout band, hole-free and each
/// simple; `None` when they cannot be.
fn band(a: &Arc, to_board: &dyn Fn(Pt) -> Point) -> Option<Vec<Vec<Point>>> {
    let (half, r, c) = (a.width / 2.0, a.radius, a.center);
    if !half.is_finite() || half <= 0.0 || !r.is_finite() {
        return None;
    }
    let full = is_full(a.start, a.end);
    let sweep = if full {
        360.0
    } else {
        (a.end - a.start).rem_euclid(360.0)
    };
    let (n, grow) = steps(sweep);
    let (outer, inner) = ((r + half) * grow, r - half * grow);
    let mut rings: Vec<Vec<Pt>> = Vec::new();
    if full && inner <= 0.0 {
        let mut disk = arc_at(c, outer, 0.0, 360.0, n);
        disk.pop();
        rings.push(disk);
    } else if full {
        // Two half rings, each a step past its half so they overlap.
        let step = 360.0 / n as f64;
        let half_n = n.div_ceil(2) + 1;
        let span = step * half_n as f64;
        for from in [-step, 180.0 - step] {
            let mut pts = arc_at(c, outer, from, span, half_n);
            pts.extend(arc_at(c, inner, from, span, half_n).into_iter().rev());
            rings.push(pts);
        }
    } else if inner > 0.0 {
        let on = |angle: f64| arc_at(c, r, angle, 0.0, 1)[0];
        let (cap_n, cap_grow) = steps(180.0);
        let cap = half * cap_grow;
        let end = a.start + sweep;
        let mut pts = arc_at(c, outer, a.start, sweep, n);
        pts.extend(arc_at(on(end), cap, end, 180.0, cap_n));
        pts.extend(arc_at(c, inner, a.start, sweep, n).into_iter().rev());
        pts.extend(arc_at(on(a.start), cap, a.start + 180.0, 180.0, cap_n));
        rings.push(pts);
    } else {
        return None;
    }
    let mut out = Vec::new();
    for mut ring in rings {
        ring.dedup_by(|p, q| (p.x - q.x).hypot(p.y - q.y) < 1e-9);
        let outline: Vec<Point> = ring.into_iter().map(to_board).collect();
        if outline_fault(&outline).is_some() {
            return None;
        }
        out.push(outline);
    }
    Some(out)
}

const KEEPOUT_FLAG_UNEXPECTED: &str = "keepout flag byte with the keepout bit set but not the keepout value: \
     imported as no keepout";

const KEEPOUT_MASK_UNREAD: &str = "keepout region's restriction mask is no number: \
     taken as keeping everything clear";

/// Report a track, arc, fill or region of `kind` whose second flag byte
/// has the keepout bit but is not exactly 2, the format's keepout (#3): it
/// is read as no keepout, which an older reading took it for. On the
/// keep-out layer it is a keepout all the same, so nothing is said. `code`
/// is the board's or the library's.
pub(crate) fn report_odd_flag(code: &'static str, kind: &str, c: &Common, report: &mut Report) {
    if c.flags & 0x02 != 0 && !c.keepout && c.layer != Layer::KEEP_OUT {
        let detail = serde_json::json!({ "kind": kind, "flags": c.flags });
        report.warn_detail(code, KEEPOUT_FLAG_UNEXPECTED, detail);
    }
}

/// Report a keepout region whose restriction property is no 32-bit mask
/// (#3); the reader takes it as keeping everything clear. `code` is the
/// board's or the library's.
pub(crate) fn report_unread_mask(
    code: &'static str,
    r: &altium_format::pcb::Region,
    report: &mut Report,
) {
    let Some(Err(text)) = altium_format::pcb::region_restrictions(&r.params) else {
        return;
    };
    if r.common.keepout {
        let detail = serde_json::json!({ "value": text });
        report.warn_detail(code, KEEPOUT_MASK_UNREAD, detail);
    }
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
    // A Signex keepout keeps all copper clear: say so only where the
    // source keeps less, or bits no one reads (#3). An item on the
    // keep-out layer that is not flagged a keepout has no mask to merge.
    let (known, unknown) = (
        c.restrictions & ALL_RESTRICTIONS,
        c.restrictions & !ALL_RESTRICTIONS,
    );
    let unflagged = !c.keepout && c.layer == Layer::KEEP_OUT;
    if !unflagged && (known != ALL_RESTRICTIONS || unknown != 0) {
        let detail = serde_json::json!({ "restrictions": c.restrictions, "unknown_bits": unknown });
        report.warn_detail(
            "pcb.keepout_restrictions_merged",
            KEEPOUT_RESTRICTIONS,
            detail,
        );
    }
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
        neck_width: 0.0,
        edge_clearance: None,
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
        keepout_forbids: None,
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
        // The whole width, between the band's corners too (chords at 5,
        // 15 .. degrees lie outside the true arcs).
        for deg in [5.0, 35.0, 85.0] {
            assert!(covers(band, about(54.999, deg)), "{deg}");
            assert!(covers(band, about(45.001, deg)), "{deg}");
        }
    }

    /// Whether any of `zones`, read as Signex reads a keepout
    /// (`Zone::as_keepout`: the outline only), covers `p`.
    fn keeps(zones: &[Zone], p: Point) -> bool {
        zones.iter().filter_map(Zone::as_keepout).any(|k| {
            let ring: Vec<Point2> = k.boundary.iter().map(|q| Point2::new(q.x, q.y)).collect();
            point_in_polygon(Point2::new(p.x, p.y), &ring)
        })
    }

    /// #3: a full keepout circle is two overlapping half rings, hole-free
    /// as a keepout zone is: the circle is kept clear, its middle is not.
    #[test]
    fn a_keepout_circle_is_two_half_rings() {
        let zones = keepout_arcs((50.0, 0.0, 360.0, 10.0));
        assert_eq!(zones.len(), 2);
        assert!(zones.iter().all(|z| z.holes.is_empty()));
        for deg in [0.0, 90.0, 175.0, 180.0, 185.0, 270.0, 355.0] {
            assert!(keeps(&zones, about(50.0, deg)), "{deg}");
            assert!(keeps(&zones, about(54.999, deg + 5.0)), "{deg}");
        }
        assert!(!keeps(&zones, about(0.0, 0.0)));
        assert!(!keeps(&zones, about(30.0, 120.0)));
        // A circle wider than it is round is a disk.
        let disk = keepout_arcs((5.0, 0.0, 360.0, 20.0));
        assert_eq!(disk.len(), 1);
        assert!(keeps(&disk, about(0.0, 0.0)));
    }

    /// #3: an arc over half a turn, and one across 0 degrees, are one band.
    #[test]
    fn wide_and_wrapping_keepout_arcs_are_one_band() {
        let wide = keepout_arcs((50.0, 0.0, 270.0, 10.0));
        assert_eq!(wide.len(), 1);
        assert!(keeps(&wide, about(50.0, 135.0)) && keeps(&wide, about(50.0, 260.0)));
        assert!(!keeps(&wide, about(50.0, 315.0)) && !keeps(&wide, about(0.0, 0.0)));
        let wrap = keepout_arcs((50.0, 350.0, 20.0, 10.0));
        assert_eq!(wrap.len(), 1);
        assert!(keeps(&wrap, about(50.0, 5.0)) && keeps(&wrap, about(50.0, 355.0)));
        assert!(!keeps(&wrap, about(50.0, 180.0)));
    }

    /// An arc whose round ends would meet is no simple band: its chords.
    #[test]
    fn a_keepout_arc_whose_ends_meet_keeps_its_chords() {
        assert_eq!(keepout_arcs((50.0, 0.0, 355.0, 20.0)).len(), 36);
    }

    /// #3: a keepout arc of a bottom-side part is one band on the board.
    #[test]
    fn a_bottom_parts_keepout_arc_is_one_band() {
        let mut doc = crate::pcb::tests::one_pad_board(Layer::BOTTOM, 0.0);
        doc.primitives.arcs.push(apcb::Arc {
            common: apcb::Common {
                layer: Layer::KEEP_OUT,
                component: Some(0),
                ..Default::default()
            },
            center: Pt::new(1000.0, 2000.0),
            radius: 50.0,
            start: 0.0,
            end: 90.0,
            width: 10.0,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let top = board.zones.iter().filter(|z| z.layer == "TopCopper");
        let top: Vec<Zone> = top.cloned().collect();
        assert_eq!(top.len(), 1);
        assert!(top[0].as_keepout().is_some());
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

    /// #3: the restrictions report is said only where the source's mask
    /// keeps less than everything clear, or carries bits no one reads.
    #[test]
    fn restrictions_are_reported_only_when_the_mask_is_not_everything() {
        for (mask, reported) in [
            (ALL_RESTRICTIONS, false),
            (0x03, true),
            (ALL_RESTRICTIONS | 0x20, true),
        ] {
            let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
            doc.primitives.regions.push(apcb::Region {
                common: apcb::Common {
                    layer: Layer::KEEP_OUT,
                    keepout: true,
                    restrictions: mask,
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
            convert(&doc, &mut report).expect("converts");
            let items = report.items().iter();
            let found: Vec<_> = items
                .filter(|i| i.code == "pcb.keepout_restrictions_merged")
                .collect();
            assert_eq!(found.len(), usize::from(reported), "{mask:#x}");
            if let Some(i) = found.first() {
                assert_eq!(i.detail["restrictions"], mask, "{mask:#x}");
                assert_eq!(i.detail["unknown_bits"], mask & !ALL_RESTRICTIONS);
            }
        }
    }

    fn codes_of(report: &Report, code: &str) -> Vec<serde_json::Value> {
        let items = report.items().iter().filter(|i| i.code == code);
        items.map(|i| i.detail.clone()).collect()
    }

    /// #3: a track whose flag byte has the keepout bit but is not 2 is no
    /// keepout: copper, as the format stores it, and said.
    #[test]
    fn a_track_with_an_odd_keepout_flag_is_copper_and_reported() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer::TOP,
                flags: 3,
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 10.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.segments.len(), 1);
        assert!(board.zones.is_empty());
        let odd = codes_of(&report, "pcb.keepout_flag_unexpected");
        assert_eq!(odd, [serde_json::json!({ "kind": "track", "flags": 3 })]);
    }

    /// #3: a line on the keep-out layer that is not flagged a keepout has
    /// no mask, so nothing is said of merging one.
    #[test]
    fn an_unflagged_keep_out_line_reports_no_merged_restrictions() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        keepout_square(&mut doc, Layer::KEEP_OUT, false);
        let mut report = Report::default();
        convert(&doc, &mut report).expect("converts");
        assert!(codes_of(&report, "pcb.keepout_restrictions_merged").is_empty());
    }

    /// #3: a keepout region whose restriction property is no number keeps
    /// everything clear, and says which value it could not read.
    #[test]
    fn an_unread_region_mask_is_reported() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                keepout: true,
                restrictions: ALL_RESTRICTIONS,
                ..Default::default()
            },
            outline: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
            ],
            params: altium_format::Params::parse(b"|KIND=0|KEEPOUTRESTRICTIONS=x|"),
            ..Default::default()
        });
        let mut report = Report::default();
        convert(&doc, &mut report).expect("converts");
        let unread = codes_of(&report, "pcb.keepout_mask_unread");
        assert_eq!(unread, [serde_json::json!({ "value": "x" })]);
        assert!(codes_of(&report, "pcb.keepout_restrictions_merged").is_empty());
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
