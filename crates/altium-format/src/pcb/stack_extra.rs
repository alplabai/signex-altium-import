//! Two parts of the layer stack beyond its rows (#86): the drill pairs a
//! via on a placeholder byte is resolved against, and the embedded stack
//! description (`V9_STACKCUSTOMDATA`), checked against the rows. Layout:
//! `docs/FORMAT_NOTES.md`, "Layer stack".

use std::io::Read;

use super::layer_ids::{MID_PLACEHOLDER, PLANE_PLACEHOLDER};
use super::{Layer, StackRow};
use crate::params::Params;

/// One drill pair: a via span the board defines (`LAYERPAIR<k>LOW` /
/// `HIGH`), its ends as copper layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrillPair {
    pub index: u32,
    pub low: Layer,
    pub high: Layer,
}

impl Layer {
    /// A copper layer of any number by its drill-pair token: `TOP`,
    /// `BOTTOM`, `MID<n>`, `PLANE<n>` (Mid 31 and up and Plane 17 and up
    /// by saved id).
    pub fn from_copper_token(token: &str) -> Option<Layer> {
        let t = token.trim().to_ascii_uppercase();
        let num = |prefix: &str| {
            let rest = t.strip_prefix(prefix)?;
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rest.parse::<u32>().ok().filter(|&n| n >= 1)
        };
        match t.as_str() {
            "TOP" => Some(Self::TOP),
            "BOTTOM" => Some(Self::BOTTOM),
            _ => {
                if let Some(m) = num("MID") {
                    // Mid m is saved id 0x01000000 + m + 1 (1..30 by byte).
                    return Layer::of_saved_id(0x0100_0001 + m);
                }
                let k = num("PLANE")?;
                Layer::of_saved_id(0x0101_0000 + k)
            }
        }
    }
}

/// Every drill pair the header defines whose two ends read as copper
/// layers, by ascending k.
pub fn drill_pairs(p: &Params) -> Vec<DrillPair> {
    let mut found: Vec<DrillPair> = Vec::new();
    for (key, value) in p.iter() {
        let upper = key.to_ascii_uppercase();
        let Some(rest) = upper.strip_prefix("LAYERPAIR") else {
            continue;
        };
        let Some(k) = rest.strip_suffix("LOW") else {
            continue;
        };
        let Ok(index) = k.parse::<u32>() else {
            continue;
        };
        let high = p.str(&format!("LAYERPAIR{index}HIGH"));
        if let (Some(low), Some(high)) = (
            Layer::from_copper_token(value),
            Layer::from_copper_token(high),
        ) {
            found.push(DrillPair { index, low, high });
        }
    }
    found.sort_by_key(|d| d.index);
    found.dedup_by_key(|d| d.index);
    found
}

/// How a via's span reads once its placeholder ends are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViaSpan {
    /// No end is a placeholder byte: the bytes are the span.
    Bytes,
    /// Exactly one drill pair fits: its ends, provisional.
    Resolved(DrillPair),
    /// Two or more drill pairs fit: the bytes are kept.
    Ambiguous(Vec<DrillPair>),
    /// No drill pair fits: the bytes are kept.
    Unmatched,
}

/// Whether layer `l` is what placeholder end `byte` may stand for: Mid 30
/// or a mid layer past it for byte 31, Plane 16 or a plane past it for
/// byte 54; any other byte stands for itself.
fn may_be(byte: Layer, l: Layer) -> bool {
    match byte.0 {
        MID_PLACEHOLDER => l == byte || l.mid_past_byte().is_some(),
        PLANE_PLACEHOLDER => l == byte || l.plane_past_byte().is_some(),
        _ => l == byte,
    }
}

fn is_placeholder(l: Layer) -> bool {
    matches!(l.0, MID_PLACEHOLDER | PLANE_PLACEHOLDER)
}

/// Resolve a via from `start` to `end` (legacy bytes) against the board's
/// drill pairs (#86): only a via with a placeholder end (31 or 54) is
/// resolved; a pair fits when each via end may stand for one pair end,
/// either way round.
pub fn resolve_via(start: Layer, end: Layer, pairs: &[DrillPair]) -> ViaSpan {
    if !is_placeholder(start) && !is_placeholder(end) {
        return ViaSpan::Bytes;
    }
    let fits: Vec<DrillPair> = (pairs.iter())
        .filter(|d| {
            (may_be(start, d.low) && may_be(end, d.high))
                || (may_be(start, d.high) && may_be(end, d.low))
        })
        .copied()
        .collect();
    match fits.as_slice() {
        [] => ViaSpan::Unmatched,
        [one] => ViaSpan::Resolved(*one),
        _ => ViaSpan::Ambiguous(fits),
    }
}

/// The most an embedded stack description may inflate to.
const MAX_CUSTOM_DATA: u64 = 16 << 20;

/// Check the embedded stack description against the V9 `rows` whose row
/// GUIDs are `guids` (in row order): it must decode (base64, then zlib),
/// and name each row's GUID, in order. It adds no layer and changes no
/// order: the rows are authoritative. `Some(note)` when it does not
/// decode or does not match; `None` when it does, or there is none.
pub fn check_custom_data(p: &Params, guids: &[String]) -> Option<String> {
    let raw = p.get("V9_STACKCUSTOMDATA")?.trim();
    if raw.is_empty() {
        return None;
    }
    let Some(bytes) = base64(raw) else {
        return Some("the embedded stack description is no base64 text; it is not read".into());
    };
    let mut text = Vec::new();
    let read = flate2::read::ZlibDecoder::new(bytes.as_slice())
        .take(MAX_CUSTOM_DATA)
        .read_to_end(&mut text);
    if read.is_err() {
        return Some("the embedded stack description does not inflate; it is not read".into());
    }
    let text = String::from_utf8_lossy(&text).to_ascii_lowercase();
    let mut at = 0;
    for g in guids {
        let id = g
            .trim()
            .trim_start_matches('{')
            .trim_end_matches('}')
            .to_ascii_lowercase();
        if id.is_empty() {
            continue;
        }
        match text[at..].find(&id) {
            Some(i) => at += i + id.len(),
            None => {
                return Some(
                    "the embedded stack description does not name the stack rows in their order; the rows are used".into(),
                );
            }
        }
    }
    None
}

/// The row GUIDs of a V9 stack, in row order.
pub(super) fn row_guids(rows: &[StackRow]) -> Vec<String> {
    rows.iter().map(|r| r.guid.clone()).collect()
}

/// Standard base64 (with or without padding; whitespace ignored).
fn base64(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        Some(u32::from(v))
    };
    let digits: Vec<u8> = (text.bytes())
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let body = digits
        .strip_suffix(b"==")
        .or(digits.strip_suffix(b"="))
        .unwrap_or(&digits);
    if body.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    for chunk in body.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= value(c)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..chunk.len() - 1]);
    }
    Some(out)
}

#[cfg(test)]
#[path = "stack_extra_tests.rs"]
mod tests;
