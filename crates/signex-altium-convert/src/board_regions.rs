//! Regions by kind (#58): which kind a region is, and what the board makes
//! of the ones that neither shape a pad nor open its mask or paste:
//! footprint drawings in copper, footprint cutouts, pour cutouts, and the
//! kinds no output draws. Rules: `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::{PadShape, PcbBoard, Point, Zone};
use signex_types::pcb_sketch::PcbCutout;
use signex_types::zone_cutout::POUR_CUTOUT_FILL;
use uuid::Uuid;

use crate::area_geom::{EDGE_MILS, meet, pad_outline};
use crate::board_areas::{PlacedPads, board_outline, filled_poly};
use crate::check::signex_world;
use crate::footprint_areas::has_copper_on;
use crate::pcb::{LayerNames, fp_local, pad_net, zone};
use crate::report::Report;
use crate::units::MM_PER_MIL;

/// Why a region whose outline was not read whole is not imported.
pub(crate) const OUTLINE_NOT_WHOLE: &str = "its outline was not read whole (a corner that is no number, holes, or holes that did not read)";

/// Why a cavity region is not imported.
pub(crate) const CAVITY: &str = "it defines a cavity, which Signex has no place for";

/// Why a polygon cutout on an internal plane is not imported.
pub(crate) const CUTOUT_ON_PLANE: &str = "a polygon cutout on a plane";

const FREE_REGION_DROPPED: &str = "cutout or non-copper region not imported";

const FOOTPRINT_POUR_CUTOUT: &str = "polygon cutout inside a placed footprint imported as a board pour cutout that does not move with the footprint";

/// A region's kind, as its `KIND` and `ISBOARDCUTOUT` say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegionKind {
    /// Kind 0: copper on a copper layer, a filled shape on another.
    Plain,
    /// Kind 0 or 1 flagged `ISBOARDCUTOUT`: a hole through the board.
    BoardCutout,
    /// Kind 1 without the flag: the pours on its layer leave it empty.
    PolygonCutout,
    /// Kind 2: a named or dashed outline, which no output draws.
    NamedOutline,
    /// Kind 4: the part's cavity.
    Cavity,
    /// Kind 3, any other kind, or none stated.
    Unknown,
    /// Flagged `ISBOARDCUTOUT` on another kind than 0 or 1: perhaps a lost
    /// board cutout, so not taken as its kind.
    FlaggedOther,
}

/// Why a region flagged a board cutout on another kind is not imported.
pub(crate) const FLAGGED_OTHER: &str = "it is flagged a board cutout, but its kind is not 0 or 1";

impl RegionKind {
    /// The kind of `r`, as its `KIND` states it.
    pub(crate) fn of(r: &apcb::Region) -> Self {
        let kind = r.stated_kind();
        match kind {
            Some(0 | 1) if r.is_board_cutout() => Self::BoardCutout,
            _ if r.is_board_cutout() => Self::FlaggedOther,
            Some(0) => Self::Plain,
            Some(1) => Self::PolygonCutout,
            Some(2) => Self::NamedOutline,
            Some(4) => Self::Cavity,
            _ => Self::Unknown,
        }
    }
}

/// The copper of source pad `p`, placed at `at` (footprint slot, pad), on
/// `layer` as the placed Signex pad has it (#61): the custom outline a
/// region gave it, mapped back to the source frame about the pad, else its
/// own copper ([`copper_outline`]). A board octagon's outline is its top
/// or bottom shape only, so an octagon keeps its own copper per layer.
fn signex_copper(
    p: &apcb::Pad,
    at: Option<(usize, usize)>,
    layer: Layer,
    board: &PcbBoard,
) -> Vec<Pt> {
    let Some((slot, k)) = at else {
        return copper_outline(p, layer);
    };
    let fp = &board.footprints[slot];
    let pad = &fp.pads[k];
    let shaped = pad.shape == PadShape::Custom && !pad.custom_outline.is_empty();
    if !shaped || crate::octagon::is_board_octagon(pad) {
        return copper_outline(p, layer);
    }
    // The outline turns with the pad (its own turn, #3), then with its
    // footprint (`signex_world`), as Signex places it.
    let middle = signex_world(fp, pad.position);
    let (s, co) = pad.rotation.to_radians().sin_cos();
    let corner = |c: &Point| {
        let (x, y) = (c.x * co - c.y * s, c.x * s + c.y * co);
        let w = signex_world(fp, Point::new(pad.position.x + x, pad.position.y + y));
        // The sheet's y runs down, the source's up.
        let (dx, dy) = ((w.x - middle.x) / MM_PER_MIL, (middle.y - w.y) / MM_PER_MIL);
        Pt::new(p.position.x + dx, p.position.y + dy)
    };
    pad.custom_outline.iter().map(corner).collect()
}

/// The copper of board pad `p` on copper layer `layer`, grown by
/// [`EDGE_MILS`] as the library path tests a touch: on an inner layer its
/// mid size, which every inner layer of the board pad takes
/// (`pad_layer_sizes`), on its own shape.
fn copper_outline(p: &apcb::Pad, layer: Layer) -> Vec<Pt> {
    if layer.mid().is_none() {
        return pad_outline(p, layer, EDGE_MILS);
    }
    let inner = apcb::Pad {
        size_top: p.size_mid,
        ..p.clone()
    };
    pad_outline(&inner, layer, EDGE_MILS)
}

/// Why a copper drawing of `c` would not be on its own net; `None` when it
/// would. Signex gives a footprint copper drawing the net of the
/// footprint's own pads with a net and copper on its layer that it
/// touches, as `board` has them ([`signex_copper`]), and none when it
/// touches none.
pub(crate) fn drawing_net_differs(
    c: &FootprintCopper,
    placed: &PlacedPads<'_>,
    board: &PcbBoard,
) -> Option<&'static str> {
    let doc = placed.doc;
    let number = |n: Option<u16>| pad_net(doc, n).map_or(0, |n| n.number);
    let own = number(c.net);
    let mut touched: Vec<u32> = Vec::new();
    for (i, p) in doc.primitives.pads.iter().enumerate() {
        let at = placed.at.get(i).copied().flatten();
        let n = number(p.common.net);
        if at.map(|(s, _)| s) != Some(c.slot) || n == 0 || !has_copper_on(p, c.layer) {
            continue;
        }
        if meet(&c.outline, &signex_copper(p, at, c.layer, board)) {
            touched.push(n);
        }
    }
    touched.sort_unstable();
    touched.dedup();
    match touched.as_slice() {
        [] if own == 0 => None,
        [] => Some("it touches no pad of its footprint"),
        [n] if *n == own => None,
        [_] => Some("its net is not the net of the pads it touches"),
        _ => Some("it touches pads of other nets"),
    }
}

/// Copper of a placed footprint: a region or a fill that is neither a
/// keepout nor on a plane, whose outline is simple.
pub(crate) struct FootprintCopper {
    pub(crate) slot: usize,
    pub(crate) layer: Layer,
    pub(crate) net: Option<u16>,
    /// The outline in the source frame, for the pads it touches.
    pub(crate) outline: Vec<Pt>,
    /// The outline in the board frame, without its closing corner.
    pub(crate) world: Vec<Point>,
    pub(crate) token: String,
    /// The code and message when it stays board copper.
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
}

/// A copper drawing of its footprint when Signex would give it its own net
/// ([`drawing_net_differs`]); otherwise board copper on its net, which
/// does not move with the footprint, reported with the reason.
pub(crate) fn place_copper(
    c: FootprintCopper,
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let Some(why) = drawing_net_differs(&c, placed, board) else {
        let fp = &mut board.footprints[c.slot];
        let g = filled_poly(fp, c.token, &c.world);
        fp.graphics.push(g);
        return;
    };
    report.warn_detail(
        c.code,
        c.message,
        serde_json::json!({ "layer": c.token, "reason": why }),
    );
    board.zones.push(zone(placed.doc, c.net, c.token, c.world));
}

/// A board cutout of footprint `slot` over `ring` (board frame, without
/// its closing corner): the footprint's own through cutout, with no edge
/// radius, so it moves with the part. Fewer than 3 corners is not one.
pub(crate) fn place_cutout(
    slot: usize,
    ring: &[Point],
    board: &mut PcbBoard,
    token: String,
    report: &mut Report,
) -> Result<(), &'static str> {
    if ring.len() < 3 {
        return Err("its outline has fewer than 3 corners");
    }
    let fp = &board.footprints[slot];
    let mut boundary: Vec<Point> = ring.iter().map(|p| fp_local(fp, *p)).collect();
    // `Footprint::placed_cutouts` reverses a bottom part's boundary, so
    // stored reversed it is placed in the region's order.
    if fp.is_bottom_side() {
        boundary.reverse();
    }
    let fp = &mut board.footprints[slot];
    fp.cutouts.push(PcbCutout {
        uuid: Uuid::new_v4(),
        boundary,
        edge_radius: 0.0,
        through: true,
        depth: None,
        side: Default::default(),
    });
    report.warn_detail(
        "pcb.footprint_cutout",
        "board cutout inside a placed footprint written as the footprint's own cutout",
        serde_json::json!({ "footprint": fp.reference, "layer": token }),
    );
    Ok(())
}

/// A pour cutout on `layer` over `outline`: no copper and no net; the
/// pours on its layer leave its area empty.
fn pour_cutout(doc: &PcbDoc, layer: String, outline: Vec<Point>) -> Zone {
    Zone {
        fill_type: POUR_CUTOUT_FILL.into(),
        ..zone(doc, None, layer, outline)
    }
}

/// The pour cutouts of polygon cutout `r` (outline `world`, board frame):
/// one on its copper layer, or, on the multi-layer, one on each copper
/// layer of the stack that is not a plane. A footprint's (`owned`) is a
/// board one and does not move with it, reported. `Err` with the reason
/// when it is on a plane; on a layer that is not copper it is not drawn.
pub(crate) fn place_pour_cutouts(
    r: &apcb::Region,
    world: &[Point],
    owned: bool,
    doc: &PcbDoc,
    board: &mut PcbBoard,
    names: &LayerNames,
    report: &mut Report,
) -> Result<(), &'static str> {
    let layer = r.common.layer;
    let layers: Vec<String> = if layer == Layer::MULTI_LAYER {
        (names.stack.iter())
            .filter(|(_, plane)| !plane)
            .map(|(token, _)| token.clone())
            .collect()
    } else if layer.is_plane() {
        return Err(CUTOUT_ON_PLANE);
    } else if layer.is_copper() {
        vec![names.of(layer)]
    } else {
        not_drawn("polygon cutout", names.of(layer), report);
        return Ok(());
    };
    for token in layers {
        if owned {
            report.warn_detail(
                "pcb.footprint_pour_cutout_board",
                FOOTPRINT_POUR_CUTOUT,
                serde_json::json!({ "layer": token }),
            );
        }
        board.zones.push(pour_cutout(doc, token, world.to_vec()));
    }
    Ok(())
}

/// A region of a kind the source's outputs never draw (`kind`): not
/// imported, and no loss.
pub(crate) fn not_drawn(kind: &str, layer: String, report: &mut Report) {
    report.warn_detail(
        "pcb.region_not_drawn",
        "region of a kind the source's outputs never draw not imported",
        serde_json::json!({ "kind": kind, "layer": layer }),
    );
}

/// A free region that is neither copper nor a plane void (`world`, board
/// frame): a polygon cutout, a free plain region off copper, or a kind
/// that is not imported, reported with the reason.
pub(crate) fn place_free(
    r: &apcb::Region,
    world: Vec<Point>,
    doc: &PcbDoc,
    board: &mut PcbBoard,
    names: &LayerNames,
    report: &mut Report,
) {
    let layer = r.common.layer;
    let token = names.of(layer);
    // The kind as stated, read as for a footprint's region (free copper,
    // the caller's, keeps a missing `KIND` as 0).
    let why = match RegionKind::of(r) {
        RegionKind::Plain | RegionKind::PolygonCutout if r.outline_lossy => OUTLINE_NOT_WHOLE,
        RegionKind::Plain if layer != Layer::MULTI_LAYER => {
            return board_outline(token, world, board, report);
        }
        RegionKind::Plain => "a plain region on the multi-layer",
        RegionKind::BoardCutout => {
            "a board cutout outside a footprint: the import writes no board sketch yet"
        }
        RegionKind::PolygonCutout => {
            match place_pour_cutouts(r, &world, false, doc, board, names, report) {
                Ok(()) => return,
                Err(why) => why,
            }
        }
        RegionKind::NamedOutline => return not_drawn("named outline", token, report),
        RegionKind::Cavity => CAVITY,
        RegionKind::FlaggedOther => FLAGGED_OTHER,
        RegionKind::Unknown => "its kind is not known",
    };
    report.warn_detail(
        "pcb.region_cutout_dropped",
        FREE_REGION_DROPPED,
        serde_json::json!({ "layer": token, "reason": why }),
    );
}

#[cfg(test)]
mod tests {
    use altium_format::Params;
    use signex_types::format::SnxPcb;
    use signex_types::pcb::{Footprint, FpGraphic};

    use super::*;
    use crate::pcb::convert;
    use crate::pcb::tests::{assert_lands_on, linked_region, one_pad_board};

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    fn codes(report: &Report) -> Vec<&'static str> {
        report.items().iter().map(|i| i.code).collect()
    }

    /// The `reason` details of the items under `code`.
    fn reasons(report: &Report, code: &str) -> Vec<String> {
        (report.items().iter())
            .filter(|i| i.code == code)
            .map(|i| i.detail["reason"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// A square of half side `half` mils around `centre`.
    fn square(centre: Pt, half: f64) -> Vec<Pt> {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter()
            .map(|&(x, y)| Pt::new(centre.x + x * half, centre.y + y * half))
            .collect()
    }

    /// A region of component 0 (`owned`) or of none, on `layer`, with the
    /// properties `params`.
    fn region(layer: Layer, params: &str, outline: Vec<Pt>, owned: bool) -> apcb::Region {
        let mut r = linked_region(layer, outline);
        r.params = Params::parse(params.as_bytes());
        r.kind = r.params.i64("KIND").unwrap_or(0);
        if !owned {
            r.common.component = None;
        }
        r
    }

    /// The one pad's board with nets N0 to N7, its pad on net `net`.
    fn netted(layer: Layer, rotation: f64, net: u16) -> PcbDoc {
        let mut doc = one_pad_board(layer, rotation);
        doc.nets = (0..8).map(|i| format!("N{i}")).collect();
        doc.primitives.pads[0].common.net = Some(net);
        doc
    }

    /// Drawing `g` of `fp`, placed on the board the way Signex places it.
    fn placed(fp: &Footprint, g: &FpGraphic) -> Vec<Point> {
        (g.points.iter())
            .map(|p| crate::check::signex_world(fp, *p))
            .collect()
    }

    const LOSSES: [&str; 3] = [
        "pcb.footprint_region_dropped",
        "pcb.footprint_region_zone",
        "pcb.region_cutout_dropped",
    ];

    fn no_loss(report: &Report, what: &str) {
        let codes = codes(report);
        assert!(
            !LOSSES.iter().any(|c| codes.contains(c)),
            "{what}: {codes:?}"
        );
    }

    /// A footprint's silkscreen or mechanical region is its filled drawing,
    /// placed with it on either side.
    #[test]
    fn a_footprint_region_off_copper_is_its_filled_drawing() {
        let outline = vec![
            Pt::new(950.0, 1950.0),
            Pt::new(1050.0, 1950.0),
            Pt::new(1000.0, 2050.0),
        ];
        for (side, layer, rotation, token) in [
            (Layer::TOP, Layer::TOP_OVERLAY, 0.0, "TopSilkscreen"),
            (
                Layer::BOTTOM,
                Layer::BOTTOM_OVERLAY,
                90.0,
                "BottomSilkscreen",
            ),
            (Layer::TOP, Layer(69), 0.0, "Mechanical13"),
        ] {
            let mut doc = one_pad_board(side, rotation);
            let r = region(layer, "|KIND=0|", outline.clone(), true);
            doc.primitives.regions.push(r);
            let (board, report) = converted(&doc);
            let fp = &board.footprints[0];
            assert_eq!(fp.graphics.len(), 1, "{token}");
            let g = &fp.graphics[0];
            let kind = (g.graphic_type.as_str(), g.layer.as_str(), g.fill.as_str());
            assert_eq!(kind, ("poly", token, "solid"));
            assert_lands_on(&doc, &placed(fp, g), &outline, token);
            assert!(board.zones.is_empty(), "{token}");
            no_loss(&report, token);
        }
    }

    /// Copper over its own pad on the pad's net is the footprint's copper
    /// drawing, at every quarter turn on both sides; also on the bottom
    /// copper of a drilled pad.
    #[test]
    fn footprint_copper_on_its_pads_net_is_a_copper_drawing() {
        for (side, token) in [(Layer::TOP, "TopCopper"), (Layer::BOTTOM, "BottomCopper")] {
            for rotation in [0.0, 90.0, 180.0, 270.0] {
                let what = format!("{token} at {rotation}");
                let mut doc = netted(side, rotation, 4);
                let outline = square(doc.primitives.pads[0].position, 15.0);
                let mut r = region(side, "|KIND=0|", outline.clone(), true);
                r.common.net = Some(4);
                doc.primitives.regions.push(r);
                let (board, report) = converted(&doc);
                let fp = &board.footprints[0];
                assert_eq!(fp.graphics.len(), 1, "{what}");
                assert_eq!(fp.graphics[0].layer, token, "{what}");
                assert_lands_on(&doc, &placed(fp, &fp.graphics[0]), &outline, &what);
                assert!(board.zones.is_empty(), "{what}");
                no_loss(&report, &what);
            }
        }
        let mut doc = netted(Layer::TOP, 0.0, 4);
        let p = &mut doc.primitives.pads[0];
        (p.common.layer, p.hole, p.plated) = (Layer::MULTI_LAYER, 10.0, true);
        let mut r = region(Layer::BOTTOM, "|KIND=0|", square(p.position, 15.0), true);
        r.common.net = Some(4);
        doc.primitives.regions.push(r);
        let (board, report) = converted(&doc);
        let layers: Vec<&str> = (board.footprints[0].graphics.iter())
            .map(|g| g.layer.as_str())
            .collect();
        assert_eq!(layers, ["BottomCopper"]);
        assert!(board.zones.is_empty());
        no_loss(&report, "drilled");
    }

    /// Where Signex would give the drawing another net than the region's,
    /// it stays board copper on the region's net, said with why; a region
    /// with no net that touches no pad is a drawing.
    #[test]
    fn footprint_copper_whose_net_its_pads_do_not_give_is_board_copper() {
        let at = Pt::new(1100.0, 2050.0);
        let far = Pt::new(3000.0, 3000.0);
        let both = vec![
            Pt::new(1090.0, 2040.0),
            Pt::new(1110.0, 2040.0),
            Pt::new(1110.0, 2110.0),
            Pt::new(1090.0, 2110.0),
        ];
        for (outline, net, why) in [
            (
                square(at, 15.0),
                Some(5),
                "its net is not the net of the pads it touches",
            ),
            (
                square(far, 15.0),
                Some(4),
                "it touches no pad of its footprint",
            ),
            (both, Some(4), "it touches pads of other nets"),
            (square(far, 15.0), None, ""),
        ] {
            let mut doc = netted(Layer::TOP, 0.0, 4);
            let mut second = doc.primitives.pads[0].clone();
            second.name = "2".into();
            second.position = Pt::new(1100.0, 2120.0);
            second.common.net = Some(6);
            doc.primitives.pads.push(second);
            let mut r = region(Layer::TOP, "|KIND=0|", outline, true);
            r.common.net = net;
            doc.primitives.regions.push(r);
            let (board, report) = converted(&doc);
            let zone_reasons = reasons(&report, "pcb.footprint_region_zone");
            if why.is_empty() {
                assert_eq!(board.footprints[0].graphics.len(), 1);
                assert!(board.zones.is_empty());
                no_loss(&report, "no net");
                continue;
            }
            assert_eq!(zone_reasons, [why]);
            assert_eq!(board.zones.len(), 1, "{why}");
            let number = net.map_or(0, |n| u32::from(n) + 1);
            assert_eq!(board.zones[0].net, number, "{why}");
            assert!(board.footprints[0].graphics.is_empty(), "{why}");
        }
    }

    /// A footprint's copper fill takes the same rule.
    #[test]
    fn a_footprint_copper_fill_takes_the_copper_region_rule() {
        for (net, drawn) in [(4, true), (5, false)] {
            let mut doc = netted(Layer::TOP, 0.0, 4);
            doc.primitives.fills.push(apcb::Fill {
                common: apcb::Common {
                    layer: Layer::TOP,
                    component: Some(0),
                    net: Some(net),
                    ..Default::default()
                },
                a: Pt::new(1080.0, 2040.0),
                b: Pt::new(1120.0, 2060.0),
                rotation: 0.0,
                expansion_bytes_set: false,
            });
            let (board, report) = converted(&doc);
            let graphics = &board.footprints[0].graphics;
            let fill_zone = reasons(&report, "pcb.footprint_fill_zone");
            if drawn {
                assert_eq!(graphics.len(), 1);
                assert_eq!(graphics[0].layer, "TopCopper");
                assert!(board.zones.is_empty());
                assert!(fill_zone.is_empty());
            } else {
                assert!(graphics.is_empty());
                assert_eq!(board.zones.len(), 1);
                assert_eq!(fill_zone, ["its net is not the net of the pads it touches"]);
            }
        }
    }

    /// #60, #34: a fill on the multi-layer, free or a footprint's, is copper
    /// on every signal layer, not on the top layer alone; reported.
    #[test]
    fn a_multilayer_fill_is_copper_on_every_signal_layer() {
        for owned in [false, true] {
            let mut doc = netted(Layer::TOP, 0.0, 4);
            doc.primitives.fills.push(apcb::Fill {
                common: apcb::Common {
                    layer: Layer::MULTI_LAYER,
                    component: owned.then_some(0),
                    net: Some(4),
                    ..Default::default()
                },
                a: Pt::new(500.0, 500.0),
                b: Pt::new(540.0, 520.0),
                rotation: 0.0,
                expansion_bytes_set: false,
            });
            let (board, report) = converted(&doc);
            assert!(board.footprints[0].graphics.is_empty(), "owned {owned}");
            assert!(board.graphics.is_empty(), "owned {owned}");
            let layers: Vec<&str> = board.zones.iter().map(|z| z.layer.as_str()).collect();
            assert_eq!(layers, ["TopCopper", "BottomCopper"], "owned {owned}");
            assert!(
                board.zones.iter().all(|z| z.net_name == "N4"),
                "owned {owned}"
            );
            let code = "pcb.multilayer_fill_copper";
            let carried: Vec<_> = report.items().iter().filter(|i| i.code == code).collect();
            assert_eq!(carried.len(), 1, "owned {owned}");
            assert_eq!(carried[0].detail["fills"], 1);
            assert_eq!(carried[0].detail["in_footprint"], usize::from(owned));
            assert_eq!(carried[0].detail["layers"], 2);
            let dropped = report
                .items()
                .iter()
                .filter(|i| i.code == "pcb.multilayer_fill_dropped");
            assert_eq!(dropped.count(), 0, "owned {owned}");
        }
    }

    /// #34: on a stack with a mid layer and a plane, a multi-layer fill is
    /// copper on top, the mid layer and bottom, never on the plane; its mask
    /// record opens nothing.
    #[test]
    fn a_multilayer_fill_skips_the_planes_and_opens_nothing() {
        let mut doc = netted(Layer::TOP, 0.0, 4);
        let (mid1, plane1) = (Layer(2), Layer(39));
        doc.board.copper_stack = [Layer::TOP, mid1, plane1, Layer::BOTTOM]
            .iter()
            .map(|l| (*l, String::new()))
            .collect();
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer::MULTI_LAYER,
                net: Some(4),
                ..Default::default()
            },
            a: Pt::new(500.0, 500.0),
            b: Pt::new(540.0, 520.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        doc.primitive_masks.records = vec![altium_format::pcb_primitive_masks::PrimitiveMask {
            primitive: altium_format::pcb_primitive_masks::MaskPrimitive::Fill,
            index: Some(0),
            solder: altium_format::pcb_primitive_masks::MaskMode::Rule,
            paste: altium_format::pcb_primitive_masks::MaskMode::Rule,
        }];
        let (board, report) = converted(&doc);
        let solid: Vec<&str> = (board.zones.iter())
            .filter(|z| z.fill_type == "solid")
            .map(|z| z.layer.as_str())
            .collect();
        assert_eq!(solid, ["TopCopper", "Inner1Copper", "BottomCopper"]);
        assert!(board.graphics.is_empty(), "no mask or paste opening");
        let line = (report.items().iter())
            .find(|i| i.code == "pcb.multilayer_fill_copper")
            .expect("reported");
        assert_eq!(line.detail["layers"], 3);
        assert!(
            report
                .items()
                .iter()
                .all(|i| i.code != "pcb.copper_openings")
        );
    }

    /// A multi-layer fill of `net` over `a`..`b`, of footprint 0 when
    /// `owned`.
    fn multilayer_fill(a: Pt, b: Pt, net: u16, owned: bool) -> apcb::Fill {
        apcb::Fill {
            common: apcb::Common {
                layer: Layer::MULTI_LAYER,
                component: owned.then_some(0),
                net: Some(net),
                ..Default::default()
            },
            a,
            b,
            rotation: 0.0,
            expansion_bytes_set: false,
        }
    }

    /// #34: a bottom part's multi-layer fill over its drilled pad, on the
    /// pad's net, is a copper drawing of the footprint on every signal
    /// layer, the inner one too.
    #[test]
    fn a_bottom_parts_multilayer_fill_is_a_drawing_on_every_signal_layer() {
        let mut doc = netted(Layer::BOTTOM, 0.0, 4);
        doc.board.copper_stack = [Layer::TOP, Layer(2), Layer::BOTTOM]
            .iter()
            .map(|l| (*l, String::new()))
            .collect();
        let p = &mut doc.primitives.pads[0];
        (p.common.layer, p.hole, p.plated) = (Layer::MULTI_LAYER, 10.0, true);
        p.size_mid = Pt::new(20.0, 40.0);
        let at = p.position;
        let (a, b) = (
            Pt::new(at.x - 15.0, at.y - 15.0),
            Pt::new(at.x + 15.0, at.y + 15.0),
        );
        doc.primitives.fills.push(multilayer_fill(a, b, 4, true));
        let (board, report) = converted(&doc);
        let mut layers: Vec<&str> = (board.footprints[0].graphics.iter())
            .map(|g| g.layer.as_str())
            .collect();
        layers.sort_unstable();
        assert_eq!(layers, ["BottomCopper", "Inner1Copper", "TopCopper"]);
        assert!(board.zones.iter().all(|z| z.fill_type != "solid"));
        no_loss(&report, "bottom multi-layer fill");
        assert!(!codes(&report).contains(&"pcb.footprint_fill_zone"));
    }

    /// #34: a multi-layer fill with no width or height draws nothing and is
    /// not reported; the one report line counts the fills carried.
    #[test]
    fn a_multilayer_fill_with_no_area_draws_nothing() {
        let mut doc = netted(Layer::TOP, 0.0, 4);
        let flat = multilayer_fill(Pt::new(500.0, 500.0), Pt::new(540.0, 500.0), 4, false);
        let real = multilayer_fill(Pt::new(500.0, 600.0), Pt::new(540.0, 620.0), 4, false);
        doc.primitives
            .fills
            .extend([flat.clone(), real.clone(), real]);
        let (board, report) = converted(&doc);
        assert_eq!(board.zones.len(), 4, "two fills on two layers");
        let lines: Vec<_> = (report.items().iter())
            .filter(|i| i.code == "pcb.multilayer_fill_copper")
            .collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].detail["fills"], 2);
        assert_eq!(lines[0].detail["in_footprint"], 0);
        let mut only_flat = netted(Layer::TOP, 0.0, 4);
        only_flat.primitives.fills.push(flat);
        let (board, report) = converted(&only_flat);
        assert!(board.zones.is_empty());
        assert!(
            report
                .items()
                .iter()
                .all(|i| !i.code.starts_with("pcb.multilayer_fill"))
        );
    }

    /// A footprint's board cutout (kind 1 or 0, flagged) is its own through
    /// cutout, placed back on the region's corners on either side.
    #[test]
    fn a_footprint_board_cutout_is_its_own_cutout() {
        let outline = square(Pt::new(1000.0, 2000.0), 30.0);
        for params in ["|KIND=1|ISBOARDCUTOUT=TRUE|", "|KIND=0|ISBOARDCUTOUT=TRUE|"] {
            for (side, rotation) in [(Layer::TOP, 0.0), (Layer::BOTTOM, 90.0)] {
                let what = format!("{params} on {side:?}");
                let mut doc = one_pad_board(side, rotation);
                let r = region(Layer::MULTI_LAYER, params, outline.clone(), true);
                doc.primitives.regions.push(r);
                let (board, report) = converted(&doc);
                let fp = &board.footprints[0];
                assert_eq!(fp.cutouts.len(), 1, "{what}");
                let c = &fp.cutouts[0];
                assert!(c.through && c.edge_radius == 0.0, "{what}");
                assert_eq!(c.boundary.len(), 4, "{what}");
                let on_board: Vec<_> = fp.placed_cutouts().collect();
                assert_lands_on(&doc, &on_board[0].boundary, &outline, &what);
                assert_eq!(
                    codes(&report)
                        .iter()
                        .filter(|c| **c == "pcb.footprint_cutout")
                        .count(),
                    1
                );
                no_loss(&report, &what);
            }
        }
    }

    /// The pour cutouts of `board`.
    fn pour_cutouts(board: &PcbBoard) -> Vec<&Zone> {
        board.zones.iter().filter(|z| z.is_pour_cutout()).collect()
    }

    /// A free polygon cutout on copper is a pour cutout with no net, kept
    /// as one through a save; on the multi-layer one per copper layer that
    /// is not a plane.
    #[test]
    fn a_free_polygon_cutout_is_a_pour_cutout() {
        let outline = square(Pt::new(500.0, 500.0), 20.0);
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives
            .regions
            .push(region(Layer::TOP, "|KIND=1|", outline.clone(), false));
        let (board, report) = converted(&doc);
        let cut = pour_cutouts(&board);
        assert_eq!(cut.len(), 1);
        assert_eq!((cut[0].layer.as_str(), cut[0].net), ("TopCopper", 0));
        assert_lands_on(&doc, &cut[0].outline, &outline, "pour cutout");
        no_loss(&report, "pour cutout");
        let text = SnxPcb::new(board).write_string().expect("writes");
        let again = SnxPcb::parse(&text).expect("reads").board;
        assert_eq!(pour_cutouts(&again).len(), 1);

        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.board.copper_stack = [Layer::TOP, Layer(2), Layer(39), Layer::BOTTOM]
            .into_iter()
            .map(|l| (l, String::new()))
            .collect();
        doc.primitives
            .regions
            .push(region(Layer::MULTI_LAYER, "|KIND=1|", outline, false));
        let (board, _) = converted(&doc);
        let mut layers: Vec<&str> = pour_cutouts(&board)
            .into_iter()
            .map(|z| z.layer.as_str())
            .collect();
        assert_eq!(layers.len(), 3);
        layers.dedup();
        assert_eq!(layers.len(), 3, "{layers:?}");
    }

    /// A footprint's polygon cutout is a board one, said so; one on a plane
    /// is not imported, said with why.
    #[test]
    fn owned_and_plane_polygon_cutouts_are_reported() {
        let outline = square(Pt::new(1000.0, 2000.0), 20.0);
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives
            .regions
            .push(region(Layer::TOP, "|KIND=1|", outline.clone(), true));
        let (board, report) = converted(&doc);
        assert_eq!(pour_cutouts(&board).len(), 1);
        let codes = codes(&report);
        let board_cut = codes
            .iter()
            .filter(|c| **c == "pcb.footprint_pour_cutout_board");
        assert_eq!(board_cut.count(), 1);

        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives
            .regions
            .push(region(Layer(39), "|KIND=1|", outline, false));
        let (board, report) = converted(&doc);
        assert!(pour_cutouts(&board).is_empty());
        assert_eq!(
            reasons(&report, "pcb.region_cutout_dropped"),
            [CUTOUT_ON_PLANE]
        );
    }

    /// Named outlines are never drawn (info), free or owned; a cavity is
    /// dropped with why.
    #[test]
    fn named_outlines_and_cavities_are_not_imported() {
        let outline = square(Pt::new(1000.0, 2000.0), 20.0);
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        for owned in [false, true] {
            let r = region(Layer(57), "|KIND=2|", outline.clone(), owned);
            doc.primitives.regions.push(r);
        }
        let (board, report) = converted(&doc);
        assert!(board.footprints[0].graphics.is_empty());
        assert!(board.graphics.is_empty());
        let codes = codes(&report);
        assert_eq!(
            codes
                .iter()
                .filter(|c| **c == "pcb.region_not_drawn")
                .count(),
            2
        );
        no_loss(&report, "named outline");

        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let r = region(Layer(57), "|KIND=4|CAVITYHEIGHT=10mil|", outline, true);
        doc.primitives.regions.push(r);
        let (board, report) = converted(&doc);
        assert!(board.footprints[0].graphics.is_empty());
        assert_eq!(reasons(&report, "pcb.footprint_region_dropped"), [CAVITY]);
    }

    /// A free silkscreen region is a filled board drawing, as a free fill
    /// is (#113): a silkscreen block, with no outline report.
    #[test]
    fn a_free_silkscreen_region_is_a_filled_board_drawing() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let outline = square(Pt::new(500.0, 500.0), 20.0);
        doc.primitives
            .regions
            .push(region(Layer::TOP_OVERLAY, "|KIND=0|", outline, false));
        let (board, report) = converted(&doc);
        assert_eq!(board.graphics.len(), 1);
        assert_eq!(board.graphics[0].layer, "TopSilkscreen");
        assert!(board.graphics[0].drawn_filled(), "{:?}", board.graphics[0]);
        assert!(!codes(&report).contains(&"pcb.board_fill_outline"));
        no_loss(&report, "free silkscreen");
    }

    /// Where Signex draws only lines (the board outline, its margin) a
    /// free filled shape stays an outline, and says so (#113).
    #[test]
    fn a_filled_shape_on_the_board_outline_layer_stays_an_outline() {
        // A converted board (PcbBoard has no Default), its own drawings
        // cleared, so only the two shapes below are there.
        let (mut board, _) = converted(&one_pad_board(Layer::TOP, 0.0));
        board.graphics.clear();
        let mut report = Report::default();
        let world = vec![
            Point::new(0.0, 0.0),
            Point::new(1.0, 0.0),
            Point::new(1.0, 1.0),
        ];
        for token in ["EdgeCuts", "Margin"] {
            crate::board_areas::board_outline(token.into(), world.clone(), &mut board, &mut report);
        }
        assert!(
            board.graphics.iter().all(|g| !g.filled),
            "{:?}",
            board.graphics
        );
        let outlines = (report.items().iter())
            .filter(|i| i.code == "pcb.board_fill_outline")
            .count();
        assert_eq!(outlines, 2);
    }

    /// Unchanged: an owned paste region is still its footprint's paste
    /// drawing (pad-linked copper still shapes its pad: `board_areas`).
    #[test]
    fn an_owned_paste_region_is_still_a_paste_drawing() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let outline = square(Pt::new(1000.0, 2000.0), 20.0);
        doc.primitives
            .regions
            .push(region(Layer::TOP_PASTE, "|KIND=0|", outline, true));
        let (board, _) = converted(&doc);
        let layers: Vec<&str> = (board.footprints[0].graphics.iter())
            .map(|g| g.layer.as_str())
            .collect();
        assert_eq!(layers, ["TopPaste"]);
    }

    /// The routes that import nothing, or a pour cutout per layer: each
    /// says what it says, with its reason or count.
    #[test]
    fn the_other_region_routes_say_why() {
        let outline = square(Pt::new(1000.0, 2000.0), 20.0);
        let stack = [Layer::TOP, Layer(2), Layer(39), Layer::BOTTOM];
        let flagged = "|KIND=2|ISBOARDCUTOUT=TRUE|";
        let free_cutout =
            "a board cutout outside a footprint: the import writes no board sketch yet";
        // (layer, params, owned, lossy, code, reason or "" for a count)
        let cases: [(Layer, &str, bool, bool, &str, &str); 10] = [
            (
                Layer::TOP,
                "|KIND=1|ISBOARDCUTOUT=TRUE|",
                false,
                false,
                "pcb.region_cutout_dropped",
                free_cutout,
            ),
            (
                Layer(57),
                "|KIND=4|",
                false,
                false,
                "pcb.region_cutout_dropped",
                CAVITY,
            ),
            (
                Layer::MULTI_LAYER,
                "|KIND=0|",
                false,
                false,
                "pcb.region_cutout_dropped",
                "a plain region on the multi-layer",
            ),
            (
                Layer(39),
                "|KIND=1|",
                true,
                false,
                "pcb.footprint_region_dropped",
                CUTOUT_ON_PLANE,
            ),
            (
                Layer(57),
                "|KIND=1|",
                false,
                false,
                "pcb.region_not_drawn",
                "",
            ),
            (
                Layer::TOP,
                "|KIND=1|",
                false,
                true,
                "pcb.region_cutout_dropped",
                OUTLINE_NOT_WHOLE,
            ),
            (
                Layer::TOP_OVERLAY,
                "|KIND=0|",
                false,
                true,
                "pcb.region_cutout_dropped",
                OUTLINE_NOT_WHOLE,
            ),
            (
                Layer(57),
                flagged,
                false,
                false,
                "pcb.region_cutout_dropped",
                FLAGGED_OTHER,
            ),
            (
                Layer(57),
                flagged,
                true,
                false,
                "pcb.footprint_region_dropped",
                FLAGGED_OTHER,
            ),
            (
                Layer::TOP_OVERLAY,
                "|ISBOARDCUTOUT=FALSE|",
                false,
                false,
                "pcb.region_cutout_dropped",
                "its kind is not known",
            ),
        ];
        for (layer, params, owned, lossy, code, why) in cases {
            let what = format!("{layer:?} {params} owned {owned} lossy {lossy}");
            let mut doc = one_pad_board(Layer::TOP, 0.0);
            let mut r = region(layer, params, outline.clone(), owned);
            r.outline_lossy = lossy;
            doc.primitives.regions.push(r);
            let (board, report) = converted(&doc);
            assert!(pour_cutouts(&board).is_empty(), "{what}");
            assert!(board.graphics.is_empty(), "{what}");
            assert!(board.footprints[0].graphics.is_empty(), "{what}");
            if why.is_empty() {
                let n = codes(&report).iter().filter(|c| **c == code).count();
                assert_eq!(n, 1, "{what}");
            } else {
                assert_eq!(reasons(&report, code), [why], "{what}");
            }
        }

        // A footprint's polygon cutout on the multi-layer: one board pour
        // cutout and one report per copper layer that is not a plane.
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.board.copper_stack = stack.into_iter().map(|l| (l, String::new())).collect();
        let r = region(Layer::MULTI_LAYER, "|KIND=1|", outline, true);
        doc.primitives.regions.push(r);
        let (board, report) = converted(&doc);
        assert_eq!(pour_cutouts(&board).len(), 3);
        let codes = codes(&report);
        let said = codes
            .iter()
            .filter(|c| **c == "pcb.footprint_pour_cutout_board");
        assert_eq!(said.count(), 3);
    }

    /// A component index past the board's list is no owner: the region is
    /// free, here a filled silkscreen board drawing.
    #[test]
    fn a_region_of_a_component_the_board_lacks_is_free() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let outline = square(Pt::new(500.0, 500.0), 20.0);
        let mut r = region(Layer::TOP_OVERLAY, "|KIND=0|", outline, true);
        r.common.component = Some(5);
        doc.primitives.regions.push(r);
        let (board, report) = converted(&doc);
        assert_eq!(board.graphics.len(), 1);
        assert!(board.graphics[0].drawn_filled(), "{:?}", board.graphics[0]);
        assert!(board.footprints[0].graphics.is_empty());
        no_loss(&report, "component past the list");
    }

    /// On an inner layer a drilled pad's copper is its mid size, as the
    /// board pad's inner layers are: a region that meets only the mid size
    /// touches it.
    #[test]
    fn inner_copper_meets_the_pads_mid_size() {
        let mut doc = netted(Layer::TOP, 0.0, 4);
        doc.board.copper_stack = [Layer::TOP, Layer(2), Layer::BOTTOM]
            .into_iter()
            .map(|l| (l, String::new()))
            .collect();
        let p = &mut doc.primitives.pads[0];
        (p.common.layer, p.hole, p.plated) = (Layer::MULTI_LAYER, 10.0, true);
        p.size_mid = Pt::new(60.0, 60.0);
        // A simple pad has its top size everywhere (#161).
        p.stack_mode = apcb::PadStackMode::TopMiddleBottom;
        // 15 mil right of the top copper's edge, inside the mid size.
        let mut r = region(
            Layer(2),
            "|KIND=0|",
            square(Pt::new(1125.0, 2050.0), 3.0),
            true,
        );
        r.common.net = Some(4);
        doc.primitives.regions.push(r);
        let (board, report) = converted(&doc);
        let layers: Vec<&str> = (board.footprints[0].graphics.iter())
            .map(|g| g.layer.as_str())
            .collect();
        assert_eq!(layers, ["Inner1Copper"]);
        assert!(board.zones.is_empty());
        no_loss(&report, "inner");
    }

    /// Every footprint side and turn, with the copper read before or after
    /// the region that shapes the pad.
    fn shaped_cases() -> impl Iterator<Item = (Layer, f64, bool)> {
        let sides = [Layer::TOP, Layer::BOTTOM].into_iter();
        let turns = sides.flat_map(|l| [0.0, 90.0, 180.0, 270.0].map(|r| (l, r)));
        turns.flat_map(|(l, r)| [false, true].map(|first| (l, r, first)))
    }

    /// The one pad's board on `layer` turned by `rotation`, the pad a 1 mil
    /// placeholder on net 4 that an L region shapes, and copper on `net`
    /// over the L's foot, 15 mil from the pad's middle; the copper is read
    /// before the L when `copper_first`.
    fn foot_on_shaped_pad(case: (Layer, f64, bool), net: Option<u16>) -> PcbDoc {
        let (layer, rotation, copper_first) = case;
        let mut doc = netted(layer, rotation, 4);
        crate::pcb::tests::placeholder_pad(&mut doc);
        let at = doc.primitives.pads[0].position;
        doc.primitives.pads[0].record = 1;
        let shape = linked_region(layer, crate::pcb::tests::l_around(at));
        let foot = square(Pt::new(at.x + 15.0, at.y - 5.0), 3.0);
        let mut copper = region(layer, "|KIND=0|", foot, true);
        copper.common.net = net;
        let regions = if copper_first {
            [copper, shape]
        } else {
            [shape, copper]
        };
        doc.primitives.regions.extend(regions);
        doc
    }

    /// The footprint's copper drawings of `board`.
    fn copper_drawings(board: &PcbBoard) -> usize {
        let graphics = board.footprints[0].graphics.iter();
        graphics.filter(|g| g.layer.ends_with("Copper")).count()
    }

    /// #61: a pad a linked region shaped is touched on the custom outline
    /// Signex writes, on either side, at every turn, whichever region is
    /// read first: copper on its net that meets only the outline is the
    /// footprint's copper drawing.
    #[test]
    fn a_region_shaped_pad_is_touched_on_its_custom_outline() {
        for case in shaped_cases() {
            let (board, report) = converted(&foot_on_shaped_pad(case, Some(4)));
            let what = format!("{case:?}");
            let pads = &board.footprints[0].pads;
            assert_eq!(pads[0].shape, signex_types::pcb::PadShape::Custom, "{what}");
            assert_eq!(copper_drawings(&board), 1, "{what}");
            assert!(board.zones.is_empty(), "{what}");
            no_loss(&report, &what);
        }
    }

    /// #61: copper with no net that meets only a shaped pad's outline would
    /// take the pad's net as a drawing, so it stays board copper with no
    /// net, said with why.
    #[test]
    fn netless_copper_on_a_shaped_pad_stays_board_copper() {
        for case in shaped_cases() {
            let (board, report) = converted(&foot_on_shaped_pad(case, None));
            let what = format!("{case:?}");
            let why = reasons(&report, "pcb.footprint_region_zone");
            let want = "its net is not the net of the pads it touches";
            assert_eq!(why, [want], "{what}");
            assert_eq!(board.zones.len(), 1, "{what}");
            assert_eq!(board.zones[0].net, 0, "{what}");
        }
    }

    /// #61: a footprint fill, read before every region, is decided once the
    /// pad has its shape too: on the pad's net over the L's foot, it is the
    /// footprint's drawing.
    #[test]
    fn a_fill_on_a_region_shaped_pad_is_touched_on_its_outline() {
        for (layer, rotation, _) in shaped_cases().filter(|c| !c.2) {
            let mut doc = foot_on_shaped_pad((layer, rotation, false), Some(4));
            let at = doc.primitives.pads[0].position;
            doc.primitives.regions.pop();
            doc.primitives.fills.push(apcb::Fill {
                common: apcb::Common {
                    layer,
                    component: Some(0),
                    net: Some(4),
                    ..Default::default()
                },
                a: Pt::new(at.x + 12.0, at.y - 8.0),
                b: Pt::new(at.x + 18.0, at.y - 2.0),
                rotation: 0.0,
                expansion_bytes_set: false,
            });
            let (board, report) = converted(&doc);
            let what = format!("{layer:?} at {rotation}");
            assert_eq!(copper_drawings(&board), 1, "{what}");
            assert!(board.zones.is_empty(), "{what}");
            let why = reasons(&report, "pcb.footprint_fill_zone");
            assert!(why.is_empty(), "{what}: {why:?}");
        }
    }

    /// A board octagon keeps its own copper per layer: its custom outline is
    /// its top shape only. A drilled octagon, 80 mil on top and 40 mil
    /// inside, and a netless footprint fill on Inner1 30 mil from its
    /// middle: the fill misses the 40 mil copper, so it is a drawing.
    #[test]
    fn an_octagon_on_an_inner_layer_is_touched_on_its_mid_size() {
        let mut doc = netted(Layer::TOP, 0.0, 4);
        let inner = Layer(2);
        let stack = [Layer::TOP, inner, Layer::BOTTOM];
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        let pad = &mut doc.primitives.pads[0];
        pad.common.layer = Layer::MULTI_LAYER;
        (pad.hole, pad.plated) = (20.0, true);
        (pad.shape_top, pad.shape_bottom) = (apcb::PadShape::Octagonal, apcb::PadShape::Octagonal);
        (pad.size_top, pad.size_bottom) = (Pt::new(80.0, 80.0), Pt::new(80.0, 80.0));
        pad.size_mid = Pt::new(40.0, 40.0);
        pad.stack_mode = apcb::PadStackMode::TopMiddleBottom;
        let at = pad.position;
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: inner,
                component: Some(0),
                ..Default::default()
            },
            a: Pt::new(at.x + 30.0, at.y - 3.0),
            b: Pt::new(at.x + 36.0, at.y + 3.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        let (board, report) = converted(&doc);
        assert_eq!(board.footprints[0].pads[0].shape, PadShape::Custom);
        assert_eq!(copper_drawings(&board), 1);
        assert!(board.zones.is_empty());
        assert!(reasons(&report, "pcb.footprint_fill_zone").is_empty());
    }

    /// The one pad's board (the pad 20 x 40 mil at (1100, 2050), net 4) with
    /// a footprint copper region on `net` over `outline`, offset from the
    /// pad's middle.
    fn self_crossing(net: u16, outline: &[(f64, f64)]) -> (PcbBoard, Report) {
        self_crossing_on((Layer::TOP, 0.0), net, outline)
    }

    /// As [`self_crossing`], the footprint on `side` turned by its angle.
    fn self_crossing_on(
        (layer, rotation): (Layer, f64),
        net: u16,
        outline: &[(f64, f64)],
    ) -> (PcbBoard, Report) {
        let mut doc = netted(layer, rotation, 4);
        let at = doc.primitives.pads[0].position;
        let outline = outline.iter().map(|&(x, y)| Pt::new(at.x + x, at.y + y));
        let mut r = region(layer, "|KIND=0|", outline.collect(), true);
        r.common.net = Some(net);
        doc.primitives.regions.push(r);
        converted(&doc)
    }

    /// A figure eight crossing at the pad's middle, a lobe each side.
    const EIGHT: [(f64, f64); 4] = [(-10.0, -10.0), (10.0, 10.0), (10.0, -10.0), (-10.0, 10.0)];

    fn split_pieces(report: &Report) -> Vec<(u64, u64)> {
        let items = report.items().iter();
        let split = items.filter(|i| i.code == "pcb.footprint_region_split");
        let pieces = |i: &crate::report::Item| {
            let n = |k: &str| i.detail[k].as_u64().unwrap_or_default();
            (n("pieces"), n("corners_dropped"))
        };
        split.map(pieces).collect()
    }

    /// The area, mm², of a polygon.
    fn area_mm2(ring: &[Point]) -> f64 {
        let n = ring.len();
        let twice: f64 = (0..n)
            .map(|i| ring[i].x * ring[(i + 1) % n].y - ring[(i + 1) % n].x * ring[i].y)
            .sum();
        twice.abs() / 2.0
    }

    /// #63: a figure eight of footprint copper on its pad's net is its two
    /// lobes, each the footprint's copper drawing, covering the source's
    /// area, both lobes included; said with the number of pieces.
    #[test]
    fn a_figure_eight_of_footprint_copper_is_both_its_lobes() {
        let (board, report) = self_crossing(4, &EIGHT);
        let fp = &board.footprints[0];
        let copper: Vec<_> = fp
            .graphics
            .iter()
            .filter(|g| g.layer == "TopCopper")
            .collect();
        assert_eq!(copper.len(), 2);
        assert!(board.zones.is_empty());
        no_loss(&report, "eight");
        assert_eq!(split_pieces(&report), [(2, 0)]);
        // Two triangles of 100 mil² each.
        let area: f64 = copper.iter().map(|g| area_mm2(&placed(fp, g))).sum();
        let want = 200.0 * MM_PER_MIL * MM_PER_MIL;
        assert!((area - want).abs() < 1e-9, "{area} {want}");
    }

    /// #63: each lobe takes the net rule on its own: on another net than
    /// the pad's, both are board copper on their net, said with why.
    #[test]
    fn lobes_on_another_net_are_board_copper() {
        let (board, report) = self_crossing(5, &EIGHT);
        assert_eq!(copper_drawings(&board), 0);
        assert_eq!(board.zones.len(), 2);
        let why = reasons(&report, "pcb.footprint_region_zone");
        let want = "its net is not the net of the pads it touches";
        assert_eq!(why, [want, want]);
        assert!(reasons(&report, "pcb.footprint_region_dropped").is_empty());
    }

    /// #63: a square with a zero-width spike on one side is the square.
    #[test]
    fn a_spike_on_footprint_copper_is_dropped_from_its_outline() {
        let spiked = [
            (-5.0, -5.0),
            (5.0, -5.0),
            (5.0, 0.0),
            (5.0, 8.0),
            (5.0, 0.0),
            (5.0, 5.0),
            (-5.0, 5.0),
        ];
        let (board, report) = self_crossing(4, &spiked);
        assert_eq!(copper_drawings(&board), 1);
        no_loss(&report, "spike");
        assert_eq!(split_pieces(&report), [(1, 3)]);
    }

    /// #63 (Open): loops that share area would need the source's fill
    /// rule, which is not known, so the region is dropped, with why.
    #[test]
    fn footprint_copper_that_curls_over_itself_is_dropped() {
        let curl = [
            (-20.0, -20.0),
            (10.0, -20.0),
            (10.0, 10.0),
            (-10.0, 10.0),
            (-10.0, -10.0),
            (0.0, -10.0),
            (0.0, 20.0),
            (-20.0, 20.0),
        ];
        let (board, report) = self_crossing(4, &curl);
        assert_eq!(copper_drawings(&board), 0);
        assert!(board.zones.is_empty());
        let why = reasons(&report, "pcb.footprint_region_dropped");
        assert_eq!(why, [crate::outline_loops::OVERLAPS]);
        assert!(split_pieces(&report).is_empty());
    }

    /// The copper drawings' placed area, mm².
    fn drawn_area(board: &PcbBoard) -> f64 {
        let fp = &board.footprints[0];
        let copper = fp.graphics.iter().filter(|g| g.layer.ends_with("Copper"));
        copper.map(|g| area_mm2(&placed(fp, g))).sum()
    }

    /// #63: a figure eight whose waist is a corner the outline passes twice
    /// is its two lobes too.
    #[test]
    fn a_figure_eight_with_a_corner_waist_is_both_its_lobes() {
        let eight = [
            (-10.0, -10.0),
            (0.0, 0.0),
            (10.0, -10.0),
            (10.0, 10.0),
            (0.0, 0.0),
            (-10.0, 10.0),
        ];
        let (board, report) = self_crossing(4, &eight);
        assert_eq!(copper_drawings(&board), 2);
        assert!(board.zones.is_empty());
        no_loss(&report, "waist");
        assert_eq!(split_pieces(&report), [(2, 0)]);
        let want = 200.0 * MM_PER_MIL * MM_PER_MIL;
        assert!((drawn_area(&board) - want).abs() < 1e-9);
    }

    /// #63: each lobe takes the net rule on its own: one over the pad is a
    /// drawing, one beside it, on the pad's net but touching no pad, board
    /// copper said with why.
    #[test]
    fn a_lobe_off_the_pad_is_board_copper() {
        let eight = [(5.0, -10.0), (25.0, 10.0), (25.0, -10.0), (5.0, 10.0)];
        let (board, report) = self_crossing(4, &eight);
        assert_eq!(copper_drawings(&board), 1);
        assert_eq!(board.zones.len(), 1);
        let why = reasons(&report, "pcb.footprint_region_zone");
        assert_eq!(why, ["it touches no pad of its footprint"]);
    }

    /// #63: on a turned and on a mirrored footprint each lobe is tested on
    /// its source corners and drawn on its board ones: both lobes over the
    /// pad are drawings of the source's area.
    #[test]
    fn the_lobes_of_a_turned_or_mirrored_footprint_keep_their_corners() {
        for side in [
            (Layer::TOP, 90.0),
            (Layer::BOTTOM, 0.0),
            (Layer::BOTTOM, 270.0),
        ] {
            let (board, report) = self_crossing_on(side, 4, &EIGHT);
            assert_eq!(copper_drawings(&board), 2, "{side:?}");
            assert!(board.zones.is_empty(), "{side:?}");
            no_loss(&report, &format!("{side:?}"));
            let want = 200.0 * MM_PER_MIL * MM_PER_MIL;
            assert!((drawn_area(&board) - want).abs() < 1e-9, "{side:?}");
        }
    }

    /// #63: an outline whose edges run along each other runs back along
    /// itself: dropped, as not a simple polygon.
    #[test]
    fn footprint_copper_running_back_along_itself_is_dropped() {
        let back = [
            (-15.0, -5.0),
            (15.0, -5.0),
            (15.0, 5.0),
            (5.0, 5.0),
            (5.0, -5.0),
            (-5.0, -5.0),
            (-5.0, 5.0),
            (-15.0, 5.0),
        ];
        let (board, report) = self_crossing(4, &back);
        assert_eq!(copper_drawings(&board), 0);
        let why = reasons(&report, "pcb.footprint_region_dropped");
        assert_eq!(why, [crate::outline_loops::NOT_SIMPLE]);
    }

    /// #63: two lobes meeting where one's corner lies on the other's edge,
    /// turned 30 degrees, so the stored corner is not on the edge exactly:
    /// cut there and kept as the two lobes, not dropped.
    #[test]
    fn lobes_meeting_on_an_edge_off_the_axes_are_kept() {
        let t = crate::outline_loops::tests::turned_t();
        let (board, report) = self_crossing(4, &t);
        assert!(reasons(&report, "pcb.footprint_region_dropped").is_empty());
        assert_eq!(split_pieces(&report), [(2, 0)]);
        assert_eq!(copper_drawings(&board) + board.zones.len(), 2);
    }
}
