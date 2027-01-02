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
/// the copper the source file stored for it is its stored fill
/// (`pour_fill`) until Signex pours it again.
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
    // The source states no minimum copper width for a pour, only its neck
    // width: Signex's default minimum thickness would cut copper the source
    // keeps (between the neck width and that default).
    z.min_thickness = 0.0;
    // A shelved pour keeps its outline and settings and draws no copper,
    // in the source as in Signex (#193).
    z.shelved = poly.is_shelved();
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
/// copper, the one way Signex tells live copper apart differently (#3). A
/// shelved pour fills nothing, so it is not counted (#193).
pub(super) fn report_dead_copper_touch(zones: &[Zone], report: &mut Report) {
    let dead = |z: &&Zone| z.fill_type == POUR_FILL && z.remove_dead_islands && !z.shelved;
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
        edge_clearance: None,
        remove_dead_islands: false,
        shelved: false,
        unfilled: false,
        source_fill: None,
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
        keepout_forbids: None,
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

    /// #193: a shelved pour is a shelved Signex pour, holding no copper;
    /// a pour that needs a repour (`COPPERINVALIDATE`) is not shelved.
    #[test]
    fn a_shelved_pour_is_carried_shelved() {
        let doc = pours_board(
            &[
                "|POURINDEX=1|SHELVED=TRUE|",
                "|POURINDEX=2|SHELVED=FALSE|",
                "|POURINDEX=3|COPPERINVALIDATE=TRUE|",
            ],
            None,
        );
        let (board, _) = converted(&doc, "pcb.pour_hatch_solid");
        let shelved: Vec<bool> = board.zones.iter().map(|z| z.shelved).collect();
        assert_eq!(shelved, [true, false, false]);
        assert!(board.zones[0].is_shelved_pour());
        assert!(board.zones[1].is_filling_pour() && board.zones[2].is_filling_pour());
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

    /// A pour sets no minimum thickness: the source states none, and its
    /// neck width alone says how thin its copper may be. Signex's default
    /// (10 mil) would drop slivers between 5 and 10 mil the source keeps.
    #[test]
    fn a_pour_keeps_copper_down_to_its_neck_width() {
        let board = pours_board(&["|KIND=0|", "|REMOVENECKS=FALSE|"], None);
        let (board, _) = converted(&board, "pcb.pour_neck_width_unread");
        let pours: Vec<_> = board.zones.iter().filter(|z| z.is_pour()).collect();
        let thickness: Vec<f64> = pours.iter().map(|z| z.min_thickness).collect();
        assert_eq!(thickness, vec![0.0, 0.0]);
        assert!(near(pours[0].neck_width, 0.127));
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
        // #193 review: a shelved pour fills nothing and is not counted.
        let shelved = pours_board(&["|KIND=0|", "|SHELVED=TRUE|"], Some(0));
        let (_, said) = converted(&shelved, "pcb.pour_dead_copper_touch");
        assert_eq!(said, [serde_json::json!({ "pours": 1 })]);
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

    /// #128: a board-wide outline clearance with a value for pours alone
    /// (12 mil, over 20 mil for all copper) is each pour's own edge
    /// clearance, written as `snxpcb/1.26` and read back; the board says
    /// nothing about it.
    #[test]
    fn a_pour_keeps_its_own_edge_clearance_on_the_board() {
        let mut doc = pours_board(&["|KIND=0|"], None);
        doc.rules.rules = vec![altium_format::pcb_rules::Rule {
            number: 0,
            params: altium_format::Params::parse(
                b"|RULEKIND=BoardOutlineClearance|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=20mil|OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:120000|",
            ),
        }];
        let mut report = Report::default();
        let board = crate::pcb::convert(&doc, &mut report).expect("converts");
        let pours: Vec<&Zone> = (board.zones.iter())
            .filter(|z| z.fill_type == POUR_FILL)
            .collect();
        assert_eq!(pours.len(), 1);
        assert_eq!(pours[0].edge_clearance, Some(0.3048));
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(
            codes.iter().all(|c| !c.starts_with("pcb.edge_clearance")),
            "{codes:?}"
        );

        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        let token = text.lines().next().and_then(|l| l.split('"').nth(1));
        assert_eq!(token, Some("snxpcb/1.26"));
        let back = signex_types::format::SnxPcb::parse(&text)
            .expect("reads")
            .board;
        let back = back
            .zones
            .iter()
            .find(|z| z.fill_type == POUR_FILL)
            .unwrap();
        assert_eq!(back.edge_clearance, Some(0.3048));
    }

    /// #128 review: a pour whose gap equals the project's edge rule sets
    /// none in a project and follows the rule (the board keeps its older
    /// format); imported alone, with no rule to follow, it keeps its value.
    /// A pour whose value differs keeps it in a project too.
    #[test]
    fn a_pour_equal_to_the_project_edge_rule_follows_it() {
        let with_rule = |extra: &str| {
            let mut doc = pours_board(&["|KIND=0|"], None);
            doc.rules.rules = vec![altium_format::pcb_rules::Rule {
                number: 0,
                params: altium_format::Params::parse(
                    format!("|RULEKIND=BoardOutlineClearance|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=15mil|{extra}")
                        .as_bytes(),
                ),
            }];
            doc
        };
        let pour_edge = |board: &signex_types::pcb::PcbBoard| {
            let pour = board.zones.iter().find(|z| z.fill_type == POUR_FILL);
            pour.expect("a pour").edge_clearance
        };
        let equal = with_rule("");
        let mut report = Report::default();
        let mut board = crate::pcb::convert(&equal, &mut report).expect("converts");
        assert_eq!(pour_edge(&board), Some(0.381), "imported alone");
        crate::pcb::follow_project_edge_rule(&mut board, &equal);
        assert_eq!(pour_edge(&board), None, "in a project");
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        let token = text.lines().next().and_then(|l| l.split('"').nth(1));
        assert_ne!(token, Some("snxpcb/1.26"));

        let differs =
            with_rule("OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:120000|");
        let mut board = crate::pcb::convert(&differs, &mut report).expect("converts");
        crate::pcb::follow_project_edge_rule(&mut board, &differs);
        assert_eq!(pour_edge(&board), Some(0.3048));

        // No rule for the whole board, so the project writes none: a pour
        // keeping no gap of its own (0) keeps that.
        let mut pours_only = pours_board(&["|KIND=0|"], None);
        pours_only.rules.rules = vec![altium_format::pcb_rules::Rule {
            number: 0,
            params: altium_format::Params::parse(
                b"|RULEKIND=BoardOutlineClearance|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=InPolygon|SCOPE2EXPRESSION=All|GAP=15mil|OBJECTCLEARANCES=ClearanceObj_Poly-ClearanceObj_OutlineEdge:0|",
            ),
        }];
        let mut board = crate::pcb::convert(&pours_only, &mut report).expect("converts");
        assert_eq!(pour_edge(&board), Some(0.0));
        crate::pcb::follow_project_edge_rule(&mut board, &pours_only);
        assert_eq!(pour_edge(&board), Some(0.0));
    }

    /// #128: with no outline clearance rule a pour sets none, so the board
    /// keeps its format version.
    #[test]
    fn a_pour_without_an_outline_rule_sets_no_edge_clearance() {
        let mut report = Report::default();
        let board =
            crate::pcb::convert(&pours_board(&["|KIND=0|"], None), &mut report).expect("converts");
        assert!(board.zones.iter().all(|z| z.edge_clearance.is_none()));
    }
}
