//! Pours and solid copper zones.

use altium_format::pcb::{self as apcb, PcbDoc};
use signex_types::pcb::{Point, Zone};
use uuid::Uuid;

use super::pad_net;

/// The `fill_type` of a polygon pour, whose copper Signex computes.
pub(super) const POUR_FILL: &str = "pour";

/// A polygon pour as a Signex pour: its net, its pour order as the
/// priority, and the board's clearance rule (a 0 clearance defers to it);
/// Signex refills it rather than taking the poured copper as drawn.
///
/// Altium pours the lowest `POURINDEX` first, and later pours give way to
/// it; Signex fills the highest priority first. So the priority counts
/// down from the board's last pour index: `last_pour - POURINDEX`.
pub(super) fn pour(
    doc: &PcbDoc,
    poly: &apcb::Polygon,
    last_pour: i64,
    layer: String,
    outline: Vec<Point>,
) -> Zone {
    let mut z = zone(doc, poly.net, layer, outline);
    z.fill_type = POUR_FILL.into();
    let index = poly.params.i64("POURINDEX").unwrap_or(0).max(0);
    z.priority = u32::try_from((last_pour - index).max(0)).unwrap_or(u32::MAX);
    z.clearance = 0.0;
    z
}

/// Solid copper exactly `outline` (a fill or a copper region).
pub(crate) fn zone(doc: &PcbDoc, net: Option<u16>, layer: String, outline: Vec<Point>) -> Zone {
    let (net, net_name) = pad_net(doc, net)
        .map(|n| (n.number, n.name))
        .unwrap_or_default();
    Zone {
        min_island_area: 0.0,
        remove_dead_islands: false,
        shelved: false,
        unfilled: false,
        uuid: Uuid::new_v4(),
        net,
        net_name,
        layer,
        outline,
        holes: Vec::new(),
        priority: 0,
        fill_type: "solid".into(),
        thermal_relief: true,
        thermal_gap: signex_types::pcb::PCB_THERMAL_GAP_MM,
        thermal_width: signex_types::pcb::PCB_THERMAL_BRIDGE_MM,
        clearance: signex_types::pcb::PCB_DEFAULT_CLEARANCE_MM,
        min_thickness: signex_types::pcb::PCB_ZONE_MIN_THICKNESS_MM,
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
