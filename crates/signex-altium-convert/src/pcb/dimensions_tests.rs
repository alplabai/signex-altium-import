//! #97, #83: board dimensions, built in the test.

use altium_format::pcb::{self as apcb, Layer};
use altium_format::pcb_dimensions::DimText;
use signex_types::format::SnxPcb;

use super::*;

fn free(x: f64, y: f64) -> DimRef {
    DimRef {
        point: Pt::new(x, y),
        ..DimRef::default()
    }
}

/// A linear dimension between two free points on Mechanical 1, its line
/// through `text`, measuring along `angle`.
fn linear_dim(a: Pt, b: Pt, text: Pt, angle: f64) -> Dimension {
    Dimension {
        kind: 1,
        layer: Layer::from_name("MECHANICAL1"),
        text_point: Some(text),
        angle,
        refs: vec![free(a.x, a.y), free(b.x, b.y)],
        ..Dimension::default()
    }
}

/// The board of `dims` (no outline or primitives: the frame is the
/// origin, so board mils (x, y) are (x, -y) in mm), its dimensions and
/// report.
fn run(doc: PcbDoc) -> (Vec<BoardDimension>, Report) {
    let mut report = Report::default();
    let board = crate::pcb::convert(&doc, &mut report).expect("converts");
    (board.free.dimensions, report)
}

fn run_dims(dims: Vec<Dimension>) -> (Vec<BoardDimension>, Report) {
    run(PcbDoc {
        dimensions: dims,
        ..PcbDoc::default()
    })
}

fn codes(report: &Report) -> Vec<&'static str> {
    report.items().iter().map(|i| i.code).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// A linear dimension at 180 degrees between free points: horizontal, the
/// projected value, its line through the text point.
#[test]
fn a_linear_dimension_at_180_degrees_is_horizontal() {
    let d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(5334.65, 0.0),
        Pt::new(2000.0, 100.0),
        180.0,
    );
    let (dims, report) = run_dims(vec![d]);
    assert!(
        codes(&report)
            .iter()
            .all(|c| !c.starts_with("pcb.dimension")),
        "{:?}",
        codes(&report)
    );
    let [dim] = dims.as_slice() else {
        panic!("{dims:?}")
    };
    assert_eq!(dim.effective_kind(), Some(DimensionKind::Horizontal));
    assert_eq!(dim.layer, "Mechanical1");
    assert!(
        close(dim.value_mm(), 5334.65 * 0.0254),
        "{}",
        dim.value_mm()
    );
    // The text point is 100 mil up the board, 2.54 mm up the page (y down).
    assert!(close(dim.offset, -2.54), "{}", dim.offset);
    assert!(dim.drawing().is_some());
}

/// The projected value, not the straight distance: points apart in both
/// x and y, measured across.
#[test]
fn a_linear_value_is_projected_on_its_direction() {
    let d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 500.0),
        Pt::new(0.0, -200.0),
        0.0,
    );
    let (dims, _) = run_dims(vec![d]);
    assert!(close(dims[0].value_mm(), 25.4), "{}", dims[0].value_mm());
    let v = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 500.0),
        Pt::new(300.0, 0.0),
        270.0,
    );
    let (dims, _) = run_dims(vec![v]);
    assert_eq!(dims[0].effective_kind(), Some(DimensionKind::Vertical));
    assert!(close(dims[0].value_mm(), 12.7), "{}", dims[0].value_mm());
}

/// Along its own points: aligned. Along any other slant: not held,
/// reported, never imported.
#[test]
fn a_slanted_linear_dimension_is_aligned_or_dropped() {
    let along = (500.0f64).atan2(1000.0).to_degrees();
    let ok = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 500.0),
        Pt::new(0.0, 100.0),
        along,
    );
    let other = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 500.0),
        Pt::new(0.0, 100.0),
        30.0,
    );
    let (dims, report) = run_dims(vec![ok, other]);
    assert_eq!(dims.len(), 1);
    assert_eq!(dims[0].effective_kind(), Some(DimensionKind::Aligned));
    assert_eq!(
        codes(&report)
            .iter()
            .filter(|c| **c == "pcb.dimension_dropped")
            .count(),
        1
    );
    let line = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.dimension_dropped")
        .unwrap();
    assert!(line.message.contains("30 degrees"), "{}", line.message);
}

/// A radial dimension naming arc 0: from its centre to its edge toward the
/// kink, on Mechanical 2.
#[test]
fn a_radial_dimension_measures_its_arc() {
    let arc = apcb::Arc {
        center: Pt::new(1000.0, 1000.0),
        radius: 100.0,
        end: 360.0,
        width: 10.0,
        common: apcb::Common {
            layer: Layer::from_name("MECHANICAL2").unwrap(),
            ..Default::default()
        },
        ..Default::default()
    };
    let d = Dimension {
        kind: 3,
        layer: Layer::from_name("MECHANICAL2"),
        refs: vec![
            DimRef {
                point: Pt::new(1000.0, 1000.0),
                object: RefObject::Arc,
                prim: Some(0),
                anchor: 1,
            },
            free(1000.0, 1300.0),
        ],
        ..Dimension::default()
    };
    // A bad index keeps the point: a circle of no size, so not imported.
    let mut stale = d.clone();
    stale.refs[0].prim = Some(9);
    let mut doc = PcbDoc {
        dimensions: vec![d, stale],
        ..PcbDoc::default()
    };
    doc.primitives.arcs.push(arc);
    let (dims, report) = run(doc);
    let [dim] = dims.as_slice() else {
        panic!("{dims:?}")
    };
    assert_eq!(dim.effective_kind(), Some(DimensionKind::Radial));
    assert_eq!(dim.layer, "Mechanical2");
    assert!(close(dim.value_mm(), 2.54), "{}", dim.value_mm());
    assert!(close(dim.end.x, dim.start.x), "{:?}", dim);
    let dropped: Vec<_> = report
        .items()
        .iter()
        .filter(|i| i.code == "pcb.dimension_dropped")
        .collect();
    assert_eq!(dropped.len(), 1);
    assert!(
        dropped[0].message.contains("no size"),
        "{}",
        dropped[0].message
    );
}

/// Issue #83: Mechanical 24 is held; past Signex's 32 the dimension is on
/// a layer of its own, reported as other board items are.
#[test]
fn dimensions_past_mechanical_16_keep_their_layer() {
    let mut on_24 = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(100.0, 0.0),
        Pt::new(0.0, 50.0),
        0.0,
    );
    on_24.layer = Layer::from_name("MECHANICAL24");
    let mut on_40 = on_24.clone();
    on_40.layer = Layer::from_name("MECHANICAL40");
    let (dims, report) = run_dims(vec![on_24, on_40]);
    assert_eq!(dims[0].layer, "Mechanical24");
    assert_eq!(
        dims[1].layer,
        format!("{}40", crate::pcb::layers::UNHELD_PREFIX)
    );
    assert!(
        codes(&report).contains(&"layer.mechanical_beyond"),
        "{:?}",
        codes(&report)
    );
}

/// Kinds Signex has no dimension for, the leader, the older kind and an
/// unknown id: each reported, none imported.
#[test]
fn kinds_signex_does_not_hold_are_reported() {
    let dims: Vec<Dimension> = [2u8, 4, 5, 6, 7, 8, 9, 10, 42, 0]
        .iter()
        .map(|&kind| Dimension {
            kind,
            layer: Layer::from_name("MECHANICAL1"),
            refs: vec![free(0.0, 0.0), free(100.0, 0.0)],
            ..Dimension::default()
        })
        .collect();
    let (out, report) = run_dims(dims);
    assert!(out.is_empty());
    let dropped = codes(&report)
        .iter()
        .filter(|c| **c == "pcb.dimension_dropped")
        .count();
    assert_eq!(dropped, 10);
    assert!(report.items().iter().any(|i| {
        i.message
            .starts_with("unknown-kind dimension not imported: kind 42")
    }));
}

/// A layer no key names is not guessed; keys that disagree are said.
#[test]
fn a_layer_unknown_or_disputed_is_reported() {
    let mut none = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(100.0, 0.0),
        Pt::new(0.0, 50.0),
        0.0,
    );
    none.layer = None;
    none.layer_token = "NOSUCHLAYER".into();
    let mut disputed = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(100.0, 0.0),
        Pt::new(0.0, 50.0),
        0.0,
    );
    disputed.layer_disagrees = true;
    let (dims, report) = run_dims(vec![none, disputed]);
    assert_eq!(dims.len(), 1);
    let c = codes(&report);
    assert!(
        c.contains(&"pcb.dimension_dropped") && c.contains(&"pcb.dimension_layer_disagrees"),
        "{c:?}"
    );
}

/// The look Signex holds is mapped; what it lacks is said once per kind
/// per import, not per record.
#[test]
fn the_look_is_mapped_and_losses_said_once() {
    let mut d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 0.0),
        Pt::new(0.0, 100.0),
        0.0,
    );
    d.arrow_size = Some(60.0);
    d.text_height = Some(60.0);
    d.precision = Some(9);
    d.unit = "Mils".into();
    d.format = "10mil".into();
    d.prefix = "L ".into();
    d.truetype = true;
    d.arrow_position = "Outside".into();
    d.locked = true;
    let (dims, report) = run_dims(vec![d.clone(), d]);
    let dim = &dims[0];
    assert!(close(dim.style.arrow_length, 1.524));
    assert!(close(dim.style.arrow_width, 1.016));
    assert!(close(dim.text_height, 1.524));
    assert_eq!(dim.precision, 6);
    assert_eq!(dim.style.unit, DimensionUnits::Mil);
    assert!(dim.style.show_unit);
    assert_eq!(dim.style.prefix, "L ");
    assert_eq!(dim.style.font, BoardFont::Sans);
    assert!(dim.locked);
    let looks: Vec<&str> = (report.items().iter())
        .filter(|i| i.code == "pcb.dimension_look")
        .map(|i| i.message.as_str())
        .collect();
    assert_eq!(looks.len(), 2, "{looks:?}");
}

/// A manual value keeps its place, as Signex measures it from the line's
/// middle.
#[test]
fn a_manual_value_keeps_its_place() {
    let mut d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 0.0),
        Pt::new(0.0, 100.0),
        0.0,
    );
    d.text_position = "Manual".into();
    d.texts = vec![DimText {
        at: Pt::new(700.0, 150.0),
        ..DimText::default()
    }];
    let (dims, _) = run_dims(vec![d]);
    let dim = &dims[0];
    assert_eq!(dim.style.text_position, DimensionTextPosition::Manual);
    // 200 mil past the middle along the line, 50 mil past the line.
    assert!(close(dim.text_at.x, 5.08), "{:?}", dim.text_at);
    assert!(close(dim.text_at.y, -1.27), "{:?}", dim.text_at);
}

/// An import with dimensions of every kind never makes a board Signex
/// cannot edit: what is placed is a kind Signex holds, draws, and reads
/// back from its own file.
#[test]
fn an_import_with_dimensions_stays_editable() {
    let mut dims: Vec<Dimension> = (0u8..=12)
        .map(|kind| Dimension {
            kind,
            layer: Layer::from_name("MECHANICAL1"),
            text_point: Some(Pt::new(0.0, 100.0)),
            refs: vec![free(0.0, 0.0), free(1000.0, 0.0)],
            ..Dimension::default()
        })
        .collect();
    dims.push(linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(0.0, 1000.0),
        Pt::new(100.0, 0.0),
        90.0,
    ));
    let mut report = Report::default();
    let board = crate::pcb::convert(
        &PcbDoc {
            dimensions: dims,
            ..PcbDoc::default()
        },
        &mut report,
    )
    .expect("converts");
    assert_eq!(board.free.dimensions.len(), 2);
    for d in &board.free.dimensions {
        assert!(
            d.effective_kind()
                .is_some_and(|k| DimensionKind::ALL.contains(&k))
        );
        assert!(d.drawing().is_some(), "{d:?}");
    }
    let text = SnxPcb::new(board).write_string().expect("writes");
    // No dimension is written as a kind Signex does not hold (the slot such
    // a kind would take is `unknown_kind`).
    assert!(!text.contains("unknown_kind"), "{text}");
    let back = SnxPcb::parse(&text).expect("reads back").board;
    assert_eq!(back.free.dimensions.len(), 2);
}

fn dropped_lines(report: &Report) -> Vec<&crate::report::Item> {
    (report.items().iter())
        .filter(|i| i.code == "pcb.dimension_dropped")
        .collect()
}

fn look_lines(report: &Report) -> Vec<&str> {
    (report.items().iter())
        .filter(|i| i.code == "pcb.dimension_look")
        .map(|i| i.message.as_str())
        .collect()
}

/// A dimension storage that does not read keeps the board and is said
/// once.
#[test]
fn an_unread_dimension_storage_keeps_the_board() {
    let doc = PcbDoc {
        dimension_storage: DimensionStorage {
            unread: true,
            error: Some("bad sector chain".into()),
            ..DimensionStorage::default()
        },
        ..PcbDoc::default()
    };
    let (dims, report) = run(doc);
    assert!(dims.is_empty());
    let dropped = dropped_lines(&report);
    assert_eq!(dropped.len(), 1);
    assert!(
        dropped[0].message.contains("dimension storage not read"),
        "{}",
        dropped[0].message
    );
}

/// A stream cut short keeps the dimensions read before the cut and says
/// how many bytes it did not read.
#[test]
fn a_cut_dimension_stream_keeps_its_records_and_reports() {
    fn record(kind: u8, text: &[u8]) -> Vec<u8> {
        let mut payload = text.to_vec();
        payload.push(0);
        let mut out = vec![kind, 0];
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
        out
    }
    let linear = b"|LAYER=MECHANICAL1|DIMENSIONKIND=1|TEXTX=0mil|TEXTY=100mil|\
REFERENCES_COUNT=2|REFERENCE0POINTX=0mil|REFERENCE0POINTY=0mil|\
REFERENCE1POINTX=1000mil|REFERENCE1POINTY=0mil|";
    let mut cut = record(1, linear);
    cut.truncate(10);
    let data = [record(1, linear), cut].concat();
    let (records, storage) = altium_format::pcb_dimensions::dimensions_from(Ok(Some(data)));
    let (dims, report) = run(PcbDoc {
        dimensions: records,
        dimension_storage: storage,
        ..PcbDoc::default()
    });
    assert_eq!(dims.len(), 1);
    let dropped = dropped_lines(&report);
    assert_eq!(dropped.len(), 1);
    assert!(
        dropped[0].message.contains("10 bytes"),
        "{}",
        dropped[0].message
    );
    assert_eq!(dropped[0].detail["bytes_unread"], 10);
}

/// A linear dimension with a measured point missing its x or y is not
/// placed at (0, 0): it is dropped and reported.
#[test]
fn a_dimension_missing_a_needed_point_is_dropped() {
    let mut d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 0.0),
        Pt::new(0.0, 100.0),
        0.0,
    );
    d.refs_point_missing = vec![1];
    let (dims, report) = run_dims(vec![d]);
    assert!(dims.is_empty());
    let dropped = dropped_lines(&report);
    assert_eq!(dropped.len(), 1);
    assert!(
        dropped[0].message.contains("no x or y"),
        "{}",
        dropped[0].message
    );
}

/// A manual text place skipped for a missing x or y is a look loss; the
/// value sits beside the line.
#[test]
fn a_manual_text_place_missing_a_coordinate_is_said() {
    let mut d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 0.0),
        Pt::new(0.0, 100.0),
        0.0,
    );
    d.text_position = "Manual".into();
    d.texts_unplaced = vec![1];
    let (dims, report) = run_dims(vec![d]);
    assert_eq!(dims.len(), 1);
    assert_eq!(dims[0].text_at, dims[0].above_text_at());
    let looks = look_lines(&report);
    assert!(
        looks.iter().any(|m| m.contains("manual text place")),
        "{looks:?}"
    );
}

/// A radial dimension whose arc resolves is placed, and the lost link to
/// its arc is said once per import.
#[test]
fn a_radial_dimension_says_it_does_not_follow_its_arc() {
    let arc = apcb::Arc {
        center: Pt::new(1000.0, 1000.0),
        radius: 100.0,
        end: 360.0,
        width: 10.0,
        common: apcb::Common {
            layer: Layer::from_name("MECHANICAL2").unwrap(),
            ..Default::default()
        },
        ..Default::default()
    };
    let d = Dimension {
        kind: 3,
        layer: Layer::from_name("MECHANICAL2"),
        refs: vec![
            DimRef {
                point: Pt::new(1000.0, 1000.0),
                object: RefObject::Arc,
                prim: Some(0),
                anchor: 1,
            },
            free(1000.0, 1300.0),
        ],
        ..Dimension::default()
    };
    let mut doc = PcbDoc {
        dimensions: vec![d.clone(), d],
        ..PcbDoc::default()
    };
    doc.primitives.arcs.push(arc);
    let (dims, report) = run(doc);
    assert_eq!(dims.len(), 2);
    let follows: Vec<_> = look_lines(&report)
        .into_iter()
        .filter(|m| m.contains("does not follow its arc"))
        .collect();
    assert_eq!(follows.len(), 1, "{follows:?}");
}

/// A stroke font other than the default and a text stroke width each
/// give one look line per kind per import.
#[test]
fn a_stroke_font_and_text_stroke_width_are_said_once() {
    let mut d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 0.0),
        Pt::new(0.0, 100.0),
        0.0,
    );
    d.font = "SERIF".into();
    d.text_line_width = Some(10.0);
    let mut sans = d.clone();
    sans.font = "SANSSERIF".into();
    let (_, report) = run_dims(vec![d, sans]);
    let looks = look_lines(&report);
    assert_eq!(
        looks.iter().filter(|m| m.contains("stroke font")).count(),
        1,
        "{looks:?}"
    );
    assert_eq!(
        looks.iter().filter(|m| m.contains("stroke width")).count(),
        1,
        "{looks:?}"
    );
}

/// A dimension on copper, the multi-layer or the drill guide is never
/// placed as board artwork: dropped and reported with its layer. One on
/// an overlay is placed.
#[test]
fn a_dimension_off_the_drawing_layers_is_dropped() {
    let on = |layer: Layer, token: &str| {
        let mut d = linear_dim(
            Pt::new(0.0, 0.0),
            Pt::new(1000.0, 0.0),
            Pt::new(0.0, 100.0),
            0.0,
        );
        d.layer = Some(layer);
        d.layer_token = token.into();
        d
    };
    let (dims, report) = run_dims(vec![
        on(Layer::MULTI_LAYER, "MULTILAYER"),
        on(Layer::TOP, "TOP"),
        on(Layer::DRILL_GUIDE, "DRILLGUIDE"),
        on(Layer(2), "MID1"),
        on(Layer::TOP_OVERLAY, "TOPOVERLAY"),
    ]);
    assert_eq!(dims.len(), 1);
    assert_eq!(dims[0].layer, "TopSilkscreen");
    let dropped = dropped_lines(&report);
    assert_eq!(dropped.len(), 4);
    let layers: Vec<_> = dropped.iter().map(|i| i.detail["layer"].clone()).collect();
    for token in ["MULTILAYER", "TOP", "DRILLGUIDE", "MID1"] {
        assert!(layers.contains(&serde_json::json!(token)), "{layers:?}");
    }
}

/// Along its own points reversed (its direction + 180 degrees) a linear
/// dimension is aligned too: the same measured length.
#[test]
fn a_linear_dimension_along_its_points_reversed_is_aligned() {
    let along = (500.0f64).atan2(1000.0).to_degrees() + 180.0;
    let d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 500.0),
        Pt::new(0.0, 100.0),
        along,
    );
    let (dims, report) = run_dims(vec![d]);
    assert!(dropped_lines(&report).is_empty());
    assert_eq!(dims[0].effective_kind(), Some(DimensionKind::Aligned));
    let length = (1000.0f64).hypot(500.0) * 0.0254;
    assert!(close(dims[0].value_mm(), length), "{}", dims[0].value_mm());
}

/// A text turned by just under a full turn is not turned.
#[test]
fn a_text_angle_near_a_full_turn_is_not_turned() {
    let mut d = linear_dim(
        Pt::new(0.0, 0.0),
        Pt::new(1000.0, 0.0),
        Pt::new(0.0, 100.0),
        0.0,
    );
    d.text_position = "Manual".into();
    d.texts = vec![DimText {
        at: Pt::new(500.0, 150.0),
        angle: 359.995,
        ..DimText::default()
    }];
    let mut below = d.clone();
    below.texts[0].angle = -0.005;
    let (_, report) = run_dims(vec![d, below]);
    let looks = look_lines(&report);
    assert!(looks.iter().all(|m| !m.contains("turned")), "{looks:?}");
}
