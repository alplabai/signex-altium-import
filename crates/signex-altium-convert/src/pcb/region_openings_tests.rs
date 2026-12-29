use altium_format::Params;
use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_primitive_masks::{MaskMode, MaskPrimitive, PrimitiveMask, PrimitiveMasks};
use altium_format::pcb_rules::{Rule, Rules};
use altium_format::sch::Pt;
use signex_types::pcb::{PcbBoard, Point};

use super::super::convert;
use super::super::tests::{one_pad_board, world_of};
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
    assert_eq!(line["regions"], 2);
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
/// tracks, arcs and records naming no primitive are reported.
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
    assert_eq!(lost["tracks"], 1);
    assert_eq!(lost["arcs"], 1);
    assert_eq!(lost["no_primitive"], 1);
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
