//! How a binary layout file names a layer past the legacy byte (#80, #82).
//! A layer the byte names keeps its byte; Mechanical 17 and up, Mid 31 and
//! up and Plane 17 and up are held as their saved layer id
//! (`0x01000000 + (family << 16) + number`), which no byte reaches.
//! Layout: `docs/FORMAT_NOTES.md`, "Mechanical layers past 16" and
//! "Copper layers past the byte".

use std::collections::{BTreeMap, HashMap};

use super::{Common, Layer};
use crate::bin::Reader;
use crate::error::Result;
use crate::params::Params;

/// A layer as messages show it: the legacy byte's number, or `Mechanical
/// <n>` for one the byte cannot name (#80).
impl std::fmt::Display for Layer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Ok(byte) = u8::try_from(self.0) {
            return write!(f, "{byte}");
        }
        if let Some(n) = self.mechanical() {
            return write!(f, "Mechanical {n}");
        }
        if let Some(m) = self.mid_past_byte() {
            return write!(f, "Mid {m}");
        }
        if let Some(m) = self.plane_past_byte() {
            return write!(f, "Plane {m}");
        }
        write!(f, "{:#010x}", self.0)
    }
}

impl Layer {
    /// A copper or mechanical layer by name (`Top`, `Bottom`, `Mid 30`,
    /// `Plane 2`, `Mechanical 5`, past the byte too); any other layer as
    /// [`Display`](std::fmt::Display) shows it.
    pub fn named(self) -> String {
        if self == Self::TOP {
            return "Top".into();
        }
        if self == Self::BOTTOM {
            return "Bottom".into();
        }
        let mid = self.mid().map(u16::from).or(self.mid_past_byte());
        let plane = self.plane().map(u16::from).or(self.plane_past_byte());
        match (mid, plane, self.mechanical()) {
            (Some(m), _, _) => format!("Mid {m}"),
            (_, Some(m), _) => format!("Plane {m}"),
            (_, _, Some(n)) => format!("Mechanical {n}"),
            _ => self.to_string(),
        }
    }

    /// The layer a signal, plane or mechanical saved id names; `None` for
    /// any other id.
    pub fn of_saved_id(id: u32) -> Option<Layer> {
        let family = id.checked_sub(SIGNAL_SAVED_BASE)? >> 16;
        let n = id & 0xFFFF;
        Some(match (family, n) {
            (0, 0xFFFF) => Self::BOTTOM,
            (0, 1..=31) => Layer(n),
            (1, 1..=16) => Layer(38 + n),
            (2, 1..=16) => Layer(56 + n),
            (0..=2, 1..) => Layer(id),
            _ => return None,
        })
    }
}

/// The saved layer id of signal number 0: Top is 1, Mid m is `m + 1`.
const SIGNAL_SAVED_BASE: u32 = 0x0100_0000;

/// The saved layer id of Bottom, a special signal number.
const BOTTOM_SAVED: u32 = 0x0100_FFFF;

/// The saved layer id of plane 0: Plane m is `m`.
const PLANE_SAVED_BASE: u32 = 0x0101_0000;

/// The legacy byte a primitive on Mid 31 and up stores: Mid 30's (#82).
pub const MID_PLACEHOLDER: u32 = 31;

/// The legacy byte a primitive on Plane 17 and up stores: Plane 16's.
pub const PLANE_PLACEHOLDER: u32 = 54;

impl Layer {
    /// Mid layer `m` past what the byte names (31 and up), held by its
    /// saved id (#82); `None` for any other layer.
    pub fn mid_past_byte(self) -> Option<u16> {
        let n = self.0.checked_sub(SIGNAL_SAVED_BASE)?;
        if (32..0xFFFF).contains(&n) {
            u16::try_from(n - 1).ok()
        } else {
            None
        }
    }

    /// Plane `m` past what the byte names (17 and up), held by its saved
    /// id (#82); `None` for any other layer.
    pub fn plane_past_byte(self) -> Option<u16> {
        let n = self.0.checked_sub(PLANE_SAVED_BASE)?;
        u16::try_from(n).ok().filter(|&m| m >= 17)
    }

    /// The saved id of a layer the format gives one to in families 0..2
    /// (signal, plane, mechanical); `None` for system layers.
    fn saved_id(self) -> Option<u32> {
        match self.0 {
            1..=31 => Some(SIGNAL_SAVED_BASE + self.0),
            32 => Some(BOTTOM_SAVED),
            39..=54 => Some(PLANE_SAVED_BASE + self.0 - 38),
            57..=72 => Some(MECH_SAVED_BASE + self.0 - 56),
            id if (SIGNAL_SAVED_BASE..0x0103_0000).contains(&id) => Some(id),
            _ => None,
        }
    }
}

/// The saved layer id of mechanical layer 0: `0x01000000 + (2 << 16)`.
pub const MECH_SAVED_BASE: u32 = 0x0102_0000;

/// The kind-mapping id of mechanical layer 0, for Mechanical 17 and up.
const MECH_KIND_BASE: u32 = 0x0400_0000;

/// The legacy byte a primitive on Mechanical 17 and up stores in place of
/// its layer: the byte of Mechanical 16.
pub const MECH_PLACEHOLDER: u32 = 72;

impl Layer {
    /// Mechanical layer `n` (1-based): its legacy byte for 1..=16, else its
    /// saved id.
    pub fn mechanical_n(n: u16) -> Layer {
        if (1..=16).contains(&n) {
            Layer(56 + u32::from(n))
        } else {
            Layer(MECH_SAVED_BASE + u32::from(n))
        }
    }

    /// Parse the text-record spelling (`TOP`, `MID3`, `MECHANICAL1`,
    /// `MECHANICAL24`, ...): a mechanical layer of any number (#80).
    pub fn from_name(name: &str) -> Option<Layer> {
        let n = name
            .trim()
            .to_ascii_uppercase()
            .replace([' ', '-', '_'], "");
        let num = |prefix: &str| n.strip_prefix(prefix).and_then(|r| r.parse::<u16>().ok());
        Some(match n.as_str() {
            "TOP" | "TOPLAYER" => Self::TOP,
            "BOTTOM" | "BOTTOMLAYER" => Self::BOTTOM,
            "TOPOVERLAY" => Self::TOP_OVERLAY,
            "BOTTOMOVERLAY" => Self::BOTTOM_OVERLAY,
            "TOPPASTE" => Self::TOP_PASTE,
            "BOTTOMPASTE" => Self::BOTTOM_PASTE,
            "TOPSOLDER" => Self::TOP_SOLDER,
            "BOTTOMSOLDER" => Self::BOTTOM_SOLDER,
            "DRILLGUIDE" => Self::DRILL_GUIDE,
            "KEEPOUT" | "KEEPOUTLAYER" => Self::KEEP_OUT,
            "DRILLDRAWING" => Self::DRILL_DRAWING,
            "MULTILAYER" => Self::MULTI_LAYER,
            _ => {
                let mid = num("MIDLAYER")
                    .or_else(|| num("MID"))
                    .filter(|m| (1..=30).contains(m));
                let plane = num("INTERNALPLANE")
                    .or_else(|| num("PLANE"))
                    .filter(|m| (1..=16).contains(m));
                let mech = num("MECHANICAL")
                    .or_else(|| num("MECH"))
                    .filter(|&m| m >= 1);
                mid.map(|m| Layer(u32::from(m) + 1))
                    .or(plane.map(|m| Layer(u32::from(m) + 38)))
                    .or(mech.map(Self::mechanical_n))?
            }
        })
    }
}

/// The mechanical number a saved layer id names: family 2, number 1 and
/// up; `None` for any other id.
pub fn mechanical_of_saved_id(id: u32) -> Option<u16> {
    let n = id.checked_sub(MECH_SAVED_BASE)?;
    u16::try_from(n).ok().filter(|&n| n >= 1)
}

/// Whether a saved layer id is in a family the format defines: signal,
/// plane, mechanical, system or dielectric (`0x0100xxxx` to `0x0104xxxx`).
pub fn is_known_saved_id(id: u32) -> bool {
    (0x0100_0000..0x0105_0000).contains(&id)
}

/// The side field of a track, arc, fill, text or pad: the saved id at
/// `at` of `b` when `b` is long enough (`len` bytes or more). It is kept in
/// `common.layer_id`. It decides the layer only on a placeholder byte and
/// only into that byte's own family, past what the byte names: byte 72 to
/// Mechanical 17 and up (#80), byte 31 to Mid 31 and up, byte 54 to Plane
/// 17 and up (#82). An item really on Mechanical 16, Mid 30 or Plane 16
/// stores the same byte with that layer's own id. Any other byte stays
/// whatever the id says: the converter reports an id that names another
/// layer (`layer_id_disagrees`). Zero or missing: the byte stays.
pub(crate) fn apply_side_id(common: &mut Common, b: &[u8], at: usize, len: usize) {
    if b.len() < len {
        return;
    }
    let Some(raw) = b.get(at..at + 4).and_then(|m| <[u8; 4]>::try_from(m).ok()) else {
        return;
    };
    let id = u32::from_le_bytes(raw);
    common.layer_id = id;
    let past = Layer(id);
    let moves = match common.layer.0 {
        MECH_PLACEHOLDER => past.mechanical().is_some_and(|n| n > 16),
        MID_PLACEHOLDER => past.mid_past_byte().is_some(),
        PLANE_PLACEHOLDER => past.plane_past_byte().is_some(),
        _ => false,
    };
    if moves {
        common.layer = past;
    }
}

/// Whether a side id names a layer other than the one the item is on
/// (#80, #82): the reader kept the byte. Ids are compared for the signal,
/// plane and mechanical families, where the layer has one; a mechanical id
/// on any other layer disagrees too.
pub fn layer_id_disagrees(common: &Common) -> bool {
    let id = common.layer_id;
    if !(SIGNAL_SAVED_BASE..0x0103_0000).contains(&id) {
        return false;
    }
    match common.layer.saved_id() {
        Some(own) => own != id,
        None => mechanical_of_saved_id(id).is_some(),
    }
}

/// A `V7_LAYER` / `LAYER_V7` property token that names a mechanical layer
/// past 16 decides the layer of a body, region or polygon (#80); any other
/// token leaves the legacy layer.
pub(crate) fn token_layer(params: &Params, keys: &[&str]) -> Option<Layer> {
    let token = keys.iter().find_map(|k| params.get(k))?;
    Layer::from_name(token).filter(|l| l.mechanical().is_some_and(|n| n > 16))
}

/// Mechanical-layer roles from `LayerKindMapping`: layer -> kind. A layer
/// is the legacy byte (57..72) for Mechanical 1..16 and `0x04000000 + n`
/// for Mechanical 17 and up; both come back as [`Layer`]s.
///
/// Layout: a length-prefixed UTF-16 version string, a `u32` checksum, a
/// `u32` count, then `count` pairs of `u32` (layer id, kind).
pub fn layer_kinds(data: Option<&[u8]>) -> HashMap<Layer, LayerKind> {
    let mut map = HashMap::new();
    let Some(data) = data else { return map };
    let mut r = Reader::new(data, "LayerKindMapping");
    let header = |r: &mut Reader| -> Result<u32> {
        r.block("version")?;
        r.skip(4, "checksum")?;
        r.u32("count")
    };
    let Ok(n) = header(&mut r) else { return map };
    for _ in 0..n.min(4096) {
        let (Ok(layer), Ok(kind)) = (r.u32("layer"), r.u32("kind")) else {
            break;
        };
        let layer = match layer {
            57..=72 => Some(Layer(layer)),
            id => id
                .checked_sub(MECH_KIND_BASE)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 16)
                .map(Layer::mechanical_n),
        };
        if let (Some(layer), Some(kind)) = (layer, LayerKind::from_code(kind)) {
            map.insert(layer, kind);
        }
    }
    map
}

/// The mechanical-layer roles this importer acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    AssemblyTop,
    AssemblyBottom,
    CourtyardTop,
    CourtyardBottom,
    BodyTop,
    BodyBottom,
}

impl LayerKind {
    /// Codes confirmed against layer names in the samples.
    fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            1 => Self::AssemblyTop,
            2 => Self::AssemblyBottom,
            11 => Self::CourtyardTop,
            12 => Self::CourtyardBottom,
            26 => Self::BodyTop,
            27 => Self::BodyBottom,
            _ => return None,
        })
    }

    /// The kind a header row's `MECHKIND` text names; `None` for a kind
    /// this importer does not act on.
    pub fn from_text(text: &str) -> Option<Self> {
        Some(match text.trim() {
            "AssemblyTop" => Self::AssemblyTop,
            "AssemblyBottom" => Self::AssemblyBottom,
            "CourtyardTop" => Self::CourtyardTop,
            "CourtyardBottom" => Self::CourtyardBottom,
            "3DBodyTop" => Self::BodyTop,
            "3DBodyBottom" => Self::BodyBottom,
            _ => return None,
        })
    }
}

/// One mechanical layer as the header names it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MechRow {
    /// The name as stored (may be the default `Mechanical <n>`); empty
    /// when the header gives none.
    pub name: String,
    pub enabled: bool,
    /// The `MECHKIND` text, for Mechanical 17 and up.
    pub kind: Option<String>,
}

/// The reserved system numbers kept out of the user layer list: the route
/// guide (32767) and coverlay outlines (64530 and up).
fn is_reserved(n: u16) -> bool {
    n == 32767 || n >= 64530
}

/// The header's mechanical layers by number: `LAYER<57..72>NAME` and
/// `MECHENABLED` for 1..16, and every `LAYERV7_<i>` row group, keyed by its
/// `LAYERID` (mechanical family only), not by its index. A group past the
/// sixteenth counts only with a name and a valid id; one in the first
/// sixteen with no name reads "Mechanical <17 + i>". With no `LAYERV7_`
/// rows, the `V9_CACHE_LAYER<N>_` copy is read the same way.
pub fn mechanical_rows(p: &Params) -> BTreeMap<u16, MechRow> {
    let mut out = BTreeMap::new();
    for n in 1..=16u16 {
        let byte = 56 + n;
        let name = p.string(&format!("LAYER{byte}NAME"));
        let enabled = p.get(&format!("LAYER{byte}MECHENABLED"));
        if name.is_empty() && enabled.is_none() {
            continue;
        }
        let row = MechRow {
            name,
            enabled: p.bool(&format!("LAYER{byte}MECHENABLED")),
            kind: None,
        };
        out.insert(n, row);
    }
    // A header can hold a thousand row groups: index its keys once.
    let keys: HashMap<String, &str> = p.iter().map(|(k, v)| (k.to_ascii_uppercase(), v)).collect();
    let get = |k: String| keys.get(&k).map(|v| v.trim()).unwrap_or("");
    let v7 = groups(&keys, "LAYERV7_", "");
    let groups = if v7.is_empty() {
        groups(&keys, "V9_CACHE_LAYER", "_")
    } else {
        v7
    };
    for (i, key) in groups {
        let Ok(id) = get(format!("{key}LAYERID")).parse::<u32>() else {
            continue;
        };
        let Some(n) = mechanical_of_saved_id(id).filter(|&n| !is_reserved(n)) else {
            continue;
        };
        let mut name = get(format!("{key}NAME")).to_string();
        if name.is_empty() {
            if i >= 16 {
                continue;
            }
            name = format!("Mechanical {}", 17 + i);
        }
        let kind = Some(get(format!("{key}MECHKIND")).to_string()).filter(|k| !k.is_empty());
        let enabled = get(format!("{key}MECHENABLED")).to_ascii_uppercase();
        let enabled = matches!(enabled.as_str(), "T" | "TRUE" | "1");
        out.entry(n).or_insert(MechRow {
            name,
            enabled,
            kind,
        });
    }
    out
}

/// Every row group `<prefix><i><sep>LAYERID` present, as (i, key prefix),
/// lowest first; `keys` are upper case.
fn groups(keys: &HashMap<String, &str>, prefix: &str, sep: &str) -> Vec<(u32, String)> {
    let mut found: Vec<(u32, String)> = keys
        .keys()
        .filter_map(|upper| {
            let rest = upper.strip_prefix(prefix)?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let tail = &rest[digits.len()..];
            (tail == format!("{sep}LAYERID")).then_some(())?;
            let i = digits.parse::<u32>().ok()?;
            Some((i, format!("{prefix}{digits}{sep}")))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
#[path = "layer_ids_tests.rs"]
mod tests;
