//! Regions and fills inside a board's placed footprints: a region linked to
//! a pad is that pad's custom shape, a mask or paste region or a fill is a
//! filled footprint drawing, and plain copper is board copper. Also the
//! openings of board pads, decided once their shape is final. The rules
//! are in `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::{BoardGraphic, Footprint, FpGraphic, Pad, PadShape, PcbBoard, Point};
use signex_types::pcb_pad_mask::MaskKind;
use signex_types::pcb_pad_shape::outline_fault;
use uuid::Uuid;

use crate::area_geom::{fill_outline, shapes_pad};
use crate::board_drawn::DrawnFaces;
use crate::board_mask::CachedPads;
use crate::board_paste::report_no_paste_by_rule;
use crate::board_regions::{
    CAVITY, FLAGGED_OTHER, FootprintCopper, OUTLINE_NOT_WHOLE, RegionKind, not_drawn, place_cutout,
    place_pour_cutouts,
};
use crate::board_tenting::{
    NO_PASTE_KEEPS_OPEN, report_tenting_lost, surface_openings, surface_tented,
};
use crate::footprint_areas::{open_ring, pad_frame_outline};
use crate::octagon::is_board_octagon;
use crate::outline_loops::simple_loops;
use crate::pad_openings::{
    BOARD_CODES, Openings, PASTE_OPENED, PASTE_OPENED_WHY, decide, report_removed, signex_opens,
};
use crate::pcb::pour_pieces::{PourLink, pour_link};
use crate::pcb::{LayerNames, fp_graphic_defaults, fp_local, is_keepout, zone};
use crate::report::Report;
use crate::units::MM_PER_MIL;

pub(crate) const FOOTPRINT_REGION_DROPPED: &str = "region inside a placed footprint not imported";

pub(crate) const REGION_PAD_SHAPE: &str = "a region linked to a pad became the pad's custom outline; its solder mask and paste open over the whole outline";

pub(crate) const REGION_PAD_SHAPE_NO_PASTE: &str = "a region linked to a pad became the pad's custom outline; its solder mask opens over the whole outline (its own expansion removes its paste)";

pub(crate) const REGION_PAD_SHAPE_RULE_NO_PASTE: &str = "a region linked to a pad became the pad's custom outline; its solder mask opens over the whole outline (the board's paste rule gives it no paste)";

const REGION_PAD_SHAPE_NO_MASK: &str = "a region linked to a pad became the pad's custom outline; its paste opens over the whole outline (its own expansion removes its solder mask opening)";

pub(crate) const REGION_PAD_SHAPE_TENTED: &str = "a region linked to a pad became the pad's custom outline; its paste opens over the whole outline (the pad is tented, so it opens no solder mask)";

const REGION_PAD_SHAPE_NEITHER: &str = "a region linked to a pad became the pad's custom outline; its own expansions remove its solder mask and paste openings";

pub(crate) const REGION_PAD_NO_MATCH: &str = "a region linked to a pad not imported: not exactly one surface pad of its component on its layer lies inside it";

const REGION_PAD_TAKEN: &str =
    "a region linked to a pad not imported: its pad already has a custom outline";

const REGION_PAD_FAULT: &str =
    "a region linked to a pad not imported: its outline cannot be a pad outline";

const REGION_FREE_PAD_NOT_SHAPED: &str = "a copper region in no component, linked to a pad, does not shape it; it is imported as board copper";

pub(crate) const FOOTPRINT_COPPER_ZONE: &str = "copper region inside a placed footprint imported as board copper that does not move with the footprint";

pub(crate) const FOOTPRINT_FILL_ZONE: &str = "copper fill inside a placed footprint imported as board copper that does not move with the footprint";

pub(crate) const BOARD_FILL_OUTLINE: &str = "a filled shape outside a footprint on a layer Signex draws as lines only (the board outline or its margin) is drawn as an outline";

const MULTILAYER_FILL: &str =
    "fill on the multi-layer not imported: which copper layers it means is not known";
const MULTILAYER_FILL_COPPER: &str = "fill(s) on the multi-layer imported as copper on every signal layer, none on the planes, with no solder mask or paste opening; not checked against the source's output (its plane films, its mask and paste films, substacks)";

/// The source document and where each of its pads landed: footprint slot
/// and place in that footprint's pads, by source pad index.
pub(crate) struct PlacedPads<'a> {
    pub(crate) doc: &'a PcbDoc,
    pub(crate) at: Vec<Option<(usize, usize)>>,
    /// Which of each pad's expansions came from the rule cache.
    pub(crate) cache: &'a CachedPads<'a>,
    /// What replaces each pad's openings (`board_drawn`, #45), by source
    /// pad index.
    pub(crate) drawn: Vec<DrawnFaces>,
}

impl PlacedPads<'_> {
    /// The footprint slot of source component `c`, when it is on the board.
    fn owner(&self, c: Option<u16>) -> Option<usize> {
        component_slot(self.doc, c)
    }
}

/// The footprint of component `c` on `doc`, when the board has it.
pub(crate) fn component_slot(doc: &PcbDoc, c: Option<u16>) -> Option<usize> {
    c.map(usize::from).filter(|&i| i < doc.components.len())
}

/// A solder mask or paste layer.
pub(crate) fn is_opening_layer(l: Layer) -> bool {
    matches!(
        l,
        Layer::TOP_PASTE | Layer::BOTTOM_PASTE | Layer::TOP_SOLDER | Layer::BOTTOM_SOLDER
    )
}

/// A pad's `what` layer (`"Paste"` or `"SolderMask"`) on its bottom face
/// when `bottom`, else its top.
pub(crate) fn face_layer(bottom: bool, what: &str) -> String {
    format!("{}{what}", if bottom { "Bottom" } else { "Top" })
}

/// The layers of a surface pad with copper on `copper`: its paste and mask
/// layers where it keeps those openings.
pub(crate) fn surface_layers(copper: String, bottom: bool, open: Openings) -> Vec<String> {
    let mut layers = vec![copper];
    if open.paste {
        layers.push(face_layer(bottom, "Paste"));
    }
    if open.mask {
        layers.push(face_layer(bottom, "SolderMask"));
    }
    layers
}

/// The copper size (mils) a pad's own expansion is judged against: the box
/// of its custom outline once a region gave it one, else its own size.
fn opening_size(src: &apcb::Pad, pad: &Pad) -> Pt {
    if pad.shape != PadShape::Custom {
        return if src.common.layer == Layer::BOTTOM {
            src.size_bottom
        } else {
            src.size_top
        };
    }
    let span = |axis: fn(&Point) -> f64| {
        let lo = pad
            .custom_outline
            .iter()
            .map(axis)
            .fold(f64::INFINITY, f64::min);
        let hi = pad
            .custom_outline
            .iter()
            .map(axis)
            .fold(f64::NEG_INFINITY, f64::max);
        (hi - lo) / MM_PER_MIL
    };
    Pt::new(span(|p| p.x), span(|p| p.y))
}

/// Report, for every surface pad on the board, each opening its own
/// expansion, or the value it saved from the board's rules
/// (`board_mask::with_rule_cache`), took away. A pad left with neither
/// lists its copper alone; fabrication then gives it both, each grown by
/// that value, so it opens nothing, as in the source; the IPC-356 netlist
/// reads the same openings (signex #4313), so it is covered there too.
pub(crate) fn report_pad_openings(placed: &PlacedPads<'_>, board: &PcbBoard, report: &mut Report) {
    for (i, (src, at)) in placed
        .doc
        .primitives
        .pads
        .iter()
        .zip(&placed.at)
        .enumerate()
    {
        let Some((slot, k)) = *at else { continue };
        if src.hole > 0.0 {
            continue;
        }
        let fp = &board.footprints[slot];
        let open = decide(src, opening_size(src, &fp.pads[k]), true);
        let saved = placed.cache.saved(i);
        // A face whose opening is drawn (#45) is said by `board_drawn`.
        let drawn = placed.drawn.get(i).copied().unwrap_or_default();
        let bottom = src.common.layer == Layer::BOTTOM;
        let (paste_drawn, mask_drawn) = (drawn.owns_paste(bottom), drawn.owns_mask(bottom));
        // Paste the board's no-paste rule took away is said as the rule's,
        // not as a value of the pad's own (#43).
        let ruled = placed.cache.no_paste(i) && !paste_drawn;
        let said = Openings {
            paste: open.paste || ruled || paste_drawn,
            mask: open.mask || mask_drawn,
        };
        let before = report.items().len();
        report_removed(src, said, true, None, saved, &BOARD_CODES, report);
        // The placed footprint the pad is on, so its lines merge per
        // footprint (#91): its reference, else its footprint name. A free
        // pad's holder is not named (its id is the importer's own); the
        // slot is dropped again once the lines are merged.
        let label = if !fp.reference.trim().is_empty() {
            Some(fp.reference.clone())
        } else if fp.footprint_id != crate::pcb::FREE_PAD_FOOTPRINT {
            Some(fp.footprint_id.clone())
        } else {
            None
        };
        if let Some(label) = &label {
            report.tag_since(before, "footprint", label.clone().into());
        }
        report.tag_since(before, "footprint_slot", slot.into());
        if ruled {
            report_no_paste_by_rule(src, report);
        }
        // Those lines are info: the pad lists no paste, so Signex opens none
        // either. Where it still would, that is said as a loss (#152).
        let no_paste = (!open.paste || ruled) && !paste_drawn;
        if no_paste && signex_opens(board, fp, &fp.pads[k], MaskKind::Paste, None) {
            let mut detail = serde_json::json!({ "pad": src.name, "why": PASTE_OPENED_WHY });
            if let Some(label) = &label {
                detail["footprint"] = label.clone().into();
            }
            report.warn_detail(
                "pcb.pad_paste_opened",
                format!("pad {} {PASTE_OPENED}", src.name),
                detail,
            );
        }
        // Tenting follows the openings the pad lists in the end (drawn
        // openings, #45, included).
        let lists = |what: &str| fp.pads[k].layers.contains(&face_layer(bottom, what));
        let (paste, mask) = (lists("Paste"), lists("SolderMask"));
        if mask && !paste && surface_tented(src) {
            let face = if bottom { "bottom" } else { "top" };
            report_tenting_lost(src, face, NO_PASTE_KEEPS_OPEN, report);
        }
    }
}

/// A filled polygon drawing of `fp` on `layer` over `world` (board frame).
pub(crate) fn filled_poly(fp: &Footprint, layer: String, world: &[Point]) -> FpGraphic {
    FpGraphic {
        graphic_type: "poly".into(),
        layer,
        points: world.iter().map(|p| fp_local(fp, *p)).collect(),
        fill: "solid".into(),
        ..fp_graphic_defaults()
    }
}

/// One fill that is neither a keepout nor on a plane; `world` is its
/// outline in the board frame. Copper is solid board copper; on another
/// layer it is a filled drawing of its footprint, or, outside one, a board
/// outline (the format has no filled board drawing), reported. A
/// footprint's copper goes to `pending`, decided once every pad has its
/// shape (#61, [`crate::board_regions::place_copper`]).
pub(crate) fn place_fill(
    f: &apcb::Fill,
    world: Vec<Point>,
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    names: &LayerNames,
    pending: &mut Vec<FootprintCopper>,
    report: &mut Report,
) {
    let layer = f.common.layer;
    let token = names.of(layer);
    let slot = placed.owner(f.common.component);
    // The multi-layer means every signal layer of the stack, never a plane
    // (#34): the same fill on each, each its own zone or drawing (reported
    // once per board, `report_multilayer_fills`). One with no area draws
    // nothing. With no signal layer to name (no stack), it is not imported.
    if layer == Layer::MULTI_LAYER && !has_area(f) {
        return;
    }
    let signal = match layer {
        Layer::MULTI_LAYER => names.signal_layers(),
        _ => Vec::new(),
    };
    if !signal.is_empty() {
        for &on in &signal {
            let mut one = f.clone();
            one.common.layer = on;
            place_fill(&one, world.clone(), placed, board, names, pending, report);
        }
        return;
    }
    if layer == Layer::MULTI_LAYER {
        let detail = serde_json::json!({ "in_footprint": slot.is_some() });
        return report.warn_detail("pcb.multilayer_fill_dropped", MULTILAYER_FILL, detail);
    }
    if layer.is_copper() {
        if let Some(slot) = slot {
            // The same rule as a footprint's copper region (#58).
            let copper = FootprintCopper {
                slot,
                layer,
                net: f.common.net,
                outline: fill_outline(f),
                world,
                token,
                code: "pcb.footprint_fill_zone",
                message: FOOTPRINT_FILL_ZONE,
            };
            return pending.push(copper);
        }
        board
            .zones
            .push(zone(placed.doc, f.common.net, token, world));
        return;
    }
    if let Some(slot) = slot {
        let fp = &mut board.footprints[slot];
        let g = filled_poly(fp, token, &world);
        fp.graphics.push(g);
        return;
    }
    board_outline(token, world, board, report);
}

/// Whether fill `f`'s rectangle has area.
fn has_area(f: &apcb::Fill) -> bool {
    (f.b.x - f.a.x).abs() > 0.0 && (f.b.y - f.a.y).abs() > 0.0
}

/// Report once for the board the multi-layer fills [`place_fill`] put on
/// every signal layer: those that are no keepout and have area, when the
/// board names a signal layer.
pub(crate) fn report_multilayer_fills(
    fills: &[apcb::Fill],
    placed: &PlacedPads<'_>,
    names: &LayerNames,
    report: &mut Report,
) {
    let layers = names.signal_layers().len();
    let carried: Vec<&apcb::Fill> = (fills.iter())
        .filter(|f| f.common.layer == Layer::MULTI_LAYER)
        .filter(|f| !is_keepout(&f.common) && has_area(f))
        .collect();
    if layers == 0 || carried.is_empty() {
        return;
    }
    let owned = (carried.iter())
        .filter(|f| placed.owner(f.common.component).is_some())
        .count();
    let detail = serde_json::json!({
        "fills": carried.len(),
        "in_footprint": owned,
        "layers": layers,
    });
    report.warn_detail("pcb.multilayer_fill_copper", MULTILAYER_FILL_COPPER, detail);
}

/// A filled shape outside a footprint on a layer that is not copper,
/// outline `world` (board frame, one whole ring): a filled board drawing
/// (signex #4324, #113), on a mask or paste layer an opening, on silk a
/// block. Where Signex draws only lines (the board outline, its margin:
/// `takes_fill`) it stays an outline, reported.
pub(crate) fn board_outline(
    token: String,
    world: Vec<Point>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let filled = signex_types::pcb_graphic::takes_fill("poly", &token);
    if !filled {
        report.warn_detail(
            "pcb.board_fill_outline",
            BOARD_FILL_OUTLINE,
            serde_json::json!({ "layer": token }),
        );
    }
    board.graphics.push(BoardGraphic {
        uuid: Uuid::new_v4(),
        text: String::new(),
        font_size: 0.0,
        graphic_type: "poly".into(),
        layer: token,
        width: 0.0,
        start: None,
        end: None,
        center: None,
        radius: 0.0,
        points: world,
        locked: false,
        end_cap: Default::default(),
        filled,
    });
}

/// Why a footprint region's kind or outline is not confirmed, as the
/// library asks of a footprint region (`footprint_areas::confirmed`);
/// `None` when it is.
fn unconfirmed(r: &apcb::Region) -> Option<&'static str> {
    if r.stated_kind() != Some(0) {
        Some("it does not state kind 0 (copper or an opening)")
    } else if r.is_board_cutout() {
        Some("it is a board cutout")
    } else if r.outline_lossy {
        Some(
            "its outline was not read whole (a corner that is no number, holes, or holes that did not read)",
        )
    } else {
        None
    }
}

/// Whether region `r`'s `PADINDEX` names a record no pad of `doc` has
/// (#45); 0 is no link, not a missing pad.
fn names_no_pad(r: &apcb::Region, doc: &PcbDoc) -> bool {
    matches!(r.pad_record(), Ok(Some(_))) && record_pad(r, &doc.primitives.pads).is_none()
}

/// Where the board's region loop (`pcb::convert`) sends a region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegionRoute {
    /// Poured copper: its polygon's, imported with it.
    Pour,
    /// Fewer than 3 corners: not imported.
    TooFewPoints,
    /// A keepout: a rule area, also inside a footprint.
    Keepout,
    /// A footprint's region: [`place_region`] ([`footprint_route`]).
    Footprint,
    /// A confirmed copper region on the top or bottom layer in no
    /// component, linked to a pad (`PADINDEX`): it shapes that pad where it
    /// can ([`shape_free_pad`], #48), else it is a free region.
    FreePadShape,
    /// A free region of the board.
    Free,
}

/// Where the board's region loop sends region `r` of `doc`. A component
/// index past the board's list is no owner.
pub(crate) fn region_route(r: &apcb::Region, doc: &PcbDoc) -> RegionRoute {
    let keepout = is_keepout(&r.common);
    if !keepout && pour_link(doc, &r.common) == PourLink::Piece {
        RegionRoute::Pour
    } else if r.outline.len() < 3 {
        RegionRoute::TooFewPoints
    } else if keepout {
        RegionRoute::Keepout
    } else if component_slot(doc, r.common.component).is_some() {
        RegionRoute::Footprint
    } else if matches!(r.common.layer, Layer::TOP | Layer::BOTTOM)
        && unconfirmed(r).is_none()
        && r.pad_record() != Ok(None)
    {
        RegionRoute::FreePadShape
    } else {
        RegionRoute::Free
    }
}

/// What [`place_region`] does with a footprint's region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FootprintRoute {
    /// Not carried, for the reason given.
    Dropped(&'static str),
    /// The custom outline of a surface pad of footprint `slot`.
    PadShape(usize),
    /// A paste or solder mask drawing of footprint `slot`.
    Opening(usize),
    /// A paste or solder mask region naming a pad the board does not have:
    /// the source draws it nowhere (#45).
    NoPad,
    /// A filled drawing of footprint `slot` on a layer that is neither
    /// copper nor an opening layer (#58).
    Drawing(usize),
    /// Copper of footprint `slot` not linked to a pad: its copper drawing,
    /// or board copper where Signex would give the drawing another net.
    CopperDrawing(usize),
    /// A board cutout: one of footprint `slot`'s own cutouts.
    Cutout(usize),
    /// A polygon cutout: board pour cutouts.
    PourCutout,
    /// A kind the source's outputs never draw.
    NotDrawn(&'static str),
}

/// What [`place_region`] does with footprint region `r` of `doc`.
pub(crate) fn footprint_route(r: &apcb::Region, doc: &PcbDoc) -> FootprintRoute {
    let layer = r.common.layer;
    let Some(slot) = component_slot(doc, r.common.component) else {
        return FootprintRoute::Dropped("its component is not on the board");
    };
    // The kind decides the route; an outline not read whole is not taken.
    let kind = RegionKind::of(r);
    match kind {
        RegionKind::Unknown => {
            return FootprintRoute::Dropped("it does not state kind 0 (copper or an opening)");
        }
        RegionKind::FlaggedOther => return FootprintRoute::Dropped(FLAGGED_OTHER),
        RegionKind::Cavity => return FootprintRoute::Dropped(CAVITY),
        RegionKind::NamedOutline => return FootprintRoute::NotDrawn("named outline"),
        _ if r.outline_lossy => return FootprintRoute::Dropped(OUTLINE_NOT_WHOLE),
        RegionKind::BoardCutout => return FootprintRoute::Cutout(slot),
        RegionKind::PolygonCutout => return FootprintRoute::PourCutout,
        RegionKind::Plain => {}
    }
    let linked = match r.pad_record() {
        Ok(link) => link.is_some(),
        Err(_) => return FootprintRoute::Dropped("its pad link is not a record number"),
    };
    if linked && (layer == Layer::TOP || layer == Layer::BOTTOM) {
        FootprintRoute::PadShape(slot)
    } else if layer.is_plane() || layer == Layer::MULTI_LAYER {
        FootprintRoute::Dropped("a region on this layer is not carried")
    } else if layer.is_copper() {
        FootprintRoute::CopperDrawing(slot)
    } else if !is_opening_layer(layer) {
        FootprintRoute::Drawing(slot)
    } else if names_no_pad(r, doc) {
        FootprintRoute::NoPad
    } else {
        FootprintRoute::Opening(slot)
    }
}

/// Whether the board draws region `r` as a paste or solder mask drawing
/// of its footprint: the routes the region loop and [`place_region`]
/// take. Only such a region can be a pad's drawn opening (`board_drawn`).
pub(crate) fn draws_opening(r: &apcb::Region, doc: &PcbDoc) -> bool {
    region_route(r, doc) == RegionRoute::Footprint
        && matches!(footprint_route(r, doc), FootprintRoute::Opening(_))
}

/// Place region `r` (outline `world`, board frame) where its `route` links
/// it: a footprint's region ([`place_region`]), or a free copper region
/// that shapes the pad it names ([`shape_free_pad`], #48). `Some` when it
/// is placed, with the footprint copper still to decide (#61); a free
/// region that does not shape its pad is the caller's, as
/// board copper.
pub(crate) fn place_linked(
    route: RegionRoute,
    r: &apcb::Region,
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    names: &LayerNames,
    report: &mut Report,
) -> Option<Vec<FootprintCopper>> {
    match route {
        RegionRoute::Footprint => {
            let mut pending = Vec::new();
            place_region(r, world, placed, board, names, &mut pending, report);
            Some(pending)
        }
        RegionRoute::FreePadShape => {
            shape_free_pad(r, world, placed, board, names, report).then(Vec::new)
        }
        _ => None,
    }
}

/// One region of 3 or more corners, not a keepout, in a placed footprint;
/// `world` is its outline in the board frame. Whatever is not carried is
/// reported, with the reason. Copper not linked to a pad goes to
/// `pending` (#61, [`crate::board_regions::place_copper`]).
pub(crate) fn place_region(
    r: &apcb::Region,
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    names: &LayerNames,
    pending: &mut Vec<FootprintCopper>,
    report: &mut Report,
) {
    let layer = r.common.layer;
    let token = names.of(layer);
    // The route is shared with `board_drawn` (`draws_opening`).
    let route = footprint_route(r, placed.doc);
    let slot = match route {
        FootprintRoute::Dropped(why) => return dropped(token, why, report),
        FootprintRoute::PadShape(slot) => {
            return shape_pad(r, slot, world, placed, board, token, report);
        }
        FootprintRoute::NoPad => {
            report.warn_detail(
                "pcb.opening_region_no_pad",
                "a paste or solder mask region names a pad the board does not have; the source draws it nowhere, so it is not imported",
                serde_json::json!({ "layer": token, "padindex": r.params.str("PADINDEX") }),
            );
            return;
        }
        FootprintRoute::Opening(slot) | FootprintRoute::Drawing(slot) => {
            let fp = &mut board.footprints[slot];
            let g = filled_poly(fp, token, world);
            fp.graphics.push(g);
            return;
        }
        FootprintRoute::NotDrawn(kind) => return not_drawn(kind, token, report),
        FootprintRoute::PourCutout => {
            let doc = placed.doc;
            if let Err(why) = place_pour_cutouts(r, world, true, doc, board, names, report) {
                dropped(token, why, report);
            }
            return;
        }
        FootprintRoute::Cutout(slot) | FootprintRoute::CopperDrawing(slot) => slot,
    };
    let ring = points(open_ring(world.iter().map(|p| [p.x, p.y]).collect()));
    if route == FootprintRoute::Cutout(slot) {
        if let Err(why) = place_cutout(slot, &ring, board, token.clone(), report) {
            dropped(token, why, report);
        }
        return;
    }
    let piece = |outline: Vec<Pt>, world: Vec<Point>, token: String| FootprintCopper {
        slot,
        layer,
        net: r.common.net,
        outline,
        world,
        token,
        code: "pcb.footprint_region_zone",
        message: FOOTPRINT_COPPER_ZONE,
    };
    if outline_fault(&ring).is_none() {
        return pending.push(piece(r.outline.clone(), ring, token));
    }
    // Self-crossing or folded back (#63): its simple loops, each decided
    // on its own.
    let (loops, corners) = match simple_loops(&r.outline, world) {
        Ok(found) => found,
        Err(why) => return dropped(token, why, report),
    };
    report.warn_detail(
        "pcb.footprint_region_split",
        REGION_SPLIT,
        serde_json::json!({ "layer": token, "pieces": loops.len(), "corners_dropped": corners }),
    );
    for l in loops {
        let (outline, world) = l.into_iter().unzip();
        pending.push(piece(outline, world, token.clone()));
    }
}

const REGION_SPLIT: &str = "footprint copper region whose outline crosses itself or folds back imported as simple polygons: the same copper";

fn dropped(layer: String, reason: &str, report: &mut Report) {
    report.warn_detail(
        "pcb.footprint_region_dropped",
        FOOTPRINT_REGION_DROPPED,
        serde_json::json!({ "layer": layer, "reason": reason }),
    );
}

/// The board pad whose record (its place in the pad stream, from 1) region
/// `r`'s `PADINDEX` names: copper regions (#48) and paste or solder mask
/// regions (#45) alike.
pub(crate) fn record_pad(r: &apcb::Region, pads: &[apcb::Pad]) -> Option<usize> {
    let Ok(Some(n)) = r.pad_record() else {
        return None;
    };
    pads.iter().position(|p| p.record == n)
}

/// A pad-linked copper region: the custom outline of the surface pad of
/// its component on its layer that it covers. The pad its `PADINDEX`
/// names by record is taken when it is such a pad (#48); otherwise the pad
/// is found by place, and a region over several pads is reported. The
/// pad's openings are decided again against its new outline.
fn shape_pad(
    r: &apcb::Region,
    slot: usize,
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    copper: String,
    report: &mut Report,
) {
    let pads = &placed.doc.primitives.pads;
    let shaped = |i: &usize| {
        pads[*i].common.component == r.common.component
            && shapes_pad(&r.outline, &pads[*i], r.common.layer)
    };
    let found: Vec<usize> = match record_pad(r, pads).filter(shaped) {
        Some(i) => vec![i],
        None => (0..pads.len()).filter(shaped).collect(),
    };
    let at = match found.as_slice() {
        [i] => placed.at[*i]
            .filter(|(s, _)| *s == slot)
            .map(|(s, k)| (*i, s, k)),
        _ => None,
    };
    let Some((i, slot, k)) = at else {
        report.warn_detail(
            "pcb.region_pad_not_shaped",
            REGION_PAD_NO_MATCH,
            serde_json::json!({ "pads": found.len() }),
        );
        return;
    };
    if let Err((why, detail)) = give_outline(i, (slot, k), world, placed, board, copper, report) {
        report.warn_detail("pcb.region_pad_not_shaped", why.message(), detail);
    }
}

/// A copper region with no component whose `PADINDEX` names a pad (#48):
/// the custom outline of that pad, as [`shape_pad`] gives it, when the pad
/// is a surface pad on the region's layer that the region covers. Whether
/// it shaped the pad; otherwise it is reported, and the caller keeps the
/// region as board copper.
pub(crate) fn shape_free_pad(
    r: &apcb::Region,
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    names: &LayerNames,
    report: &mut Report,
) -> bool {
    let layer = r.common.layer;
    let pads = &placed.doc.primitives.pads;
    let none = serde_json::json!({});
    if r.pad_record().is_err() {
        return free_not_shaped(r, "its pad link is not a record number", none, report);
    }
    let Some(i) = record_pad(r, pads) else {
        return free_not_shaped(r, "no pad has that record", none, report);
    };
    if pads[i].hole > 0.0 {
        return free_not_shaped(r, "the pad is drilled, not a surface pad", none, report);
    }
    if pads[i].common.layer != layer {
        return free_not_shaped(r, "the pad is not on this layer", none, report);
    }
    if !shapes_pad(&r.outline, &pads[i], layer) {
        return free_not_shaped(r, "the region does not cover the pad", none, report);
    }
    // Every pad is placed: in its component, or in a free pad's holder.
    let Some(at) = placed.at[i] else {
        return free_not_shaped(r, "the pad is not placed", none, report);
    };
    match give_outline(i, at, world, placed, board, names.of(layer), report) {
        Ok(()) => true,
        Err((why, detail)) => free_not_shaped(r, why.reason(), detail, report),
    }
}

/// Report free region `r` that did not shape its pad, for `reason`, with
/// `detail` added (the pad's, where one was found); it stays board copper.
fn free_not_shaped(
    r: &apcb::Region,
    reason: &str,
    detail: serde_json::Value,
    report: &mut Report,
) -> bool {
    let mut out = serde_json::json!({ "reason": reason, "padindex": r.params.str("PADINDEX") });
    if let (Some(out), Some(detail)) = (out.as_object_mut(), detail.as_object()) {
        out.extend(detail.clone());
    }
    let code = "pcb.free_region_pad_not_shaped";
    report.warn_detail(code, REGION_FREE_PAD_NOT_SHAPED, out);
    false
}

/// Give board pad `k` of footprint `slot`, made from source pad `i`, the
/// region outline `world` (board frame) as its custom outline, and decide
/// its openings again; reported either way. Whether it took the outline.
fn give_outline(
    i: usize,
    (slot, k): (usize, usize),
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    copper: String,
    report: &mut Report,
) -> Result<(), (NotShaped, serde_json::Value)> {
    let src = &placed.doc.primitives.pads[i];
    let fp = &board.footprints[slot];
    let boundary = open_ring(
        world
            .iter()
            .map(|p| {
                let l = fp_local(fp, *p);
                [l.x, l.y]
            })
            .collect(),
    );
    let reference = fp.reference.clone();
    let pad = &mut board.footprints[slot].pads[k];
    let detail = serde_json::json!({ "pad": pad.number, "footprint": reference });
    // An octagon's outline is the conversion's own; a region replaces it.
    if pad.shape == PadShape::Custom && !is_board_octagon(pad) {
        return Err((NotShaped::Taken, detail));
    }
    if let Err(fault) = set_outline(pad, &boundary) {
        let detail =
            serde_json::json!({ "pad": pad.number, "footprint": reference, "fault": fault });
        return Err((NotShaped::Fault, detail));
    }
    let own = decide(src, opening_size(src, pad), true);
    let open = surface_openings(src, own);
    pad.layers = surface_layers(copper, src.common.layer == Layer::BOTTOM, open);
    let what = match (open.mask, open.paste) {
        (true, true) => REGION_PAD_SHAPE,
        (true, false) if placed.cache.no_paste(i) => REGION_PAD_SHAPE_RULE_NO_PASTE,
        (true, false) => REGION_PAD_SHAPE_NO_PASTE,
        (false, true) if own.mask => REGION_PAD_SHAPE_TENTED,
        (false, true) => REGION_PAD_SHAPE_NO_MASK,
        (false, false) => REGION_PAD_SHAPE_NEITHER,
    };
    report.warn_detail("pcb.region_pad_shape", what, detail);
    Ok(())
}

/// Why a region named a pad but did not become its outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotShaped {
    /// The pad already has a custom outline: a pad is never shaped twice.
    Taken,
    /// The outline cannot be a pad outline (detail `fault`).
    Fault,
}

impl NotShaped {
    fn message(self) -> &'static str {
        match self {
            NotShaped::Taken => REGION_PAD_TAKEN,
            NotShaped::Fault => REGION_PAD_FAULT,
        }
    }

    fn reason(self) -> &'static str {
        match self {
            NotShaped::Taken => "the pad already has a custom outline",
            NotShaped::Fault => "the outline cannot be a pad outline",
        }
    }
}

/// Give board `pad` the custom outline `boundary` (footprint frame, mm),
/// in the pad's own frame; `pad` unchanged, and the fault, when the
/// outline cannot make a pad.
fn set_outline(pad: &mut Pad, boundary: &[[f64; 2]]) -> Result<(), String> {
    let at = [pad.position.x, pad.position.y];
    let (local, size) = pad_frame_outline(boundary, at, pad.rotation)?;
    pad.custom_outline = points(local);
    pad.size = Point::new(size[0], size[1]);
    pad.shape = PadShape::Custom;
    pad.roundrect_ratio = 0.0;
    Ok(())
}

fn points(xy: Vec<[f64; 2]>) -> Vec<Point> {
    xy.into_iter().map(|[x, y]| Point::new(x, y)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::convert;
    use crate::pcb::tests::{
        assert_on_region, l_around, linked_region, one_pad_board, placeholder_pad,
    };

    /// The one pad's board, the pad a 1 mil placeholder of record 7, with a
    /// copper region on `layer` in no component, linked by `padindex`,
    /// drawn around `centre` (mils).
    fn free_region(layer: Layer, padindex: &str, centre: Pt) -> PcbDoc {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        placeholder_pad(&mut doc);
        doc.primitives.pads[0].record = 7;
        let mut r = linked_region(layer, l_around(centre));
        r.common.component = None;
        r.params = altium_format::Params::parse(format!("|KIND=0|PADINDEX={padindex}|").as_bytes());
        doc.primitives.regions.push(r);
        doc
    }

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    /// The `reason` details of `pcb.free_region_pad_not_shaped`.
    fn reasons(report: &Report) -> Vec<&str> {
        (report.items().iter())
            .filter(|i| i.code == "pcb.free_region_pad_not_shaped")
            .map(|i| i.detail["reason"].as_str().unwrap_or_default())
            .collect()
    }

    fn pad(board: &PcbBoard) -> &Pad {
        &board.footprints[0].pads[0]
    }

    /// A free region whose record names a pad it covers is that pad's
    /// outline, not copper; its openings are decided on the outline: the
    /// pad's own -2 mil closes the 1 mil placeholder but not the outline.
    #[test]
    fn a_free_region_linked_to_a_pad_shapes_it() {
        let at = Pt::new(1100.0, 2050.0);
        let mut doc = free_region(Layer::TOP, "7", at);
        let p = &mut doc.primitives.pads[0];
        (p.mask_mode, p.mask_expansion) = (Some(2), Some(-2.0));
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).shape, PadShape::Custom);
        assert_eq!(pad(&board).custom_outline.len(), 6);
        assert!(pad(&board).layers.contains(&"TopSolderMask".to_string()));
        assert!(board.zones.is_empty());
        let said = |i: &crate::report::Item| i.code == "pcb.region_pad_shape";
        assert!(report.items().iter().any(said));
        assert!(reasons(&report).is_empty());
    }

    /// A free region that cannot shape its pad stays board copper, said
    /// with why: no pad of that record, a drilled pad, a pad on the other
    /// layer, a pad it does not cover, a link that is not a number.
    #[test]
    fn a_free_region_that_cannot_shape_its_pad_stays_copper() {
        let at = Pt::new(1100.0, 2050.0);
        let far = Pt::new(3000.0, 3000.0);
        let (top, bottom) = (Layer::TOP, Layer::BOTTOM);
        for (layer, padindex, centre, drilled, why) in [
            (top, "9", at, false, "no pad has that record"),
            (top, "7", at, true, "the pad is drilled, not a surface pad"),
            (bottom, "7", at, false, "the pad is not on this layer"),
            (top, "7", far, false, "the region does not cover the pad"),
            (top, "x", at, false, "its pad link is not a record number"),
        ] {
            let mut doc = free_region(layer, padindex, centre);
            if drilled {
                let p = &mut doc.primitives.pads[0];
                (p.common.layer, p.hole, p.plated) = (Layer::MULTI_LAYER, 10.0, true);
            }
            let (board, report) = converted(&doc);
            assert_ne!(pad(&board).shape, PadShape::Custom, "{why}");
            assert_eq!(board.zones.len(), 1, "{why}");
            assert_eq!(reasons(&report), [why]);
        }
    }

    /// Two free regions name one pad: the first shapes it, the second stays
    /// copper, said with why; a pad is never shaped twice.
    #[test]
    fn a_second_free_region_naming_a_shaped_pad_stays_copper() {
        let at = Pt::new(1100.0, 2050.0);
        let mut doc = free_region(Layer::TOP, "7", at);
        let again = doc.primitives.regions[0].clone();
        doc.primitives.regions.push(again);
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).shape, PadShape::Custom);
        assert_eq!(board.zones.len(), 1);
        assert_eq!(reasons(&report), ["the pad already has a custom outline"]);
        let detail = (report.items().iter())
            .find(|i| i.code == "pcb.free_region_pad_not_shaped")
            .map(|i| i.detail.clone())
            .unwrap_or_default();
        assert_eq!(detail["pad"], "1");
    }

    /// On either side and at every quarter turn of its component, a free
    /// region shapes the pad its record names: a valid custom outline whose
    /// corners land on the region's, and no copper left.
    #[test]
    fn a_free_region_shapes_its_pad_on_both_sides_at_every_turn() {
        for layer in [Layer::TOP, Layer::BOTTOM] {
            for rotation in [0.0, 90.0, 180.0, 270.0] {
                let mut doc = one_pad_board(layer, rotation);
                placeholder_pad(&mut doc);
                doc.primitives.pads[0].record = 7;
                let outline = l_around(doc.primitives.pads[0].position);
                let mut r = linked_region(layer, outline.clone());
                r.common.component = None;
                r.params = altium_format::Params::parse(b"|KIND=0|PADINDEX=7|");
                doc.primitives.regions.push(r);
                let (board, report) = converted(&doc);
                let p = pad(&board);
                let what = format!("{layer:?} at {rotation}");
                assert_eq!(p.shape, PadShape::Custom, "{what}");
                assert!(signex_types::pcb_pad_shape::pad_shape_fault(p).is_none());
                assert_on_region(&doc, &board.footprints[0], p, &outline, &what);
                assert!(board.zones.is_empty(), "{layer:?} at {rotation}");
                assert!(reasons(&report).is_empty());
            }
        }
    }

    /// Two pads of its component lie in the region. The pad its record
    /// names is taken; a record that names no pad leaves the place search,
    /// which finds two and gives neither.
    #[test]
    fn a_component_region_takes_the_pad_its_record_names() {
        let two = |padindex: &str| {
            let mut doc = one_pad_board(Layer::TOP, 0.0);
            placeholder_pad(&mut doc);
            doc.primitives.pads[0].record = 1;
            let mut second = doc.primitives.pads[0].clone();
            (second.name, second.record) = ("2".into(), 2);
            second.position = Pt::new(1100.0, 2060.0);
            doc.primitives.pads.push(second);
            let mut r = linked_region(Layer::TOP, l_around(doc.primitives.pads[0].position));
            r.params =
                altium_format::Params::parse(format!("|KIND=0|PADINDEX={padindex}|").as_bytes());
            doc.primitives.regions.push(r);
            converted(&doc)
        };
        let (board, report) = two("2");
        let shapes: Vec<bool> = (board.footprints[0].pads.iter())
            .map(|p| p.shape == PadShape::Custom)
            .collect();
        assert_eq!(shapes, [false, true]);
        assert!(!report.entries().any(|(m, _)| m == REGION_PAD_NO_MATCH));
        let (board, report) = two("5");
        let pads = &board.footprints[0].pads;
        assert!(pads.iter().all(|p| p.shape != PadShape::Custom));
        let once = |(m, n): (&str, usize)| m == REGION_PAD_NO_MATCH && n == 1;
        assert!(report.entries().any(once));
    }
}
