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
                // Mid m is saved number m + 1 in the signal family, at most
                // 0xFFFE (0xFFFF is Bottom); Plane k is k, at most 0xFFFF.
                // Past those the number would name another layer.
                if let Some(m) = num("MID") {
                    let id = (m <= 0xFFFD)
                        .then(|| 0x0100_0001_u32.checked_add(m))
                        .flatten()?;
                    return Layer::of_saved_id(id);
                }
                let k = num("PLANE").filter(|&k| k <= 0xFFFF)?;
                Layer::of_saved_id(0x0101_0000_u32.checked_add(k)?)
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
        // Digits only (no sign); a leading zero would meet another index.
        let digits = !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit());
        if !digits || (k.len() > 1 && k.starts_with('0')) {
            continue;
        }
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
    /// Exactly one drill pair fits, and the bytes name no stack layer the
    /// via could span: the pair, and its ends in the via's own order
    /// (start, end), provisional.
    Resolved {
        pair: DrillPair,
        span: (Layer, Layer),
    },
    /// Two or more readings fit (drill pairs, or a pair and the bytes
    /// themselves): the bytes are kept. The pairs that fit.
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
/// drill pairs and its copper stack `stack` (#86). Only a via with a
/// placeholder end (31 or 54) is resolved. A pair fits when each via end
/// may stand for one pair end, either way round. The bytes themselves are
/// a reading too when each placeholder end's own layer (Mid 30, Plane 16)
/// is in the stack: then a pair that also fits makes the via ambiguous,
/// and it keeps its bytes.
pub fn resolve_via(start: Layer, end: Layer, pairs: &[DrillPair], stack: &[Layer]) -> ViaSpan {
    if !is_placeholder(start) && !is_placeholder(end) {
        return ViaSpan::Bytes;
    }
    let bytes = (start, end);
    let oriented = |d: &DrillPair| -> Option<(Layer, Layer)> {
        if may_be(start, d.low) && may_be(end, d.high) {
            Some((d.low, d.high))
        } else if may_be(start, d.high) && may_be(end, d.low) {
            Some((d.high, d.low))
        } else {
            None
        }
    };
    // A pair that is the bytes' own span is the bytes reading.
    let fits: Vec<(DrillPair, (Layer, Layer))> = (pairs.iter())
        .filter_map(|d| oriented(d).map(|s| (*d, s)))
        .filter(|(_, s)| *s != bytes)
        .collect();
    let in_stack = |l: Layer| !is_placeholder(l) || stack.contains(&l);
    let bytes_fit =
        (in_stack(start) && in_stack(end)) || pairs.iter().any(|d| oriented(d) == Some(bytes));
    match (fits.as_slice(), bytes_fit) {
        ([], true) => ViaSpan::Bytes,
        ([], false) => ViaSpan::Unmatched,
        ([(pair, span)], false) => ViaSpan::Resolved {
            pair: *pair,
            span: *span,
        },
        _ => ViaSpan::Ambiguous(fits.iter().map(|(d, _)| *d).collect()),
    }
}

/// The most an embedded stack description may inflate to.
const MAX_CUSTOM_DATA: u64 = 16 << 20;

/// The note when the embedded stack description names the rows in another
/// order: the rows are used, so nothing is lost (#116, reported as info).
pub const CUSTOM_DATA_ORDER_NOTE: &str =
    "the embedded stack description does not name the stack rows in their order; the rows are used";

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
    use base64::Engine as _;
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw) else {
        return Some("the embedded stack description is no base64 text; it is not read".into());
    };
    // One byte past the cap tells a description cut off at it.
    let mut text = Vec::new();
    let read = flate2::read::ZlibDecoder::new(bytes.as_slice())
        .take(MAX_CUSTOM_DATA + 1)
        .read_to_end(&mut text);
    if read.is_err() {
        return Some("the embedded stack description does not inflate; it is not read".into());
    }
    if text.len() as u64 > MAX_CUSTOM_DATA {
        return Some("the embedded stack description is larger than 16 MiB; it is not read".into());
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
        match find_token(&text, &id, at) {
            Some(end) => at = end,
            None => return Some(CUSTOM_DATA_ORDER_NOTE.into()),
        }
    }
    None
}

/// The row GUIDs of a V9 stack, in row order.
pub(super) fn row_guids(rows: &[StackRow]) -> Vec<String> {
    rows.iter().map(|r| r.guid.clone()).collect()
}

/// Whether `text` holds `id` as a whole token: not inside a longer id
/// (`aaaa-1` is not in `aaaa-10`). From `from`; the end of the match.
fn find_token(text: &str, id: &str, from: usize) -> Option<usize> {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let mut at = from;
    while let Some(i) = text[at..].find(id) {
        let start = at + i;
        let end = start + id.len();
        let before = text[..start].chars().next_back().is_some_and(part);
        let after = text[end..].chars().next().is_some_and(part);
        if !before && !after {
            return Some(end);
        }
        // Past the match's first char, which may be more than one byte.
        at = start + id.chars().next().map_or(1, char::len_utf8);
    }
    None
}

#[cfg(test)]
#[path = "stack_extra_tests.rs"]
mod tests;
