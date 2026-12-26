//! Board dimensions (#97): the `Dimensions6/Data` stream. Each record is a
//! kind byte, a byte kept unread, a `u32` length and that many bytes of
//! property text ending in a NUL. Layout and fields: `docs/FORMAT_NOTES.md`,
//! "Board dimensions". Lengths here are mils, angles degrees.

use crate::params::{Params, parse_length_mils};
use crate::pcb::Layer;
use crate::sch::Pt;

/// The most dimension records read from one board.
const MAX_RECORDS: usize = 100_000;

/// The most texts and references read from one record.
const MAX_ITEMS: usize = 256;

/// What a reference names, by its family.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RefObject {
    /// A free point.
    #[default]
    None,
    Arc,
    Pad,
    Track,
    Via,
    Text,
    Fill,
    Region,
    BoardOutline,
    /// A family this reader does not know, by its name or id.
    Other(String),
}

/// One measured point and the object it was taken from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DimRef {
    pub point: Pt,
    pub object: RefObject,
    /// The object's index in its family's stream, as saved.
    pub prim: Option<usize>,
    pub anchor: i64,
}

/// One placed text of a dimension.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DimText {
    pub at: Pt,
    pub angle: f64,
    pub mirror: bool,
}

/// One dimension record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dimension {
    /// `DIMENSIONKIND`, else the record's kind byte.
    pub kind: u8,
    /// The layer the first of `LAYER_V7`, `DIMENSIONLAYER_V7`, `V7_LAYER`,
    /// `DIMENSIONLAYER`, `LAYER` that parses names; `None` when none does.
    pub layer: Option<Layer>,
    /// The layer keys that parse name other layers than `layer` (a
    /// `MECHANICAL16` beside a token past 16 is the exact-layer form, not a
    /// disagreement).
    pub layer_disagrees: bool,
    /// The first non-empty layer token, for a report.
    pub layer_token: String,
    pub locked: bool,
    pub text_point: Option<Pt>,
    pub angle: f64,
    pub refs: Vec<DimRef>,
    pub texts: Vec<DimText>,
    pub arrow_size: Option<f64>,
    pub arrow_line_width: Option<f64>,
    pub line_width: Option<f64>,
    pub extension_offset: Option<f64>,
    pub extension_line_width: Option<f64>,
    pub extension_pick_gap: Option<f64>,
    pub text_gap: Option<f64>,
    pub text_height: Option<f64>,
    pub text_line_width: Option<f64>,
    pub precision: Option<i64>,
    pub unit: String,
    pub format: String,
    pub prefix: String,
    pub suffix: String,
    pub truetype: bool,
    pub bold: bool,
    pub italic: bool,
    pub text_position: String,
    pub arrow_position: String,
    pub arrow_length: Option<f64>,
    pub text_value: Option<f64>,
    pub text_override: Option<String>,
    /// Every pair as read, for keys not taken above.
    pub params: Params,
}

/// The dimension records of `data` (a missing stream has none). The walk
/// stops at a header past the end, keeping the records before it.
pub fn dimensions_read(data: Option<&[u8]>) -> Vec<Dimension> {
    let Some(data) = data else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut at = 0usize;
    while data.len().saturating_sub(at) >= 6 && out.len() < MAX_RECORDS {
        let kind_byte = data[at];
        let Ok(len) = <[u8; 4]>::try_from(&data[at + 2..at + 6]) else {
            break;
        };
        let len = u32::from_le_bytes(len) as usize;
        let Some(payload) = data.get(at + 6..).and_then(|rest| rest.get(..len)) else {
            break;
        };
        at += 6 + len;
        let end = payload
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(payload.len());
        out.push(dimension(kind_byte, &Params::parse(&payload[..end])));
    }
    out
}

/// A value with its `UNICODE__<KEY>` sideband applied: the sideband wins
/// when it has as many code units as the plain value has bytes.
fn text(p: &Params, key: &str) -> String {
    let plain = p.string(key);
    let side = p.get(&format!("UNICODE__{key}")).and_then(utf16_list);
    match side {
        Some(s) if s.encode_utf16().count() == plain.chars().count() => s,
        _ => plain,
    }
}

/// A comma-separated list of decimal UTF-16 code units, decoded.
fn utf16_list(v: &str) -> Option<String> {
    let units: Option<Vec<u16>> = v.split(',').map(|u| u.trim().parse().ok()).collect();
    String::from_utf16(&units?).ok()
}

fn mils(p: &Params, key: &str) -> Option<f64> {
    p.get(key)
        .and_then(parse_length_mils)
        .filter(|v| v.is_finite())
}

fn real(p: &Params, key: &str) -> Option<f64> {
    p.get(key)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

fn int(p: &Params, key: &str) -> Option<i64> {
    let v = p.get(key)?.trim();
    v.parse::<i64>().ok().or_else(|| {
        v.parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| f.trunc() as i64)
    })
}

fn boolean(p: &Params, key: &str) -> bool {
    p.get(key).is_some_and(|v| {
        matches!(
            v.trim().to_ascii_uppercase().as_str(),
            "TRUE" | "T" | "1" | "YES"
        )
    })
}

fn point(p: &Params, x: &str, y: &str) -> Option<Pt> {
    Some(Pt::new(mils(p, x)?, mils(p, y)?))
}

/// The prefix or suffix: the `<KEY>UNIV` list when it decodes, else the
/// plain copy with byte 0xFF (read as U+00FF) turned back into a space.
fn affix(p: &Params, key: &str) -> String {
    match p.get(&format!("{key}UNIV")).and_then(utf16_list) {
        Some(s) => s,
        None => text(p, key).replace('\u{ff}', " "),
    }
}

/// The layer, by the order the format's drawing uses, and whether the
/// keys disagree.
fn layer(p: &Params) -> (Option<Layer>, bool, String) {
    let keys = [
        "LAYER_V7",
        "DIMENSIONLAYER_V7",
        "V7_LAYER",
        "DIMENSIONLAYER",
        "LAYER",
    ];
    let tokens: Vec<&str> = (keys.iter())
        .filter_map(|k| p.get(k))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    let parsed: Vec<Layer> = tokens.iter().filter_map(|t| Layer::from_name(t)).collect();
    let Some(&first) = parsed.first() else {
        return (None, false, tokens.first().unwrap_or(&"").to_string());
    };
    let exact_form =
        |l: Layer| l.mechanical() == Some(16) && first.mechanical().is_some_and(|n| n > 16);
    let disagrees = parsed.iter().any(|&l| l != first && !exact_form(l));
    (
        Some(first),
        disagrees,
        tokens.first().unwrap_or(&"").to_string(),
    )
}

fn ref_object(p: &Params, i: usize) -> RefObject {
    let string = p.string(&format!("REFERENCE{i}OBJECTSTRING"));
    let by_name = match string.trim().to_ascii_lowercase().as_str() {
        "" => None,
        "noobject" => Some(RefObject::None),
        "arc" => Some(RefObject::Arc),
        "pad" => Some(RefObject::Pad),
        "track" => Some(RefObject::Track),
        "via" => Some(RefObject::Via),
        "text" => Some(RefObject::Text),
        "fill" => Some(RefObject::Fill),
        "polyregion" | "region" => Some(RefObject::Region),
        "boardoutline" => Some(RefObject::BoardOutline),
        other => Some(RefObject::Other(other.to_string())),
    };
    by_name.unwrap_or_else(|| match int(p, &format!("REFERENCE{i}OBJECTID")) {
        None | Some(-1) => RefObject::None,
        Some(1) => RefObject::Arc,
        Some(2) => RefObject::Pad,
        Some(3) => RefObject::Via,
        Some(4) => RefObject::Track,
        Some(5) => RefObject::Text,
        Some(6) => RefObject::Fill,
        Some(11) => RefObject::Region,
        Some(25) => RefObject::BoardOutline,
        Some(n) => RefObject::Other(n.to_string()),
    })
}

fn references(p: &Params) -> Vec<DimRef> {
    let count = int(p, "REFERENCES_COUNT")
        .unwrap_or(0)
        .clamp(0, MAX_ITEMS as i64) as usize;
    (0..count)
        .map(|i| DimRef {
            point: point(
                p,
                &format!("REFERENCE{i}POINTX"),
                &format!("REFERENCE{i}POINTY"),
            )
            .unwrap_or_default(),
            object: ref_object(p, i),
            prim: int(p, &format!("REFERENCE{i}PRIM")).and_then(|n| usize::try_from(n).ok()),
            anchor: int(p, &format!("REFERENCE{i}ANCHOR")).unwrap_or(-1),
        })
        .collect()
}

fn texts(p: &Params) -> Vec<DimText> {
    let mut out = Vec::new();
    for n in 1..=MAX_ITEMS {
        let (x, y) = (format!("TEXT{n}X"), format!("TEXT{n}Y"));
        if p.get(&x).is_none() && p.get(&y).is_none() {
            break;
        }
        out.push(DimText {
            at: Pt::new(mils(p, &x).unwrap_or(0.0), mils(p, &y).unwrap_or(0.0)),
            angle: real(p, &format!("TEXT{n}ANGLE")).unwrap_or(0.0),
            mirror: boolean(p, &format!("TEXT{n}MIRROR")),
        });
    }
    out
}

fn dimension(kind_byte: u8, p: &Params) -> Dimension {
    let kind = int(p, "DIMENSIONKIND")
        .and_then(|k| u8::try_from(k).ok())
        .unwrap_or(kind_byte);
    let (layer, layer_disagrees, layer_token) = layer(p);
    Dimension {
        kind,
        layer,
        layer_disagrees,
        layer_token,
        locked: boolean(p, "LOCKED") || boolean(p, "DIMENSIONLOCKED"),
        text_point: point(p, "TEXTX", "TEXTY"),
        angle: real(p, "ANGLE").unwrap_or(0.0),
        refs: references(p),
        texts: texts(p),
        arrow_size: mils(p, "ARROWSIZE"),
        arrow_line_width: mils(p, "ARROWLINEWIDTH"),
        line_width: mils(p, "LINEWIDTH"),
        extension_offset: mils(p, "EXTENSIONOFFSET"),
        extension_line_width: mils(p, "EXTENSIONLINEWIDTH"),
        extension_pick_gap: mils(p, "EXTENSIONPICKGAP"),
        text_gap: mils(p, "TEXTGAP"),
        text_height: mils(p, "TEXTHEIGHT"),
        text_line_width: mils(p, "TEXTLINEWIDTH"),
        precision: int(p, "TEXTPRECISION"),
        unit: p.string("TEXTDIMENSIONUNIT"),
        format: p.string("TEXTFORMAT"),
        prefix: affix(p, "TEXTPREFIX"),
        suffix: affix(p, "TEXTSUFFIX"),
        truetype: boolean(p, "USETTFONTS"),
        bold: boolean(p, "BOLD"),
        italic: boolean(p, "ITALIC"),
        text_position: p.string("TEXTPOSITION"),
        arrow_position: p.string("ARROWPOSITION"),
        arrow_length: mils(p, "ARROWLENGTH"),
        text_value: real(p, "TEXTVALUE"),
        text_override: p.get("TEXT").map(|_| text(p, "TEXT")),
        params: p.clone(),
    }
}

#[cfg(test)]
#[path = "pcb_dimensions_tests.rs"]
mod tests;
