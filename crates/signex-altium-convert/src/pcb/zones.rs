//! Pours and solid copper zones.

use altium_format::params::parse_length_mils;
use altium_format::pcb::{self as apcb, PcbDoc};
use signex_types::pcb::{Point, Zone};
use uuid::Uuid;

use super::pad_net;
use crate::report::Report;
use crate::units::MM_PER_MIL;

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
    report: &mut Report,
) -> Zone {
    let mut z = zone(doc, poly.net, layer, outline);
    z.fill_type = POUR_FILL.into();
    report_unread_threshold(poly, report);
    let index = poly.params.i64("POURINDEX").unwrap_or(0).max(0);
    z.priority = u32::try_from((last_pour - index).max(0)).unwrap_or(u32::MAX);
    z.clearance = 0.0;
    (z.remove_dead_islands, z.min_island_area) = islands(poly);
    z.neck_width = neck_width(poly, report);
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
/// or the threshold is not above 0). Both measure an island inside its
/// outer contour, holes not subtracted (Signex #4322), so the limit is
/// carried as is (#110).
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

/// The source's neck width limit when it sets none: 5 mil.
const DEFAULT_NECK_MILS: f64 = 5.0;

/// A pour's neck width, mm (#110): the copper narrower than this that the
/// source cuts before it removes islands, as Signex's `neck_width` does
/// (#4371). `NECKWIDTHTHRESHOLD` is a length text such as `5mil`, used when
/// `REMOVENECKS` is on, as it is unless set off; 0 when off. A limit that is
/// no length, or below 0, takes the default and is reported.
fn neck_width(poly: &apcb::Polygon, report: &mut Report) -> f64 {
    let p = &poly.params;
    if !(p.get("REMOVENECKS").is_none() || p.bool("REMOVENECKS")) {
        return 0.0;
    }
    let mils = match p.get("NECKWIDTHTHRESHOLD") {
        None => DEFAULT_NECK_MILS,
        Some(raw) => match parse_length_mils(raw).filter(|mils| *mils >= 0.0) {
            Some(mils) => mils,
            None => {
                report.warn_detail(
                    "pcb.pour_neck_width_unread",
                    "pour neck width limit is no length: the default 5 mil is used",
                    serde_json::json!({ "value": raw }),
                );
                DEFAULT_NECK_MILS
            }
        },
    };
    mils * MM_PER_MIL
}

pub(super) const DEAD_COPPER_TOUCH: &str = "pour dead copper removal carried, but Signex keeps \
     an island that touches copper of its net at a single point, where the source needs them to \
     overlap";

/// Report once per board, when any of its polygon pours removes dead
/// copper, the one way Signex tells live copper apart differently (#3).
pub(super) fn report_dead_copper_touch(zones: &[Zone], report: &mut Report) {
    let dead = |z: &&Zone| z.fill_type == POUR_FILL && z.remove_dead_islands;
    let pours = zones.iter().filter(dead).count();
    if pours > 0 {
        let detail = serde_json::json!({ "pours": pours });
        report.warn_detail("pcb.pour_dead_copper_touch", DEAD_COPPER_TOUCH, detail);
    }
}

/// Report a pour whose `AREATHRESHOLD` is there but no number: its island
/// limit is then the source's default (#3).
fn report_unread_threshold(poly: &apcb::Polygon, report: &mut Report) {
    let p = &poly.params;
    if let Some(value) = p
        .get("AREATHRESHOLD")
        .filter(|_| p.f64("AREATHRESHOLD").is_none())
    {
        report.warn_detail(
            "pcb.pour_island_area_unread",
            "pour island area limit is no number: the default 2500 mil² is used",
            serde_json::json!({ "value": value }),
        );
    }
}

/// Solid copper exactly `outline` (a fill or a copper region).
pub(crate) fn zone(doc: &PcbDoc, net: Option<u16>, layer: String, outline: Vec<Point>) -> Zone {
    let (net, net_name) = pad_net(doc, net)
        .map(|n| (n.number, n.name))
        .unwrap_or_default();
    Zone {
        min_island_area: 0.0,
        neck_width: 0.0,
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

    /// #3: a negative threshold removes nothing; one that is no number
    /// takes the default and is reported with its value.
    #[test]
    fn odd_island_thresholds() {
        let (_, area) = islands(&pour_with("|AREATHRESHOLD=-5|", Some(0)));
        assert_eq!(area, 0.0);
        let bad = pour_with("|AREATHRESHOLD=big|", Some(0));
        let (_, area) = islands(&bad);
        assert!(near(area, 1.6129));
        let mut report = Report::default();
        report_unread_threshold(&bad, &mut report);
        let items = report.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].code, "pcb.pour_island_area_unread");
        assert_eq!(items[0].detail["value"], "big");
        let mut quiet = Report::default();
        report_unread_threshold(&pour_with("|AREATHRESHOLD=1.0E10|", None), &mut quiet);
        assert!(quiet.items().is_empty());
    }

    /// A board of `params` polygon pours of net `net`, each a 100 mil square
    /// on top.
    fn pours_board(params: &[&str], net: Option<u16>) -> PcbDoc {
        let mut doc = crate::pcb::tests::one_pad_board(apcb::Layer::TOP, 0.0);
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let vertex = |&(x, y): &(f64, f64)| apcb::Vertex {
            at: altium_format::sch::Pt::new(x, y),
            ..Default::default()
        };
        for p in params {
            doc.polygons.push(apcb::Polygon {
                layer: apcb::Layer::TOP,
                net,
                vertices: corners.iter().map(vertex).collect(),
                params: altium_format::Params::parse(p.as_bytes()),
            });
        }
        doc
    }

    /// The board `doc` converts to, and the details of its `code` lines.
    fn converted(
        doc: &PcbDoc,
        code: &str,
    ) -> (signex_types::pcb::PcbBoard, Vec<serde_json::Value>) {
        let mut report = Report::default();
        let board = crate::pcb::convert(doc, &mut report).expect("converts");
        let items = report.items().iter();
        let found = items.filter(|i| i.code == code);
        (board, found.map(|i| i.detail.clone()).collect())
    }

    /// #110: Signex measures an island inside its outer contour as the
    /// source does (signex #4322), so the island limit is carried as set
    /// and the board says nothing about how it is measured.
    #[test]
    fn the_island_area_limit_is_carried_without_a_measure_line() {
        let two = pours_board(&["|KIND=0|", "|AREATHRESHOLD=1.0E10|"], None);
        let mut report = Report::default();
        let board = crate::pcb::convert(&two, &mut report).expect("converts");
        let areas: Vec<f64> = board.zones.iter().map(|z| z.min_island_area).collect();
        assert!(
            near(areas[0], 1.6129) && near(areas[1], 0.064516),
            "{areas:?}"
        );
        assert!(report.items().iter().all(|i| !i.code.contains("island")));
    }

    /// #110: a pour that removes necks (on unless set off) cuts copper
    /// narrower than its `NECKWIDTHTHRESHOLD` (5 mil when absent) before it
    /// drops islands, as Signex's `neck_width` does; with necks off it cuts
    /// nothing.
    #[test]
    fn a_pour_carries_its_neck_width() {
        let width = |params: &str| neck_width(&pour_with(params, None), &mut Report::default());
        assert!(near(width("|KIND=0|"), 0.127));
        assert!(near(
            width("|REMOVENECKS=TRUE|NECKWIDTHTHRESHOLD=8mil|"),
            0.2032
        ));
        assert!(near(width("|NECKWIDTHTHRESHOLD=0.3mm|"), 0.3));
        assert_eq!(width("|REMOVENECKS=FALSE|NECKWIDTHTHRESHOLD=8mil|"), 0.0);
        let mut zero = Report::default();
        let none = neck_width(&pour_with("|NECKWIDTHTHRESHOLD=0mil|", None), &mut zero);
        assert_eq!(none, 0.0);
        assert!(zero.items().is_empty());
        let board = pours_board(&["|NECKWIDTHTHRESHOLD=10mil|", "|REMOVENECKS=FALSE|"], None);
        let (board, lost) = converted(&board, "pcb.pour_neck_width_unread");
        let necks: Vec<f64> = board.zones.iter().map(|z| z.neck_width).collect();
        assert!(near(necks[0], 0.254) && necks[1] == 0.0, "{necks:?}");
        assert!(lost.is_empty());
    }

    /// #110: a neck width limit that is no length, or below 0, takes the
    /// default 5 mil and is reported with its value.
    #[test]
    fn odd_neck_widths_take_the_default() {
        for raw in ["wide", "-3mil"] {
            let mut report = Report::default();
            let params = format!("|NECKWIDTHTHRESHOLD={raw}|");
            assert!(near(
                neck_width(&pour_with(&params, None), &mut report),
                0.127
            ));
            let items = report.items();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].code, "pcb.pour_neck_width_unread");
            assert_eq!(items[0].detail["value"], raw);
        }
    }

    /// #110: the one thing still filled otherwise is how live copper is
    /// told apart: a board whose pours remove dead copper is told once
    /// that Signex keeps an island touching its net at a single point.
    #[test]
    fn the_dead_copper_touch_is_said_once_per_board() {
        let two = pours_board(
            &["|KIND=0|", "|REMOVEDEAD=TRUE|", "|REMOVEDEAD=FALSE|"],
            Some(0),
        );
        let (_, said) = converted(&two, "pcb.pour_dead_copper_touch");
        assert_eq!(said, [serde_json::json!({ "pours": 2 })]);
        let none = pours_board(&["|REMOVEDEAD=FALSE|"], Some(0));
        assert!(converted(&none, "pcb.pour_dead_copper_touch").1.is_empty());
        let no_net = pours_board(&["|KIND=0|"], None);
        assert!(
            converted(&no_net, "pcb.pour_dead_copper_touch")
                .1
                .is_empty()
        );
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
