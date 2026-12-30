//! A full-stack pad's per-layer table checked against its sizes (#162):
//! the table at the tail of the per-layer block stores each layer's size,
//! shape and corner a second time. The pad's copper comes from the main
//! block and the slots (`pad_layer_sizes`); a table row that disagrees on
//! a layer of the board's stack is reported. The mapping is in
//! `docs/CONVERSION.md`, "Pad per-layer table".

use altium_format::pcb::{self as apcb, PadLayerTable, PadTableRow};
use altium_format::sch::Pt;

use crate::report::Report;
use crate::units::mm;

const UNMATCHED: &str = "pcb.pad_layer_table_unmatched";

/// The saved id of signal layer 0: Top is 1, Mid n is `n + 1`.
const SIGNAL_SAVED_BASE: u32 = 0x0100_0000;

/// The saved id of Bottom.
const BOTTOM_SAVED: u32 = 0x0100_FFFF;

/// The shape code of a rounded rectangle, in a row or a slot.
const ROUNDED: u8 = 9;

/// The shape code of a round face.
const ROUND: u8 = 1;

/// The main shape code that is a rounded rectangle when it has a corner.
const ROUNDED_BY_CORNER: u8 = 4;

/// The per-layer index of the bottom face.
const BOTTOM_INDEX: usize = 31;

/// Report full-stack pad `pad`'s per-layer table where it does not match
/// the sizes the pad takes: each layer of `stack` (the board's copper
/// stack, token and source layer) that is Top, Mid 1 to Mid 30 or Bottom
/// is looked up by its layer id, and a row whose size, shape or (on a
/// rounded rectangle) corner differs from the main block or slot for that
/// layer is reported once per layer. A table that does not read is
/// reported once. The slots stay the source of the copper; a pad with no
/// table, no slots (`pcb.pad_layer_size_dropped`'s), a geometry block that
/// does not read whole (`pcb.pad_layer_block_unread`'s), or no row for a
/// layer says nothing here.
pub(crate) fn report_layer_table(
    pad: &apcb::Pad,
    stack: &[(&str, apcb::Layer)],
    report: &mut Report,
) {
    if pad.size_and_shape_unread {
        return;
    }
    let (Some(table), Some(slots)) = (&pad.layer_table, &pad.layers) else {
        return;
    };
    if !matches!(table, PadLayerTable::Rows(_)) {
        report_odd(pad, table, report);
        return;
    }
    for &(_, layer) in stack {
        let Some(stored) = stored(pad, slots, layer) else {
            continue;
        };
        if let Some(row) = table.row(stored.id) {
            compare(pad, &stored, row, report);
        }
    }
}

/// A layer's size, shape and corner as the main block and slots store
/// them, with its row id and its name for a report.
struct Stored {
    id: u32,
    label: String,
    size: Pt,
    shape: u8,
    /// Whether the face is a rounded rectangle (the face rule of
    /// `docs/FORMAT_NOTES.md`, "Pad shapes and corners").
    rounded: bool,
    corner: u8,
}

/// What the conversion takes from the main block and slots for copper
/// layer `layer`: Top and Bottom from the main block, Mid 1 the main mid,
/// Mid n (2 to 30) slot n - 2, or the main mid where that slot is 0 x 0
/// (#161, reported as `zero_slot`). `None` for a plane or a mid layer past
/// Mid 30: no slot holds those.
fn stored(pad: &apcb::Pad, slots: &apcb::PadLayers, layer: apcb::Layer) -> Option<Stored> {
    let (id, label, index, size, code) = if layer == apcb::Layer::TOP {
        (
            SIGNAL_SAVED_BASE + 1,
            "top".to_string(),
            0,
            pad.size_top,
            pad.shape_codes[0],
        )
    } else if layer == apcb::Layer::BOTTOM {
        (
            BOTTOM_SAVED,
            "bottom".to_string(),
            BOTTOM_INDEX,
            pad.size_bottom,
            pad.shape_codes[2],
        )
    } else {
        let n = layer.mid()?;
        let (size, code) = if n == 1 {
            (pad.size_mid, pad.shape_codes[1])
        } else {
            let k = usize::from(n) - 2;
            let slot = *slots.mid_sizes.get(k)?;
            if slot.x == 0.0 && slot.y == 0.0 {
                (pad.size_mid, pad.shape_codes[1])
            } else {
                (slot, *slots.mid_shapes.get(k)?)
            }
        };
        let id = SIGNAL_SAVED_BASE + u32::from(n) + 1;
        (id, format!("Mid {n}"), usize::from(n), size, code)
    };
    let corner = slots.corner_radii.get(index).copied().unwrap_or(0);
    let alt_rounded = (slots.shapes.as_ref()).is_some_and(|s| s.get(index) == Some(&ROUNDED));
    let rounded = alt_rounded || code == ROUNDED || (code == ROUNDED_BY_CORNER && corner > 0);
    Some(Stored {
        id,
        label,
        size,
        shape: shape_key(code, rounded),
        rounded,
        corner,
    })
}

/// Shape code `code` as compared: 9 for a rounded rectangle, code 4 that
/// is not one round (1), as the face rule reads it.
fn shape_key(code: u8, rounded: bool) -> u8 {
    match code {
        _ if rounded => ROUNDED,
        ROUNDED_BY_CORNER => ROUND,
        other => other,
    }
}

/// Report `row` when its size, shape or, on a rounded rectangle both
/// stores agree on, corner differs from `stored`.
fn compare(pad: &apcb::Pad, stored: &Stored, row: &PadTableRow, report: &mut Report) {
    // A row is a rounded rectangle by its code alone: round pads' rows
    // hold a corner (50) too.
    let row_rounded = row.shape == ROUNDED;
    let row_shape = shape_key(row.shape, row_rounded);
    let mut differs = Vec::new();
    if row.size != stored.size {
        differs.push("size");
    }
    if row_shape != stored.shape {
        differs.push("shape");
    }
    // On a round pad the rows hold a corner the per-layer corners do not:
    // only a rounded rectangle's corner is compared.
    let corners = stored.rounded && row_rounded;
    if corners && row.corner_pct != u16::from(stored.corner) {
        differs.push("corner");
    }
    if differs.is_empty() {
        return;
    }
    let text = |size: Pt, shape: u8, corner: Option<u16>| {
        let corner = corner.map_or_else(String::new, |c| format!(", corner {c} %"));
        format!("{} x {} mm, shape {shape}{corner}", mm(size.x), mm(size.y))
    };
    let corner_of = |c: u16| corners.then_some(c);
    let given = text(row.size, row_shape, corner_of(row.corner_pct));
    let stored_corner = corner_of(u16::from(stored.corner));
    let kept = text(stored.size, stored.shape, stored_corner);
    let mut detail = serde_json::json!({
        "pad": pad.name,
        "layer": stored.label,
        "why": "row_differs",
        "differs": differs,
        "sizes": { "size_mm": [mm(stored.size.x), mm(stored.size.y)], "shape": stored.shape },
        "row": { "size_mm": [mm(row.size.x), mm(row.size.y)], "shape": row_shape },
    });
    if corners {
        detail["sizes"]["corner_pct"] = stored.corner.into();
        detail["row"]["corner_pct"] = row.corner_pct.into();
    }
    report.warn_detail(
        UNMATCHED,
        format!(
            "pad {}: its per-layer table gives {} {given} where its sizes give {kept}; the sizes are used",
            pad.name, stored.label
        ),
        detail,
    );
}

/// Report a per-layer table that does not read: it is not compared.
fn report_odd(pad: &apcb::Pad, table: &PadLayerTable, report: &mut Report) {
    let (why, what) = match *table {
        PadLayerTable::HeaderShort { len } => (
            "table_short",
            format!("the block ends at {len} bytes, inside the row count and stride"),
        ),
        PadLayerTable::StrideShort { count, stride } => (
            "stride_short",
            format!("{count} rows of {stride} bytes, shorter than a row"),
        ),
        PadLayerTable::RowsPastEnd { count, stride, len } => (
            "rows_past_end",
            format!("{count} rows of {stride} bytes run past the block's {len} bytes"),
        ),
        PadLayerTable::Rows(_) => return,
    };
    report.warn_detail(
        UNMATCHED,
        format!(
            "pad {}: its per-layer table does not read ({what}), so it is not compared with its sizes; the sizes are used",
            pad.name
        ),
        serde_json::json!({ "pad": pad.name, "why": why }),
    );
}

#[cfg(test)]
#[path = "pad_layer_table_tests.rs"]
mod tests;
