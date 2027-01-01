//! A pad's per-layer row table (#162): the tail of its per-layer block,
//! after the 596-byte geometry part and the 32-byte removed-ring map. Each
//! row gives one layer's shape, size and corner, keyed by the layer's
//! saved id. Layout: `docs/FORMAT_NOTES.md`, "Full stack per-layer table".

use crate::sch::Pt;

/// Where the table's row count sits in the per-layer block.
pub const PAD_TABLE_AT: usize = 628;

/// Where the rows start: after the row count and the row stride.
const ROWS_AT: usize = 636;

/// The bytes of a row that are read; a longer stride's extra bytes are not.
pub const PAD_TABLE_ROW_LEN: usize = 15;

/// One row of a pad's per-layer table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadTableRow {
    /// The layer's saved id: (family << 16) | code, so 0x01000001 Top,
    /// 0x01000000 + n + 1 Mid n, 0x0100FFFF Bottom.
    pub layer_id: u32,
    /// The shape code, numbered as the main block's.
    pub shape: u8,
    /// The size in mils.
    pub size: Pt,
    /// The corner radius, percent of the shorter side's half.
    pub corner_pct: u16,
}

/// A pad's per-layer table, or why it does not read.
#[derive(Debug, Clone, PartialEq)]
pub enum PadLayerTable {
    /// The rows, in stored order (not the layer order).
    Rows(Vec<PadTableRow>),
    /// The block ends inside the row count or the row stride.
    HeaderShort { len: usize },
    /// A stride shorter than a row.
    StrideShort { count: u32, stride: u32 },
    /// `count` rows of `stride` bytes run past the block's end.
    RowsPastEnd { count: u32, stride: u32, len: usize },
}

impl PadLayerTable {
    /// The first row for saved layer id `id`, when the table reads.
    pub fn row(&self, id: u32) -> Option<&PadTableRow> {
        match self {
            Self::Rows(rows) => rows.iter().find(|r| r.layer_id == id),
            _ => None,
        }
    }
}

/// The per-layer table at the tail of per-layer block `block`; `None` when
/// the block ends at or before [`PAD_TABLE_AT`]. A table with no rows reads
/// as no rows, whatever its stride.
pub(crate) fn layer_table(block: &[u8]) -> Option<PadLayerTable> {
    let len = block.len();
    if len <= PAD_TABLE_AT {
        return None;
    }
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(block.get(at..at + 4)?.try_into().ok()?))
    };
    let (Some(count), Some(stride)) = (u32_at(PAD_TABLE_AT), u32_at(PAD_TABLE_AT + 4)) else {
        return Some(PadLayerTable::HeaderShort { len });
    };
    if count == 0 {
        return Some(PadLayerTable::Rows(Vec::new()));
    }
    if (stride as usize) < PAD_TABLE_ROW_LEN {
        return Some(PadLayerTable::StrideShort { count, stride });
    }
    let past_end = || PadLayerTable::RowsPastEnd { count, stride, len };
    let Some(end) = (count as usize)
        .checked_mul(stride as usize)
        .and_then(|n| n.checked_add(ROWS_AT))
    else {
        return Some(past_end());
    };
    if end > len {
        return Some(past_end());
    }
    let rows = block[ROWS_AT..end]
        .chunks_exact(stride as usize)
        .map(|r| row(&r[..PAD_TABLE_ROW_LEN]))
        .collect();
    Some(PadLayerTable::Rows(rows))
}

/// One row's first [`PAD_TABLE_ROW_LEN`] bytes.
fn row(r: &[u8]) -> PadTableRow {
    let u16_at = |at: usize| u16::from_le_bytes([r[at], r[at + 1]]);
    let i32_at = |at: usize| i32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
    let coord = |at: usize| f64::from(i32_at(at)) / 10_000.0;
    PadTableRow {
        layer_id: (u32::from(u16_at(2)) << 16) | u32::from(u16_at(0)),
        shape: r[4],
        size: Pt::new(coord(5), coord(9)),
        corner_pct: u16_at(13),
    }
}

#[cfg(test)]
#[path = "pad_table_tests.rs"]
mod tests;
