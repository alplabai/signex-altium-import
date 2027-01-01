//! #162: a full-stack pad's per-layer table against its sizes.

use altium_format::pcb::{self as apcb, Layer, PadLayerTable, PadStackMode, PadTableRow, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::{LayerSizes, Point};

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

const TOP: u32 = 0x0100_0001;
const BOTTOM: u32 = 0x0100_FFFF;
/// The "base" row of unknown meaning: kept in the table, never compared.
const BASE: u32 = 0x0180_0004;
const MASK_TOP: u32 = 0x0103_000A;
const PASTE_TOP: u32 = 0x0103_0008;

fn mid(n: u32) -> u32 {
    0x0100_0001 + n
}

fn row(layer_id: u32, shape: u8, size: f64, corner_pct: u16) -> PadTableRow {
    PadTableRow {
        layer_id,
        shape,
        size: Pt::new(size, size),
        corner_pct,
    }
}

/// A full-stack round pad drilled through Top, Mid 1 to Mid `n`, Bottom:
/// 20 mil on top and bottom, 30 mil on Mid 1, slot k (Mid k + 2) 40 mil,
/// and a per-layer table that agrees with them on Top, Mid 1 to Mid 30
/// and Bottom, stored in the source's order (base row, Mid 1, Top,
/// Bottom, Mid 2 and on, mask and paste rows). The round rows hold a
/// corner of 50 the per-layer corners do not.
fn full_stack_board(n: u32) -> PcbDoc {
    let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
    let mut stack = vec![Layer::TOP];
    stack.extend((2..2 + n).map(Layer));
    stack.push(Layer::BOTTOM);
    doc.board.copper_stack = stack.into_iter().map(|l| (l, String::new())).collect();
    let pad = &mut doc.primitives.pads[0];
    pad.hole = 10.0;
    pad.plated = true;
    pad.stack_mode = PadStackMode::Full;
    pad.size_top = Pt::new(20.0, 20.0);
    pad.size_bottom = Pt::new(20.0, 20.0);
    pad.size_mid = Pt::new(30.0, 30.0);
    pad.shape_codes = [1, 1, 1];
    pad.layers = Some(apcb::PadLayers {
        mid_sizes: vec![Pt::new(40.0, 40.0); 29],
        mid_shapes: vec![1; 29],
        corner_radii: vec![0; 32],
        ..Default::default()
    });
    let mut rows = vec![
        row(BASE, 1, 60.0, 0),
        row(mid(1), 1, 30.0, 50),
        row(TOP, 1, 20.0, 50),
        row(BOTTOM, 1, 20.0, 0),
    ];
    rows.extend((2..=30).map(|m| row(mid(m), 1, 40.0, 50)));
    rows.extend([row(MASK_TOP, 1, 68.0, 0), row(PASTE_TOP, 1, 0.0, 0)]);
    pad.layer_table = Some(PadLayerTable::Rows(rows));
    doc
}

/// The table's row for `id` in `doc`'s pad.
fn row_mut(doc: &mut PcbDoc, id: u32) -> &mut PadTableRow {
    match doc.primitives.pads[0].layer_table.as_mut() {
        Some(PadLayerTable::Rows(rows)) => rows.iter_mut().find(|r| r.layer_id == id).unwrap(),
        other => panic!("no rows: {other:?}"),
    }
}

/// The `pcb.pad_layer_table_unmatched` details of converting `doc`, and
/// the pad's sizes by layer.
fn unmatched(doc: &PcbDoc) -> (Vec<serde_json::Value>, Option<LayerSizes<Point>>) {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    let items = (report.items().iter())
        .filter(|i| i.code == "pcb.pad_layer_table_unmatched")
        .map(|i| i.detail.clone())
        .collect();
    (items, board.footprints[0].pads[0].layer_sizes.clone())
}

/// Rows that agree with the sizes say nothing, whatever their order; the
/// base row, the mask and paste rows and the round rows' corners are not
/// compared.
#[test]
fn matching_rows_say_nothing() {
    for n in [0, 2, 4] {
        let (items, _) = unmatched(&full_stack_board(n));
        assert!(items.is_empty(), "{n}: {items:?}");
    }
}

/// A row of another size names the pad, the layer and both values; the
/// pad keeps its slot's size.
#[test]
fn a_row_of_another_size_is_reported_and_the_slot_kept() {
    let mut doc = full_stack_board(2);
    row_mut(&mut doc, mid(2)).size = Pt::new(45.0, 40.0);
    let (items, sizes) = unmatched(&doc);
    assert_eq!(items.len(), 1, "{items:?}");
    let item = &items[0];
    assert_eq!(item["pad"], "1");
    assert_eq!(item["layer"], "Mid 2");
    assert_eq!(item["why"], "row_differs");
    assert_eq!(item["differs"], serde_json::json!(["size"]));
    assert_eq!(item["sizes"]["size_mm"], serde_json::json!([1.016, 1.016]));
    assert_eq!(item["row"]["size_mm"], serde_json::json!([1.143, 1.016]));
    // The slots stay the source: the same sizes as with no table.
    doc.primitives.pads[0].layer_table = None;
    assert_eq!(sizes, unmatched(&doc).1);
}

/// A row of another shape is reported, on top and bottom too.
#[test]
fn a_row_of_another_shape_is_reported() {
    let mut doc = full_stack_board(0);
    row_mut(&mut doc, BOTTOM).shape = 2;
    let (items, _) = unmatched(&doc);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["layer"], "bottom");
    assert_eq!(items[0]["differs"], serde_json::json!(["shape"]));
    assert_eq!(items[0]["sizes"]["shape"], 1);
    assert_eq!(items[0]["row"]["shape"], 2);
}

/// The corner is compared on a rounded rectangle only: a round pad's rows
/// hold 50 where its per-layer corners hold 0, and say nothing; a rounded
/// rectangle's row of another corner is reported with both corners.
#[test]
fn only_a_rounded_rectangles_corner_is_compared() {
    let mut doc = full_stack_board(0);
    row_mut(&mut doc, BOTTOM).corner_pct = 50;
    assert!(unmatched(&doc).0.is_empty());

    let rounded = |top_row_corner: u16| {
        let mut doc = full_stack_board(0);
        let pad = &mut doc.primitives.pads[0];
        pad.shape_codes = [9, 1, 9];
        let layers = pad.layers.as_mut().unwrap();
        layers.corner_radii[0] = 25;
        layers.corner_radii[31] = 25;
        for id in [TOP, BOTTOM] {
            let r = row_mut(&mut doc, id);
            (r.shape, r.corner_pct) = (9, 25);
        }
        row_mut(&mut doc, TOP).corner_pct = top_row_corner;
        unmatched(&doc).0
    };
    assert!(rounded(25).is_empty());
    let items = rounded(40);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["layer"], "top");
    assert_eq!(items[0]["differs"], serde_json::json!(["corner"]));
    assert_eq!(items[0]["sizes"]["corner_pct"], 25);
    assert_eq!(items[0]["row"]["corner_pct"], 40);
}

/// A row for a mid layer the board does not have is not compared: its
/// slot and row may hold leftovers.
#[test]
fn a_row_for_a_layer_not_in_the_stack_is_not_compared() {
    let mut doc = full_stack_board(2);
    row_mut(&mut doc, mid(3)).size = Pt::new(99.0, 99.0);
    row_mut(&mut doc, mid(30)).shape = 2;
    assert!(unmatched(&doc).0.is_empty());
}

/// Rows are found by their layer id, not their place: in a table stored
/// backwards, the differing row is still named by its own layer, and a
/// stack in another order looks each layer up the same way.
#[test]
fn rows_are_found_by_layer_id_not_order() {
    let mut doc = full_stack_board(4);
    let stack = [
        Layer::TOP,
        Layer(4),
        Layer(5),
        Layer(3),
        Layer(2),
        Layer::BOTTOM,
    ];
    doc.board.copper_stack = stack.into_iter().map(|l| (l, String::new())).collect();
    if let Some(PadLayerTable::Rows(rows)) = doc.primitives.pads[0].layer_table.as_mut() {
        rows.reverse();
    }
    row_mut(&mut doc, mid(4)).size = Pt::new(41.0, 41.0);
    let (items, _) = unmatched(&doc);
    let layers: Vec<_> = items.iter().map(|i| i["layer"].clone()).collect();
    assert_eq!(layers, [serde_json::json!("Mid 4")]);
}

/// A table that does not read is reported once and not compared; the pad
/// keeps its sizes. A pad with no table, no rows or no row for a layer
/// says nothing.
#[test]
fn a_short_or_odd_table_is_reported_not_compared() {
    let reference = unmatched(&full_stack_board(2)).1;
    let odd = [
        (PadLayerTable::HeaderShort { len: 630 }, "table_short"),
        (
            PadLayerTable::StrideShort {
                count: 37,
                stride: 9,
            },
            "stride_short",
        ),
        (
            PadLayerTable::RowsPastEnd {
                count: 37,
                stride: 15,
                len: 900,
            },
            "rows_past_end",
        ),
    ];
    for (table, why) in odd {
        let mut doc = full_stack_board(2);
        doc.primitives.pads[0].layer_table = Some(table);
        let (items, sizes) = unmatched(&doc);
        assert_eq!(items.len(), 1, "{why}: {items:?}");
        assert_eq!(items[0]["why"], why);
        assert_eq!(items[0]["pad"], "1");
        assert_eq!(sizes, reference, "{why}");
    }
    let quiet = [
        None,
        Some(PadLayerTable::Rows(Vec::new())),
        Some(PadLayerTable::Rows(vec![row(BASE, 1, 60.0, 0)])),
    ];
    for table in quiet {
        let mut doc = full_stack_board(2);
        doc.primitives.pads[0].layer_table = table.clone();
        assert!(unmatched(&doc).0.is_empty(), "{table:?}");
    }
}

/// Only a full-stack pad's table is compared: a top-middle-bottom pad's
/// differing row says nothing here.
#[test]
fn only_a_full_stack_pads_table_is_compared() {
    let mut doc = full_stack_board(2);
    doc.primitives.pads[0].stack_mode = PadStackMode::TopMiddleBottom;
    row_mut(&mut doc, TOP).size = Pt::new(50.0, 50.0);
    assert!(unmatched(&doc).0.is_empty());
}

/// Review: code 4 with no corner is round on the stored side, and a row
/// is a rounded rectangle by its code alone, so a round pad stored as
/// code 4 (corner 0) against round rows, or a code 4 row holding the
/// round rows' corner of 50, says nothing.
#[test]
fn code_4_reads_as_the_face_rule_on_both_sides() {
    let mut doc = full_stack_board(2);
    doc.primitives.pads[0].shape_codes = [4, 4, 4];
    doc.primitives.pads[0].layers.as_mut().unwrap().mid_shapes = vec![4; 29];
    assert!(unmatched(&doc).0.is_empty());

    let mut doc = full_stack_board(2);
    let r = row_mut(&mut doc, TOP);
    (r.shape, r.corner_pct) = (4, 50);
    assert!(unmatched(&doc).0.is_empty());
}

/// Review: a zero slot on a present mid layer takes the mid size (#161),
/// so its row is compared with the mid size, not with 0 x 0.
#[test]
fn a_zero_slot_is_compared_with_the_mid_size_it_takes() {
    let mut doc = full_stack_board(2);
    doc.primitives.pads[0].layers.as_mut().unwrap().mid_sizes[0] = Pt::new(0.0, 0.0);
    row_mut(&mut doc, mid(2)).size = Pt::new(30.0, 30.0);
    assert!(unmatched(&doc).0.is_empty());

    row_mut(&mut doc, mid(2)).size = Pt::new(0.0, 0.0);
    let (items, _) = unmatched(&doc);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["layer"], "Mid 2");
    assert_eq!(
        items[0]["sizes"]["size_mm"],
        serde_json::json!([0.762, 0.762])
    );
}

/// Review: a pad whose geometry block does not read whole is reported by
/// `pcb.pad_layer_block_unread`, and its table is not compared.
#[test]
fn an_unread_geometry_block_is_not_compared() {
    let mut doc = full_stack_board(2);
    doc.primitives.pads[0].size_and_shape_unread = true;
    row_mut(&mut doc, TOP).size = Pt::new(50.0, 50.0);
    assert!(unmatched(&doc).0.is_empty());
}
