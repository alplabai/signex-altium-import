//! #193: a pour carries the fill its source file stored, or says why not.

use altium_format::Params;
use altium_format::pcb::{self as apcb, Layer, PcbDoc, ShapeRegion, Vertex};
use altium_format::sch::Pt;
use signex_types::zone_source_fill::SourceFillPiece;

use super::*;
use crate::pcb::tests::world_of;
use crate::report::Report;

/// A square of side `side` at `(x, y)`, corners in the source frame.
fn square(x: f64, y: f64, side: f64) -> Vec<Pt> {
    vec![
        Pt::new(x, y),
        Pt::new(x + side, y),
        Pt::new(x + side, y + side),
        Pt::new(x, y + side),
    ]
}

/// A two-layer board with a pad (for the frame) and one solid pour of net
/// GND per entry of `layers`, polygon `i` on `layers[i]`.
fn board(layers: &[Layer]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.board.copper_stack = vec![(Layer::TOP, String::new()), (Layer::BOTTOM, String::new())];
    doc.nets = vec!["GND".into()];
    for (i, layer) in layers.iter().enumerate() {
        let vertices = square(1000.0, 1000.0, 1000.0)
            .into_iter()
            .map(|at| Vertex { at, arc: None })
            .collect();
        let params = format!("|POURINDEX={i}|HATCHSTYLE=Solid|");
        doc.polygons.push(apcb::Polygon {
            layer: *layer,
            net: Some(0),
            vertices,
            params: Params::parse(params.as_bytes()),
        });
    }
    doc
}

/// A region on `layer` linked to polygon `polygon`, as the parser reads a
/// straight-segment record: an outline and its holes.
fn piece_of(polygon: u16, layer: Layer, outline: Vec<Pt>, holes: Vec<Vec<Pt>>) -> apcb::Region {
    apcb::Region {
        common: apcb::Common {
            layer,
            net: Some(0),
            polygon: Some(polygon),
            ..Default::default()
        },
        outline,
        params: Params::parse(b"|KIND=0|ISSHAPEBASED=FALSE|SUBPOLYINDEX=0|"),
        outline_lossy: !holes.is_empty(),
        holes,
        ..Default::default()
    }
}

fn world(doc: &PcbDoc, ring: &[Pt]) -> Vec<signex_types::schematic::Point> {
    ring.iter().map(|p| world_of(doc, *p)).collect()
}

fn not_carried(report: &Report) -> Vec<&crate::report::Item> {
    let code = "pcb.pour_fill_not_carried";
    report.items().iter().filter(|i| i.code == code).collect()
}

#[test]
fn a_pours_stored_fill_is_carried_with_its_holes_on_its_layer() {
    let mut doc = board(&[Layer::BOTTOM]);
    let (outline, hole) = (square(1100.0, 1050.0, 400.0), square(1200.0, 1150.0, 100.0));
    let piece = piece_of(0, Layer::BOTTOM, outline.clone(), vec![hole.clone()]);
    let other = square(1600.0, 1600.0, 200.0);
    doc.primitives.regions = vec![piece, piece_of(0, Layer::BOTTOM, other.clone(), vec![])];
    let mut report = Report::default();
    let board = crate::pcb::convert(&doc, &mut report).expect("converts");
    let pour = (board.zones.iter())
        .find(|z| z.fill_type == "pour")
        .expect("the pour");
    assert_eq!(pour.layer, "BottomCopper");
    let want = vec![
        SourceFillPiece {
            outline: world(&doc, &outline),
            holes: vec![world(&doc, &hole)],
        },
        SourceFillPiece {
            outline: world(&doc, &other),
            holes: Vec::new(),
        },
    ];
    assert_eq!(pour.source_fill.as_ref(), Some(&want));
    assert!(not_carried(&report).is_empty(), "{:?}", report.items());
    // The pieces stay out of the board's free copper.
    let solid = board.zones.iter().filter(|z| z.fill_type != "pour").count();
    assert_eq!(solid, 0);
}

#[test]
fn a_ring_closed_on_its_first_corner_is_carried_open() {
    let mut doc = board(&[Layer::TOP]);
    let mut closed = square(1100.0, 1100.0, 300.0);
    closed.push(closed[0]);
    doc.primitives.regions = vec![piece_of(0, Layer::TOP, closed.clone(), vec![])];
    let frame = Frame::for_doc(&doc);
    let pieces = stored_fill(&doc, 0, &frame).expect("carried");
    assert_eq!(pieces[0].outline, world(&doc, &closed[..4]));
}

#[test]
fn pours_without_a_stored_fill_are_poured_again_and_said_once() {
    let mut doc = board(&[Layer::TOP, Layer::TOP, Layer::TOP, Layer::BOTTOM]);
    // 0: no piece. 1: hatched, its strokes are tracks. 2: a shape-based
    // piece that counts. 3: a piece whose holes did not read.
    doc.polygons[1].params = Params::parse(b"|POURINDEX=1|HATCHSTYLE=45Degree|");
    doc.shape_regions.regions = vec![ShapeRegion {
        common: apcb::Common {
            layer: Layer::TOP,
            polygon: Some(2),
            ..Default::default()
        },
        params: Params::parse(b"|KIND=0|ISSHAPEBASED=TRUE|"),
        ..Default::default()
    }];
    let mut unread = piece_of(3, Layer::BOTTOM, square(1100.0, 1100.0, 300.0), vec![]);
    (unread.holes_unread, unread.outline_lossy) = (true, true);
    doc.primitives.regions = vec![unread];
    let mut report = Report::default();
    let board = crate::pcb::convert(&doc, &mut report).expect("converts");
    let pours: Vec<_> = board
        .zones
        .iter()
        .filter(|z| z.fill_type == "pour")
        .collect();
    assert_eq!(pours.len(), 4);
    assert!(pours.iter().all(|z| z.source_fill.is_none()));
    let said = not_carried(&report);
    assert_eq!(said.len(), 1, "once per board");
    let detail = &said[0].detail;
    assert_eq!(detail["pours"], 4);
    for key in ["no_pieces", "hatched", "shape_based", "unread"] {
        assert_eq!(detail[key], 1, "{key}: {detail}");
    }
}

#[test]
fn a_straight_record_saying_shape_based_counts_only_with_no_shape_based_stream() {
    let mut doc = board(&[Layer::TOP]);
    let mut twin = piece_of(0, Layer::TOP, square(1100.0, 1100.0, 300.0), vec![]);
    twin.params = Params::parse(b"|KIND=0|ISSHAPEBASED=TRUE|");
    doc.primitives.regions = vec![twin];
    let frame = Frame::for_doc(&doc);
    assert!(
        stored_fill(&doc, 0, &frame).is_ok(),
        "no shape-based stream"
    );
    // A free shape-based record (a cutout) puts the stream on the board.
    doc.shape_regions.regions = vec![ShapeRegion::default()];
    assert_eq!(stored_fill(&doc, 0, &frame), Err(NotCarried::NoPieces));
}

#[test]
fn a_piece_on_another_layer_or_of_another_pour_is_not_its_fill() {
    let mut doc = board(&[Layer::TOP, Layer::BOTTOM]);
    let ring = square(1100.0, 1100.0, 300.0);
    doc.primitives.regions = vec![
        piece_of(0, Layer::BOTTOM, ring.clone(), vec![]),
        piece_of(1, Layer::BOTTOM, ring, vec![]),
    ];
    let frame = Frame::for_doc(&doc);
    assert_eq!(stored_fill(&doc, 0, &frame), Err(NotCarried::NoPieces));
    assert_eq!(stored_fill(&doc, 1, &frame).map(|p| p.len()), Ok(1));
}
