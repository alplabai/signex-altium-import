//! Regions and fills inside a board's placed footprints: a region linked to
//! a pad is that pad's custom shape, a mask or paste region or a fill is a
//! filled footprint drawing, and plain copper is board copper. The rules
//! are in `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use signex_types::pcb::{Footprint, FpGraphic, Pad, PadShape, PcbBoard, Point};
use signex_types::pcb_pad_shape::outline_fault;

use crate::area_geom::shapes_pad;
use crate::footprint_areas::{open_ring, pad_frame_outline};
use crate::pcb::{LayerNames, fp_graphic_defaults, fp_local, zone};
use crate::report::Report;

pub(crate) const FOOTPRINT_REGION_DROPPED: &str = "region inside a placed footprint not imported";

pub(crate) const REGION_PAD_SHAPE: &str = "a region linked to a pad became the pad's custom outline; its solder mask and paste open over the whole outline";

pub(crate) const REGION_PAD_NO_MATCH: &str = "a region linked to a pad not imported: not exactly one surface pad of its component on its layer lies inside it";

const REGION_PAD_TAKEN: &str =
    "a region linked to a pad not imported: its pad already has a custom outline";

const REGION_PAD_FAULT: &str =
    "a region linked to a pad not imported: its outline cannot be a pad outline";

pub(crate) const FOOTPRINT_COPPER_ZONE: &str = "copper region inside a placed footprint imported as board copper that does not move with the footprint";

/// The source document and where each of its pads landed: footprint slot
/// and place in that footprint's pads, by source pad index.
pub(crate) struct PlacedPads<'a> {
    pub(crate) doc: &'a PcbDoc,
    pub(crate) at: Vec<Option<(usize, usize)>>,
}

/// A solder mask or paste layer.
pub(crate) fn is_opening_layer(l: Layer) -> bool {
    matches!(
        l,
        Layer::TOP_PASTE | Layer::BOTTOM_PASTE | Layer::TOP_SOLDER | Layer::BOTTOM_SOLDER
    )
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

/// One region of 3 or more corners, not a keepout, in a placed footprint;
/// `world` is its outline in the board frame. Whatever is not carried is
/// reported.
pub(crate) fn place_region(
    r: &apcb::Region,
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    names: &LayerNames,
    report: &mut Report,
) {
    let layer = r.common.layer;
    let token = names.of(layer);
    let solid = r.kind == 0 && !r.is_board_cutout();
    let slot = r
        .common
        .component
        .map(usize::from)
        .filter(|&i| solid && i < placed.doc.components.len());
    let Some(slot) = slot else {
        return dropped(token, report);
    };
    let linked = !matches!(r.pad_record(), Ok(None));
    if linked && (layer == Layer::TOP || layer == Layer::BOTTOM) {
        return shape_pad(r, slot, world, placed, board, report);
    }
    if is_opening_layer(layer) {
        let fp = &mut board.footprints[slot];
        let g = filled_poly(fp, token, world);
        fp.graphics.push(g);
        return;
    }
    if layer.is_copper() && layer.plane().is_none() && !r.outline_lossy {
        let ring = points(open_ring(world.iter().map(|p| [p.x, p.y]).collect()));
        if outline_fault(&ring).is_none() {
            report.warn_detail(
                "pcb.footprint_region_zone",
                FOOTPRINT_COPPER_ZONE,
                serde_json::json!({ "layer": token }),
            );
            board
                .zones
                .push(zone(placed.doc, r.common.net, token, ring));
            return;
        }
    }
    dropped(token, report);
}

fn dropped(layer: String, report: &mut Report) {
    report.warn_detail(
        "pcb.footprint_region_dropped",
        FOOTPRINT_REGION_DROPPED,
        serde_json::json!({ "layer": layer }),
    );
}

/// A pad-linked copper region: the custom outline of the one surface pad
/// of its component on its layer that it covers. A board's `PADINDEX` only
/// says the region has a pad: no board read so far proves what its number
/// counts (a library's counts its footprint's own records), so the pad is
/// found by place, and a region over several pads is reported.
fn shape_pad(
    r: &apcb::Region,
    slot: usize,
    world: &[Point],
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let pads = &placed.doc.primitives.pads;
    let found: Vec<usize> = (0..pads.len())
        .filter(|&i| pads[i].common.component == r.common.component)
        .filter(|&i| shapes_pad(&r.outline, &pads[i], r.common.layer))
        .collect();
    let at = match found.as_slice() {
        [i] => placed.at[*i].filter(|(s, _)| *s == slot),
        _ => None,
    };
    let Some((slot, k)) = at else {
        report.warn_detail(
            "pcb.region_pad_not_shaped",
            REGION_PAD_NO_MATCH,
            serde_json::json!({ "pads": found.len() }),
        );
        return;
    };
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
    if pad.shape == PadShape::Custom {
        report.warn_detail("pcb.region_pad_not_shaped", REGION_PAD_TAKEN, detail);
        return;
    }
    match set_outline(pad, &boundary) {
        Ok(()) => report.warn_detail("pcb.region_pad_shape", REGION_PAD_SHAPE, detail),
        Err(fault) => {
            let detail =
                serde_json::json!({ "pad": pad.number, "footprint": reference, "fault": fault });
            report.warn_detail("pcb.region_pad_not_shaped", REGION_PAD_FAULT, detail);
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
