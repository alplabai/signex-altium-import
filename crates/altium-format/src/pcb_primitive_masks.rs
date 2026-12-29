//! A board's per-primitive solder mask and paste settings
//! (`ExtendedPrimitiveInformation/Data`, #132): which tracks, arcs, fills
//! and regions open the mask or paste over their copper, and by how much.
//! Layout and what is proven: `docs/FORMAT_NOTES.md`, "Primitive mask and
//! paste openings".

use crate::params::Params;

/// The most mask records read from one board; past it the walk stops as
/// for a stream cut short.
pub const MAX_RECORDS: usize = 100_000;

/// The kind of primitive a record names (`PRIMITIVEOBJECTID`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MaskPrimitive {
    Track,
    Arc,
    Fill,
    Region,
    Polygon,
    /// Any other name, as written.
    Other(String),
}

impl MaskPrimitive {
    fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_uppercase().as_str() {
            "TRACK" => Self::Track,
            "ARC" => Self::Arc,
            "FILL" => Self::Fill,
            "REGION" => Self::Region,
            "POLYGON" => Self::Polygon,
            _ => Self::Other(name.trim().to_string()),
        }
    }
}

/// How one side (solder mask or paste) opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MaskMode {
    /// No opening: `None`, empty, missing or any other text.
    None,
    /// By the board's expansion rule for that side.
    Rule,
    /// By the record's own length, in mils (signed); `None` when the length
    /// does not read.
    Manual(Option<f64>),
}

impl MaskMode {
    /// The mode `mode_key` states, with `length_key` for a manual one. The
    /// mode text is matched exactly.
    fn of(p: &Params, mode_key: &str, length_key: &str) -> Self {
        match p.str(mode_key) {
            "Rule" => Self::Rule,
            "Manual" => Self::Manual(manual_length(p.str(length_key))),
            _ => Self::None,
        }
    }

    /// Whether this side opens at all.
    pub fn opens(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// A manual length: a decimal number of mils with an optional `mil`
/// suffix, kept to the file's unit (1/10000 mil).
fn manual_length(raw: &str) -> Option<f64> {
    let t = raw.trim();
    let number = match t.len().checked_sub(3) {
        Some(cut) if t.is_char_boundary(cut) && t[cut..].eq_ignore_ascii_case("mil") => &t[..cut],
        _ => t,
    };
    (number.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map(|mils| (mils * 10_000.0).round() / 10_000.0)
}

/// One mask record.
#[derive(Debug, Clone, PartialEq)]
pub struct PrimitiveMask {
    pub primitive: MaskPrimitive,
    /// The primitive's place in its own stream, from 0; `None` when it does
    /// not read.
    pub index: Option<usize>,
    pub solder: MaskMode,
    pub paste: MaskMode,
}

/// A board's mask records, and whether the stream was cut short (a record
/// whose length runs past the end, or one past [`MAX_RECORDS`], stops the
/// walk).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrimitiveMasks {
    pub records: Vec<PrimitiveMask>,
    pub cut_short: bool,
}

/// Read `ExtendedPrimitiveInformation/Data` as the container gave it: no
/// stream, or one that does not read, is no records (the latter marked cut
/// short). Records whose `TYPE` is not `Mask` are left out.
pub fn primitive_masks_read(read: crate::error::Result<Option<Vec<u8>>>) -> PrimitiveMasks {
    match read {
        Ok(Some(data)) => primitive_masks(&data),
        Ok(None) => PrimitiveMasks::default(),
        Err(_) => PrimitiveMasks {
            records: Vec::new(),
            cut_short: true,
        },
    }
}

/// The mask records of the stream's bytes: each record a u32
/// little-endian length, then that many bytes of `|KEY=VALUE` text.
pub fn primitive_masks(data: &[u8]) -> PrimitiveMasks {
    let mut out = PrimitiveMasks::default();
    let mut at = 0usize;
    while data.len() - at >= 4 {
        if out.records.len() >= MAX_RECORDS {
            out.cut_short = true;
            break;
        }
        let mut len = [0u8; 4];
        len.copy_from_slice(&data[at..at + 4]);
        let n = u32::from_le_bytes(len) as usize;
        at += 4;
        let Some(body) = data.get(at..at.saturating_add(n)) else {
            out.cut_short = true;
            break;
        };
        at += n;
        let p = Params::parse(body);
        if !p.str("TYPE").trim().eq_ignore_ascii_case("Mask") {
            continue;
        }
        out.records.push(PrimitiveMask {
            primitive: MaskPrimitive::from_name(p.str("PRIMITIVEOBJECTID")),
            index: p
                .i64("PRIMITIVEINDEX")
                .and_then(|i| usize::try_from(i).ok()),
            solder: MaskMode::of(&p, "SOLDERMASKEXPANSIONMODE", "SOLDERMASKEXPANSION_MANUAL"),
            paste: MaskMode::of(&p, "PASTEMASKEXPANSIONMODE", "PASTEMASKEXPANSION_MANUAL"),
        });
    }
    out
}

#[cfg(test)]
#[path = "pcb_primitive_masks_tests.rs"]
mod tests;
