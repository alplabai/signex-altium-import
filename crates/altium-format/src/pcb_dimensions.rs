//! Board dimensions (#97): the `Dimensions6/Data` stream. Each record is a
//! kind byte, a byte kept unread, a `u32` length and that many bytes of
//! property text ending in a NUL. Layout and fields: `docs/FORMAT_NOTES.md`,
//! "Board dimensions". Lengths here are mils, angles degrees.

use std::collections::HashMap;

use crate::error::Result;
use crate::params::{Params, parse_length_mils};
use crate::pcb::Layer;
use crate::sch::Pt;

/// The most dimension records read from one board.
const MAX_RECORDS: usize = 100_000;

/// The most texts and references read from one record.
const MAX_ITEMS: usize = 256;

/// The exact-layer keys: a `MECHANICAL16` beside one of these naming a
/// layer past 16 is the exact-layer form, not a disagreement.
const V7_KEYS: [&str; 3] = ["LAYER_V7", "DIMENSIONLAYER_V7", "V7_LAYER"];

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
    /// The point; (0, 0) when its index is in
    /// [`Dimension::refs_point_missing`].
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
    /// `MECHANICAL16` beside an exact-layer key naming a layer past 16 is
    /// the exact-layer form, not a disagreement).
    pub layer_disagrees: bool,
    /// The first non-empty layer token, for a report.
    pub layer_token: String,
    pub locked: bool,
    pub text_point: Option<Pt>,
    pub angle: f64,
    pub refs: Vec<DimRef>,
    /// The index of each reference whose `POINTX` or `POINTY` is absent or
    /// does not parse: its `point` is not the measured point.
    pub refs_point_missing: Vec<usize>,
    /// The `TEXT<n>` whose X and Y both read, in order.
    pub texts: Vec<DimText>,
    /// The `n` of each `TEXT<n>` skipped for a missing X or Y.
    pub texts_unplaced: Vec<usize>,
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
    /// `FONT`, the stroke font, as saved.
    pub font: String,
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

/// How the dimension storage read, beside the records it gave.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DimensionStorage {
    /// The stream does not read at all: no dimension is known.
    pub unread: bool,
    pub error: Option<String>,
    /// Bytes after the last record read that the walk did not read: a
    /// header or length past the end, or records past the limit.
    pub bytes_unread: usize,
    /// The walk stopped at the most records read from one board.
    pub record_limit: bool,
}

/// The dimension records of the `Dimensions6/Data` stream `read` and how
/// it read; a missing stream has none. A stream that does not read keeps
/// the board: it is marked unread.
pub fn dimensions_from(read: Result<Option<Vec<u8>>>) -> (Vec<Dimension>, DimensionStorage) {
    match read {
        Ok(data) => walk(data.as_deref().unwrap_or_default()),
        Err(e) => (
            Vec::new(),
            DimensionStorage {
                unread: true,
                error: Some(e.to_string()),
                ..Default::default()
            },
        ),
    }
}

/// The dimension records of `data` (a missing stream has none). The walk
/// stops at a header past the end, keeping the records before it.
pub fn dimensions_read(data: Option<&[u8]>) -> Vec<Dimension> {
    walk(data.unwrap_or_default()).0
}

fn walk(data: &[u8]) -> (Vec<Dimension>, DimensionStorage) {
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut storage = DimensionStorage::default();
    while at < data.len() {
        if out.len() >= MAX_RECORDS {
            storage.record_limit = true;
            break;
        }
        let Some(header) = data.get(at..at + 6) else {
            break;
        };
        let kind_byte = header[0];
        let len = u32::from_le_bytes([header[2], header[3], header[4], header[5]]) as usize;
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
    storage.bytes_unread = data.len().saturating_sub(at);
    (out, storage)
}

/// One record's pairs by upper-case key, the first of a repeated key
/// kept, so each lookup is one hash and not a scan of the record.
struct Fields<'a> {
    map: HashMap<String, &'a str>,
}

impl<'a> Fields<'a> {
    fn of(p: &'a Params) -> Self {
        let mut map = HashMap::new();
        for (k, v) in p.iter() {
            map.entry(k.to_ascii_uppercase()).or_insert(v);
        }
        Self { map }
    }

    fn len(&self) -> usize {
        self.map.len()
    }

    fn get(&self, key: &str) -> Option<&'a str> {
        self.map.get(&key.to_ascii_uppercase()).copied()
    }

    fn string(&self, key: &str) -> String {
        self.get(key).unwrap_or("").to_string()
    }
}

/// A value with its `UNICODE__<KEY>` sideband applied: the sideband wins
/// when it has as many code units as the plain value has bytes.
fn text(p: &Fields, key: &str) -> String {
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

fn mils(p: &Fields, key: &str) -> Option<f64> {
    p.get(key)
        .and_then(parse_length_mils)
        .filter(|v| v.is_finite())
}

fn real(p: &Fields, key: &str) -> Option<f64> {
    p.get(key)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

fn int(p: &Fields, key: &str) -> Option<i64> {
    let v = p.get(key)?.trim();
    v.parse::<i64>().ok().or_else(|| {
        v.parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| f.trunc() as i64)
    })
}

fn boolean(p: &Fields, key: &str) -> bool {
    p.get(key).is_some_and(|v| {
        matches!(
            v.trim().to_ascii_uppercase().as_str(),
            "TRUE" | "T" | "1" | "YES"
        )
    })
}

fn point(p: &Fields, x: &str, y: &str) -> Option<Pt> {
    Some(Pt::new(mils(p, x)?, mils(p, y)?))
}

/// The prefix or suffix: the `<KEY>UNIV` list when it decodes, else the
/// plain copy with byte 0xFF (read as U+00FF) turned back into a space.
fn affix(p: &Fields, key: &str) -> String {
    match p.get(&format!("{key}UNIV")).and_then(utf16_list) {
        Some(s) => s,
        None => text(p, key).replace('\u{ff}', " "),
    }
}

/// The layer, by the order the format's drawing uses, whether the keys
/// disagree, and the first non-empty token.
fn layer(p: &Fields) -> (Option<Layer>, bool, String) {
    let keys = [
        "LAYER_V7",
        "DIMENSIONLAYER_V7",
        "V7_LAYER",
        "DIMENSIONLAYER",
        "LAYER",
    ];
    let tokens: Vec<(&str, &str)> = (keys.iter())
        .filter_map(|&k| p.get(k).map(|t| (k, t.trim())))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    let token = tokens.first().map_or(String::new(), |(_, t)| t.to_string());
    let parsed: Vec<(&str, Layer)> = (tokens.iter())
        .filter_map(|&(k, t)| Layer::from_name(t).map(|l| (k, l)))
        .collect();
    let Some(&(key, first)) = parsed.first() else {
        return (None, false, token);
    };
    // The exact-layer form only where an exact-layer key wins.
    let exact_form = |l: Layer| {
        V7_KEYS.contains(&key)
            && l.mechanical() == Some(16)
            && first.mechanical().is_some_and(|n| n > 16)
    };
    let disagrees = parsed.iter().any(|&(_, l)| l != first && !exact_form(l));
    (Some(first), disagrees, token)
}

fn ref_object(p: &Fields, i: usize) -> RefObject {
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

/// The references, up to `REFERENCES_COUNT`, the record's own number of
/// pairs and the first index whose X and Y are both absent, and the
/// indices of those with only one of them readable.
fn references(p: &Fields) -> (Vec<DimRef>, Vec<usize>) {
    let count = int(p, "REFERENCES_COUNT")
        .unwrap_or(0)
        .clamp(0, MAX_ITEMS as i64) as usize;
    let (mut out, mut missing) = (Vec::new(), Vec::new());
    for i in 0..count.min(p.len()) {
        let (x, y) = (format!("REFERENCE{i}POINTX"), format!("REFERENCE{i}POINTY"));
        if p.get(&x).is_none() && p.get(&y).is_none() {
            break;
        }
        let at = point(p, &x, &y);
        if at.is_none() {
            missing.push(i);
        }
        out.push(DimRef {
            point: at.unwrap_or_default(),
            object: ref_object(p, i),
            prim: int(p, &format!("REFERENCE{i}PRIM")).and_then(|n| usize::try_from(n).ok()),
            anchor: int(p, &format!("REFERENCE{i}ANCHOR")).unwrap_or(-1),
        });
    }
    (out, missing)
}

/// The texts while `TEXT<n>X` or `TEXT<n>Y` exists, and the `n` of those
/// skipped for a missing or unreadable X or Y.
fn texts(p: &Fields) -> (Vec<DimText>, Vec<usize>) {
    let (mut out, mut unplaced) = (Vec::new(), Vec::new());
    for n in 1..=MAX_ITEMS {
        let (x, y) = (format!("TEXT{n}X"), format!("TEXT{n}Y"));
        if p.get(&x).is_none() && p.get(&y).is_none() {
            break;
        }
        let Some(at) = point(p, &x, &y) else {
            unplaced.push(n);
            continue;
        };
        out.push(DimText {
            at,
            angle: real(p, &format!("TEXT{n}ANGLE")).unwrap_or(0.0),
            mirror: boolean(p, &format!("TEXT{n}MIRROR")),
        });
    }
    (out, unplaced)
}

fn dimension(kind_byte: u8, params: &Params) -> Dimension {
    let p = &Fields::of(params);
    let kind = int(p, "DIMENSIONKIND")
        .and_then(|k| u8::try_from(k).ok())
        .unwrap_or(kind_byte);
    let (layer, layer_disagrees, layer_token) = layer(p);
    let (refs, refs_point_missing) = references(p);
    let (texts, texts_unplaced) = texts(p);
    Dimension {
        kind,
        layer,
        layer_disagrees,
        layer_token,
        locked: boolean(p, "LOCKED") || boolean(p, "DIMENSIONLOCKED"),
        text_point: point(p, "TEXTX", "TEXTY"),
        angle: real(p, "ANGLE").unwrap_or(0.0),
        refs,
        refs_point_missing,
        texts,
        texts_unplaced,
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
        font: p.string("FONT"),
        bold: boolean(p, "BOLD"),
        italic: boolean(p, "ITALIC"),
        text_position: p.string("TEXTPOSITION"),
        arrow_position: p.string("ARROWPOSITION"),
        arrow_length: mils(p, "ARROWLENGTH"),
        text_value: real(p, "TEXTVALUE"),
        text_override: p.get("TEXT").map(|_| text(p, "TEXT")),
        params: params.clone(),
    }
}

#[cfg(test)]
#[path = "pcb_dimensions_tests.rs"]
mod tests;
