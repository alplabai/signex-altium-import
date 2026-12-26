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
    (z.remove_dead_islands, z.min_island_area) = islands(poly);
    z
}

/// mm² per internal unit squared (1/10000 mil = 2.54 nm, so 6.4516 nm²).
const AREA_UNIT_MM2: f64 = 6.4516e-12;

/// The source's island area limit when it sets none: 2500 mil².
const DEFAULT_AREA_THRESHOLD: f64 = 250_000_000_000.0;

/// A pour's island removal (#3): whether it drops islands touching no
/// copper of its net (`REMOVEDEAD`, on unless set off; never for a pour
/// with no net, which would drop every island), and the area, mm², under
/// which it drops an island (`AREATHRESHOLD` in internal units squared,
/// when `REMOVEISLANDSBYAREA` is on, as it is unless set off; 0 when off
/// or the threshold is not above 0).
fn islands(poly: &apcb::Polygon) -> (bool, f64) {
    let p = &poly.params;
    let on = |key: &str| p.get(key).is_none() || p.bool(key);
    let dead = on("REMOVEDEAD") && poly.net.is_some();
    let threshold = p.f64_or("AREATHRESHOLD", DEFAULT_AREA_THRESHOLD);
    let area = if on("REMOVEISLANDSBYAREA") && threshold > 0.0 {
        threshold * AREA_UNIT_MM2
    } else {
        0.0
    };
    (dead, area)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pour_with(params: &str, net: Option<u16>) -> apcb::Polygon {
        apcb::Polygon {
            net,
            params: altium_format::Params::parse(params.as_bytes()),
            ..Default::default()
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    /// #3: with nothing set a pour drops dead islands and islands under
    /// 2500 mil² (1.6129 mm²), as the source does.
    #[test]
    fn a_pour_removes_islands_by_default() {
        let (dead, area) = islands(&pour_with("|KIND=0|", Some(0)));
        assert!(dead);
        assert!(near(area, 1.6129), "{area}");
    }

    /// #3: each setting turns its removal off, the threshold is read in
    /// internal units squared (exponent form too), and a threshold at or
    /// below 0 removes nothing.
    #[test]
    fn island_settings_are_read() {
        let (dead, _) = islands(&pour_with("|REMOVEDEAD=FALSE|", Some(0)));
        assert!(!dead);
        let (_, area) = islands(&pour_with("|REMOVEISLANDSBYAREA=FALSE|", Some(0)));
        assert_eq!(area, 0.0);
        let (_, area) = islands(&pour_with("|AREATHRESHOLD=1.0E10|", Some(0)));
        assert!(near(area, 0.064516), "{area}");
        let (_, area) = islands(&pour_with("|AREATHRESHOLD=0.000000|", Some(0)));
        assert_eq!(area, 0.0);
    }

    /// A pour with no net has no copper of its net to keep islands by: no
    /// dead-island removal.
    #[test]
    fn a_pour_with_no_net_keeps_its_islands_connected_or_not() {
        let (dead, area) = islands(&pour_with("|REMOVEDEAD=TRUE|", None));
        assert!(!dead);
        assert!(near(area, 1.6129));
    }
}
