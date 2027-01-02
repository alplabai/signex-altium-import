use altium_format::Params;
use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_primitive_masks::{MaskMode, MaskPrimitive, PrimitiveMask, PrimitiveMasks};
use altium_format::pcb_rules::{Rule, Rules};
use altium_format::sch::Pt;
use signex_types::pcb::{PcbBoard, Point};

use super::super::convert;
use super::super::tests::{assert_lands_on, one_pad_board, world_of};
use crate::report::Report;

/// A square region of footprint 0 on `layer`, 40 mil, clear of the pad.
fn region(layer: Layer) -> apcb::Region {
    apcb::Region {
        common: apcb::Common {
            layer,
            component: Some(0),
            ..Default::default()
        },
        outline: square(),
        params: Params::parse(b"|KIND=0|"),
        ..Default::default()
    }
}

/// `doc` with a pour on `layer` over the square, the board's first
/// polygon: what a pour piece's link 0 names.
fn with_pour(mut doc: PcbDoc, layer: Layer) -> PcbDoc {
    let vertices = (square().into_iter())
        .map(|at| apcb::Vertex { at, arc: None })
        .collect();
    doc.polygons.push(apcb::Polygon {
        layer,
        net: None,
        vertices,
        params: Params::parse(b"|POURINDEX=1|"),
    });
    doc
}

fn square() -> Vec<Pt> {
    [
        (1200.0, 2000.0),
        (1240.0, 2000.0),
        (1240.0, 2040.0),
        (1200.0, 2040.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect()
}

fn record(
    primitive: MaskPrimitive,
    index: usize,
    solder: MaskMode,
    paste: MaskMode,
) -> PrimitiveMask {
    PrimitiveMask {
        primitive,
        index: Some(index),
        solder,
        paste,
    }
}

/// The one-pad board with a footprint region on `layer` and `records`.
fn board_with(layer: Layer, records: Vec<PrimitiveMask>) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.regions.push(region(layer));
    doc.primitive_masks = PrimitiveMasks {
        records,
        cut_short: false,
    };
    doc
}

fn with_rules(mut doc: PcbDoc, rules: &[&str]) -> PcbDoc {
    doc.rules = Rules {
        rules: (rules.iter())
            .map(|p| Rule {
                number: 14,
                params: Params::parse(
                    format!("|ENABLED=TRUE|SCOPE1EXPRESSION=All|PRIORITY=1{p}").as_bytes(),
                ),
            })
            .collect(),
        unread: false,
        error: None,
    };
    doc
}

fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    (board, report)
}

/// The footprint drawings on `layer` (token), each as board points.
fn drawn(board: &PcbBoard, token: &str) -> Vec<Vec<Point>> {
    let fp = &board.footprints[0];
    (fp.graphics.iter())
        .filter(|g| g.layer == token)
        .map(|g| {
            g.points
                .iter()
                .map(|p| crate::check::signex_world(fp, *p))
                .collect()
        })
        .collect()
}

fn detail(report: &Report, code: &str) -> Option<serde_json::Value> {
    (report.items().iter())
        .find(|i| i.code == code)
        .map(|i| i.detail.clone())
}

/// The box of `points`: min x, min y, max x, max y.
fn bounds(points: &[Point]) -> [f64; 4] {
    let xs = points.iter().map(|p| p.x);
    let ys = points.iter().map(|p| p.y);
    [
        xs.clone().fold(f64::MAX, f64::min),
        ys.clone().fold(f64::MAX, f64::min),
        xs.fold(f64::MIN, f64::max),
        ys.fold(f64::MIN, f64::max),
    ]
}

/// A Rule/Rule record with no rules on the board: paste at the exact
/// outline, solder mask grown by the 4 mil default with round corners.
#[test]
fn a_rule_record_opens_paste_exactly_and_mask_by_the_default() {
    let doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Rule,
            MaskMode::Rule,
        )],
    );
    let (board, report) = converted(&doc);
    let paste = drawn(&board, "TopPaste");
    assert_eq!(paste.len(), 1);
    let want: Vec<Point> = square().into_iter().map(|p| world_of(&doc, p)).collect();
    assert_eq!(paste[0].len(), 4);
    for (got, want) in paste[0].iter().zip(&want) {
        assert!((got.x - want.x).abs() < 1e-6 && (got.y - want.y).abs() < 1e-6);
    }
    let mask = drawn(&board, "TopSolderMask");
    assert_eq!(mask.len(), 1);
    assert!(mask[0].len() > 8, "corners rounded: {}", mask[0].len());
    let [x0, y0, x1, y1] = bounds(&mask[0]);
    let [w0, v0, w1, v1] = bounds(&want);
    let grow = 4.0 * 0.0254;
    for (got, want) in [
        (x0, w0 - grow),
        (y0, v0 - grow),
        (x1, w1 + grow),
        (y1, v1 + grow),
    ] {
        assert!((got - want).abs() < 2e-3, "{got} against {want}");
    }
    let line = detail(&report, "pcb.copper_openings").expect("reported");
    assert_eq!(line["region_openings"], 2);
    assert_eq!(
        (line["solder"].clone(), line["paste"].clone()),
        (1.into(), 1.into())
    );
}

/// With no record a copper region opens nothing.
#[test]
fn no_record_opens_nothing() {
    let doc = board_with(Layer::TOP, Vec::new());
    let (board, report) = converted(&doc);
    assert!(drawn(&board, "TopPaste").is_empty());
    assert!(drawn(&board, "TopSolderMask").is_empty());
    assert!(detail(&report, "pcb.copper_openings").is_none());
}

/// The board's solder rule sets a Rule mask; a percent paste rule opens
/// with no expansion and is reported; a no-paste rule opens no paste.
#[test]
fn rules_set_the_rule_expansions() {
    let rec = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::Rule,
        MaskMode::Rule,
    )];
    let doc = with_rules(
        board_with(Layer::TOP, rec.clone()),
        &[
            "|RULEKIND=SolderMaskExpansion|EXPANSION=0mil",
            "|RULEKIND=PasteMaskExpansion|EXPANSION=0mil|PERCENT=10",
        ],
    );
    let (board, report) = converted(&doc);
    let mask = drawn(&board, "TopSolderMask");
    assert_eq!(mask[0].len(), 4, "a 0 mil rule opens the exact outline");
    assert_eq!(drawn(&board, "TopPaste")[0].len(), 4);
    let approx = detail(&report, "pcb.copper_opening_approximated").expect("reported");
    assert_eq!(approx["paste_percent"], 1);

    let doc = with_rules(
        board_with(Layer::TOP, rec),
        &["|RULEKIND=PasteMaskExpansion|EXPANSION=0mil|USEPASTE=FALSE"],
    );
    let (board, _) = converted(&doc);
    assert!(drawn(&board, "TopPaste").is_empty());
    assert_eq!(drawn(&board, "TopSolderMask").len(), 1);
}

/// A manual value of its own: a shrink by 2 mil; one that does not read
/// opens with no expansion and is reported.
#[test]
fn manual_values_shrink_and_an_unread_one_opens_exactly() {
    let doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Manual(Some(-2.0)),
            MaskMode::Manual(None),
        )],
    );
    let (board, report) = converted(&doc);
    let mask = drawn(&board, "TopSolderMask");
    let [x0, _, x1, _] = bounds(&mask[0]);
    assert!(((x1 - x0) - 36.0 * 0.0254).abs() < 2e-3, "{}", x1 - x0);
    assert_eq!(drawn(&board, "TopPaste")[0].len(), 4);
    let approx = detail(&report, "pcb.copper_opening_approximated").expect("reported");
    assert_eq!(approx["manual_unread"], 1);
}

/// A fill outside any footprint on the bottom: a board drawing on the
/// bottom solder mask, its rectangle grown by 2 mil with sharp corners.
#[test]
fn a_free_bottom_fill_opens_a_grown_rectangle_on_the_board() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.fills.push(apcb::Fill {
        common: apcb::Common {
            layer: Layer::BOTTOM,
            ..Default::default()
        },
        a: Pt::new(1300.0, 2000.0),
        b: Pt::new(1340.0, 2020.0),
        rotation: 0.0,
        expansion_bytes_set: false,
    });
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Fill,
        0,
        MaskMode::Manual(Some(2.0)),
        MaskMode::None,
    )];
    let (board, _) = converted(&doc);
    let opening: Vec<_> = (board.graphics.iter())
        .filter(|g| g.layer == "BottomSolderMask")
        .collect();
    assert_eq!(opening.len(), 1);
    assert!(opening[0].filled);
    assert_eq!(opening[0].points.len(), 4);
    let [x0, y0, x1, y1] = bounds(&opening[0].points);
    assert!(((x1 - x0) - 44.0 * 0.0254).abs() < 1e-6);
    assert!(((y1 - y0) - 24.0 * 0.0254).abs() < 1e-6);
    assert!(!board.graphics.iter().any(|g| g.layer == "BottomPaste"));
}

/// Inner layers never open; a pad's custom shape is opened by its pad;
/// records naming no region, track or arc of the board are reported.
#[test]
fn what_opens_nothing_and_what_is_reported() {
    let rule = |kind, i| record(kind, i, MaskMode::Rule, MaskMode::Rule);
    let mut doc = board_with(
        Layer(2),
        vec![
            rule(MaskPrimitive::Region, 0),
            rule(MaskPrimitive::Region, 1),
            rule(MaskPrimitive::Region, 9),
            rule(MaskPrimitive::Track, 0),
            rule(MaskPrimitive::Arc, 0),
            rule(MaskPrimitive::Polygon, 0),
        ],
    );
    let stack = [Layer::TOP, Layer(2), Layer::BOTTOM];
    doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
    let mut linked = region(Layer::TOP);
    linked.params = Params::parse(b"|KIND=0|PADINDEX=1|");
    doc.primitives.regions.push(linked);
    let (board, report) = converted(&doc);
    assert!(drawn(&board, "TopPaste").is_empty());
    assert!(drawn(&board, "TopSolderMask").is_empty());
    assert!(detail(&report, "pcb.copper_openings").is_none());
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    // Region 9, and track 0 and arc 0 of a board with neither.
    assert_eq!(lost["no_primitive"], 3);
    assert!(lost.get("tracks").is_none() && lost.get("arcs").is_none());
    assert_eq!(lost["items"], 3);
}

/// A polygon cutout opens its solder mask by its mode but never paste.
#[test]
fn a_cutout_opens_no_paste() {
    let mut doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Manual(Some(0.0)),
            MaskMode::Rule,
        )],
    );
    doc.primitives.regions[0].kind = 1;
    let (board, _) = converted(&doc);
    assert!(drawn(&board, "TopPaste").is_empty());
    assert_eq!(drawn(&board, "TopSolderMask").len(), 1);

    let mut doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Manual(Some(0.0)),
            MaskMode::Rule,
        )],
    );
    doc.primitives.regions[0].params = Params::parse(b"|KIND=0|ISBOARDCUTOUT=TRUE|");
    let (board, _) = converted(&doc);
    assert!(drawn(&board, "TopPaste").is_empty());
    assert_eq!(drawn(&board, "TopSolderMask").len(), 1);
}

/// A bottom region under a rule with a separate bottom value opens by that
/// value.
#[test]
fn a_bottom_region_takes_the_rules_bottom_value() {
    let doc = with_rules(
        board_with(
            Layer::BOTTOM,
            vec![record(
                MaskPrimitive::Region,
                0,
                MaskMode::Rule,
                MaskMode::None,
            )],
        ),
        &[
            "|RULEKIND=SolderMaskExpansion|EXPANSION=4mil|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=0mil",
        ],
    );
    let (board, report) = converted(&doc);
    let mask = drawn(&board, "BottomSolderMask");
    assert_eq!(mask.len(), 1);
    assert_eq!(
        mask[0].len(),
        4,
        "the 0 mil bottom value opens the exact outline"
    );
    assert!(detail(&report, "pcb.copper_opening_approximated").is_none());
}

/// A turned fill opens its grown rectangle turned the same way.
#[test]
fn a_turned_fill_opens_a_turned_rectangle() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let fill = apcb::Fill {
        common: apcb::Common {
            layer: Layer::TOP,
            ..Default::default()
        },
        a: Pt::new(1300.0, 2000.0),
        b: Pt::new(1340.0, 2020.0),
        rotation: 30.0,
        expansion_bytes_set: false,
    };
    doc.primitives.fills.push(fill.clone());
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Fill,
        0,
        MaskMode::Manual(Some(2.0)),
        MaskMode::None,
    )];
    let (board, _) = converted(&doc);
    let opening: Vec<_> = (board.graphics.iter())
        .filter(|g| g.layer == "TopSolderMask")
        .collect();
    assert_eq!(opening.len(), 1);
    let lo = Pt::new(1298.0, 1998.0);
    let hi = Pt::new(1342.0, 2022.0);
    let want: Vec<Point> = (super::rect_corners(lo, hi, 30.0).into_iter())
        .map(|p| world_of(&doc, p))
        .collect();
    assert_eq!(opening[0].points.len(), 4);
    for (got, want) in opening[0].points.iter().zip(&want) {
        assert!((got.x - want.x).abs() < 1e-6 && (got.y - want.y).abs() < 1e-6);
    }
    let [x0, _, x1, _] = bounds(&opening[0].points);
    assert!(
        (x1 - x0) > 44.0 * 0.0254 + 1e-3,
        "turned, so wider than its side"
    );
}

/// A fill with no area opens nothing and is no loss.
#[test]
fn a_fill_with_no_area_opens_nothing_quietly() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.fills.push(apcb::Fill {
        common: apcb::Common {
            layer: Layer::TOP,
            ..Default::default()
        },
        a: Pt::new(1300.0, 2000.0),
        b: Pt::new(1300.0, 2020.0),
        rotation: 0.0,
        expansion_bytes_set: false,
    });
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Fill,
        0,
        MaskMode::Rule,
        MaskMode::Rule,
    )];
    let (board, report) = converted(&doc);
    assert!(!board.graphics.iter().any(|g| g.layer == "TopSolderMask"));
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
}

/// Keepout regions, pour pieces, regions whose outline is not whole and
/// regions whose pad link does not read open nothing and are counted.
#[test]
fn regions_whose_copper_is_not_carried_open_nothing() {
    let rule = |i| record(MaskPrimitive::Region, i, MaskMode::Rule, MaskMode::Rule);
    let mut doc = board_with(Layer::TOP, (0..4).map(rule).collect());
    let base = doc.primitives.regions[0].clone();
    doc.primitives.regions[0].common.keepout = true;
    let mut piece = base.clone();
    piece.common.polygon = Some(0);
    let mut lossy = base.clone();
    lossy.outline_lossy = true;
    let mut unlinked = base;
    unlinked.params = Params::parse(b"|KIND=0|PADINDEX=x|");
    doc.primitives.regions.extend([piece, lossy, unlinked]);
    let doc = with_pour(doc, Layer::TOP);
    let (board, report) = converted(&doc);
    assert!(drawn(&board, "TopPaste").is_empty());
    assert!(drawn(&board, "TopSolderMask").is_empty());
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    assert_eq!(lost["keepouts"], 1);
    assert_eq!(lost["pour_pieces"], 1);
    assert_eq!(lost["outline_not_whole"], 1);
    assert_eq!(lost["pad_link_unread"], 1);
}

/// #195: a region linked with 0xFFFE, a piece of a plane's outline, is not
/// a pour piece: it opens as any other region.
#[test]
fn a_plane_outline_piece_opens_as_any_region() {
    let mut doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Rule,
            MaskMode::Rule,
        )],
    );
    doc.primitives.regions[0].common.polygon = Some(apcb::PLANE_OUTLINE_PIECE);
    let (board, report) = converted(&doc);
    assert_eq!(drawn(&board, "TopPaste").len(), 1);
    assert_eq!(drawn(&board, "TopSolderMask").len(), 1);
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
}

/// A region of a part on the bottom side opens on the bottom films, where
/// its copper is.
#[test]
fn a_region_of_a_bottom_part_opens_under_it() {
    let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
    doc.primitives.regions.push(region(Layer::BOTTOM));
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::None,
        MaskMode::Manual(Some(0.0)),
    )];
    let (board, _) = converted(&doc);
    let paste = drawn(&board, "BottomPaste");
    assert_eq!(paste.len(), 1);
    let want: Vec<Point> = square().into_iter().map(|p| world_of(&doc, p)).collect();
    for p in &paste[0] {
        assert!(
            want.iter()
                .any(|w| (w.x - p.x).abs() < 1e-4 && (w.y - p.y).abs() < 1e-4),
            "{p:?} is not a corner of the region"
        );
    }
}

/// A record whose index does not read names no primitive, also when
/// repeated.
#[test]
fn records_without_an_index_name_no_primitive() {
    let mut rec = record(MaskPrimitive::Region, 0, MaskMode::Rule, MaskMode::Rule);
    rec.index = None;
    let doc = board_with(Layer::TOP, vec![rec.clone(), rec]);
    let (_, report) = converted(&doc);
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    assert_eq!(lost["no_primitive"], 2);
    assert!(lost.get("repeated").is_none());
}

/// A C-shaped region grown past its 4 mil gap closes round a hole: the
/// opening is cut into pieces without holes that leave the hole open
/// (#34), so nothing is approximated.
#[test]
fn a_grown_outline_that_closes_a_hole_keeps_it_open() {
    let mut doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Manual(Some(3.0)),
            MaskMode::None,
        )],
    );
    let c = [
        (0.0, 0.0),
        (60.0, 0.0),
        (60.0, 60.0),
        (32.0, 60.0),
        (32.0, 45.0),
        (45.0, 45.0),
        (45.0, 15.0),
        (15.0, 15.0),
        (15.0, 45.0),
        (28.0, 45.0),
        (28.0, 60.0),
        (0.0, 60.0),
    ];
    doc.primitives.regions[0].outline = (c.iter())
        .map(|&(x, y)| Pt::new(1200.0 + x, 2000.0 + y))
        .collect();
    let (board, report) = converted(&doc);
    let pieces = drawn(&board, "TopSolderMask");
    assert!(pieces.len() >= 2, "{pieces:?}");
    let centre = world_of(&doc, Pt::new(1230.0, 2030.0));
    assert!(!covers(&pieces, centre), "the hole stays open");
    let solid = world_of(&doc, Pt::new(1205.0, 2030.0));
    assert!(covers(&pieces, solid));
    assert!(detail(&report, "pcb.copper_opening_approximated").is_none());
}

/// Whether point `p` lies inside any of `rings` (board frame), by the
/// even-odd rule.
fn covers(rings: &[Vec<Point>], p: Point) -> bool {
    rings.iter().any(|ring| {
        let n = ring.len();
        (0..n).fold(false, |inside, i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            let crosses =
                (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            inside != crosses
        })
    })
}

/// A region named by several records opens once; the repeats are counted.
#[test]
fn a_repeated_record_opens_once() {
    let rec = record(MaskPrimitive::Region, 0, MaskMode::Rule, MaskMode::Rule);
    let doc = board_with(Layer::TOP, vec![rec.clone(), rec.clone(), rec]);
    let (board, report) = converted(&doc);
    assert_eq!(drawn(&board, "TopPaste").len(), 1);
    assert_eq!(drawn(&board, "TopSolderMask").len(), 1);
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    assert_eq!(lost["repeated"], 2);
}

/// The area of a ring (board frame, mm), by the shoelace sum.
fn area(ring: &[Point]) -> f64 {
    let twice: f64 = (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    twice.abs() / 2.0
}

/// A footprint's 8-corner copper tab, the fourth region of the board
/// (index 3), with a Rule/Rule record and the board's rules both scoped to
/// All: paste 0 mil, solder mask 4 mil. Paste opens on the tab's outline;
/// the mask opens 0.1016 mm wider with round corners.
#[test]
fn a_footprint_tab_with_rule_records_opens_by_the_boards_rules() {
    // The tab's corners in mm, about a point clear of the pad.
    let mm = [
        (-0.9, -0.1),
        (-0.05, -0.95),
        (1.85, -0.95),
        (2.5, -0.3),
        (2.5, 0.3),
        (1.85, 0.95),
        (-0.05, 0.95),
        (-0.9, 0.1),
    ];
    let tab: Vec<Pt> = (mm.iter())
        .map(|&(x, y)| Pt::new(1400.0 + x / 0.0254, 2000.0 + y / 0.0254))
        .collect();
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    for _ in 0..3 {
        doc.primitives.regions.push(region(Layer::TOP));
    }
    let mut copper = region(Layer::TOP);
    copper.outline = tab.clone();
    doc.primitives.regions.push(copper);
    doc.primitive_masks = PrimitiveMasks {
        records: vec![record(
            MaskPrimitive::Region,
            3,
            MaskMode::Rule,
            MaskMode::Rule,
        )],
        cut_short: false,
    };
    let doc = with_rules(
        doc,
        &[
            "|RULEKIND=PasteMaskExpansion|EXPANSION=0mil",
            "|RULEKIND=SolderMaskExpansion|EXPANSION=4mil",
        ],
    );

    let (board, report) = converted(&doc);

    let paste = drawn(&board, "TopPaste");
    assert_eq!(paste.len(), 1, "only the tab opens paste");
    assert_lands_on(&doc, &paste[0], &tab, "paste on the tab's outline");
    assert!(
        (area(&paste[0]) - 5.315).abs() < 1e-3,
        "{}",
        area(&paste[0])
    );
    let mask = drawn(&board, "TopSolderMask");
    assert_eq!(mask.len(), 1, "only the tab opens the mask");
    assert!(mask[0].len() > 8, "corners rounded: {}", mask[0].len());
    let want: Vec<Point> = tab.iter().map(|p| world_of(&doc, *p)).collect();
    let [x0, y0, x1, y1] = bounds(&mask[0]);
    let [w0, v0, w1, v1] = bounds(&want);
    let grow = 0.1016;
    for (got, want) in [
        (x0, w0 - grow),
        (y0, v0 - grow),
        (x1, w1 + grow),
        (y1, v1 + grow),
    ] {
        assert!((got - want).abs() < 2e-3, "{got} against {want}");
    }
    assert!((area(&mask[0]) - 6.246).abs() < 0.01, "{}", area(&mask[0]));
    assert!(
        detail(&report, "pcb.copper_opening_approximated").is_none(),
        "the board's rules cover it as they are"
    );
}

/// Fills whose unsettled bytes are set are reported once.
#[test]
fn fills_with_unsettled_bytes_are_reported() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.fills.push(apcb::Fill {
        common: apcb::Common {
            layer: Layer::TOP,
            ..Default::default()
        },
        a: Pt::new(1300.0, 2000.0),
        b: Pt::new(1340.0, 2020.0),
        rotation: 0.0,
        expansion_bytes_set: true,
    });
    let (_, report) = converted(&doc);
    let line = detail(&report, "pcb.fill_expansion_bytes_unused").expect("reported");
    assert_eq!(line["items"], 1);
}

/// A copper track of no footprint, 10 mil wide, from (1300, 2000) to
/// (1400, 2000) mil on `layer`.
fn track(layer: Layer) -> apcb::Track {
    apcb::Track {
        common: apcb::Common {
            layer,
            ..Default::default()
        },
        a: Pt::new(1300.0, 2000.0),
        b: Pt::new(1400.0, 2000.0),
        width: 10.0,
    }
}

fn with_track(t: apcb::Track, solder: MaskMode, paste: MaskMode) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.tracks.push(t);
    doc.primitive_masks.records = vec![record(MaskPrimitive::Track, 0, solder, paste)];
    doc
}

/// #34: a track's Rule/Rule record with no rules opens a line on the
/// solder mask at its width plus twice the 4 mil default and a line on
/// the paste at its own width, both on its ends, as board drawings.
#[test]
fn a_track_opens_lines_at_its_width_plus_the_expansion() {
    let doc = with_track(track(Layer::TOP), MaskMode::Rule, MaskMode::Rule);
    let (board, report) = converted(&doc);
    for (layer, mils) in [("TopSolderMask", 18.0), ("TopPaste", 10.0)] {
        let lines: Vec<_> = (board.graphics.iter())
            .filter(|g| g.layer == layer)
            .collect();
        assert_eq!(lines.len(), 1, "{layer}");
        let g = lines[0];
        assert_eq!(g.graphic_type, "line");
        assert!(
            (g.width - mils * 0.0254).abs() < 1e-9,
            "{layer}: {}",
            g.width
        );
        let (a, b) = (g.start.expect("start"), g.end.expect("end"));
        let (wa, wb) = (
            world_of(&doc, Pt::new(1300.0, 2000.0)),
            world_of(&doc, Pt::new(1400.0, 2000.0)),
        );
        assert!((a.x - wa.x).abs() < 1e-9 && (a.y - wa.y).abs() < 1e-9);
        assert!((b.x - wb.x).abs() < 1e-9 && (b.y - wb.y).abs() < 1e-9);
    }
    let line = detail(&report, "pcb.copper_openings").expect("reported");
    assert_eq!(line["track_openings"], 2);
    assert_eq!(
        (line["solder"].clone(), line["paste"].clone()),
        (1.into(), 1.into())
    );
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
}

/// #34: a footprint's arcs open arc drawings of the footprint: a quarter
/// arc shrunk by its own 2 mil, a full circle as a circle; no paste where
/// the paste mode is None.
#[test]
fn a_footprints_arcs_open_arc_drawings_of_the_footprint() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    for (start, end) in [(0.0, 90.0), (0.0, 360.0)] {
        doc.primitives.arcs.push(apcb::Arc {
            common: apcb::Common {
                layer: Layer::TOP,
                component: Some(0),
                ..Default::default()
            },
            center: Pt::new(1300.0, 2100.0),
            radius: 30.0,
            start,
            end,
            width: 8.0,
        });
    }
    let shrink = MaskMode::Manual(Some(-2.0));
    doc.primitive_masks.records = vec![
        record(MaskPrimitive::Arc, 0, shrink, MaskMode::None),
        record(MaskPrimitive::Arc, 1, shrink, MaskMode::None),
    ];
    let (board, report) = converted(&doc);
    let fp = &board.footprints[0];
    let mask: Vec<_> = (fp.graphics.iter())
        .filter(|g| g.layer == "TopSolderMask")
        .collect();
    let kinds: Vec<&str> = mask.iter().map(|g| g.graphic_type.as_str()).collect();
    assert_eq!(kinds, ["arc", "circle"]);
    for g in &mask {
        assert!((g.width - 4.0 * 0.0254).abs() < 1e-9, "{}", g.width);
        assert!((g.radius - 30.0 * 0.0254).abs() < 1e-9);
    }
    assert!(!fp.graphics.iter().any(|g| g.layer == "TopPaste"));
    assert!(!board.graphics.iter().any(|g| g.layer == "TopSolderMask"));
    let line = detail(&report, "pcb.copper_openings").expect("reported");
    assert_eq!(line["arc_openings"], 2);
    let approx = detail(&report, "pcb.copper_opening_approximated").expect("reported");
    assert_eq!(approx["manual_unconfirmed"], 2);
}

/// #34: a track in Manual mode on both sides opens both at its own widths,
/// each side counted as approximated.
#[test]
fn a_manual_track_opens_and_is_counted_per_side() {
    let doc = with_track(
        track(Layer::TOP),
        MaskMode::Manual(Some(3.0)),
        MaskMode::Manual(Some(-1.0)),
    );
    let (board, report) = converted(&doc);
    for (layer, mils) in [("TopSolderMask", 16.0), ("TopPaste", 8.0)] {
        let widths: Vec<f64> = (board.graphics.iter())
            .filter(|g| g.layer == layer)
            .map(|g| g.width)
            .collect();
        assert_eq!(widths.len(), 1, "{layer}");
        assert!(
            (widths[0] - mils * 0.0254).abs() < 1e-9,
            "{layer}: {widths:?}"
        );
    }
    let approx = detail(&report, "pcb.copper_opening_approximated").expect("reported");
    assert_eq!(approx["manual_unconfirmed"], 2);
}

/// #34: a bottom part's arc on bottom copper under a Rule record takes the
/// rule's separate bottom value, on the bottom solder mask, its centre and
/// mid point placed where the source has them.
#[test]
fn a_bottom_parts_arc_opens_by_the_rules_bottom_value() {
    let mut doc = one_pad_board(Layer::BOTTOM, 30.0);
    let arc = apcb::Arc {
        common: apcb::Common {
            layer: Layer::BOTTOM,
            component: Some(0),
            ..Default::default()
        },
        center: Pt::new(1300.0, 2100.0),
        radius: 30.0,
        start: 0.0,
        end: 90.0,
        width: 8.0,
    };
    let (_, mid, _) = super::super::geometry::arc_points(arc.center, arc.radius, 0.0, 90.0);
    let centre = arc.center;
    doc.primitives.arcs.push(arc);
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Arc,
        0,
        MaskMode::Rule,
        MaskMode::None,
    )];
    let doc = with_rules(
        doc,
        &[
            "|RULEKIND=SolderMaskExpansion|EXPANSION=4mil|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=1mil",
        ],
    );
    let (board, _) = converted(&doc);
    let fp = &board.footprints[0];
    assert!(fp.is_bottom_side());
    let mask: Vec<_> = (fp.graphics.iter())
        .filter(|g| g.layer == "BottomSolderMask")
        .collect();
    assert_eq!(mask.len(), 1);
    assert!(!fp.graphics.iter().any(|g| g.layer == "TopSolderMask"));
    let g = mask[0];
    assert!((g.width - 10.0 * 0.0254).abs() < 1e-9, "{}", g.width);
    for (got, source) in [(g.center, centre), (g.mid, mid)] {
        let got = crate::check::signex_world(fp, got.expect("set"));
        let want = world_of(&doc, source);
        assert!(
            (got.x - want.x).abs() < 1e-6 && (got.y - want.y).abs() < 1e-6,
            "{got:?} {want:?}"
        );
    }
}

/// A board arc drawn off copper runs from the source's end to its start:
/// the Y flip turns the sweep around (the helper shared with openings).
#[test]
fn a_board_arc_off_copper_swaps_its_ends() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let arc = apcb::Arc {
        common: apcb::Common {
            layer: Layer::TOP_OVERLAY,
            ..Default::default()
        },
        center: Pt::new(1300.0, 2100.0),
        radius: 30.0,
        start: 0.0,
        end: 90.0,
        width: 8.0,
    };
    let (s, _, e) = super::super::geometry::arc_points(arc.center, arc.radius, 0.0, 90.0);
    doc.primitives.arcs.push(arc);
    let (board, _) = converted(&doc);
    let arcs: Vec<_> = (board.graphics.iter())
        .filter(|g| g.layer == "TopSilkscreen")
        .collect();
    assert_eq!(arcs.len(), 1);
    assert_eq!(arcs[0].graphic_type, "arc");
    for (got, source) in [(arcs[0].start, e), (arcs[0].end, s)] {
        let (got, want) = (got.expect("set"), world_of(&doc, source));
        assert!((got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9);
    }
}

/// #34: a track shrunk to no width opens nothing, and that is no loss; a
/// pour's own track is a pour piece, not opened.
#[test]
fn a_shrunk_away_track_and_a_pour_track_open_nothing() {
    let mut thin = track(Layer::TOP);
    thin.width = 4.0;
    let doc = with_track(thin, MaskMode::Manual(Some(-3.0)), MaskMode::None);
    let (board, report) = converted(&doc);
    assert!(!board.graphics.iter().any(|g| g.layer == "TopSolderMask"));
    assert!(detail(&report, "pcb.copper_openings").is_none());
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
    assert!(
        detail(&report, "pcb.copper_opening_approximated").is_none(),
        "nothing drawn, nothing counted"
    );

    let mut poured = track(Layer::TOP);
    poured.common.polygon = Some(0);
    let doc = with_pour(
        with_track(poured.clone(), MaskMode::Rule, MaskMode::Rule),
        Layer::TOP,
    );
    let (board, report) = converted(&doc);
    assert!(!board.graphics.iter().any(|g| g.layer == "TopSolderMask"));
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    assert_eq!(lost["pour_pieces"], 1);

    // #195 review: a link to no imported pour is free copper, opened.
    let doc = with_track(poured, MaskMode::Rule, MaskMode::Rule);
    let (board, report) = converted(&doc);
    assert!(board.graphics.iter().any(|g| g.layer == "TopSolderMask"));
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
}

/// A 20 mil square hole in the middle of the 40 mil square region.
fn hole() -> Vec<Pt> {
    [
        (1210.0, 2010.0),
        (1210.0, 2030.0),
        (1230.0, 2030.0),
        (1230.0, 2010.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect()
}

/// The square region on top copper in no footprint, with `holes`, as the
/// format reads one: its outline alone is not the region.
fn free_holed(holes: Vec<Vec<Pt>>) -> apcb::Region {
    let mut r = region(Layer::TOP);
    r.common.component = None;
    r.outline_lossy = true;
    r.holes = holes;
    r
}

/// #34: a free copper region with a hole is solid copper less the hole.
#[test]
fn a_free_region_with_a_hole_is_copper_less_the_hole() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.regions.push(free_holed(vec![hole()]));
    let (board, report) = converted(&doc);
    let zones: Vec<_> = (board.zones.iter())
        .filter(|z| z.layer == "TopCopper")
        .collect();
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].holes.len(), 1);
    let want: Vec<Point> = hole().into_iter().map(|p| world_of(&doc, p)).collect();
    assert_eq!(zones[0].holes[0].len(), want.len());
    for (got, want) in zones[0].holes[0].iter().zip(&want) {
        assert!((got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9);
    }
    assert!(detail(&report, "pcb.region_holes_not_cut").is_none());
}

/// #34: a hole that crosses the outline is not cut by Signex: drawn as
/// copper, reported.
#[test]
fn a_hole_across_the_outline_is_reported() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let across: Vec<Pt> = [
        (1230.0, 2010.0),
        (1230.0, 2030.0),
        (1250.0, 2030.0),
        (1250.0, 2010.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect();
    doc.primitives
        .regions
        .push(free_holed(vec![hole(), across]));
    let (_, report) = converted(&doc);
    let line = detail(&report, "pcb.region_holes_not_cut").expect("reported");
    assert_eq!(
        (line["holes"].clone(), line["not_cut"].clone()),
        (2.into(), 1.into())
    );
}

/// The board drawings on `layer` (token), each as its points.
fn board_drawn(board: &PcbBoard, layer: &str) -> Vec<Vec<Point>> {
    (board.graphics.iter())
        .filter(|g| g.layer == layer)
        .map(|g| g.points.clone())
        .collect()
}

/// #34: a free region's hole stays open under its openings: at expansion
/// 0 (the paste) the opening is pieces that leave the hole open; grown by
/// 11 mil (the mask) the 20 mil hole closes and the opening is solid.
/// Nothing is approximated.
#[test]
fn a_free_regions_hole_under_its_openings() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.regions.push(free_holed(vec![hole()]));
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::Manual(Some(11.0)),
        MaskMode::Rule,
    )];
    let (board, report) = converted(&doc);
    let centre = world_of(&doc, Pt::new(1220.0, 2020.0));
    let paste = board_drawn(&board, "TopPaste");
    assert!(paste.len() >= 2, "{paste:?}");
    assert!(!covers(&paste, centre));
    assert!(covers(&paste, world_of(&doc, Pt::new(1205.0, 2020.0))));
    let mask = board_drawn(&board, "TopSolderMask");
    assert_eq!(mask.len(), 1);
    assert!(covers(&mask, centre));
    assert!(detail(&report, "pcb.copper_opening_approximated").is_none());
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
}

/// #34: a hole 30 mil wide grown by 4 mil survives as a 22 mil hole, the
/// opening cut round it; shrunk by 4 mil it widens to 38 mil.
#[test]
fn a_wide_hole_survives_growth_and_widens_in_a_shrink() {
    let wide: Vec<Pt> = [
        (1205.0, 2005.0),
        (1205.0, 2035.0),
        (1235.0, 2035.0),
        (1235.0, 2005.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect();
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(vec![wide]);
    r.outline = [
        (1180.0, 1980.0),
        (1260.0, 1980.0),
        (1260.0, 2060.0),
        (1180.0, 2060.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect();
    doc.primitives.regions.push(r);
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::Manual(Some(4.0)),
        MaskMode::Manual(Some(-4.0)),
    )];
    let (board, report) = converted(&doc);
    let at = |x: f64| world_of(&doc, Pt::new(x, 2020.0));
    let mask = board_drawn(&board, "TopSolderMask");
    assert!(!covers(&mask, at(1220.0)), "the hole's middle");
    assert!(!covers(&mask, at(1210.0)), "22 mil wide: 1209..1231");
    assert!(covers(&mask, at(1208.0)));
    let paste = board_drawn(&board, "TopPaste");
    assert!(!covers(&paste, at(1202.0)), "38 mil wide: 1201..1239");
    assert!(covers(&paste, at(1199.0)));
    assert!(detail(&report, "pcb.copper_opening_approximated").is_none());
}

/// #34: a free region whose holes did not read is copper over its outline
/// (reported) and opens over it, counted; it is not "copper dropped too".
#[test]
fn a_free_region_whose_holes_did_not_read_opens_over_its_outline() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(Vec::new());
    r.holes_unread = true;
    doc.primitives.regions.push(r);
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::Rule,
        MaskMode::None,
    )];
    let (board, report) = converted(&doc);
    assert_eq!(board_drawn(&board, "TopSolderMask").len(), 1);
    let approx = detail(&report, "pcb.copper_opening_approximated").expect("reported");
    assert_eq!(approx["holes_unread"], 1);
    assert!(detail(&report, "pcb.copper_opening_not_carried").is_none());
    let line = detail(&report, "pcb.region_holes_not_cut").expect("reported");
    assert_eq!(line["reasons"], serde_json::json!(["unread"]));
}

/// #34: a hole wholly outside the outline is named so, not as crossing it.
#[test]
fn a_hole_outside_the_outline_is_named_outside() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let outside: Vec<Pt> = [
        (1300.0, 2010.0),
        (1300.0, 2030.0),
        (1320.0, 2030.0),
        (1320.0, 2010.0),
    ]
    .iter()
    .map(|&(x, y)| Pt::new(x, y))
    .collect();
    doc.primitives.regions.push(free_holed(vec![outside]));
    let (_, report) = converted(&doc);
    let line = detail(&report, "pcb.region_holes_not_cut").expect("reported");
    assert_eq!(line["reasons"], serde_json::json!(["outside"]));
    assert_eq!(line["kind"], "copper");
}

/// #34: a keepout region with a hole keeps copper out of its outline less
/// the hole, on each layer.
#[test]
fn a_ring_keepout_lets_copper_into_its_hole() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(vec![hole()]);
    r.common.keepout = true;
    doc.primitives.regions.push(r);
    let (board, report) = converted(&doc);
    let keepouts: Vec<_> = (board.zones.iter())
        .filter(|z| z.layer == "TopCopper" && z.fill_type == crate::keepouts::KEEPOUT_FILL)
        .collect();
    assert_eq!(keepouts.len(), 1);
    assert_eq!(keepouts[0].holes.len(), 1);
    assert!(keepouts[0].hole_problems().is_empty());
    assert!(detail(&report, "pcb.region_holes_not_cut").is_none());
}

/// #34, #148: a placed part's keepout region is the footprint's own
/// keepout, which holds no holes: its hole keeps copper out, reported.
#[test]
fn a_footprint_keepouts_hole_is_reported_not_cut() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(vec![hole()]);
    (r.common.keepout, r.common.component) = (true, Some(0));
    doc.primitives.regions.push(r);
    let (board, report) = converted(&doc);
    assert_eq!(board.footprints[0].keepouts.len(), 1);
    let d = detail(&report, "pcb.region_holes_not_cut").expect("reported");
    assert_eq!(d["kind"], "footprint_keepout");
    assert_eq!(d["holes"], 1);
    assert_eq!(d["reasons"], serde_json::json!(["footprint_keepout"]));
}

/// #34: a plane void region with holes on a plane outside the stack is a
/// keepout: its islands of plane are not carried, reported (#185).
#[test]
fn a_plane_voids_islands_are_reported() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(vec![hole()]);
    // Internal plane 1.
    r.common.layer = Layer(39);
    doc.primitives.regions.push(r);
    let (_, report) = converted(&doc);
    let line = detail(&report, "pcb.plane_void_islands_dropped").expect("reported");
    assert_eq!(line["not_carried"], 1);
    assert_eq!(line["reasons"], serde_json::json!(["no_plane"]));
}

/// #34: bytes after a region's holes are reported once, with their count.
#[test]
fn bytes_after_region_holes_are_reported() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(vec![hole()]);
    r.trailing_bytes = 5;
    doc.primitives.regions.push(r.clone());
    doc.primitives.regions.push(r);
    let (_, report) = converted(&doc);
    let line = detail(&report, "pcb.region_trailing_bytes").expect("reported");
    assert_eq!(
        (line["regions"].clone(), line["bytes"].clone()),
        (2.into(), 10.into())
    );
}

/// #34: a footprint's region with holes is still not carried (Signex
/// footprint drawings hold no holes), nor opened.
#[test]
fn a_footprint_region_with_holes_is_not_carried() {
    let mut r = free_holed(vec![hole()]);
    r.common.component = Some(0);
    let mut doc = board_with(
        Layer::TOP,
        vec![record(
            MaskPrimitive::Region,
            0,
            MaskMode::Rule,
            MaskMode::Rule,
        )],
    );
    doc.primitives.regions[0] = r;
    let (board, report) = converted(&doc);
    assert!(drawn(&board, "TopSolderMask").is_empty());
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    assert_eq!(lost["outline_not_whole"], 1);
}

/// #34: an opening with more holes times corners than one cut may work
/// over is not cut into pieces: it opens solid over its holes, counted.
#[test]
fn an_opening_past_the_cut_limit_opens_solid() {
    // 50 x 50 holes of 0.4 mil squares, 0.7 mil apart, inside the 40 mil
    // square: 2500 holes of 4 corners, past 2^22 holes times corners.
    let holes: Vec<Vec<Pt>> = (0..2500)
        .map(|i| {
            let (x, y) = (
                1200.4 + 0.7 * (i % 50) as f64,
                2000.4 + 0.7 * (i / 50) as f64,
            );
            [(x, y), (x, y + 0.4), (x + 0.4, y + 0.4), (x + 0.4, y)]
                .iter()
                .map(|&(x, y)| Pt::new(x, y))
                .collect()
        })
        .collect();
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.regions.push(free_holed(holes));
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::None,
        MaskMode::Rule,
    )];
    let (board, report) = converted(&doc);
    assert_eq!(board_drawn(&board, "TopPaste").len(), 1);
    let approx = detail(&report, "pcb.copper_opening_approximated").expect("reported");
    assert_eq!(approx["holes_filled"], 1);
}

/// #34: an outline corner that is no number, with holes: the copper is
/// carried without the corner and reported; the openings count it as not
/// read whole, as before.
#[test]
fn an_outline_corner_that_did_not_read_is_reported_and_not_opened() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(vec![hole()]);
    r.outline_unread = true;
    doc.primitives.regions.push(r);
    doc.primitive_masks.records = vec![record(
        MaskPrimitive::Region,
        0,
        MaskMode::Rule,
        MaskMode::Rule,
    )];
    let (board, report) = converted(&doc);
    assert!(board_drawn(&board, "TopSolderMask").is_empty());
    let lost = detail(&report, "pcb.copper_opening_not_carried").expect("reported");
    assert_eq!(lost["outline_not_whole"], 1);
    let line = detail(&report, "pcb.region_outline_unread").expect("reported");
    assert_eq!(line["kind"], "copper");
}

/// #34: the pieces an opening is cut into cover exactly what the holed
/// piece does (a square less a square hole, cut on whole nm).
#[test]
fn cut_pieces_cover_the_holed_piece_exactly() {
    let ring = |lo: i64, hi: i64| {
        vec![
            pcb_geom::PointNm::new(lo, lo),
            pcb_geom::PointNm::new(hi, lo),
            pcb_geom::PointNm::new(hi, hi),
            pcb_geom::PointNm::new(lo, hi),
        ]
    };
    let holed = vec![pcb_geom::Polygon::new(
        ring(0, 1_000_000),
        vec![ring(250_000, 750_000)],
    )];
    let pieces = pcb_geom::hole_free_pieces(&holed);
    assert!(pieces.len() >= 2);
    assert!(pieces.iter().all(|p| p.holes.is_empty()));
    assert_eq!(super::covered(&pieces), super::covered(&holed));
}

/// #34: a plane void whose outline lost a corner that is no number is
/// reported.
#[test]
fn a_plane_void_with_an_unread_outline_corner_is_reported() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut r = free_holed(Vec::new());
    r.outline_unread = true;
    // Internal plane 1.
    r.common.layer = Layer(39);
    doc.primitives.regions.push(r);
    let (_, report) = converted(&doc);
    let line = detail(&report, "pcb.region_outline_unread").expect("reported");
    assert_eq!(line["kind"], "plane_void");
    assert!(detail(&report, "pcb.plane_void_islands_dropped").is_none());
}
