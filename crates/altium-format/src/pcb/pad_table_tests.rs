//! #162: a pad's per-layer row table at the tail of its per-layer block.

use super::*;

/// A per-layer block of `PAD_TABLE_AT` zero bytes, then the count, the
/// stride and `rows` (id, shape, x, y in 1/10000 mil, corner), each padded
/// to `stride` bytes.
fn block(count: u32, stride: u32, rows: &[(u32, u8, i32, i32, u16)]) -> Vec<u8> {
    let mut b = vec![0u8; PAD_TABLE_AT];
    b.extend(count.to_le_bytes());
    b.extend(stride.to_le_bytes());
    for &(id, shape, x, y, corner) in rows {
        let at = b.len();
        b.extend(((id & 0xFFFF) as u16).to_le_bytes());
        b.extend(((id >> 16) as u16).to_le_bytes());
        b.push(shape);
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b.extend(corner.to_le_bytes());
        b.resize(at + stride as usize, 0xAA);
    }
    b
}

#[test]
fn rows_read_by_layer_id_whatever_their_order() {
    let rows = [
        (0x0180_0004, 1, 600_000, 600_000, 0),
        (0x0100_0002, 1, 300_000, 310_000, 50),
        (0x0100_0001, 9, 240_000, 250_000, 25),
        (0x0100_FFFF, 1, 240_000, 240_000, 0),
    ];
    let table = layer_table(&block(4, 15, &rows)).expect("a table");
    let mid_1 = table.row(0x0100_0002).expect("Mid 1");
    assert_eq!(mid_1.size, Pt::new(30.0, 31.0));
    assert_eq!((mid_1.shape, mid_1.corner_pct), (1, 50));
    let top = table.row(0x0100_0001).expect("Top");
    assert_eq!((top.shape, top.size.x, top.corner_pct), (9, 24.0, 25));
    assert_eq!(table.row(0x0100_FFFF).expect("Bottom").size.y, 24.0);
    assert_eq!(table.row(0x0100_0003), None);
}

#[test]
fn a_longer_stride_reads_its_first_fifteen_bytes() {
    let rows = [
        (0x0100_0001, 1, 100_000, 100_000, 0),
        (0x0100_FFFF, 2, 200_000, 100_000, 0),
    ];
    let table = layer_table(&block(2, 20, &rows)).expect("a table");
    assert_eq!(table.row(0x0100_FFFF).expect("Bottom").shape, 2);
    assert_eq!(table.row(0x0100_FFFF).expect("Bottom").size.x, 20.0);
}

#[test]
fn a_block_that_ends_before_the_table_has_none() {
    assert_eq!(layer_table(&[]), None);
    assert_eq!(layer_table(&vec![0u8; PAD_TABLE_AT]), None);
}

#[test]
fn a_short_or_odd_table_says_why() {
    let rows = [(0x0100_0001, 1, 1, 1, 0), (0x0100_FFFF, 1, 1, 1, 0)];
    let full = block(2, 15, &rows);
    let len = PAD_TABLE_AT + 6;
    assert_eq!(
        layer_table(&full[..len]),
        Some(PadLayerTable::HeaderShort { len })
    );
    assert_eq!(
        layer_table(&full[..full.len() - 1]),
        Some(PadLayerTable::RowsPastEnd {
            count: 2,
            stride: 15,
            len: full.len() - 1,
        })
    );
    assert_eq!(
        layer_table(&block(2, 14, &[])),
        Some(PadLayerTable::StrideShort {
            count: 2,
            stride: 14
        })
    );
    // A count whose rows overflow is past the end, not a panic.
    assert!(matches!(
        layer_table(&block(u32::MAX, u32::MAX, &[])),
        Some(PadLayerTable::RowsPastEnd { .. })
    ));
    // No rows: nothing to read, whatever the stride.
    assert_eq!(
        layer_table(&block(0, 0, &[])),
        Some(PadLayerTable::Rows(Vec::new()))
    );
}
