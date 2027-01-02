//! `.PcbDoc` and `.PcbLib` into a typed primitive model.
//!
//! Geometry stays in Altium's frame: mils, Y up, absolute board
//! coordinates (footprint-local for library footprints). Binary
//! coordinates are `i32` in 1/10000 mil; text-record lengths carry a unit
//! suffix. Record layouts: `docs/FORMAT_NOTES.md`.

use std::collections::HashMap;

use crate::bin::Reader;
use crate::container::Container;
use crate::error::Result;
use crate::params::Params;
use crate::sch::Pt;

mod layer_ids;
mod mech_pairs;
mod pad_table;
mod records;
mod shape_regions;
mod stack;
mod stack_extra;
mod via_mask;

pub use via_mask::{VIA_MODE_OWN, ViaMask};

pub use shape_regions::{ShapeCorner, ShapeRegion, ShapeRegions, shape_regions_read};

pub use stack_extra::{
    CUSTOM_DATA_ORDER_NOTE, DrillPair, ViaSpan, check_custom_data, drill_pairs, resolve_via,
};

pub use stack::{BoardStack, Dielectric, StackFamily, StackRow, StackRowKind, read_stack};

pub use mech_pairs::{MechPairs, mechanical_pairs};

pub use pad_table::{PAD_TABLE_AT, PAD_TABLE_ROW_LEN, PadLayerTable, PadTableRow};

pub use layer_ids::{
    LayerKind, MECH_PLACEHOLDER, MECH_SAVED_BASE, MID_PLACEHOLDER, MechRow, PLANE_PLACEHOLDER,
    is_known_saved_id, layer_id_disagrees, layer_kinds, mechanical_of_saved_id, mechanical_rows,
};
#[cfg(test)]
use records::{
    MASK_MODE_AT, MASK_VALUE_AT, MODE_RULE, PASTE_MODE_AT, PASTE_VALUE_AT, apply_size_and_shape,
    arc, expansion_in_mode, fill, manual_bottom_mask_expansion, manual_mask_expansion,
    manual_mask_from_hole, manual_paste_expansion, region, track,
};
use records::{board, component, polygon, wide_strings};
pub use records::{parse_primitives, region_restrictions, text_records};

/// Altium's layer numbering: the legacy byte, or the saved id of a
/// mechanical layer the byte cannot name (17 and up, #80).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct Layer(pub u32);

impl Layer {
    pub const TOP: Layer = Layer(1);
    pub const BOTTOM: Layer = Layer(32);
    pub const TOP_OVERLAY: Layer = Layer(33);
    pub const BOTTOM_OVERLAY: Layer = Layer(34);
    pub const TOP_PASTE: Layer = Layer(35);
    pub const BOTTOM_PASTE: Layer = Layer(36);
    pub const TOP_SOLDER: Layer = Layer(37);
    pub const BOTTOM_SOLDER: Layer = Layer(38);
    pub const DRILL_GUIDE: Layer = Layer(55);
    pub const KEEP_OUT: Layer = Layer(56);
    pub const DRILL_DRAWING: Layer = Layer(73);
    pub const MULTI_LAYER: Layer = Layer(74);

    /// Mid layer `n` (1-based) for 1..=30.
    pub fn mid(self) -> Option<u8> {
        (2..=31).contains(&self.0).then(|| (self.0 - 1) as u8)
    }
    /// Internal plane `n` (1-based) for 1..=16.
    pub fn plane(self) -> Option<u8> {
        (39..=54).contains(&self.0).then(|| (self.0 - 38) as u8)
    }
    /// Mechanical layer `n` (1-based): 1..=16 by the legacy byte, 17 and
    /// up by the saved id (#80).
    pub fn mechanical(self) -> Option<u16> {
        match self.0 {
            57..=72 => Some((self.0 - 56) as u16),
            id => layer_ids::mechanical_of_saved_id(id).filter(|&n| n > 16),
        }
    }

    /// An internal plane, by byte (1..16) or past it (17 and up, #82).
    /// Every plane rule (split lines, voids) goes by this, not by
    /// [`Layer::plane`], which names only the byte's planes.
    pub fn is_plane(self) -> bool {
        self.plane_number().is_some()
    }

    /// The plane number of an internal plane, by byte or past it (#86).
    pub fn plane_number(self) -> Option<u16> {
        self.plane().map(u16::from).or(self.plane_past_byte())
    }

    /// Top, bottom, a mid layer or a plane, those past the byte too (#82).
    pub fn is_copper(self) -> bool {
        self == Self::TOP
            || self == Self::BOTTOM
            || self.mid().is_some()
            || self.plane().is_some()
            || self.mid_past_byte().is_some()
            || self.plane_past_byte().is_some()
    }
}

/// Fields every binary primitive starts with.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Common {
    pub layer: Layer,
    pub locked: bool,
    pub keepout: bool,
    /// Bits 0x20 and 0x40 of the first flag byte: on a pad, its top and
    /// bottom faces tented (covered by solder mask, #41). Read on every
    /// record; only a pad's are used.
    pub tent_top: bool,
    pub tent_bottom: bool,
    pub net: Option<u16>,
    pub polygon: Option<u16>,
    pub component: Option<u16>,
    /// What a keepout blocks (#3): bits of [`ALL_RESTRICTIONS`], higher
    /// bits as read; on tracks, arcs, fills and regions, else 0.
    pub restrictions: u32,
    /// The second flag byte as read (a keepout is exactly 2 on those, #3).
    pub flags: u8,
    /// The saved layer id of the record's side field, 0 when it has none
    /// (#80; `layer_ids::apply_side_id`).
    pub layer_id: u32,
}

/// The polygon link of a piece of an internal plane's outline, not of a
/// signal pour (the link is `0xFFFF` on a free primitive).
pub const PLANE_OUTLINE_PIECE: u16 = 0xFFFE;

impl Common {
    /// The signal pour this primitive is a piece of, if any: its polygon
    /// link, less the plane outline mark.
    pub fn pour(&self) -> Option<u16> {
        self.polygon.filter(|&i| i != PLANE_OUTLINE_PIECE)
    }
}

/// Every keepout restriction: vias (0x01), tracks (0x02), copper such as
/// pours, regions and fills (0x04), SMD pads (0x08), through-hole pads
/// (0x10).
pub const ALL_RESTRICTIONS: u32 = 0x1F;

fn index(raw: u16) -> Option<u16> {
    (raw != u16::MAX).then_some(raw)
}

fn common(r: &mut Reader) -> Result<Common> {
    let layer = Layer(u32::from(r.u8("layer")?));
    let f1 = r.u8("flags")?;
    let f2 = r.u8("flags")?;
    let net = index(r.u16("net")?);
    let polygon = index(r.u16("polygon")?);
    let component = index(r.u16("component")?);
    r.skip(4, "reserved")?;
    Ok(Common {
        layer,
        // Bit 2 of the first flag byte is *unlocked*.
        locked: f1 & 0x04 == 0,
        keepout: f2 & 0x02 != 0,
        tent_top: f1 & 0x20 != 0,
        tent_bottom: f1 & 0x40 != 0,
        net,
        polygon,
        component,
        restrictions: 0,
        flags: f2,
        layer_id: 0,
    })
}

/// Binary coordinate unit: 1/10000 mil.
fn coord(r: &mut Reader, what: &'static str) -> Result<f64> {
    Ok(f64::from(r.i32(what)?) / 10_000.0)
}

fn pt(r: &mut Reader, what: &'static str) -> Result<Pt> {
    Ok(Pt::new(coord(r, what)?, coord(r, what)?))
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    pub common: Common,
    pub a: Pt,
    pub b: Pt,
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arc {
    pub common: Common,
    pub center: Pt,
    pub radius: f64,
    /// Degrees, counter-clockwise from +X.
    pub start: f64,
    pub end: f64,
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Via {
    pub common: Common,
    pub position: Pt,
    pub diameter: f64,
    pub hole: f64,
    pub start_layer: Layer,
    pub end_layer: Layer,
    /// The copper layers whose ring is removed, by legacy copper index
    /// (0 top, 1..30 Mid 1..30, 31 bottom), from [`VIA_RING_MAP_AT`]; none
    /// where the record ends before the map.
    pub removed_rings: [bool; 32],
    /// Its solder mask settings (#169); the tent bits are
    /// [`Common::tent_top`] and [`Common::tent_bottom`].
    pub mask: ViaMask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadShape {
    #[default]
    Round,
    Rect,
    Octagonal,
    RoundedRect,
}

impl PadShape {
    pub(crate) fn from_code(code: u8) -> Self {
        match code {
            2 => Self::Rect,
            3 => Self::Octagonal,
            9 => Self::RoundedRect,
            _ => Self::Round,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HoleShape {
    #[default]
    Round,
    Square,
    Slot,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pad {
    pub common: Common,
    pub name: String,
    pub position: Pt,
    pub size_top: Pt,
    pub size_mid: Pt,
    pub size_bottom: Pt,
    pub hole: f64,
    pub shape_top: PadShape,
    pub shape_bottom: PadShape,
    pub rotation: f64,
    pub plated: bool,
    pub hole_shape: HoleShape,
    /// Slot length for [`HoleShape::Slot`].
    pub slot_length: f64,
    /// A hole shape code other than 0 (round), 1 (square) or 2 (slot), as
    /// stored; the hole then reads as round.
    pub hole_shape_unknown: Option<u8>,
    /// The slot's axis, degrees counter-clockwise from the pad's own x
    /// axis (the pad's rotation turns it further).
    pub hole_rotation: f64,
    /// Top-layer corner radius, percent of the shorter side's half.
    pub corner_radius_pct: u8,
    /// Bottom-layer corner radius, likewise (`pcb_pad_corners`, #54).
    pub corner_radius_pct_bottom: u8,
    /// The pad's place among all records of its primitive stream, from 1
    /// (0 when not read from a stream): in a library footprint's stream,
    /// or in a board's pad stream. A region's `PADINDEX` names its pad by
    /// this number ([`Region::pad_record`]).
    pub record: usize,
    /// The pad's own paste expansion in mils (negative shrinks the
    /// opening); `None` when it follows the design rule.
    pub paste_expansion: Option<f64>,
    /// The pad's own solder mask expansion in mils; `None` when it follows
    /// the design rule.
    pub mask_expansion: Option<f64>,
    /// The paste and mask mode bytes as stored (offsets 101 and 102), cache
    /// states: 2 the pad's own value, 1 the value computed from the rule,
    /// 0 read as following the rule, as 1 is (assumed,
    /// `docs/FORMAT_NOTES.md`); `None` in a block too short to hold them.
    pub paste_mode: Option<u8>,
    pub mask_mode: Option<u8>,
    /// The paste and solder mask expansions in mils the board's rules gave
    /// the pad at its last save (mode byte 1, in the fields mode 2 keeps
    /// the pad's own value in); `None` in any other state, where no
    /// trusted value is stored.
    pub paste_rule_cache: Option<f64>,
    pub mask_rule_cache: Option<f64>,
    /// The pad's own bottom solder mask expansion in mils, when it is on
    /// its own mask settings and keeps a separate bottom value (flag at
    /// offset 120, value at 121, #44); `None` otherwise, when the bottom
    /// takes [`Pad::mask_expansion`].
    pub mask_expansion_bottom: Option<f64>,
    /// The pad's solder mask is measured from its hole edge (#47): on its
    /// own mask settings, bit 0x01 of the byte at offset 125. The opening
    /// is then a disk of the hole's diameter plus twice the expansion.
    pub mask_from_hole: bool,
    /// The shape codes of the main block as stored: top, mid, bottom.
    pub shape_codes: [u8; 3],
    /// The per-layer block, when the pad has one that reads whole.
    pub layers: Option<PadLayers>,
    /// The pad has a per-layer block that does not read whole.
    pub size_and_shape_unread: bool,
    /// The copper layers whose ring is removed, by legacy copper index
    /// (0 top, 1..30 Mid 1..30, 31 bottom): the per-layer block's map at
    /// [`PAD_RING_MAP_AT`]; none where the block is shorter. On a
    /// bottom-side pad the map follows the side flip.
    pub removed_rings: [bool; 32],
    /// How the pad's copper sizes go by layer (#161): the main block's
    /// byte at [`PAD_STACK_MODE_AT`]; simple when the block ends before it.
    pub stack_mode: PadStackMode,
    /// The per-layer row table at the tail of the per-layer block (#162,
    /// from [`PAD_TABLE_AT`]), read whether or not the block's geometry
    /// reads whole; `None` where the block ends before it.
    pub layer_table: Option<PadLayerTable>,
}

/// The main block's offset of a pad's stack mode byte (#161).
pub const PAD_STACK_MODE_AT: usize = 62;

/// How a pad's copper sizes go by layer (`docs/FORMAT_NOTES.md`, "Pad
/// stack mode").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadStackMode {
    /// 0: the top size on every copper layer.
    #[default]
    Simple,
    /// 1: the top size on top, the mid size on every inner layer, the
    /// bottom size on bottom.
    TopMiddleBottom,
    /// 2: a size per layer: the mid size on Mid 1, the per-layer block's
    /// slots on Mid 2 to Mid 30.
    Full,
    /// Another value, as stored.
    Other(u8),
}

impl PadStackMode {
    pub(crate) fn from_code(code: Option<u8>) -> Self {
        match code {
            None | Some(0) => Self::Simple,
            Some(1) => Self::TopMiddleBottom,
            Some(2) => Self::Full,
            Some(other) => Self::Other(other),
        }
    }
}

/// Where the removed-ring map starts in a pad's per-layer block: right
/// after its 596-byte geometry part, one byte per legacy copper index.
pub const PAD_RING_MAP_AT: usize = 596;

/// Where the removed-ring map starts in a via's record, one byte per
/// legacy copper index; byte 241 after it is not part of the map.
pub const VIA_RING_MAP_AT: usize = 209;

/// The 32 removed-ring flags of a map at `at` in `block`: a byte that is
/// not 0 is removed, and a byte past the block's end is kept.
pub fn ring_map(block: &[u8], at: usize) -> [bool; 32] {
    std::array::from_fn(|i| block.get(at + i).is_some_and(|b| *b != 0))
}

/// A pad's per-layer block (`docs/FORMAT_NOTES.md`): 29 mid-layer sizes
/// (all x, then all y) and shapes, 32 copper offsets from the hole (all x,
/// then all y; index 0 top, 31 bottom), and, when present, 32 per-layer
/// shapes (9 = rounded rectangle) with their corner radii.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PadLayers {
    pub mid_sizes: Vec<Pt>,
    pub mid_shapes: Vec<u8>,
    /// 64 values: x of layers 0..32, then y of layers 0..32, in mils.
    pub offsets: Vec<f64>,
    pub shapes: Option<Vec<u8>>,
    pub corner_radii: Vec<u8>,
}

impl PadLayers {
    /// The copper offset from the hole on layer `i` (0 top, 31 bottom).
    pub fn offset(&self, i: usize) -> (f64, f64) {
        (
            self.offsets.get(i).copied().unwrap_or(0.0),
            self.offsets.get(32 + i).copied().unwrap_or(0.0),
        )
    }
}

impl Pad {
    /// Whether the pad's own paste expansion shrinks its paste opening to
    /// nothing on the side whose copper is `size`: the pad has no paste.
    pub fn paste_removed(&self, size: Pt) -> bool {
        removes(self.paste_expansion, size)
    }

    /// As [`Pad::paste_removed`], for the solder mask opening.
    pub fn mask_removed(&self, size: Pt) -> bool {
        removes(self.mask_expansion, size)
    }
}

/// Whether an expansion shrinks an opening of copper `size` to nothing.
fn removes(expansion: Option<f64>, size: Pt) -> bool {
    expansion.is_some_and(|e| e <= -size.x.abs().min(size.y.abs()) / 2.0)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fill {
    pub common: Common,
    pub a: Pt,
    pub b: Pt,
    pub rotation: f64,
    /// The record's bytes 37..42 are not all zero: values that look like
    /// expansions but whose meaning is not settled (#132); not used.
    pub expansion_bytes_set: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Text {
    pub common: Common,
    pub position: Pt,
    pub height: f64,
    pub rotation: f64,
    pub mirrored: bool,
    pub stroke_width: f64,
    pub is_comment: bool,
    pub is_designator: bool,
    pub text: String,
    /// How the text is drawn: stroke font, TrueType font or barcode
    /// (`docs/FORMAT_NOTES.md`, "Board text fonts").
    pub font: TextFont,
    /// The TrueType font's name, for a TrueType text only: "Arial" when the
    /// record names none or its block ends before the whole name field;
    /// `None` otherwise, as a stroke text's name is stale.
    pub font_name: Option<String>,
    /// The inverted (knockout) flag as stored. It decides a TrueType text's
    /// knockout; a stroke text is drawn plainly with it, and a barcode has
    /// its own.
    pub inverted: bool,
    /// The bold and italic bytes as stored; they apply to TrueType text
    /// only. Italic's place is not seen set on a sample (FORMAT_NOTES).
    pub bold: bool,
    pub italic: bool,
    /// How far the knockout box reaches past the glyphs, mils; stale on a
    /// text that is not inverted, and None when the block ends before it.
    pub inverted_margin: Option<f64>,
    /// The "use inverted rectangle" byte: the knockout box is the saved
    /// text box, not the glyphs plus the margin.
    pub inverted_box: bool,
    /// What the position is the anchor of (#160): the frame, the
    /// justification and the snap point.
    pub anchor: TextAnchor,
}

/// Where a text's position sits on the text (`docs/FORMAT_NOTES.md`,
/// "Board text anchor"): unframed, the start of the baseline; framed, the
/// frame's lower-left corner. When the snap point is set, the point the
/// justification names on the text's box is put on it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextAnchor {
    /// The frame's width and height, mils, when the text is framed.
    pub frame: Option<(f64, f64)>,
    /// The justification as stored: 1..9 (column `(j-1)/3` left, centre,
    /// right; row `(j-1)%3` top, middle, bottom); 0 when the block ends
    /// before it.
    pub justification: u8,
    /// The snap point, mils: the justification is marked valid and the
    /// point is set.
    pub snap: Option<Pt>,
}

pub const TEXT_FRAME_WIDTH_AT: usize = 124;
pub const TEXT_FRAME_HEIGHT_AT: usize = 128;
pub const TEXT_JUSTIFICATION_AT: usize = 132;
pub const TEXT_FRAMED_AT: usize = 230;
pub const TEXT_JUSTIFICATION_VALID_AT: usize = 240;
/// The snap point's x then y, i32 internal units each; `i32::MIN` = unset.
pub const TEXT_SNAP_AT: usize = 244;

/// The frame, justification and snap point of a text's `main` block: each
/// absent when the block ends before its field.
pub fn text_anchor_fields(main: &[u8]) -> TextAnchor {
    let i32_at = |at: usize| {
        main.get(at..at + 4)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mils = |v: i32| f64::from(v) / 10_000.0;
    let framed = main.get(TEXT_FRAMED_AT).is_some_and(|b| *b != 0);
    let frame = framed
        .then(|| {
            Some((
                mils(i32_at(TEXT_FRAME_WIDTH_AT)?),
                mils(i32_at(TEXT_FRAME_HEIGHT_AT)?),
            ))
        })
        .flatten();
    let valid = main
        .get(TEXT_JUSTIFICATION_VALID_AT)
        .is_some_and(|b| *b != 0);
    let snap = match (i32_at(TEXT_SNAP_AT), i32_at(TEXT_SNAP_AT + 4)) {
        (Some(x), Some(y)) if valid && x != i32::MIN && y != i32::MIN => {
            Some(Pt::new(mils(x), mils(y)))
        }
        _ => None,
    };
    TextAnchor {
        frame,
        justification: main.get(TEXT_JUSTIFICATION_AT).copied().unwrap_or(0),
        snap,
    }
}

/// How a board text is drawn, from its font kind byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextFont {
    #[default]
    Stroke,
    TrueType,
    Barcode,
    /// A kind byte other than 0, 1 and 2, as stored.
    Other(u8),
}

impl TextFont {
    pub(crate) fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Stroke,
            1 => Self::TrueType,
            2 => Self::Barcode,
            other => Self::Other(other),
        }
    }
}

/// Offsets in a text's main block of the font fields (layout:
/// `docs/FORMAT_NOTES.md`, "Board text fonts").
pub const TEXT_FONT_KIND_AT: usize = 43;
/// The copy of the font kind inside the barcode block, which decides the
/// kind when the block reaches [`TEXT_BARCODE_BLOCK_END`].
pub const TEXT_FONT_KIND_COPY_AT: usize = 160;
pub const TEXT_BARCODE_BLOCK_END: usize = 230;
pub const TEXT_FONT_NAME_AT: usize = 46;
/// The font name's field: 32 UTF-16LE code units.
pub const TEXT_FONT_NAME_LEN: usize = 64;
pub const TEXT_INVERTED_AT: usize = 110;
pub const TEXT_BOLD_AT: usize = 44;
pub const TEXT_ITALIC_AT: usize = 45;
/// The knockout margin: a u32 in internal units.
pub const TEXT_INVERTED_MARGIN_AT: usize = 111;
pub const TEXT_INVERTED_BOX_AT: usize = 123;

/// The name a TrueType text with an empty name field is drawn in.
pub const TEXT_DEFAULT_TRUETYPE_FONT: &str = "Arial";

/// The font kind, TrueType name and inverted flag of a text's `main`
/// block, each read only when the block reaches the end of its field.
pub fn text_font_fields(main: &[u8]) -> (TextFont, Option<String>, bool) {
    let kind_at = if main.len() >= TEXT_BARCODE_BLOCK_END {
        TEXT_FONT_KIND_COPY_AT
    } else {
        TEXT_FONT_KIND_AT
    };
    let font = TextFont::from_code(main.get(kind_at).copied().unwrap_or(0));
    let truetype = matches!(font, TextFont::TrueType | TextFont::Other(_));
    let font_name = truetype.then(|| {
        let end = TEXT_FONT_NAME_AT + TEXT_FONT_NAME_LEN;
        let name = main.get(TEXT_FONT_NAME_AT..end).map(utf16_until_nul);
        // Trimmed, so "Arial " and "Arial" are one font; a name of spaces
        // is empty.
        match name.as_deref().map(str::trim) {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => TEXT_DEFAULT_TRUETYPE_FONT.to_string(),
        }
    });
    let inverted = main.get(TEXT_INVERTED_AT).is_some_and(|b| *b != 0);
    (font, font_name, inverted)
}

/// The bold, italic, knockout margin and knockout box fields of a text's
/// `main` block: a flag is off, and the margin None, when the block ends
/// before its field.
pub fn text_face_fields(main: &[u8]) -> TextFaceFields {
    let flag = |at: usize| main.get(at).is_some_and(|b| *b != 0);
    let margin = main
        .get(TEXT_INVERTED_MARGIN_AT..TEXT_INVERTED_MARGIN_AT + 4)
        .map(|b| f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])) / 10_000.0);
    TextFaceFields {
        bold: flag(TEXT_BOLD_AT),
        italic: flag(TEXT_ITALIC_AT),
        inverted_margin: margin,
        inverted_box: flag(TEXT_INVERTED_BOX_AT),
    }
}

/// What [`text_face_fields`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextFaceFields {
    pub bold: bool,
    pub italic: bool,
    pub inverted_margin: Option<f64>,
    pub inverted_box: bool,
}

/// UTF-16LE code units up to the first NUL unit; what follows it is
/// leftover bytes and is not decoded.
fn utf16_until_nul(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|u| *u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// A copper region, cutout, or board cutout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Region {
    pub common: Common,
    /// 0 copper, 1 polygon cutout, 2 board cutout (per `KIND=`).
    pub kind: i64,
    pub outline: Vec<Pt>,
    pub params: Params,
    /// The outline alone is not the whole region: a corner was not a
    /// finite number (left out, `outline_unread`), its holes did not read
    /// (`holes_unread`),
    /// the record holds the shape-based twin's corner layout, or it has
    /// holes (`holes` is then not empty).
    pub outline_lossy: bool,
    /// The holes that cut the region (#34), in the file's frame. Holes that
    /// cut nothing are left out.
    pub holes: Vec<Vec<Pt>>,
    /// A hole ran past the record or had a corner that is no number: the
    /// region's holes are not known, and `holes` is empty.
    pub holes_unread: bool,
    /// An outline corner was not a finite number and is left out of
    /// `outline`: the outline is not the source's.
    pub outline_unread: bool,
    /// The record holds its shape-based twin's corner layout (37-byte
    /// corners), which the 16-byte reading does not read whole: `outline`
    /// is not the source's and `holes` is empty.
    pub twin_layout: bool,
    /// Bytes after the last hole, of unknown meaning, not read.
    pub trailing_bytes: usize,
}

impl Region {
    /// The pad this region is part of, as [`Pad::record`]: `PADINDEX`
    /// counts every record of a library footprint's primitive stream from
    /// 1, or on a board the records of its pad stream from 1 (measured on
    /// one board's copper regions and assumed for its paste and solder mask
    /// regions, `docs/FORMAT_NOTES.md`). In the files checked so far it
    /// always names a pad the region touches. `Ok(None)` with no link
    /// (absent, or 0); `Err` with the text of a negative or unreadable one.
    pub fn pad_record(&self) -> std::result::Result<Option<usize>, String> {
        let Some(raw) = self.params.get("PADINDEX") else {
            return Ok(None);
        };
        match raw.trim().parse::<i64>() {
            Ok(0) => Ok(None),
            Ok(i) if i > 0 => usize::try_from(i).map(Some).map_err(|_| raw.to_string()),
            _ => Err(raw.to_string()),
        }
    }

    /// The kind as the file states it (`KIND=`); `None` when it states none
    /// or one that does not read as a number.
    pub fn stated_kind(&self) -> Option<i64> {
        self.params.i64("KIND")
    }

    /// A board cutout, as real files flag one: `ISBOARDCUTOUT`. (`KIND=2`
    /// is not taken as one: no file read so far shows it.)
    pub fn is_board_cutout(&self) -> bool {
        self.params.bool("ISBOARDCUTOUT")
    }

    /// `ISSHAPEBASED` as stored: FALSE on a straight-segment pour piece,
    /// TRUE on one saved here as its shape-based twin's copy; `None` when
    /// the record states none. The twin rule: [`ShapeRegion`].
    pub fn stated_shape_based(&self) -> Option<bool> {
        shape_regions::stated_shape_based(&self.params)
    }

    /// `SUBPOLYINDEX` as stored: the sub-polygon number within its pour,
    /// -1 off a pour; its exact meaning is not known.
    pub fn sub_polygon_index(&self) -> Option<i64> {
        self.params.i64("SUBPOLYINDEX")
    }
}

/// One vertex of a text-record outline (board shape, polygon).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vertex {
    pub at: Pt,
    /// `Some` when the edge leaving this vertex is an arc.
    pub arc: Option<VertexArc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VertexArc {
    pub center: Pt,
    pub radius: f64,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Polygon {
    pub layer: Layer,
    pub net: Option<u16>,
    pub vertices: Vec<Vertex>,
    pub params: Params,
}

impl Polygon {
    /// `SHELVED`: the pour is kept in the file but not active, and draws
    /// no copper; its saved pieces may still be in the file.
    pub fn is_shelved(&self) -> bool {
        self.params.bool("SHELVED")
    }

    /// `COPPERINVALIDATE`: the pour changed after its fill was saved, and
    /// needs a repour. Its saved pieces are still what it last poured.
    pub fn copper_invalidated(&self) -> bool {
        self.params.bool("COPPERINVALIDATE")
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Component {
    pub layer: Layer,
    pub position: Pt,
    pub rotation: f64,
    pub pattern: String,
    pub locked: bool,
    pub unique_id: String,
    pub source_library: String,
    pub description: String,
    pub params: Params,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Board {
    pub origin: Pt,
    pub outline: Vec<Vertex>,
    /// Copper layers, top to bottom, with their display names: the copper
    /// rows of [`Board::stack`].
    pub copper_stack: Vec<(Layer, String)>,
    /// The layer stack as read, with its family and notes (#86).
    pub stack: BoardStack,
    /// The mechanical layer pairs the header defines (#84).
    pub mechanical_pairs: MechPairs,
    pub params: Params,
}

/// Every primitive kind, as they appear in a footprint stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    Arc(Arc),
    // Boxed: a pad (with its per-layer stack) is far larger than the others.
    Pad(Box<Pad>),
    Via(Via),
    Track(Track),
    Text(Text),
    Fill(Fill),
    Region(Region),
}

/// A component body (record 12): a 3D model placement, from its text
/// parameters (`MODELID`, `MODEL.NAME`, `MODEL.3D.ROTX`, ...). Layout
/// observed in `tests/samples/Simple.PcbLib`: the common header, five
/// bytes, then the parameter text as a length-prefixed block; the outline
/// geometry after it is not read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Body {
    pub common: Common,
    pub params: Params,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Primitives {
    pub arcs: Vec<Arc>,
    pub pads: Vec<Pad>,
    pub vias: Vec<Via>,
    pub tracks: Vec<Track>,
    pub texts: Vec<Text>,
    pub fills: Vec<Fill>,
    pub regions: Vec<Region>,
    pub bodies: Vec<Body>,
    /// Primitive type ids this model skips, with counts.
    pub skipped: HashMap<u8, usize>,
}

impl Primitives {
    fn push(&mut self, p: Primitive) {
        match p {
            Primitive::Arc(x) => self.arcs.push(x),
            Primitive::Pad(x) => self.pads.push(*x),
            Primitive::Via(x) => self.vias.push(x),
            Primitive::Track(x) => self.tracks.push(x),
            Primitive::Text(x) => self.texts.push(x),
            Primitive::Fill(x) => self.fills.push(x),
            Primitive::Region(x) => self.regions.push(x),
        }
    }
}

/// One `.PcbDoc`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PcbDoc {
    pub board: Board,
    pub nets: Vec<String>,
    pub components: Vec<Component>,
    pub polygons: Vec<Polygon>,
    pub primitives: Primitives,
    pub layer_kinds: HashMap<Layer, LayerKind>,
    pub rules: crate::pcb_rules::Rules,
    /// The pads' custom mask shapes (`CustomMaskShapes/Data`, #45).
    pub mask_shapes: crate::pcb_mask_shapes::MaskShapes,
    /// Which tracks, arcs, fills and regions open the solder mask or paste
    /// (`ExtendedPrimitiveInformation/Data`, #132).
    pub primitive_masks: crate::pcb_primitive_masks::PrimitiveMasks,
    /// The object classes (`Classes6/Data`, #55).
    pub classes: crate::pcb_classes::Classes,
    /// The differential pairs (`DifferentialPairs6/Data`, #107).
    pub diff_pairs: crate::pcb_diff_pairs::DiffPairs,
    /// The dimensions (`Dimensions6/Data`, #97).
    pub dimensions: Vec<crate::pcb_dimensions::Dimension>,
    /// How `Dimensions6/Data` read: not at all, or cut short.
    pub dimension_storage: crate::pcb_dimensions::DimensionStorage,
    /// The font files the board embeds (`EmbeddedFonts6`, #168).
    pub embedded_fonts: crate::pcb_embedded_fonts::EmbeddedFonts,
    /// The shape-based regions (`ShapeBasedRegions6/Data`, #193): read,
    /// not imported. Kept apart from `primitives.regions`, which the board
    /// imports.
    pub shape_regions: ShapeRegions,
}

impl PcbDoc {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let mut c = Container::open(path)?;
        Self::from_container(&mut c)
    }

    pub fn from_container(c: &mut Container) -> Result<Self> {
        let wide = wide_strings(c.stream_opt("WideStrings6/Data")?.as_deref());
        let mut prims = Primitives::default();
        for storage in [
            "Arcs6", "Pads6", "Vias6", "Tracks6", "Texts6", "Fills6", "Regions6",
        ] {
            if let Some(data) = c.stream_opt(&format!("{storage}/Data"))? {
                parse_primitives(&data, storage, &wide, &mut prims)?;
            }
        }
        let nets = text_records(c.stream_opt("Nets6/Data")?.as_deref(), "Nets6")?
            .iter()
            .map(|p| p.string("NAME"))
            .collect();
        let components = text_records(c.stream_opt("Components6/Data")?.as_deref(), "Components6")?
            .iter()
            .map(component)
            .collect();
        let polygons = text_records(c.stream_opt("Polygons6/Data")?.as_deref(), "Polygons6")?
            .iter()
            .map(polygon)
            .collect();
        let board = text_records(c.stream_opt("Board6/Data")?.as_deref(), "Board6")?
            .first()
            .map(board)
            .unwrap_or_default();
        let layer_kinds = layer_kinds(c.stream_opt("LayerKindMapping/Data")?.as_deref());
        // Optional: a fault here marks the rules unread, not the board.
        let rules = crate::pcb_rules::rules_read(c.stream_opt("Rules6/Data"));
        // Optional too: a fault is counted, the pads left as they are.
        let mask_shapes =
            crate::pcb_mask_shapes::mask_shapes_read(c.stream_opt("CustomMaskShapes/Data"));
        // Optional too: a fault marks the dimensions unread, not the board.
        let (dimensions, dimension_storage) =
            crate::pcb_dimensions::dimensions_from(c.stream_opt("Dimensions6/Data"));
        Ok(Self {
            board,
            nets,
            components,
            polygons,
            primitives: prims,
            layer_kinds,
            rules,
            mask_shapes,
            // Optional too: a fault opens nothing and is reported.
            primitive_masks: crate::pcb_primitive_masks::primitive_masks_read(
                c.stream_opt("ExtendedPrimitiveInformation/Data"),
            ),
            classes: crate::pcb_classes::classes_read(c.stream_opt("Classes6/Data")),
            diff_pairs: crate::pcb_diff_pairs::diff_pairs_read(
                c.stream_opt("DifferentialPairs6/Data"),
            ),
            dimensions,
            dimension_storage,
            // Optional too: a fault keeps the records before it.
            embedded_fonts: crate::pcb_embedded_fonts::embedded_fonts_read(
                c.stream_opt("EmbeddedFonts6/Header"),
                c.stream_opt("EmbeddedFonts6/Data"),
            ),
            // Optional too: a fault keeps the records before it.
            shape_regions: shape_regions_read(c.stream_opt("ShapeBasedRegions6/Data")),
        })
    }

    pub fn net_name(&self, net: Option<u16>) -> Option<&str> {
        net.and_then(|n| self.nets.get(usize::from(n)))
            .map(String::as_str)
    }
}

/// One footprint in a `.PcbLib`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Footprint {
    pub name: String,
    pub primitives: Primitives,
    pub params: Params,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PcbLib {
    pub footprints: Vec<Footprint>,
    /// The library header (`Library/Data`): layer names and stack.
    pub params: Params,
    pub layer_kinds: HashMap<Layer, LayerKind>,
    /// The mechanical layer pairs the header defines (#84).
    pub mechanical_pairs: MechPairs,
    /// The container's root-entry modified time, if it records one.
    pub modified: Option<std::time::SystemTime>,
    /// The embedded model table (`Library/Models`), in stream order.
    pub models: Vec<LibModel>,
    /// The container's DIFAT had to be repaired to be read.
    pub repaired: bool,
    /// Root storages with a `Data` stream that are not footprints.
    pub skipped: Vec<SkippedStorage>,
}

/// A root storage of a footprint library read as not a footprint.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SkippedStorage {
    /// It is the library's `FileVersionInfo`.
    pub version_info: bool,
    /// Size of its `Data` stream.
    pub data_len: usize,
}

/// The footprint directory after `Library/Data`'s header: a `u32` count and
/// that many `[u32 len][length-prefixed name]` blocks.
fn footprint_list(r: &mut Reader) -> Option<Vec<String>> {
    let n = r.u32("footprint count").ok()? as usize;
    if n > r.remaining() / 5 {
        return None;
    }
    (0..n)
        .map(|_| pascal(r.block("footprint entry").ok()?))
        .collect::<Option<Vec<_>>>()
        .filter(|l| !l.is_empty())
}

/// The length-prefixed string a block opens with.
fn pascal(b: &[u8]) -> Option<String> {
    let n = *b.first()? as usize;
    Some(crate::params::decode_ansi(b.get(1..1 + n)?))
}

/// One entry of a library's model table: its record in `Library/Models/Data`
/// and the inflated bytes of numbered stream `Library/Models/<index>`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LibModel {
    /// The GUID a body's `MODELID` names, braces included.
    pub id: String,
    pub name: String,
    pub embedded: bool,
    /// The model file's bytes; `None` when not embedded or unreadable.
    pub data: Option<Vec<u8>>,
    /// Why `data` is absent although the model claims to be embedded.
    pub problem: Option<String>,
}

fn read_models(c: &mut Container, budget: &mut crate::limits::Budget) -> Result<Vec<LibModel>> {
    let Some(table) = c.stream_opt("Library/Models/Data")? else {
        return Ok(Vec::new());
    };
    let records = text_records(Some(&table), "Library/Models/Data")?;
    let mut out = Vec::new();
    for (i, p) in records.iter().enumerate() {
        let embedded = !p
            .get("EMBED")
            .is_some_and(|v| v.eq_ignore_ascii_case("FALSE"));
        let mut m = LibModel {
            id: p.string("ID"),
            name: p.string("NAME"),
            embedded,
            ..Default::default()
        };
        if embedded {
            match c.stream_opt(&format!("Library/Models/{i}")) {
                Ok(Some(raw)) => match budget.inflate_zlib(&format!("Library/Models/{i}"), &raw) {
                    Ok(buf) => m.data = Some(buf),
                    Err(e) => m.problem = Some(e.to_string()),
                },
                Ok(None) => m.problem = Some(format!("model stream Library/Models/{i} is missing")),
                Err(e) => m.problem = Some(e.to_string()),
            }
        }
        out.push(m);
    }
    Ok(out)
}

impl PcbLib {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let mut c = Container::open(path)?;
        Self::from_container(&mut c)
    }

    /// As [`PcbLib::open`], charging model inflation to a budget shared by
    /// the run (`limits.rs`).
    pub fn open_with(
        path: impl AsRef<std::path::Path>,
        budget: &mut crate::limits::Budget,
    ) -> Result<Self> {
        let mut c = Container::open(path)?;
        Self::from_container_with(&mut c, budget)
    }

    pub fn from_container(c: &mut Container) -> Result<Self> {
        Self::from_container_with(c, &mut crate::limits::Budget::default())
    }

    /// As [`PcbLib::from_container`], charging model inflation to a run-wide
    /// budget (`limits.rs`).
    pub fn from_container_with(
        c: &mut Container,
        budget: &mut crate::limits::Budget,
    ) -> Result<Self> {
        let mut lib = PcbLib {
            modified: c.modified(),
            repaired: c.repaired(),
            ..PcbLib::default()
        };
        let mut listed = None;
        if let Some(data) = c.stream_opt("Library/Data")? {
            // The header text record, then the footprint directory.
            let mut r = Reader::new(&data, "Library/Data");
            if let Ok(block) = r.block("library header") {
                lib.params = Params::parse(block);
                lib.mechanical_pairs = mechanical_pairs(&lib.params);
                listed = footprint_list(&mut r);
            }
        }
        lib.models = read_models(c, budget)?;
        lib.layer_kinds = layer_kinds(c.stream_opt("Library/LayerKindMapping/Data")?.as_deref());
        for storage in c.root_storages() {
            if storage == "Library" {
                continue;
            }
            let Some(data) = c.stream_opt(&format!("{storage}/Data"))? else {
                continue;
            };
            // A footprint's Data opens with a block holding its name. The
            // directory decides which storages are footprints; without one,
            // the block must hold exactly one length-prefixed string.
            let mut r = Reader::new(&data, "footprint Data");
            let name = r.block("footprint name").ok().and_then(|b| {
                let exact = b.first().map(|&n| n as usize + 1) == Some(b.len());
                let name = pascal(b)?;
                match &listed {
                    Some(list) => list.contains(&name).then_some(name),
                    None => exact.then_some(name),
                }
            });
            let Some(name) = name else {
                lib.skipped.push(SkippedStorage {
                    version_info: storage == "FileVersionInfo",
                    data_len: data.len(),
                });
                continue;
            };
            let wide = wide_strings(c.stream_opt(&format!("{storage}/WideStrings"))?.as_deref());
            let mut primitives = Primitives::default();
            parse_primitives(&data[r.pos()..], &storage, &wide, &mut primitives)?;
            let params = c
                .stream_opt(&format!("{storage}/Parameters"))?
                .and_then(|raw| text_records(Some(&raw), "Parameters").ok())
                .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
                .unwrap_or_default();
            lib.footprints.push(Footprint {
                name,
                primitives,
                params,
            });
        }
        Ok(lib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One via record of `len` zero bytes whose removed-ring bytes at
    /// `removed` (legacy copper indexes) are set to `value`.
    fn via_record(len: usize, removed: &[usize], value: u8) -> Vec<u8> {
        let mut block = vec![0u8; len];
        for i in removed {
            block[VIA_RING_MAP_AT + i] = value;
        }
        let mut data = vec![3u8];
        data.extend_from_slice(&(len as u32).to_le_bytes());
        data.extend(block);
        data
    }

    fn parsed_via(data: &[u8]) -> Via {
        let mut out = Primitives::default();
        parse_primitives(data, "Vias6", &HashMap::new(), &mut out).expect("parses");
        out.vias.into_iter().next().expect("one via")
    }

    /// #125: a via's map runs from byte 209 (top) through 240 (bottom), one
    /// byte per legacy copper index; any byte but 0 is removed, and byte
    /// 241 (the separate mask flag) is not part of it.
    #[test]
    fn a_vias_removed_rings_are_read_by_legacy_copper_index() {
        let mut data = via_record(321, &[1, 30], 1);
        data[5 + 241] = 1;
        let via = parsed_via(&data);
        let removed: Vec<usize> = (0..32).filter(|i| via.removed_rings[*i]).collect();
        assert_eq!(removed, [1, 30]);
        let odd = parsed_via(&via_record(321, &[2], 0x7F));
        assert!(
            odd.removed_rings[2],
            "a nonzero byte other than 1 is removed"
        );
    }

    /// #125: a record that ends at or before the map removes nothing; one
    /// that ends inside it reads the bytes it holds.
    #[test]
    fn a_short_via_record_removes_what_it_holds() {
        let short = parsed_via(&via_record(209, &[], 0));
        assert_eq!(short.removed_rings, [false; 32]);
        let via = parsed_via(&via_record(VIA_RING_MAP_AT + 3, &[1], 1));
        assert!(via.removed_rings[1]);
        assert!(!via.removed_rings[5]);
    }

    /// Review of #125: a whole pad record (type 2, six blocks) whose sixth
    /// block is 628 bytes with Mid 1 and Mid 2 removed: the map is read
    /// from that block, and a byte at the same place in the main block
    /// is not.
    #[test]
    fn a_pad_records_map_comes_from_its_sixth_block() {
        let block = |bytes: Vec<u8>| {
            let mut out = (bytes.len() as u32).to_le_bytes().to_vec();
            out.extend(bytes);
            out
        };
        let mut sixth = vec![0u8; 628];
        sixth[PAD_RING_MAP_AT + 1] = 1;
        sixth[PAD_RING_MAP_AT + 2] = 1;
        let mut main = vec![0u8; PAD_RING_MAP_AT + 32];
        main[PAD_RING_MAP_AT + 5] = 1;
        let mut data = vec![2u8];
        data.extend(block(vec![0]));
        data.extend(block(Vec::new()));
        data.extend(block(Vec::new()));
        data.extend(block(Vec::new()));
        data.extend(block(main));
        data.extend(block(sixth));
        let mut out = Primitives::default();
        parse_primitives(&data, "Pads6", &HashMap::new(), &mut out).expect("parses");
        let pad = out.pads.first().expect("one pad");
        let removed: Vec<usize> = (0..32).filter(|i| pad.removed_rings[*i]).collect();
        assert_eq!(removed, [1, 2]);
    }

    /// #161: a pad's stack mode is the main block's byte at 62 (0 simple,
    /// 1 top-middle-bottom, 2 full, another value kept); a main block that
    /// ends before it reads simple.
    #[test]
    fn a_pads_stack_mode_is_read_from_its_main_block() {
        let block = |bytes: Vec<u8>| {
            let mut out = (bytes.len() as u32).to_le_bytes().to_vec();
            out.extend(bytes);
            out
        };
        let read = |main: Vec<u8>| {
            let mut data = vec![2u8];
            data.extend(block(vec![0]));
            for _ in 0..3 {
                data.extend(block(Vec::new()));
            }
            data.extend(block(main));
            data.extend(block(Vec::new()));
            let mut out = Primitives::default();
            parse_primitives(&data, "Pads6", &HashMap::new(), &mut out).expect("parses");
            out.pads[0].stack_mode
        };
        let with = |code: u8| {
            let mut main = vec![0u8; 120];
            main[PAD_STACK_MODE_AT] = code;
            read(main)
        };
        assert_eq!(with(0), PadStackMode::Simple);
        assert_eq!(with(1), PadStackMode::TopMiddleBottom);
        assert_eq!(with(2), PadStackMode::Full);
        assert_eq!(with(7), PadStackMode::Other(7));
        assert_eq!(read(vec![0u8; PAD_STACK_MODE_AT]), PadStackMode::Simple);
    }

    /// #125: a pad's map sits at 596..627 of its per-layer block; a block
    /// of 596 bytes or none removes nothing, a partial one reads what it
    /// holds.
    #[test]
    fn a_pads_ring_map_follows_its_per_layer_block() {
        let mut block = vec![0u8; 651];
        block[PAD_RING_MAP_AT + 3] = 1;
        block[PAD_RING_MAP_AT + 31] = 2;
        let map = ring_map(&block, PAD_RING_MAP_AT);
        let removed: Vec<usize> = (0..32).filter(|i| map[*i]).collect();
        assert_eq!(removed, [3, 31]);
        assert_eq!(ring_map(&block[..596], PAD_RING_MAP_AT), [false; 32]);
        assert_eq!(ring_map(&[], PAD_RING_MAP_AT), [false; 32]);
        let partial = ring_map(&block[..600], PAD_RING_MAP_AT);
        assert!(partial[3] && !partial[31]);
    }

    /// A text main block of `len` zero bytes with font kind `kind` at 43,
    /// `name` written as UTF-16LE at 46 (then a NUL, then `leftover`), and
    /// the inverted byte at 110.
    fn text_main(len: usize, kind: u8, name: &str, leftover: &str, inverted: u8) -> Vec<u8> {
        let mut main = vec![0u8; len];
        let mut field: Vec<u8> = Vec::new();
        for unit in name
            .encode_utf16()
            .chain([0])
            .chain(leftover.encode_utf16())
        {
            field.extend(unit.to_le_bytes());
        }
        field.truncate(TEXT_FONT_NAME_LEN);
        let end = (TEXT_FONT_NAME_AT + field.len()).min(len);
        if end > TEXT_FONT_NAME_AT {
            main[TEXT_FONT_NAME_AT..end].copy_from_slice(&field[..end - TEXT_FONT_NAME_AT]);
        }
        if len > TEXT_FONT_KIND_AT {
            main[TEXT_FONT_KIND_AT] = kind;
        }
        if len > TEXT_FONT_KIND_COPY_AT {
            main[TEXT_FONT_KIND_COPY_AT] = kind;
        }
        if len > TEXT_INVERTED_AT {
            main[TEXT_INVERTED_AT] = inverted;
        }
        main
    }

    /// One text record (type 5): `main`, then a string block holding "T".
    fn parsed_text(main: Vec<u8>) -> Text {
        let mut data = vec![5u8];
        data.extend((main.len() as u32).to_le_bytes());
        data.extend(main);
        data.extend(2u32.to_le_bytes());
        data.extend([1u8, b'T']);
        let mut out = Primitives::default();
        parse_primitives(&data, "Texts6", &HashMap::new(), &mut out).expect("parses");
        out.texts.into_iter().next().expect("one text")
    }

    /// #126: a TrueType text names its font up to the first NUL, whatever
    /// leftovers follow; a stroke text's name is stale and not read; the
    /// inverted byte at 110 is read as stored.
    #[test]
    fn a_texts_font_kind_name_and_inverted_flag_are_read() {
        let t = parsed_text(text_main(252, 1, "Roboto Mono", "Calibri", 1));
        assert_eq!(t.font, TextFont::TrueType);
        assert_eq!(t.font_name.as_deref(), Some("Roboto Mono"));
        assert!(t.inverted);
        let stroke = parsed_text(text_main(252, 0, "Arial", "", 0));
        assert_eq!((stroke.font, stroke.font_name), (TextFont::Stroke, None));
        assert!(!stroke.inverted);
        let empty = parsed_text(text_main(252, 1, "", "Fira Code", 0));
        assert_eq!(
            empty.font_name.as_deref(),
            Some("Arial"),
            "an empty name is Arial"
        );
    }

    /// #126: from 230 bytes the kind copy at 160 decides, so a barcode with
    /// 0 at 43 is a barcode; a shorter block has only the byte at 43.
    #[test]
    fn the_kind_copy_decides_on_a_block_with_a_barcode_part() {
        let mut main = text_main(252, 0, "Arial", "", 0);
        main[TEXT_FONT_KIND_COPY_AT] = 2;
        assert_eq!(parsed_text(main).font, TextFont::Barcode);
        let mut short = text_main(226, 1, "Calibri", "", 0);
        short[TEXT_FONT_KIND_COPY_AT] = 0;
        let t = parsed_text(short);
        assert_eq!(t.font, TextFont::TrueType);
        assert_eq!(t.font_name.as_deref(), Some("Calibri"));
    }

    /// Review of #126: a kind byte the format does not define is kept as
    /// stored, with its name read; a name filling all 32 units with no NUL
    /// is read whole.
    #[test]
    fn an_undefined_kind_and_a_full_name_field() {
        let odd = parsed_text(text_main(252, 3, "Calibri", "", 0));
        assert_eq!(odd.font, TextFont::Other(3));
        assert_eq!(odd.font_name.as_deref(), Some("Calibri"));
        let full = "A".repeat(32);
        let t = parsed_text(text_main(252, 1, &full, "", 0));
        assert_eq!(t.font_name.as_deref(), Some(full.as_str()));
    }

    /// #126: a block too short for a field takes its default: a kind byte
    /// past the end reads stroke, a name field cut short reads Arial, an
    /// inverted byte past the end reads off.
    #[test]
    fn a_short_text_block_takes_the_defaults() {
        let stroke = parsed_text(text_main(43, 1, "", "", 0));
        assert_eq!(stroke.font, TextFont::Stroke);
        let cut = parsed_text(text_main(100, 1, "Calibri", "", 0));
        assert_eq!(cut.font, TextFont::TrueType);
        assert_eq!(cut.font_name.as_deref(), Some("Arial"));
        assert!(!cut.inverted);
    }

    /// #145: bold at 44, italic at 45, the knockout margin (u32, internal
    /// units, read as mils) at 111 and the knockout box byte at 123.
    #[test]
    fn a_texts_bold_italic_margin_and_box_are_read() {
        let mut main = text_main(252, 1, "Calibri", "", 1);
        main[TEXT_BOLD_AT] = 1;
        main[TEXT_ITALIC_AT] = 1;
        main[TEXT_INVERTED_MARGIN_AT..TEXT_INVERTED_MARGIN_AT + 4]
            .copy_from_slice(&50_000u32.to_le_bytes());
        main[TEXT_INVERTED_BOX_AT] = 1;
        let t = parsed_text(main);
        assert!(t.bold && t.italic && t.inverted_box);
        assert_eq!(t.inverted_margin, Some(5.0), "50000 internal units = 5 mil");
        let plain = parsed_text(text_main(252, 1, "Calibri", "", 0));
        assert!(!plain.bold && !plain.italic && !plain.inverted_box);
        assert_eq!(plain.inverted_margin, Some(0.0));
    }

    /// #160: the frame (flag at 230, width 124, height 128), the
    /// justification (132) and the snap point (244, 248), set only when the
    /// justification is valid (240) and neither coordinate is `i32::MIN`.
    #[test]
    fn a_texts_frame_justification_and_snap_point_are_read() {
        let mut main = text_main(252, 0, "", "", 0);
        let put = |main: &mut Vec<u8>, at: usize, v: i32| {
            main[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };
        put(&mut main, TEXT_FRAME_WIDTH_AT, 1_000_000);
        put(&mut main, TEXT_FRAME_HEIGHT_AT, 500_000);
        main[TEXT_JUSTIFICATION_AT] = 5;
        put(&mut main, TEXT_SNAP_AT, 20_000);
        put(&mut main, TEXT_SNAP_AT + 4, -30_000);
        let plain = parsed_text(main.clone()).anchor;
        assert_eq!(plain.frame, None, "not framed");
        assert_eq!(plain.justification, 5);
        assert_eq!(plain.snap, None, "justification not marked valid");
        main[TEXT_FRAMED_AT] = 1;
        main[TEXT_JUSTIFICATION_VALID_AT] = 1;
        let set = parsed_text(main.clone()).anchor;
        assert_eq!(set.frame, Some((100.0, 50.0)));
        assert_eq!(set.snap, Some(Pt::new(2.0, -3.0)));
        put(&mut main, TEXT_SNAP_AT, i32::MIN);
        assert_eq!(parsed_text(main.clone()).anchor.snap, None, "unset point");
        let short = text_anchor_fields(&main[..TEXT_JUSTIFICATION_AT]);
        assert_eq!(short, TextAnchor::default());
    }

    /// #145 review: a font name is trimmed, so trailing spaces name the same
    /// font, and a name of spaces reads Arial like an empty one.
    #[test]
    fn a_font_name_is_trimmed() {
        let spaced = parsed_text(text_main(252, 1, "Arial  ", "", 0));
        assert_eq!(spaced.font_name.as_deref(), Some("Arial"));
        let blank = parsed_text(text_main(252, 1, "   ", "", 0));
        assert_eq!(blank.font_name.as_deref(), Some("Arial"));
        let inner = parsed_text(text_main(252, 1, " Fira Code ", "", 0));
        assert_eq!(inner.font_name.as_deref(), Some("Fira Code"));
    }

    /// #145: a block that ends before a face field reads it off, and the
    /// margin None: a margin cut inside its four bytes is missing, not 0.
    #[test]
    fn a_short_text_block_has_no_face_fields() {
        let mut main = text_main(252, 1, "Calibri", "", 1);
        main[TEXT_BOLD_AT] = 1;
        main[TEXT_INVERTED_MARGIN_AT..TEXT_INVERTED_MARGIN_AT + 4]
            .copy_from_slice(&50_000u32.to_le_bytes());
        main[TEXT_INVERTED_BOX_AT] = 1;
        let bold_only = text_face_fields(&main[..TEXT_ITALIC_AT]);
        assert!(bold_only.bold && !bold_only.italic);
        let cut = text_face_fields(&main[..TEXT_INVERTED_MARGIN_AT + 3]);
        assert_eq!(cut.inverted_margin, None);
        assert!(!cut.inverted_box);
        let none = text_face_fields(&main[..TEXT_BOLD_AT]);
        assert_eq!(none, TextFaceFields::default());
    }

    #[test]
    fn layer_names() {
        assert_eq!(Layer::from_name("TOP"), Some(Layer::TOP));
        assert_eq!(Layer::from_name("MID3"), Some(Layer(4)));
        assert_eq!(Layer::from_name("MECHANICAL1"), Some(Layer(57)));
        assert_eq!(Layer::from_name("Mechanical 13"), Some(Layer(69)));
        assert_eq!(Layer::from_name("PLANE2"), Some(Layer(40)));
        assert!(Layer(40).is_copper() && !Layer::TOP_OVERLAY.is_copper());
        // #80: a mechanical layer of any number is a name (Mechanical 250
        // was refused before); Mechanical 0 is none.
        assert_eq!(
            Layer::from_name("MECHANICAL250"),
            Some(Layer::mechanical_n(250))
        );
        assert_eq!(Layer::from_name("MECHANICAL0"), None);
        assert_eq!(Layer::from_name("MID31"), None);
    }

    #[test]
    fn a_pad_sets_its_own_paste_expansion_with_the_manual_mode() {
        let mut main = vec![0u8; 194];
        main[86..90].copy_from_slice(&(-999_990_000i32).to_le_bytes());
        main[101] = 1;
        assert_eq!(manual_paste_expansion(&main), None, "rule");
        main[101] = 2;
        assert_eq!(manual_paste_expansion(&main), Some(-99_999.0));
        assert_eq!(
            manual_mask_expansion(&main),
            None,
            "the mask mode is its own"
        );
        assert_eq!(manual_paste_expansion(&main[..100]), None, "short block");
        let pad = Pad {
            paste_expansion: Some(-10.0),
            ..Default::default()
        };
        assert!(pad.paste_removed(Pt::new(20.0, 40.0)));
        assert!(!pad.paste_removed(Pt::new(30.0, 40.0)));
    }

    /// #41: bits 0x20 and 0x40 of the first flag byte are the top and
    /// bottom tenting, beside the unlocked bit 0x04.
    #[test]
    fn the_first_flag_byte_holds_the_tenting_of_each_face() {
        let read = |f1: u8| {
            let mut bytes = vec![1, f1, 0];
            bytes.extend([0xFF; 6]);
            bytes.extend([0; 4]);
            common(&mut Reader::new(&bytes, "test")).expect("reads")
        };
        let plain = read(0x04);
        assert!(!plain.tent_top && !plain.tent_bottom && !plain.locked);
        let top = read(0x24);
        assert!(top.tent_top && !top.tent_bottom && !top.locked);
        let both = read(0x60);
        assert!(both.tent_top && both.tent_bottom && both.locked);
    }

    /// The mask pair, as `Simple.PcbLib` shows it: the pad named
    /// `… Mask 0.05` has mode 2 at 102 and 0.05 mm (19685 units) at 90.
    #[test]
    fn a_pad_sets_its_own_mask_expansion_with_the_manual_mode() {
        let mut main = vec![0u8; 194];
        main[90..94].copy_from_slice(&19_685i32.to_le_bytes());
        main[102] = 1;
        assert_eq!(manual_mask_expansion(&main), None, "rule");
        main[102] = 2;
        assert_eq!(manual_mask_expansion(&main), Some(1.9685));
        assert_eq!(manual_paste_expansion(&main), None);
        let pad = Pad {
            mask_expansion: Some(-10.0),
            ..Default::default()
        };
        assert!(pad.mask_removed(Pt::new(20.0, 40.0)));
        assert!(!pad.paste_removed(Pt::new(20.0, 40.0)));
    }

    /// #47: bit 0x01 at 125 measures a manual pad's mask from its hole; the
    /// rule's mode, a clear bit, other bits alone, or a short block do not.
    #[test]
    fn a_manual_pad_measures_its_mask_from_the_hole_by_a_bit() {
        let mut main = vec![0u8; 126];
        main[102] = 2;
        assert!(!manual_mask_from_hole(&main), "clear");
        main[125] = 0x01;
        assert!(manual_mask_from_hole(&main));
        main[125] = 0xFE;
        assert!(!manual_mask_from_hole(&main), "other bits");
        main[125] = 0x03;
        assert!(manual_mask_from_hole(&main));
        main[102] = 1;
        assert!(!manual_mask_from_hole(&main), "rule mode");
        main[102] = 2;
        assert!(!manual_mask_from_hole(&main[..125]), "short");
    }

    /// #44: a manual pad's flag at 120 switches on the bottom expansion at
    /// 121; a clear flag, the rule's mode, or a block too short for either
    /// gives none.
    #[test]
    fn a_manual_pad_keeps_a_separate_bottom_mask_expansion() {
        let mut main = vec![0u8; 125];
        main[102] = 2;
        main[121..125].copy_from_slice(&(-120_000i32).to_le_bytes());
        assert_eq!(manual_bottom_mask_expansion(&main), None, "flag clear");
        main[120] = 1;
        assert_eq!(manual_bottom_mask_expansion(&main), Some(-12.0));
        main[120] = 0xFF;
        assert_eq!(manual_bottom_mask_expansion(&main), Some(-12.0), "nonzero");
        main[102] = 1;
        assert_eq!(manual_bottom_mask_expansion(&main), None, "rule mode");
        main[102] = 2;
        let (short_value, short_flag) = (&main[..124], &main[..120]);
        assert_eq!(manual_bottom_mask_expansion(short_value), None);
        assert_eq!(manual_bottom_mask_expansion(short_flag), None);
    }

    /// Mode byte 1 marks the stored expansions as the rule's value at the
    /// last save; 0 (no trusted saved value) and 2 (the pad's own) do not.
    #[test]
    fn a_pad_in_the_rule_mode_keeps_the_rule_cache() {
        let mut main = vec![0u8; 194];
        main[86..90].copy_from_slice(&(-20_000i32).to_le_bytes());
        main[90..94].copy_from_slice(&40_000i32.to_le_bytes());
        main[101] = 1;
        main[102] = 1;
        let cache = |m: &[u8]| {
            (
                expansion_in_mode(m, PASTE_MODE_AT, PASTE_VALUE_AT, MODE_RULE),
                expansion_in_mode(m, MASK_MODE_AT, MASK_VALUE_AT, MODE_RULE),
            )
        };
        assert_eq!(cache(&main), (Some(-2.0), Some(4.0)));
        assert_eq!(manual_paste_expansion(&main), None);
        main[101] = 0;
        main[102] = 2;
        assert_eq!(cache(&main), (None, None), "not computed, own");
        // Mode 0 gives no value of the pad's own either: it follows the rule.
        assert_eq!(manual_paste_expansion(&main), None, "not computed");
        assert_eq!(manual_mask_expansion(&main), Some(4.0), "own");
        assert_eq!(cache(&main[..100]), (None, None), "short block");
    }

    #[test]
    fn a_region_with_a_corner_that_is_no_number_is_lossy_and_bytes_after_it_are_counted() {
        let block = |corners: &[(f64, f64)], tail: &[u8]| {
            let mut b = vec![0u8; 13 + 5];
            let params = b"|KIND=0|";
            b.extend_from_slice(&(params.len() as u32).to_le_bytes());
            b.extend_from_slice(params);
            b.extend_from_slice(&(corners.len() as u32).to_le_bytes());
            for (x, y) in corners {
                b.extend_from_slice(&(x * 10_000.0).to_le_bytes());
                b.extend_from_slice(&(y * 10_000.0).to_le_bytes());
            }
            b.extend_from_slice(tail);
            b
        };
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let ok = region(&block(&square, &[]), "t").unwrap();
        assert!(!ok.outline_lossy);
        assert_eq!(ok.outline.len(), 4);
        let nan = [(0.0, 0.0), (f64::NAN, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let lossy = region(&block(&nan, &[]), "t").unwrap();
        assert!(lossy.outline_lossy && lossy.outline_unread);
        assert!(!ok.outline_unread);
        // #34: bytes after the outline (no holes) are data of unknown
        // meaning, counted; the region is whole.
        let tail = region(&block(&square, &[1, 2, 3]), "t").unwrap();
        assert!(!tail.outline_lossy);
        assert_eq!(tail.trailing_bytes, 3);
    }

    /// A region record with `holes` after its outline, the hole count at
    /// byte 14 as the file stores it, and `tail` after them.
    fn holed(outline: &[(f64, f64)], holes: &[&[(f64, f64)]], tail: &[u8]) -> Vec<u8> {
        let ring = |b: &mut Vec<u8>, corners: &[(f64, f64)]| {
            b.extend_from_slice(&(corners.len() as u32).to_le_bytes());
            for (x, y) in corners {
                b.extend_from_slice(&(x * 10_000.0).to_le_bytes());
                b.extend_from_slice(&(y * 10_000.0).to_le_bytes());
            }
        };
        let mut b = vec![0u8; 13 + 5];
        b[14..16].copy_from_slice(&(holes.len() as u16).to_le_bytes());
        let params = b"|KIND=0|";
        b.extend_from_slice(&(params.len() as u32).to_le_bytes());
        b.extend_from_slice(params);
        ring(&mut b, outline);
        for hole in holes {
            ring(&mut b, hole);
        }
        b.extend_from_slice(tail);
        b
    }

    const SQUARE: [(f64, f64); 4] = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    const HOLE: [(f64, f64); 4] = [(2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (4.0, 2.0)];

    /// #34: the holes after the outline are read; a closing corner and a
    /// second lap are dropped. A region with holes is otherwise whole.
    #[test]
    fn a_regions_holes_follow_its_outline() {
        let closed = [HOLE[0], HOLE[1], HOLE[2], HOLE[3], HOLE[0]];
        let twice = [HOLE, HOLE].concat();
        let r = region(&holed(&SQUARE, &[&closed[..], &twice[..]], &[]), "t").unwrap();
        assert_eq!(r.outline.len(), 4);
        assert!(r.outline_lossy, "the outline alone is not the region");
        assert_eq!(r.holes.len(), 2);
        let want: Vec<Pt> = HOLE.iter().map(|&(x, y)| Pt::new(x, y)).collect();
        assert_eq!(r.holes[0], want);
        assert_eq!(r.holes[1], want);
    }

    /// #34: holes that cut nothing (fewer than 3 corners, or all on one
    /// line, as the nearly coincident corners some pours save) are left
    /// out, and the region is whole.
    #[test]
    fn holes_that_cut_nothing_leave_the_region_whole() {
        let two: [(f64, f64); 2] = [(2.0, 2.0), (4.0, 4.0)];
        let line = [(2.0, 2.0), (3.0, 3.0), (4.0, 4.0)];
        let tiny = 1e-9 / 10_000.0;
        let flat = [(5.0, 5.0), (5.0 + tiny, 5.0), (5.0, 5.0 + tiny)];
        let r = region(&holed(&SQUARE, &[&two[..], &line[..], &flat[..]], &[]), "t").unwrap();
        assert!(r.holes.is_empty());
        assert!(!r.outline_lossy);
    }

    /// #34: an outline corner that is no number is left out and marked
    /// (`outline_unread`); the holes are still read.
    #[test]
    fn an_outline_corner_that_is_no_number_is_marked_with_holes_kept() {
        let nan = [SQUARE[0], (f64::NAN, 0.0), SQUARE[1], SQUARE[2], SQUARE[3]];
        let r = region(&holed(&nan, &[&HOLE], &[]), "t").unwrap();
        assert!(r.outline_unread && r.outline_lossy);
        assert_eq!(r.outline.len(), 4);
        assert_eq!(r.holes.len(), 1);
    }

    /// #34: a hole that crosses itself (a figure eight, whose signed area is
    /// 0) still cuts copper: it is kept.
    #[test]
    fn a_figure_eight_hole_is_kept() {
        let eight = [(2.0, 2.0), (4.0, 4.0), (4.0, 2.0), (2.0, 4.0)];
        let r = region(&holed(&SQUARE, &[&eight[..]], &[]), "t").unwrap();
        assert_eq!(r.holes.len(), 1);
        assert_eq!(r.holes[0].len(), 4);
    }

    /// #34: a hole count that runs past the record or a hole corner that
    /// is no number: the holes are not known (`holes_unread`), none kept,
    /// the outline still read.
    #[test]
    fn holes_that_do_not_read_are_marked_unread() {
        let mut short = holed(&SQUARE, &[&HOLE], &[]);
        short.truncate(short.len() - 8);
        let nan = [(2.0, 2.0), (f64::NAN, 4.0), (4.0, 4.0)];
        for bytes in [short, holed(&SQUARE, &[&nan], &[])] {
            let r = region(&bytes, "t").unwrap();
            assert!(r.outline_lossy);
            assert!(r.holes_unread);
            assert!(r.holes.is_empty());
            assert_eq!(r.outline.len(), 4);
        }
    }

    /// #34: bytes after the last hole are data of unknown meaning: the
    /// holes are kept and the bytes counted.
    #[test]
    fn bytes_after_the_holes_are_counted_and_the_holes_kept() {
        let r = region(&holed(&SQUARE, &[&HOLE], &[0, 1]), "t").unwrap();
        assert_eq!(r.holes.len(), 1);
        assert!(!r.holes_unread);
        assert_eq!(r.trailing_bytes, 2);
    }

    /// #34: a record whose outline is the shape-based twin's C + 1 corners
    /// of 37 bytes (met in library footprints) fits that layout to its end
    /// and not the 16-byte one: it is not read whole.
    #[test]
    fn a_record_in_the_twin_corner_layout_is_not_read_whole() {
        let mut b = vec![0u8; 13 + 5];
        let params = b"|KIND=0|";
        b.extend_from_slice(&(params.len() as u32).to_le_bytes());
        b.extend_from_slice(params);
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(&[0u8; 5 * 37]);
        let r = region(&b, "t").unwrap();
        assert!(r.outline_lossy);
        assert!(r.holes.is_empty());
        assert_eq!(r.trailing_bytes, 0);
        // The same bytes one short fit neither: only counted.
        b.pop();
        let r = region(&b, "t").unwrap();
        assert!(!r.outline_lossy);
        assert_eq!(r.trailing_bytes, 5 * 37 - 64 - 1);
    }

    /// A main subrecord of `len` zero bytes, its second flag byte `flag`,
    /// with the 32-bit `mask` at `at` when it fits.
    fn subrecord(len: usize, flag: u8, at: usize, mask: u32) -> Vec<u8> {
        let mut b = vec![0u8; len];
        b[2] = flag;
        if let Some(m) = b.get_mut(at..at + 4) {
            m.copy_from_slice(&mask.to_le_bytes());
        }
        b
    }

    /// #3: a track's, arc's and fill's keepout restriction mask is the
    /// 32-bit field at 45, 56 and 46 of a full-length main subrecord, its
    /// unknown bits kept; a shorter, older subrecord has none, and then a
    /// keepout blocks everything and anything else nothing. A keepout is
    /// exactly flag value 2.
    #[test]
    fn keepout_restrictions_are_read_where_the_record_has_them() {
        let read = |kind: &str, b: &[u8]| -> Common {
            match kind {
                "track" => track(b, "t").unwrap().common,
                "arc" => arc(b, "t").unwrap().common,
                _ => fill(b, "t").unwrap().common,
            }
        };
        for (kind, full, older, at) in [
            ("track", 49, 45, 45),
            ("arc", 60, 56, 56),
            ("fill", 50, 46, 46),
        ] {
            let c = read(kind, &subrecord(full, 2, at, 0x23));
            assert!(c.keepout, "{kind}");
            assert_eq!(c.restrictions, 0x23, "{kind}");
            let c = read(kind, &subrecord(older, 2, at, 0x03));
            assert_eq!(
                (c.keepout, c.restrictions),
                (true, ALL_RESTRICTIONS),
                "{kind}"
            );
            let c = read(kind, &subrecord(older, 0, at, 0));
            assert_eq!((c.keepout, c.restrictions), (false, 0), "{kind}");
            // Another bit beside 0x02 makes no keepout of these.
            assert!(!read(kind, &subrecord(full, 3, at, 0)).keepout, "{kind}");
        }
    }

    /// #3: a region's mask is its `KEEPOUTRESTRICTIONS` property, or the
    /// truncated `KEEPOUTRESTRIC` when that is the only one; with neither a
    /// keepout region blocks everything.
    #[test]
    fn a_regions_keepout_restrictions_are_a_property() {
        let block = |params: &[u8]| {
            let mut b = vec![0u8; 13 + 5];
            b[2] = 2;
            b.extend_from_slice(&(params.len() as u32).to_le_bytes());
            b.extend_from_slice(params);
            b.extend_from_slice(&0u32.to_le_bytes());
            b
        };
        let mask = |params: &[u8]| region(&block(params), "t").unwrap().common.restrictions;
        assert_eq!(mask(b"|KIND=0|KEEPOUTRESTRICTIONS=6|"), 6);
        assert_eq!(mask(b"|KIND=0|KEEPOUTRESTRIC=5|"), 5);
        let both = b"|KIND=0|KEEPOUTRESTRIC=5|KEEPOUTRESTRICTIONS=6|";
        assert_eq!(mask(both), 6);
        assert_eq!(mask(b"|KIND=0|"), ALL_RESTRICTIONS);
        // The key present decides, read or not: a full key that is no
        // mask does not fall back to the truncated one.
        let bad = b"|KEEPOUTRESTRIC=5|KEEPOUTRESTRICTIONS=x|";
        assert_eq!(mask(bad), ALL_RESTRICTIONS);
        let props = |raw: &[u8]| region_restrictions(&Params::parse(raw));
        assert_eq!(props(bad), Some(Err("x".to_string())));
        assert_eq!(
            props(b"|KEEPOUTRESTRICTIONS=-3|"),
            Some(Err("-3".to_string()))
        );
        assert_eq!(props(b"|KIND=0|"), None);
    }

    /// The per-layer block byte by byte, at the offsets FORMAT_NOTES gives:
    /// mid sizes (all x, then all y) at 0, mid shapes at 232, hole shape at
    /// 262, slot length at 263, hole rotation at 267, offsets at 275, the
    /// "shapes present" byte at 531, shapes at 532 and corner radii at 564.
    #[test]
    fn the_size_and_shape_block_is_read_at_its_offsets() {
        let mut b = vec![0u8; 651];
        let put =
            |b: &mut Vec<u8>, at: usize, v: i32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        for i in 0..29 {
            put(&mut b, 4 * i, 100_000 + i as i32); // x: 10 mil and up
            put(&mut b, 116 + 4 * i, 200_000); // y: 20 mil
            b[232 + i] = 2;
        }
        b[262] = 2;
        put(&mut b, 263, 600_000);
        b[267..275].copy_from_slice(&90.0f64.to_le_bytes());
        put(&mut b, 275 + 4 * 31, 50_000); // bottom x offset
        b[531] = 1;
        b[532] = 9;
        b[532 + 31] = 9;
        b[564] = 40;
        b[564 + 31] = 25;
        let mut pad = Pad::default();
        apply_size_and_shape(&b, &mut pad).unwrap();
        let l = pad.layers.as_ref().unwrap();
        assert_eq!(l.mid_sizes[0], Pt::new(10.0, 20.0));
        assert_eq!(l.mid_sizes[28], Pt::new(10.0028, 20.0));
        assert_eq!(l.mid_shapes, vec![2; 29]);
        assert_eq!(pad.hole_shape, HoleShape::Slot);
        assert_eq!(pad.slot_length, 60.0);
        assert_eq!(pad.hole_rotation, 90.0);
        assert_eq!(l.offset(31), (5.0, 0.0));
        assert_eq!(l.offset(0), (0.0, 0.0));
        assert_eq!(pad.shape_top, PadShape::RoundedRect);
        assert_eq!(pad.corner_radius_pct, 40);
        assert_eq!(pad.shape_bottom, PadShape::RoundedRect);
        assert_eq!(l.corner_radii[31], 25);
        assert_eq!(pad.hole_shape_unknown, None);
        // A hole shape code no file shows is read as round, and kept.
        b[262] = 5;
        let mut pad = Pad::default();
        apply_size_and_shape(&b, &mut pad).unwrap();
        assert_eq!(pad.hole_shape, HoleShape::Round);
        assert_eq!(pad.hole_shape_unknown, Some(5));
        // A block cut short does not read.
        assert!(apply_size_and_shape(&b[..400], &mut Pad::default()).is_err());
        // #39: cut just after the hole shape byte (a slot, code 2), it
        // leaves the pad's hole as the main block has it.
        b[262] = 2;
        let mut pad = Pad::default();
        assert!(apply_size_and_shape(&b[..264], &mut pad).is_err());
        assert_eq!(pad.hole_shape, HoleShape::Round);
        assert_eq!(pad.hole_shape_unknown, None);
        assert_eq!((pad.slot_length, pad.hole_rotation), (0.0, 0.0));
        assert!(pad.layers.is_none());
        // Cut inside the offsets, after the slot length (60) and the hole
        // rotation (90) are read: neither is written either.
        let mut pad = Pad::default();
        assert!(apply_size_and_shape(&b[..300], &mut pad).is_err());
        assert_eq!(pad.hole_shape, HoleShape::Round);
        assert_eq!((pad.slot_length, pad.hole_rotation), (0.0, 0.0));
        assert!(pad.layers.is_none());
        // The y half of the offsets runs from 403 (32 x values, then 32 y
        // values); with "shapes present" 0, the per-layer shapes are not
        // taken, whatever they hold.
        b[262] = 0;
        put(&mut b, 403, 75_000); // top y offset: 7.5 mil
        put(&mut b, 403 + 4 * 31, -25_000); // bottom y offset: -2.5 mil
        b[531] = 0;
        let mut pad = Pad::default();
        apply_size_and_shape(&b, &mut pad).unwrap();
        let l = pad.layers.as_ref().unwrap();
        assert_eq!(l.offset(0), (0.0, 7.5));
        assert_eq!(l.offset(31), (5.0, -2.5));
        assert_eq!(l.shapes, None);
        assert_eq!(pad.shape_top, PadShape::Round);
        assert_eq!(pad.shape_bottom, PadShape::Round);
        assert_eq!(pad.corner_radius_pct, 0);
    }

    #[test]
    fn a_pad_link_that_is_negative_or_no_number_is_an_error() {
        let with = |p: &str| Region {
            params: Params::parse(p.as_bytes()),
            ..Default::default()
        };
        assert_eq!(with("|KIND=0|").pad_record(), Ok(None));
        assert_eq!(with("|PADINDEX=0|").pad_record(), Ok(None));
        assert_eq!(with("|PADINDEX=7|").pad_record(), Ok(Some(7)));
        assert!(with("|PADINDEX=-1|").pad_record().is_err());
        assert!(with("|PADINDEX=x|").pad_record().is_err());
        assert_eq!(with("|PADINDEX=7|").stated_kind(), None);
        // #45: a paste or solder mask region's link reads the same way: a
        // record from 1, 0 no link.
        assert_eq!(with("|KIND=0|PADINDEX=0|").pad_record(), Ok(None));
        assert_eq!(with("|KIND=0|PADINDEX=1|").pad_record(), Ok(Some(1)));
        assert_eq!(with("|KIND=0|PADINDEX=7|").pad_record(), Ok(Some(7)));
        assert!(with("|KIND=0|PADINDEX=-1|").pad_record().is_err());
    }
}
