//! Keepouts as Signex keepout zones (`fill_type = "keepout"`), or as a
//! placed footprint's own keepouts (#148).
//!
//! A keepout fill or region keeps its whole area clear. A keepout track or
//! arc keeps copper clear only along the line itself, so each of its
//! segments becomes a thin keepout at the line's width: a closed loop of
//! keepout lines fences nothing inside it.
//!
//! A keepout of a component is the footprint's own keepout, in the
//! footprint's frame, so it moves, turns and flips with the part; it keeps
//! its layers. One that cannot be owned stays a board keepout and is
//! reported. Board and owned keepouts alike keep what the source's
//! restriction mask keeps out (#148, #151).

use std::f64::consts::{FRAC_PI_2, PI};

use altium_format::pcb::{ALL_RESTRICTIONS, Arc, Common, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb::{PcbBoard, Point, Zone};
use signex_types::pcb_layer::PcbLayer;
use signex_types::pcb_pad_shape::outline_fault;
use signex_types::pcb_sketch::PcbKeepout;
use signex_types::sketch::attr::KeepoutKinds;
use signex_types::zone_keepout::keepout_kind_names;
use uuid::Uuid;

use crate::board_areas::component_slot;
use crate::pcb::{ARC_STEP_DEG, LayerNames, arc_polyline, fp_local, is_full};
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

pub(crate) const KEEPOUT_RESTRICTIONS: &str = "keepout with no known restriction bits, whose meaning is not known, imported as a keepout of all copper";

pub(crate) const KEEPOUT_BITS_UNKNOWN: &str =
    "footprint keepout restriction bits Signex does not know are not kept";
pub(crate) const BOARD_KEEPOUT_BITS_UNKNOWN: &str =
    "keepout restriction bits Signex does not know are not kept";
pub(crate) const FOOTPRINT_KEEPOUT_OWNED: &str =
    "keepout inside a placed footprint written as the footprint's own keepout";

/// The board's layer names and its copper layers, which every keepout
/// reads.
#[derive(Clone, Copy)]
pub(crate) struct BoardLayers<'a> {
    pub(crate) names: &'a LayerNames,
    pub(crate) copper: &'a [String],
}

/// Where a keepout's outlines go, on which copper, and what it keeps out.
struct Target {
    layers: Vec<String>,
    forbids: KeepoutKinds,
    /// The footprint slot that owns it, with its layers; `None` for a
    /// board keepout zone.
    owner: Option<(usize, Vec<PcbLayer>)>,
}

/// A keepout area (fill or region) as keepout zones on the copper it keeps
/// clear, or as its footprint's own keepout.
pub(crate) fn keepout_area(
    doc: &PcbDoc,
    c: &Common,
    outline: &[Point],
    layers: BoardLayers<'_>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let Some(target) = keepout_target(doc, c, layers, board, report) else {
        return;
    };
    place(&target, std::iter::once(outline.to_vec()), board, report);
}

/// A keepout track or arc (as a polyline) as one thin keepout per segment,
/// `width` wide, with round ends so the segments join.
pub(crate) fn keepout_line(
    doc: &PcbDoc,
    c: &Common,
    (points, width): (&[Point], f64),
    layers: BoardLayers<'_>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    if points.len() < 2 || !width.is_finite() || width <= 0.0 {
        report.warn("pcb.keepout_line_no_width", KEEPOUT_LINE_NO_WIDTH);
        return;
    }
    let Some(target) = keepout_target(doc, c, layers, board, report) else {
        return;
    };
    let capsules = points.windows(2).map(|w| capsule(w[0], w[1], width / 2.0));
    place(&target, capsules, board, report);
}

/// A keepout arc as one keepout per layer (#3): the band `width` wide about
/// the arc with round ends; a full circle two overlapping half rings (kept
/// so, though a keepout zone may now hold holes), or a disk when the width
/// reaches the centre.
/// The edges are drawn outside the true arcs, so the band covers at least
/// the width. `to_board` places a source point on the board. An arc whose
/// band would not be simple outlines (its inner edge collapsed, or its
/// ends meeting) is kept as one thin keepout per 10 degree chord.
pub(crate) fn keepout_arc(
    doc: &PcbDoc,
    a: &Arc,
    to_board: &dyn Fn(Pt) -> Point,
    layers: BoardLayers<'_>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let Some(outlines) = band(a, to_board) else {
        let line: Vec<Point> = arc_polyline(a.center, a.radius, a.start, a.end)
            .into_iter()
            .map(to_board)
            .collect();
        let line = (line.as_slice(), mm(a.width));
        keepout_line(doc, &a.common, line, layers, board, report);
        return;
    };
    let Some(target) = keepout_target(doc, &a.common, layers, board, report) else {
        return;
    };
    place(&target, outlines, board, report);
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

/// Where a keepout goes. Its copper: every copper layer for the keep-out
/// layer and for the multi-layer (#73), which the source keeps clear on all
/// copper, the item's own layer for a keepout on copper, none (reported)
/// for any other layer. A component's keepout is its footprint's own when
/// each of those layers is a board layer (#148); one that cannot be owned
/// is a board keepout, reported. Either keeps out what its mask keeps out
/// (#151). Also reports what Signex cannot carry.
fn keepout_target(
    doc: &PcbDoc,
    c: &Common,
    board_layers: BoardLayers<'_>,
    board: &PcbBoard,
    report: &mut Report,
) -> Option<Target> {
    let layers = if c.layer == Layer::KEEP_OUT || c.layer == Layer::MULTI_LAYER {
        board_layers.copper.to_vec()
    } else if c.layer.is_copper() {
        vec![board_layers.names.of(c.layer)]
    } else {
        report.warn("pcb.keepout_non_copper", KEEPOUT_NON_COPPER);
        return None;
    };
    // A component index past the board's list is no owner.
    let owner = component_slot(doc, c.component).and_then(|slot| {
        let parsed: Option<Vec<PcbLayer>> = layers.iter().map(|l| parse_pcb_layer(l)).collect();
        let owned = parsed.filter(|_| slot < board.footprints.len());
        if owned.is_none() {
            report.warn("pcb.footprint_keepout_moved", FOOTPRINT_KEEPOUT);
        }
        owned.map(|owned| (slot, owned))
    });
    // An item on the keep-out layer that is not flagged a keepout has no
    // mask: it keeps everything clear.
    let unflagged = !c.keepout && c.layer == Layer::KEEP_OUT;
    let forbids = if unflagged {
        KeepoutKinds::ALL_COPPER
    } else {
        mask_kinds(c.restrictions, owner.is_some(), report)
    };
    Some(Target {
        layers,
        forbids,
        owner,
    })
}

/// What a keepout keeps out, from the source's restriction `mask` (#148,
/// #151): vias, tracks, copper areas (pours, regions and fills), SMD pads
/// and through-hole pads. All five bits are a keepout of all copper; no
/// known bit (a mask of 0, or of unknown bits only), whose meaning is not
/// known, is taken as all copper and reported. Bits
/// Signex does not know are not kept, and are reported, for a footprint's
/// own keepout (`owned`) or a board keepout.
fn mask_kinds(mask: u32, owned: bool, report: &mut Report) -> KeepoutKinds {
    let (known, unknown) = (mask & ALL_RESTRICTIONS, mask & !ALL_RESTRICTIONS);
    let detail = serde_json::json!({ "restrictions": mask, "unknown_bits": unknown });
    if unknown != 0 {
        let (code, message) = if owned {
            ("pcb.footprint_keepout_bits_unknown", KEEPOUT_BITS_UNKNOWN)
        } else {
            ("pcb.keepout_bits_unknown", BOARD_KEEPOUT_BITS_UNKNOWN)
        };
        report.warn_detail(code, message, detail.clone());
    }
    if known == ALL_RESTRICTIONS {
        return KeepoutKinds::ALL_COPPER;
    }
    if known == 0 {
        report.warn_detail(
            "pcb.keepout_restrictions_merged",
            KEEPOUT_RESTRICTIONS,
            detail,
        );
        return KeepoutKinds::ALL_COPPER;
    }
    KeepoutKinds {
        no_vias: known & 0x01 != 0,
        no_routing: known & 0x02 != 0,
        no_pours: known & 0x04 != 0,
        no_smd_pads: known & 0x08 != 0,
        no_th_pads: known & 0x10 != 0,
        ..KeepoutKinds::default()
    }
}

/// `outlines` (board frame) as keepout zones on `target`'s copper, or as
/// its owner's keepouts in the footprint frame. A bottom part's boundary
/// is stored reversed, as `Footprint::placed_keepouts` reverses it back.
fn place(
    target: &Target,
    outlines: impl IntoIterator<Item = Vec<Point>>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let forbids = &target.forbids;
    let Some((slot, layers)) = &target.owner else {
        for outline in outlines {
            board
                .zones
                .extend(zones_on(&target.layers, &outline, *forbids));
        }
        return;
    };
    let fp = &mut board.footprints[*slot];
    let bottom = fp.is_bottom_side();
    for outline in outlines {
        let mut boundary: Vec<Point> = outline.iter().map(|p| fp_local(fp, *p)).collect();
        if bottom {
            boundary.reverse();
        }
        fp.keepouts.push(PcbKeepout {
            uuid: Uuid::new_v4(),
            boundary,
            layers: layers.clone(),
            forbids: *forbids,
        });
    }
    // Once per source item, as a footprint's own cutout is (#148).
    report.warn_detail(
        "pcb.footprint_keepout",
        FOOTPRINT_KEEPOUT_OWNED,
        serde_json::json!({
            "footprint": fp.reference,
            "layers": target.layers,
            "restrictions": keepout_kind_names(*forbids),
        }),
    );
}

/// One keepout zone per layer. What it keeps out is stored only when it is
/// not all copper, so such a board keeps its older token (#151).
fn zones_on(layers: &[String], outline: &[Point], forbids: KeepoutKinds) -> Vec<Zone> {
    layers
        .iter()
        .map(|layer| {
            let mut zone = keepout_zone(layer.clone(), outline.to_vec());
            zone.set_keepout_kinds(forbids);
            zone
        })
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
        source_fill: None,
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

    /// #3: a keepout arc of a bottom-side part is one band on the board;
    /// #148: the part's own, placed where the same arc as a board keepout
    /// lies, in the same corner order.
    #[test]
    fn a_bottom_parts_keepout_arc_is_one_band() {
        let board_of = |component| {
            let mut doc = crate::pcb::tests::one_pad_board(Layer::BOTTOM, 0.0);
            doc.primitives.arcs.push(apcb::Arc {
                common: apcb::Common {
                    layer: Layer::KEEP_OUT,
                    component,
                    ..Default::default()
                },
                center: Pt::new(1000.0, 2000.0),
                radius: 50.0,
                start: 0.0,
                end: 90.0,
                width: 10.0,
            });
            convert(&doc, &mut Report::default()).expect("converts")
        };
        let free = board_of(None);
        let top = free.zones.iter().filter(|z| z.layer == "TopCopper");
        let top: Vec<Zone> = top.cloned().collect();
        assert_eq!(top.len(), 1);
        assert!(top[0].as_keepout().is_some());

        let owned = board_of(Some(0));
        assert!(owned.zones.iter().all(|z| z.fill_type != KEEPOUT_FILL));
        let placed: Vec<PcbKeepout> = owned.footprints[0].placed_keepouts().collect();
        assert_eq!(placed.len(), 1);
        let ring = &placed[0].boundary;
        assert_eq!(ring.len(), top[0].outline.len());
        // fp_local rounds to 1e-6 mm.
        for (a, b) in ring.iter().zip(&top[0].outline) {
            assert!((a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
        }
    }

    /// One keepout region of component 0 of a two-layer board, on `layer`,
    /// with restriction `mask`.
    fn owned_region(layer: Layer, mask: u32, rotation: f64) -> PcbDoc {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.components.push(apcb::Component {
            position: Pt::new(200.0, 300.0),
            rotation,
            ..Default::default()
        });
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer,
                keepout: true,
                restrictions: mask,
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
        doc
    }

    /// #148: a part's keepout is its own, in its frame: it lies where the
    /// source drew it, and moves and turns with the part.
    #[test]
    fn a_footprint_keepout_moves_and_turns_with_its_part() {
        let doc = owned_region(Layer::TOP, ALL_RESTRICTIONS, 30.0);
        let mut report = Report::default();
        let mut board = convert(&doc, &mut report).expect("converts");
        assert!(board.zones.iter().all(|z| z.fill_type != KEEPOUT_FILL));
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(!messages.contains(&FOOTPRINT_KEEPOUT), "{messages:?}");
        assert!(!messages.contains(&KEEPOUT_RESTRICTIONS), "{messages:?}");
        // Said once, as an owned cutout is.
        let said: Vec<_> = (report.items().iter())
            .filter(|i| i.code == "pcb.footprint_keepout")
            .collect();
        assert_eq!(said.len(), 1, "{report}");
        assert_eq!(said[0].detail["layers"], serde_json::json!(["TopCopper"]));
        assert_eq!(
            said[0].detail["restrictions"],
            serde_json::json!(keepout_kind_names(KeepoutKinds::ALL_COPPER))
        );

        let fp = &board.footprints[0];
        let keepout = &fp.keepouts[0];
        assert_eq!(fp.keepouts.len(), 1);
        assert_eq!(keepout.layers, [parse_pcb_layer("TopCopper").unwrap()]);
        assert_eq!(keepout.forbids, KeepoutKinds::ALL_COPPER);
        // Where the source drew it: its first corner, at the board origin.
        let first = fp.placed_keepouts().next().unwrap().boundary[0];
        let want = crate::pcb::tests::world_of(&doc, Pt::new(0.0, 0.0));
        // fp_local rounds to 1e-6 mm.
        assert!((first.x - want.x).abs() < 1e-6 && (first.y - want.y).abs() < 1e-6);
        // Moved 10 mm right and turned a further 90 degrees about its
        // origin: that corner, by hand, is the origin plus its offset
        // (dx, dy) turned to (-dy, dx), plus 10 mm in x.
        let fp = &mut board.footprints[0];
        let origin = fp.position;
        let (dx, dy) = (first.x - origin.x, first.y - origin.y);
        fp.position.x += 10.0;
        fp.rotation += 90.0;
        let moved = fp.placed_keepouts().next().unwrap().boundary[0];
        let want = Point::new(origin.x + 10.0 - dy, origin.y + dx);
        assert!(
            (moved.x - want.x).abs() < 1e-6 && (moved.y - want.y).abs() < 1e-6,
            "{moved:?} {want:?}"
        );
        assert!((moved.x - first.x).abs() > 1e-3 || (moved.y - first.y).abs() > 1e-3);
    }

    /// #148: a bottom part's keepout, turned 30 degrees, is placed back on
    /// the corners the source drew, in their order: the mirror and the turn
    /// are undone in the order they are made.
    #[test]
    fn a_bottom_parts_turned_keepout_lands_on_its_source_corners() {
        let mut doc = owned_region(Layer::BOTTOM, ALL_RESTRICTIONS, 30.0);
        doc.components[0].layer = Layer::BOTTOM;
        let source = doc.primitives.regions[0].outline.clone();
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let fp = &board.footprints[0];
        assert!(fp.is_bottom_side());
        let placed: Vec<PcbKeepout> = fp.placed_keepouts().collect();
        assert_eq!(placed.len(), 1);
        let ring = &placed[0].boundary;
        assert_eq!(ring.len(), source.len());
        for (got, p) in ring.iter().zip(&source) {
            let want = crate::pcb::tests::world_of(&doc, *p);
            // fp_local rounds to 1e-6 mm.
            assert!(
                (got.x - want.x).abs() < 1e-6 && (got.y - want.y).abs() < 1e-6,
                "{got:?} {want:?}"
            );
        }
    }

    /// #148: a footprint keepout keeps what its mask keeps out; all five
    /// bits are all copper; a mask of 0 is all copper, reported; bits above
    /// 0x1F are reported, not kept.
    #[test]
    fn a_footprint_keepout_keeps_its_restrictions() {
        let kinds = |mask| {
            let mut report = Report::default();
            let doc = owned_region(Layer::TOP, mask, 0.0);
            let board = convert(&doc, &mut report).expect("converts");
            let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
            (board.footprints[0].keepouts[0].forbids, codes)
        };
        let (vias_and_copper, codes) = kinds(0x05);
        assert_eq!(
            vias_and_copper,
            KeepoutKinds {
                no_vias: true,
                no_pours: true,
                ..KeepoutKinds::default()
            }
        );
        assert!(!codes.contains(&"pcb.keepout_restrictions_merged"));
        let (pads, _) = kinds(0x1A);
        assert!(pads.no_routing && pads.no_smd_pads && pads.no_th_pads);
        assert!(!pads.no_vias && !pads.no_pours && !pads.no_copper);
        let (all, codes) = kinds(ALL_RESTRICTIONS);
        assert_eq!(all, KeepoutKinds::ALL_COPPER);
        // Only the owned keepout's own info line, nothing lost.
        let keepout_codes: Vec<_> = codes.iter().filter(|c| c.contains("keepout")).collect();
        assert_eq!(keepout_codes, [&"pcb.footprint_keepout"], "{codes:?}");
        let (zero, codes) = kinds(0);
        assert_eq!(zero, KeepoutKinds::ALL_COPPER);
        assert!(codes.contains(&"pcb.keepout_restrictions_merged"));
        let (high, codes) = kinds(0x02 | 0x40);
        assert_eq!(
            high,
            KeepoutKinds {
                no_routing: true,
                ..KeepoutKinds::default()
            }
        );
        assert!(codes.contains(&"pcb.footprint_keepout_bits_unknown"));
        assert!(!codes.contains(&"pcb.keepout_restrictions_merged"));
    }

    /// #148: a keepout on the keep-out layer of a part is its own on every
    /// copper layer, and a keepout line of a part is its own capsule.
    #[test]
    fn a_parts_keep_out_layer_keepout_covers_all_its_copper() {
        let doc = owned_region(Layer::KEEP_OUT, ALL_RESTRICTIONS, 0.0);
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let layers: Vec<PcbLayer> = ["TopCopper", "BottomCopper"]
            .map(|l| parse_pcb_layer(l).unwrap())
            .to_vec();
        assert_eq!(board.footprints[0].keepouts[0].layers, layers);

        let mut doc = owned_region(Layer::TOP, ALL_RESTRICTIONS, 0.0);
        doc.primitives.regions.clear();
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer::KEEP_OUT,
                component: Some(0),
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 10.0,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let keepouts = &board.footprints[0].keepouts;
        assert_eq!(keepouts.len(), 1);
        assert_eq!(keepouts[0].boundary.len(), 2 * (CAP_STEPS + 1));
        assert!(board.zones.iter().all(|z| z.fill_type != KEEPOUT_FILL));
    }

    /// #148: a part's keepout on a copper layer the board does not have
    /// cannot be the part's own: a board keepout, reported.
    #[test]
    fn a_footprint_keepout_off_the_stack_stays_a_board_keepout() {
        let doc = owned_region(Layer(2), ALL_RESTRICTIONS, 0.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.footprints[0].keepouts.is_empty());
        let keepouts = board.zones.iter().filter(|z| z.fill_type == KEEPOUT_FILL);
        assert_eq!(keepouts.count(), 1);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&FOOTPRINT_KEEPOUT), "{messages:?}");
        // No footprint owns a keepout: the board keeps its older token.
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        assert!(!text.contains(signex_types::format::SNXPCB_FORMAT_KEEPOUT_KINDS));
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

    /// #148: a footprint's keepout is its own, not a board keepout; its
    /// mask of 0, whose meaning is not known, is all copper, reported.
    #[test]
    fn a_footprint_keepout_is_its_own_and_a_zero_mask_is_reported() {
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
            0
        );
        let keepouts = &board.footprints[0].keepouts;
        assert_eq!(keepouts.len(), 1);
        assert_eq!(keepouts[0].forbids, KeepoutKinds::ALL_COPPER);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(!messages.contains(&FOOTPRINT_KEEPOUT));
        assert!(messages.contains(&KEEPOUT_RESTRICTIONS));
    }

    /// A board keepout region on the keep-out layer with restriction `mask`:
    /// its zones, the codes said, and the board's written text.
    fn board_keepout(mask: u32) -> (Vec<Zone>, Vec<&'static str>, String) {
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
        let board = convert(&doc, &mut report).expect("converts");
        let codes = report.items().iter().map(|i| i.code).collect();
        let zones: Vec<Zone> = (board.zones.iter())
            .filter(|z| z.fill_type == KEEPOUT_FILL)
            .cloned()
            .collect();
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        (zones, codes, text)
    }

    /// #151: each restriction bit of a board keepout is the kind it keeps
    /// out, on every zone it makes; a partial set is written with the
    /// keepout-kinds token, nothing lost.
    #[test]
    fn a_board_keepout_keeps_what_each_bit_keeps_out() {
        let none = KeepoutKinds::default();
        for (mask, want) in [
            (
                0x01,
                KeepoutKinds {
                    no_vias: true,
                    ..none
                },
            ),
            (
                0x02,
                KeepoutKinds {
                    no_routing: true,
                    ..none
                },
            ),
            (
                0x04,
                KeepoutKinds {
                    no_pours: true,
                    ..none
                },
            ),
            (
                0x08,
                KeepoutKinds {
                    no_smd_pads: true,
                    ..none
                },
            ),
            (
                0x10,
                KeepoutKinds {
                    no_th_pads: true,
                    ..none
                },
            ),
        ] {
            let (zones, codes, text) = board_keepout(mask);
            // One zone per copper layer, each keeping out the same kinds.
            assert_eq!(zones.len(), 2, "{mask:#x}");
            for zone in &zones {
                assert_eq!(zone.keepout_kinds(), want, "{mask:#x}");
            }
            let lost: Vec<_> = codes.iter().filter(|c| c.contains("keepout")).collect();
            assert!(lost.is_empty(), "{mask:#x}: {lost:?}");
            let token = signex_types::format::SNXPCB_FORMAT_KEEPOUT_KINDS;
            assert!(text.contains(token), "{mask:#x}");
        }
    }

    /// #151: all five bits, as a keepout with no restriction field reads,
    /// keep out all copper: stored as no set, so the board keeps its older
    /// token, and nothing is said.
    #[test]
    fn a_board_keepout_of_every_bit_is_all_copper_on_the_older_token() {
        let (zones, codes, text) = board_keepout(ALL_RESTRICTIONS);
        assert!(zones.iter().all(|z| z.keepout_forbids.is_none()));
        assert!(
            zones
                .iter()
                .all(|z| z.keepout_kinds() == KeepoutKinds::ALL_COPPER)
        );
        assert!(!codes.iter().any(|c| c.contains("keepout")), "{codes:?}");
        assert!(!text.contains(signex_types::format::SNXPCB_FORMAT_KEEPOUT_KINDS));
    }

    /// #151: a board keepout with no bit, whose meaning is not known, is
    /// all copper and said; bits Signex does not know are said as not kept,
    /// the known ones kept.
    #[test]
    fn a_board_keepouts_empty_or_unknown_bits_are_reported() {
        let (zones, codes, _) = board_keepout(0);
        assert!(
            zones
                .iter()
                .all(|z| z.keepout_kinds() == KeepoutKinds::ALL_COPPER)
        );
        assert!(
            codes.contains(&"pcb.keepout_restrictions_merged"),
            "{codes:?}"
        );
        assert!(!codes.contains(&"pcb.keepout_bits_unknown"));

        let mut report = Report::default();
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                keepout: true,
                restrictions: 0x02 | 0x20,
                ..Default::default()
            },
            outline: vec![
                Pt::new(0.0, 0.0),
                Pt::new(100.0, 0.0),
                Pt::new(100.0, 100.0),
            ],
            ..Default::default()
        });
        let board = convert(&doc, &mut report).expect("converts");
        let zones: Vec<&Zone> = (board.zones.iter())
            .filter(|z| z.fill_type == KEEPOUT_FILL)
            .collect();
        assert_eq!(zones.len(), 1);
        let routing = KeepoutKinds {
            no_routing: true,
            ..KeepoutKinds::default()
        };
        assert_eq!(zones[0].keepout_kinds(), routing);
        let said = codes_of(&report, "pcb.keepout_bits_unknown");
        assert_eq!(said.len(), 1, "{report}");
        assert_eq!(said[0]["restrictions"], 0x22);
        assert_eq!(said[0]["unknown_bits"], 0x20);
        assert!(codes_of(&report, "pcb.keepout_restrictions_merged").is_empty());
        assert!(codes_of(&report, "pcb.footprint_keepout_bits_unknown").is_empty());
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
