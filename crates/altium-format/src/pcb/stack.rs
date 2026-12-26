//! The board's layer stack (#86), from one of the header's three row
//! families: V9 rows (`V9_STACK_LAYER<N>_<FIELD>`), V8 rows
//! (`LAYER_V8_<N><FIELD>`) or the legacy chain (`LAYER<n>NEXT` from Top).
//! The indexed rows carry each layer's 32-bit saved id, so they name Mid
//! 31 and up and Plane 17 and up, which no legacy byte reaches. Layout:
//! `docs/FORMAT_NOTES.md`, "Layer stack".

use std::collections::{BTreeMap, HashMap};

use super::Layer;
use crate::params::{Params, parse_length_mils};

/// The row family a stack was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackFamily {
    V9,
    V8,
    Legacy,
}

impl StackFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V9 => "V9",
            Self::V8 => "V8",
            Self::Legacy => "legacy",
        }
    }
}

/// What one stack row is, from its saved id's family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackRowKind {
    Signal,
    Plane,
    Dielectric,
    /// A surface row with a height: solder mask.
    Mask,
    /// Any other surface row (paste, overlay): no thickness.
    Surface,
}

/// A dielectric's values (V9/V8 dielectric rows, legacy `LAYER<n>DIEL*`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dielectric {
    /// 0 none, 1 core, 2 prepreg, 3 surface material, 4 film.
    pub kind: i64,
    pub constant: f64,
    pub height_mils: f64,
    pub material: String,
}

/// One row of the stack, top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct StackRow {
    /// The row index N (legacy: position in the chain).
    pub index: u32,
    pub name: String,
    /// The row GUID (`ID`, braces kept); empty for a legacy row.
    pub guid: String,
    /// The saved id (`LAYERID`); 0 for a legacy row, which has none.
    pub layer_id: u32,
    pub kind: StackRowKind,
    /// The copper layer, for a signal or plane row.
    pub layer: Option<Layer>,
    pub copper_mils: Option<f64>,
    /// A plane row's pullback from the board edge (`PULLBACKDISTANCE`).
    pub pullback_mils: Option<f64>,
    pub dielectric: Option<Dielectric>,
}

/// The stack as read, with what the reader noticed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoardStack {
    /// `None` when no family is present.
    pub family: Option<StackFamily>,
    pub rows: Vec<StackRow>,
    /// Things to report: gaps, a blank deciding key, a disagreeing family.
    pub notes: Vec<String>,
    /// Why the legacy stack was refused (a loop), when it was.
    pub refused: Option<String>,
    /// The internal planes of a refused stack: no stack holds them, so they
    /// are not poured (reported as lost copper).
    pub unpoured_planes: Vec<Layer>,
    /// The drill pairs the header defines, for vias on a placeholder byte.
    pub drill_pairs: Vec<super::DrillPair>,
}

impl BoardStack {
    /// The copper layers top to bottom, with their names.
    pub fn copper(&self) -> Vec<(Layer, String)> {
        (self.rows.iter())
            .filter_map(|r| r.layer.map(|l| (l, r.name.clone())))
            .collect()
    }
}

/// The header keys, upper case, to their values: indexed once.
type Keys<'a> = HashMap<String, &'a str>;

/// Read the stack from the newest family present (V9, then V8, then the
/// legacy chain); the chosen family alone supplies it.
pub fn read_stack(p: &Params) -> BoardStack {
    let keys: Keys = p.iter().map(|(k, v)| (k.to_ascii_uppercase(), v)).collect();
    let mut notes: Vec<String> = Vec::new();
    // The first deciding key present decides; a blank one, or one whose
    // family holds no copper rows, falls back to the first family (newest
    // first) that has them.
    let deciding = [
        ("V9_MASTERSTACK_ID", StackFamily::V9),
        ("LAYERMASTERSTACK_V8ID", StackFamily::V8),
    ];
    let mut chosen = None;
    let mut fall_back = false;
    for (key, family) in deciding {
        let Some(value) = keys.get(key) else {
            continue;
        };
        let rows = family_rows(family, &keys);
        if value.trim().is_empty() {
            notes.push(format!(
                "{key} is blank; the first stack family with copper rows is used"
            ));
            fall_back = true;
        } else if rows.copper().is_empty() {
            notes.push(format!(
                "{key} is set but the {} rows hold no copper; the first stack family with copper rows is used",
                family.as_str()
            ));
            fall_back = true;
        } else {
            chosen = Some(rows);
        }
        break;
    }
    let mut stack = match chosen {
        Some(s) => s,
        None if fall_back => first_with_rows(&keys, p),
        None if keys.contains_key("LAYER1NAME") => legacy(p),
        None => BoardStack::default(),
    };
    notes.append(&mut stack.notes);
    stack.notes = notes;
    compare(&mut stack, &keys, p);
    // The embedded description is checked against V9 rows only; the
    // rows stay authoritative.
    if stack.family == Some(StackFamily::V9) {
        let guids = super::stack_extra::row_guids(&stack.rows);
        stack
            .notes
            .extend(super::stack_extra::check_custom_data(p, &guids));
    }
    refuse_open_ends(&mut stack);
    stack.drill_pairs = super::stack_extra::drill_pairs(p);
    stack
}

/// A stack must run from Top to Bottom: one that starts or ends on another
/// layer (a legacy chain that stops early, rows with no Bottom row) would
/// give that layer the Top or Bottom token, and the real Top or Bottom
/// copper would merge into it. Such a stack is refused, so the board falls
/// back to two layers and the other copper stays on layers of its own.
fn refuse_open_ends(stack: &mut BoardStack) {
    let copper = copper_of(stack);
    let (Some(first), Some(last), Some(family)) = (copper.first(), copper.last(), stack.family)
    else {
        return;
    };
    if *first == Layer::TOP && *last == Layer::BOTTOM && copper.len() >= 2 {
        return;
    }
    if stack.refused.is_none() {
        stack.refused = Some(format!(
            "the {} stack runs from {} to {}, not from Top to Bottom, so it is not read",
            family.as_str(),
            first.named(),
            last.named()
        ));
    }
    stack.unpoured_planes = copper.iter().copied().filter(|l| l.is_plane()).collect();
    stack.rows.clear();
}

/// The stack of a V9 or V8 family as its rows give it.
fn family_rows(family: StackFamily, keys: &Keys) -> BoardStack {
    match family {
        StackFamily::V9 => from_rows(family, indexed(keys, "V9_STACK_LAYER", "_")),
        StackFamily::V8 => from_rows(family, cut_v8(indexed(keys, "LAYER_V8_", ""))),
        StackFamily::Legacy => BoardStack::default(),
    }
}

/// The first family, newest first, whose rows hold copper; the legacy
/// chain when neither does and it is present.
fn first_with_rows(keys: &Keys, p: &Params) -> BoardStack {
    for family in [StackFamily::V9, StackFamily::V8] {
        let s = family_rows(family, keys);
        if !s.copper().is_empty() {
            return s;
        }
    }
    if keys.contains_key("LAYER1NAME") {
        legacy(p)
    } else {
        BoardStack::default()
    }
}

/// One indexed row's fields: index N -> field -> value.
type Rows<'a> = BTreeMap<u32, HashMap<String, &'a str>>;

/// Every row `<prefix><N><sep><FIELD>` present, by ascending N.
fn indexed<'a>(keys: &Keys<'a>, prefix: &str, sep: &str) -> Rows<'a> {
    let mut rows: Rows = BTreeMap::new();
    for (k, v) in keys {
        let Some(rest) = k.strip_prefix(prefix) else {
            continue;
        };
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let Ok(n) = digits.parse::<u32>() else {
            continue;
        };
        let Some(field) = rest[digits.len()..].strip_prefix(sep) else {
            continue;
        };
        if !field.is_empty() {
            rows.entry(n).or_default().insert(field.to_string(), *v);
        }
    }
    rows
}

/// The saved-id family of a row: 0 signal, 1 plane, 2 mechanical, 3
/// system, 4 dielectric.
fn id_family(id: u32) -> Option<u32> {
    id.checked_sub(0x0100_0000)
        .map(|n| n >> 16)
        .filter(|&f| f <= 4)
}

fn row_id(fields: &HashMap<String, &str>) -> Option<u32> {
    fields
        .get("LAYERID")
        .and_then(|v| v.trim().parse::<u32>().ok())
}

/// The surface system layers a stack has above and below its copper:
/// overlay, paste and solder mask, top and bottom (`0x01030006` to
/// `0x0103000B`).
fn is_surface_id(id: u32) -> bool {
    (0x0103_0006..=0x0103_000B).contains(&id)
}

/// The solder mask rows, top and bottom.
fn is_mask_id(id: u32) -> bool {
    matches!(id, 0x0103_000A | 0x0103_000B)
}

/// V8 lists the stack, then rows that are not in it (drill guide,
/// keep-out, the mechanical and system layers). The stack is the rows from
/// the first to the last copper row, the surface rows above the first,
/// and as many below the last as there are above (mirrored), stopping at
/// any row that is no surface (overlay, paste, mask) or dielectric row.
fn cut_v8(rows: Rows) -> Rows {
    let ids: Vec<(u32, Option<u32>)> = (rows.iter()).map(|(n, f)| (*n, row_id(f))).collect();
    let copper = |id: &Option<u32>| matches!(id.and_then(id_family), Some(0 | 1));
    let around = |id: &Option<u32>| match id {
        Some(i) => is_surface_id(*i) || id_family(*i) == Some(4),
        None => false,
    };
    let (Some(first), Some(last)) = (
        ids.iter().position(|(_, i)| copper(i)),
        ids.iter().rposition(|(_, i)| copper(i)),
    ) else {
        return Rows::new();
    };
    let above = ids[..first]
        .iter()
        .rev()
        .take_while(|(_, i)| around(i))
        .count();
    let start = first - above;
    let below = ids[last + 1..]
        .iter()
        .take(above)
        .take_while(|(_, i)| around(i))
        .count();
    let keep: Vec<u32> = ids[start..=last + below].iter().map(|(n, _)| *n).collect();
    rows.into_iter().filter(|(n, _)| keep.contains(n)).collect()
}

/// A V9 or V8 stack from its rows, top to bottom by N.
fn from_rows(family: StackFamily, rows: Rows) -> BoardStack {
    let mut out = BoardStack {
        family: Some(family),
        ..Default::default()
    };
    let mut expected = rows.keys().next().copied().unwrap_or(0);
    let mut seen: Vec<u32> = Vec::new();
    for (n, fields) in rows {
        if n != expected {
            out.notes.push(format!(
                "the {} stack has no row {expected}; its rows are taken in index order",
                family.as_str()
            ));
        }
        expected = n + 1;
        let Some(id) = row_id(&fields) else {
            out.notes.push(format!(
                "{} stack row {n} has no layer id; it is skipped",
                family.as_str()
            ));
            continue;
        };
        // A layer listed twice: the first row is kept, so copper can not
        // land on the later one's place.
        if seen.contains(&id) {
            out.notes.push(format!(
                "{} stack row {n} repeats layer id {id:#010x}; the first row with it is used",
                family.as_str()
            ));
            continue;
        }
        seen.push(id);
        let text = |f: &str| fields.get(f).map(|v| v.trim()).unwrap_or("");
        let length = |f: &str| parse_length_mils(text(f));
        let layer = Layer::of_saved_id(id).filter(|l| l.is_copper());
        let kind = match id_family(id) {
            Some(0) if layer.is_some() => StackRowKind::Signal,
            Some(1) if layer.is_some() => StackRowKind::Plane,
            Some(4) => StackRowKind::Dielectric,
            // Solder mask by its id (top 0x0A, bottom 0x0B), or any surface
            // row with a height; its height may still be unread.
            Some(3) if is_mask_id(id) => StackRowKind::Mask,
            Some(3) if is_surface_id(id) && length("DIELHEIGHT").is_some() => StackRowKind::Mask,
            Some(3) if is_surface_id(id) => StackRowKind::Surface,
            _ => {
                out.notes.push(format!(
                    "{} stack row {n} names layer id {id:#010x}, which is no stack layer; it is skipped, and the board thickness leaves it out",
                    family.as_str()
                ));
                continue;
            }
        };
        let dielectric =
            matches!(kind, StackRowKind::Dielectric | StackRowKind::Mask).then(|| Dielectric {
                kind: text("DIELTYPE").parse().unwrap_or(0),
                constant: text("DIELCONST").parse().unwrap_or(0.0),
                height_mils: length("DIELHEIGHT").unwrap_or(0.0),
                material: text("DIELMATERIAL").to_string(),
            });
        out.rows.push(StackRow {
            index: n,
            name: text("NAME").to_string(),
            guid: text("ID").to_string(),
            layer_id: id,
            kind,
            layer,
            copper_mils: layer.and(length("COPTHICK")),
            pullback_mils: layer.and(length("PULLBACKDISTANCE")),
            dielectric,
        });
    }
    out
}

/// Whether legacy byte `b` is a copper or plane byte.
fn copper_byte(b: u32) -> bool {
    (1..=32).contains(&b) || (39..=54).contains(&b)
}

/// The legacy chain from Top: follow `LAYER<n>NEXT` while it names a
/// copper or plane byte with a `LAYER<n>COPTHICK` row; stop at 0, an
/// unknown byte or a byte that is no copper, keeping the layers reached.
/// A NEXT back to a layer already walked is a loop: the stack is refused.
/// The dielectric below layer n is `LAYER<n>DIEL*`.
fn legacy(p: &Params) -> BoardStack {
    let mut out = BoardStack {
        family: Some(StackFamily::Legacy),
        ..Default::default()
    };
    let mut walked: Vec<u32> = Vec::new();
    let mut at = Layer::TOP.0;
    loop {
        if walked.contains(&at) {
            out.refused = Some(format!(
                "the legacy layer chain returns to layer {at}: a loop, so the stack is not read"
            ));
            out.unpoured_planes = (out.rows.iter())
                .filter_map(|r| r.layer.filter(|l| l.is_plane()))
                .collect();
            out.rows.clear();
            return out;
        }
        walked.push(at);
        let index = out.rows.len() as u32;
        let name = Some(p.string(&format!("LAYER{at}NAME")))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Layer {at}"));
        out.rows.push(StackRow {
            index,
            name,
            guid: String::new(),
            layer_id: 0,
            kind: if Layer(at).is_plane() {
                StackRowKind::Plane
            } else {
                StackRowKind::Signal
            },
            layer: Some(Layer(at)),
            copper_mils: p.pcb_mils(&format!("LAYER{at}COPTHICK")),
            pullback_mils: None,
            dielectric: None,
        });
        let next = p
            .i64(&format!("LAYER{at}NEXT"))
            .and_then(|n| u32::try_from(n).ok());
        let next = next
            .filter(|&n| copper_byte(n))
            .filter(|&n| p.get(&format!("LAYER{n}COPTHICK")).is_some());
        // A chain that stops short of Bottom is refused afterwards
        // (`refuse_open_ends`).
        let Some(next) = next else {
            break;
        };
        // The dielectric between this layer and the next.
        let key = |f: &str| format!("LAYER{at}DIEL{f}");
        if let Some(height) = p.pcb_mils(&key("HEIGHT")) {
            out.rows.push(StackRow {
                index: out.rows.len() as u32,
                name: String::new(),
                guid: String::new(),
                layer_id: 0,
                kind: StackRowKind::Dielectric,
                layer: None,
                copper_mils: None,
                pullback_mils: None,
                dielectric: Some(Dielectric {
                    kind: p.i64(&key("TYPE")).unwrap_or(0),
                    constant: p.f64(&key("CONST")).unwrap_or(0.0),
                    height_mils: height,
                    material: p.string(&key("MATERIAL")),
                }),
            });
        }
        at = next;
    }
    out
}

/// The copper layers of a stack, for comparing families.
fn copper_of(stack: &BoardStack) -> Vec<Layer> {
    stack.copper().into_iter().map(|(l, _)| l).collect()
}

/// Note where an older family disagrees with the chosen one: V8 against
/// V9, and the legacy chain against V9/V8 when no row is past the byte
/// (the chain can not name such layers).
fn compare(stack: &mut BoardStack, keys: &Keys, p: &Params) {
    let Some(family) = stack.family else { return };
    let chosen = copper_of(stack);
    if family == StackFamily::V9 {
        let v8 = from_rows(StackFamily::V8, cut_v8(indexed(keys, "LAYER_V8_", "")));
        if !v8.rows.is_empty() && copper_of(&v8) != chosen {
            stack.notes.push(
                "the V8 stack rows list other copper layers than the V9 rows; the V9 rows are used"
                    .into(),
            );
        }
    }
    let past = chosen.iter().any(|l| u8::try_from(l.0).is_err());
    if family != StackFamily::Legacy && !past && keys.contains_key("LAYER1NAME") {
        let old = legacy(p);
        if old.refused.is_none() && copper_of(&old) != chosen {
            stack.notes.push(format!(
                "the legacy layer chain lists other copper layers than the {} rows; the {} rows are used",
                family.as_str(),
                family.as_str()
            ));
        }
    }
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;
