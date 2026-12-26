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

/// Altium's layer numbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Layer(pub u8);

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
        (2..=31).contains(&self.0).then(|| self.0 - 1)
    }
    /// Internal plane `n` (1-based) for 1..=16.
    pub fn plane(self) -> Option<u8> {
        (39..=54).contains(&self.0).then(|| self.0 - 38)
    }
    /// Mechanical layer `n` (1-based) for 1..=16.
    pub fn mechanical(self) -> Option<u8> {
        (57..=72).contains(&self.0).then(|| self.0 - 56)
    }

    pub fn is_copper(self) -> bool {
        self == Self::TOP || self == Self::BOTTOM || self.mid().is_some() || self.plane().is_some()
    }

    /// Parse the text-record spelling (`TOP`, `MID3`, `MECHANICAL1`, ...).
    pub fn from_name(name: &str) -> Option<Layer> {
        let n = name
            .trim()
            .to_ascii_uppercase()
            .replace([' ', '-', '_'], "");
        let num = |prefix: &str| n.strip_prefix(prefix).and_then(|r| r.parse::<u8>().ok());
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
                    .filter(|m| (1..=16).contains(m));
                mid.map(|m| Layer(m + 1))
                    .or(plane.map(|m| Layer(m + 38)))
                    .or(mech.map(|m| Layer(m + 56)))?
            }
        })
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
}

fn index(raw: u16) -> Option<u16> {
    (raw != u16::MAX).then_some(raw)
}

fn common(r: &mut Reader) -> Result<Common> {
    let layer = Layer(r.u8("layer")?);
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
    fn from_code(code: u8) -> Self {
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
}

/// A copper region, cutout, or board cutout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Region {
    pub common: Common,
    /// 0 copper, 1 polygon cutout, 2 board cutout (per `KIND=`).
    pub kind: i64,
    pub outline: Vec<Pt>,
    pub params: Params,
    /// The outline as read is not the whole of it: a corner was not a
    /// finite number (left out), or bytes follow the corners.
    pub outline_lossy: bool,
}

impl Region {
    /// The pad this region is part of, as [`Pad::record`]: `PADINDEX`
    /// counts every record of a library footprint's primitive stream from
    /// 1, or on a board the records of its pad stream from 1 (measured on
    /// one board's copper regions, `docs/FORMAT_NOTES.md`). In the files
    /// checked so far it always names a pad the region touches. `Ok(None)`
    /// with no link (absent, or 0); `Err` with the text of a negative or
    /// unreadable one.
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

    /// A board paste or solder mask region's pad, as its place in the
    /// board's pad list from 0 (#45): `PADINDEX` as stored, 0 included.
    /// `Ok(None)` with none; `Err` with the text of a negative or
    /// unreadable one. Not proven by a capture; the caller checks the pad
    /// lies under the region (`docs/FORMAT_NOTES.md`, "Custom mask
    /// shapes").
    pub fn pad_index(&self) -> std::result::Result<Option<usize>, String> {
        let Some(raw) = self.params.get("PADINDEX") else {
            return Ok(None);
        };
        raw.trim()
            .parse::<usize>()
            .map(Some)
            .map_err(|_| raw.to_string())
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

/// Mechanical-layer roles from `LayerKindMapping`: layer -> kind.
///
/// Layout: a length-prefixed UTF-16 version string, a `u32` checksum, a
/// `u32` count, then `count` pairs of `u32` (layer id, kind).
pub fn layer_kinds(data: Option<&[u8]>) -> HashMap<u8, LayerKind> {
    let mut map = HashMap::new();
    let Some(data) = data else { return map };
    let mut r = Reader::new(data, "LayerKindMapping");
    let header = |r: &mut Reader| -> Result<u32> {
        r.block("version")?;
        r.skip(4, "checksum")?;
        r.u32("count")
    };
    let Ok(n) = header(&mut r) else { return map };
    for _ in 0..n.min(256) {
        let (Ok(layer), Ok(kind)) = (r.u32("layer"), r.u32("kind")) else {
            break;
        };
        if let (Ok(layer), Some(kind)) = (u8::try_from(layer), LayerKind::from_code(kind)) {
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
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Board {
    pub origin: Pt,
    pub outline: Vec<Vertex>,
    /// Copper layers, top to bottom, with their display names.
    pub copper_stack: Vec<(Layer, String)>,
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
    pub layer_kinds: HashMap<u8, LayerKind>,
    pub rules: crate::pcb_rules::Rules,
    /// The pads' custom mask shapes (`CustomMaskShapes/Data`, #45).
    pub mask_shapes: crate::pcb_mask_shapes::MaskShapes,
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
        Ok(Self {
            board,
            nets,
            components,
            polygons,
            primitives: prims,
            layer_kinds,
            rules,
            mask_shapes,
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
    pub layer_kinds: HashMap<u8, LayerKind>,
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

/// `[u32 len][text]` records, as used by Nets6, Components6, Board6 ...
pub fn text_records(data: Option<&[u8]>, stream: &str) -> Result<Vec<Params>> {
    let Some(data) = data else {
        return Ok(Vec::new());
    };
    let mut r = Reader::new(data, stream);
    let mut out = Vec::new();
    while r.remaining() >= 4 {
        out.push(Params::parse(r.block("text record")?));
    }
    Ok(out)
}

/// `WideStrings6`: `[u32 index][u32 byte len][UTF-16LE]` entries.
fn wide_strings(data: Option<&[u8]>) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Some(data) = data else { return map };
    // Some files store this as a single text record of ENCODEDTEXTn keys.
    if data.len() > 4 && data[4] == b'|' {
        if let Ok(recs) = text_records(Some(data), "WideStrings") {
            for p in recs {
                for (k, v) in p.iter() {
                    if let Some(n) = k.to_ascii_uppercase().strip_prefix("ENCODEDTEXT")
                        && let Ok(i) = n.parse::<u32>()
                    {
                        let text: String = v
                            .split(',')
                            .filter_map(|c| c.trim().parse::<u32>().ok())
                            .filter_map(char::from_u32)
                            .collect();
                        map.insert(i, text);
                    }
                }
            }
        }
        return map;
    }
    let mut r = Reader::new(data, "WideStrings");
    while r.remaining() >= 8 {
        let (Ok(i), Ok(bytes)) = (r.u32("index"), r.block("text")) else {
            break;
        };
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        map.insert(i, String::from_utf16_lossy(&units));
    }
    map
}

/// Parse a run of `[u8 type][blocks...]` primitive records.
pub fn parse_primitives(
    data: &[u8],
    stream: &str,
    wide: &HashMap<u32, String>,
    out: &mut Primitives,
) -> Result<()> {
    let mut r = Reader::new(data, stream);
    let mut record = 0;
    while !r.is_empty() {
        let ty = r.u8("primitive type")?;
        record += 1;
        match ty {
            1 => out.push(Primitive::Arc(arc(r.block("arc")?, stream)?)),
            2 => out.push(Primitive::Pad(Box::new(Pad {
                record,
                ..pad(&mut r)?
            }))),
            3 => out.push(Primitive::Via(via(r.block("via")?, stream)?)),
            4 => out.push(Primitive::Track(track(r.block("track")?, stream)?)),
            5 => {
                let main = r.block("text")?;
                let string = r.block("text string")?;
                out.push(Primitive::Text(text(main, string, wide, stream)?));
            }
            6 => out.push(Primitive::Fill(fill(r.block("fill")?, stream)?)),
            11 => out.push(Primitive::Region(region(r.block("region")?, stream)?)),
            12 => {
                let block = r.block("component body")?;
                // Boards count bodies as skipped (the board converter reports
                // them); libraries read them.
                *out.skipped.entry(12).or_default() += 1;
                if let Ok(b) = body(block, stream) {
                    out.bodies.push(b);
                }
            }
            // 16 dimension, ...: single-block records. A 0 ends the
            // stream; data after it is counted as one unread record of
            // type 0, so the caller can tell.
            0 => {
                if !r.is_empty() {
                    *out.skipped.entry(0).or_default() += 1;
                }
                break;
            }
            other => {
                r.block("skipped primitive")?;
                *out.skipped.entry(other).or_default() += 1;
            }
        }
    }
    Ok(())
}

fn body(b: &[u8], s: &str) -> Result<Body> {
    let mut r = Reader::new(b, s);
    let common = common(&mut r)?;
    r.skip(5, "body reserved")?;
    let text = r.block("body parameters")?;
    Ok(Body {
        common,
        params: Params::parse(text),
    })
}

fn track(b: &[u8], s: &str) -> Result<Track> {
    let mut r = Reader::new(b, s);
    let common = common(&mut r)?;
    Ok(Track {
        common,
        a: pt(&mut r, "track start")?,
        b: pt(&mut r, "track end")?,
        width: coord(&mut r, "track width")?,
    })
}

fn arc(b: &[u8], s: &str) -> Result<Arc> {
    let mut r = Reader::new(b, s);
    let common = common(&mut r)?;
    Ok(Arc {
        common,
        center: pt(&mut r, "arc center")?,
        radius: coord(&mut r, "arc radius")?,
        start: r.f64_finite("arc start")?,
        end: r.f64_finite("arc end")?,
        width: coord(&mut r, "arc width")?,
    })
}

fn via(b: &[u8], s: &str) -> Result<Via> {
    let mut r = Reader::new(b, s);
    let common = common(&mut r)?;
    let position = pt(&mut r, "via position")?;
    let diameter = coord(&mut r, "via diameter")?;
    let hole = coord(&mut r, "via hole")?;
    let start_layer = Layer(r.u8("via start layer")?);
    let end_layer = Layer(r.u8("via end layer")?);
    Ok(Via {
        common,
        position,
        diameter,
        hole,
        start_layer,
        end_layer,
    })
}

fn fill(b: &[u8], s: &str) -> Result<Fill> {
    let mut r = Reader::new(b, s);
    let common = common(&mut r)?;
    Ok(Fill {
        common,
        a: pt(&mut r, "fill a")?,
        b: pt(&mut r, "fill b")?,
        rotation: r.f64_finite("fill rotation")?,
    })
}

fn pad(r: &mut Reader) -> Result<Pad> {
    let name_block = r.block("pad name")?;
    let name = Reader::new(name_block, "pad name")
        .pascal_str("pad name")
        .unwrap_or_default();
    r.block("pad block 1")?;
    r.block("pad block 2")?;
    r.block("pad block 3")?;
    let main = r.block("pad main")?;
    let shape_block = r.block("pad size-and-shape")?;

    let mut m = Reader::new(main, "pad main");
    let common = common(&mut m)?;
    let position = pt(&mut m, "pad position")?;
    let size_top = pt(&mut m, "pad top size")?;
    let size_mid = pt(&mut m, "pad mid size")?;
    let size_bottom = pt(&mut m, "pad bottom size")?;
    let hole = coord(&mut m, "pad hole")?;
    let shape_codes = [
        m.u8("pad top shape")?,
        m.u8("pad mid shape")?,
        m.u8("pad bottom shape")?,
    ];
    let shape_top = PadShape::from_code(shape_codes[0]);
    let shape_bottom = PadShape::from_code(shape_codes[2]);
    let rotation = m.f64_finite("pad rotation")?;
    let plated = m.u8("pad plated")? != 0;

    let mut pad = Pad {
        common,
        name,
        position,
        size_top,
        size_mid,
        size_bottom,
        hole,
        shape_top,
        shape_bottom,
        rotation,
        plated,
        paste_expansion: manual_paste_expansion(main),
        mask_expansion: manual_mask_expansion(main),
        paste_mode: main.get(PASTE_MODE_AT).copied(),
        mask_mode: main.get(MASK_MODE_AT).copied(),
        paste_rule_cache: expansion_in_mode(main, PASTE_MODE_AT, PASTE_VALUE_AT, MODE_RULE),
        mask_rule_cache: expansion_in_mode(main, MASK_MODE_AT, MASK_VALUE_AT, MODE_RULE),
        mask_expansion_bottom: manual_bottom_mask_expansion(main),
        mask_from_hole: manual_mask_from_hole(main),
        shape_codes,
        ..Default::default()
    };
    // A short or odd block leaves the pad as the main block has it, and
    // says so: the caller judges.
    if !shape_block.is_empty() && apply_size_and_shape(shape_block, &mut pad).is_err() {
        pad.size_and_shape_unread = true;
    }
    Ok(pad)
}

/// Offsets in the pad main block of the paste and mask mode bytes and of
/// the expansions they qualify. Layout: `docs/FORMAT_NOTES.md`, "Pad mask
/// and paste expansion".
const PASTE_MODE_AT: usize = 101;
const PASTE_VALUE_AT: usize = 86;
const MASK_MODE_AT: usize = 102;
const MASK_VALUE_AT: usize = 90;

/// Mode byte 1: the stored expansion is the value the rule gave the pad.
const MODE_RULE: u8 = 1;
/// Mode byte 2 (manual): the stored expansion is the pad's own.
const MODE_MANUAL: u8 = 2;

/// The pad's own paste expansion in mils, when it sets one: mode byte 2
/// (manual) at offset 101 of the main block, the value an `i32` coordinate
/// at 86. `None` when the pad follows the rule or the block is too short.
fn manual_paste_expansion(main: &[u8]) -> Option<f64> {
    expansion_in_mode(main, PASTE_MODE_AT, PASTE_VALUE_AT, MODE_MANUAL)
}

/// The pad's own solder mask expansion in mils, as the paste one: mode byte
/// at offset 102, value at 90.
fn manual_mask_expansion(main: &[u8]) -> Option<f64> {
    expansion_in_mode(main, MASK_MODE_AT, MASK_VALUE_AT, MODE_MANUAL)
}

/// Offsets in the pad main block of the "separate bottom mask" flag byte
/// and the bottom solder mask expansion it switches on (#44). Layout:
/// `docs/FORMAT_NOTES.md`, "Pad mask and paste expansion".
const MASK_BOTTOM_FLAG_AT: usize = 120;
const MASK_BOTTOM_VALUE_AT: usize = 121;

/// The pad's own bottom solder mask expansion in mils: a pad on its own
/// mask settings (mode 2 at 102) whose flag at 120 is set (nonzero), the
/// value an `i32` coordinate at 121. `None` otherwise, under the rule, or
/// in a block too short to hold either.
fn manual_bottom_mask_expansion(main: &[u8]) -> Option<f64> {
    if *main.get(MASK_MODE_AT)? != MODE_MANUAL || *main.get(MASK_BOTTOM_FLAG_AT)? == 0 {
        return None;
    }
    let at = MASK_BOTTOM_VALUE_AT;
    let raw: [u8; 4] = main.get(at..at + 4)?.try_into().ok()?;
    Some(f64::from(i32::from_le_bytes(raw)) / 10_000.0)
}

/// Offset in the pad main block of the byte whose bit 0x01 says the solder
/// mask is measured from the hole edge (#47).
const MASK_FROM_HOLE_AT: usize = 125;

/// Whether a pad on its own mask settings (mode 2 at 102) measures its
/// solder mask from its hole edge; false under the rule or in a block too
/// short to hold the byte.
fn manual_mask_from_hole(main: &[u8]) -> bool {
    main.get(MASK_MODE_AT) == Some(&MODE_MANUAL)
        && main.get(MASK_FROM_HOLE_AT).is_some_and(|b| b & 0x01 != 0)
}

/// The expansion at `value_at` in mils when the mode byte at `mode_at` is
/// `mode`; `None` otherwise or in a block too short to hold either.
fn expansion_in_mode(main: &[u8], mode_at: usize, value_at: usize, mode: u8) -> Option<f64> {
    if *main.get(mode_at)? != mode {
        return None;
    }
    let raw: [u8; 4] = main.get(value_at..value_at + 4)?.try_into().ok()?;
    Some(f64::from(i32::from_le_bytes(raw)) / 10_000.0)
}

/// The optional per-layer block: 29 mid-layer sizes and shapes, the hole
/// shape, slot length, per-layer offsets, then per-layer alternate shapes
/// and corner radii (index 0 = top).
fn apply_size_and_shape(b: &[u8], pad: &mut Pad) -> Result<()> {
    let mut r = Reader::new(b, "pad size-and-shape");
    let mut xs = Vec::with_capacity(29);
    for _ in 0..29 {
        xs.push(coord(&mut r, "mid size x")?);
    }
    let mut mids = Vec::with_capacity(29);
    for x in xs {
        mids.push(Pt::new(x, coord(&mut r, "mid size y")?));
    }
    let mid_shapes = r.take(29, "mid shapes")?.to_vec();
    r.skip(1, "reserved")?;
    // Held until the block reads whole: a block cut short leaves the pad
    // as its main block has it (#39).
    let code = r.u8("hole shape")?;
    let hole_shape = match code {
        1 => HoleShape::Square,
        2 => HoleShape::Slot,
        _ => HoleShape::Round,
    };
    let slot_length = coord(&mut r, "slot length")?;
    // Kept as read, a value that is not finite included: the caller judges.
    let hole_rotation = r.f64("hole rotation")?;
    let mut offsets = Vec::with_capacity(64);
    for _ in 0..64 {
        offsets.push(coord(&mut r, "offset")?);
    }
    let has_alt = r.u8("alt shapes present")? != 0;
    let alt: Vec<u8> = r.take(32, "alt shapes")?.to_vec();
    let radius: Vec<u8> = r.take(32, "corner radius")?.to_vec();
    pad.hole_shape = hole_shape;
    // Read as round, and said: no file read so far shows another code.
    pad.hole_shape_unknown = (code > 2).then_some(code);
    pad.slot_length = slot_length;
    pad.hole_rotation = hole_rotation;
    if has_alt && alt[0] == 9 {
        pad.shape_top = PadShape::RoundedRect;
        pad.corner_radius_pct = radius[0];
    }
    if has_alt && alt[31] == 9 {
        pad.shape_bottom = PadShape::RoundedRect;
    }
    pad.layers = Some(PadLayers {
        mid_sizes: mids,
        mid_shapes,
        offsets,
        shapes: has_alt.then(|| alt.clone()),
        corner_radii: radius,
    });
    Ok(())
}

fn text(main: &[u8], string: &[u8], wide: &HashMap<u32, String>, s: &str) -> Result<Text> {
    let mut r = Reader::new(main, s);
    let common = common(&mut r)?;
    let position = pt(&mut r, "text position")?;
    let height = coord(&mut r, "text height")?;
    r.skip(2, "stroke font")?;
    let rotation = r.f64_finite("text rotation")?;
    let mirrored = r.u8("text mirror")? != 0;
    let stroke_width = coord(&mut r, "text stroke width")?;
    let is_comment = r.u8("is comment")? != 0;
    let is_designator = r.u8("is designator")? != 0;
    // The wide-string index sits at a fixed offset in current files.
    let wide_text = main
        .get(115..119)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .and_then(|i| wide.get(&i))
        .filter(|t| !t.is_empty())
        .cloned();
    let ansi = Reader::new(string, s)
        .pascal_str("text")
        .unwrap_or_default();
    Ok(Text {
        common,
        position,
        height,
        rotation,
        mirrored,
        stroke_width,
        is_comment,
        is_designator,
        text: wide_text.unwrap_or(ansi),
    })
}

fn region(b: &[u8], s: &str) -> Result<Region> {
    let mut r = Reader::new(b, s);
    let common = common(&mut r)?;
    r.skip(5, "region reserved")?;
    let params = Params::parse(r.block("region params")?);
    let n = r.u32("region vertex count")? as usize;
    let mut outline = Vec::with_capacity(n.min(1 << 16));
    let mut outline_lossy = false;
    for _ in 0..n {
        let x = r.f64("region x")? / 10_000.0;
        let y = r.f64("region y")? / 10_000.0;
        if x.is_finite() && y.is_finite() {
            outline.push(Pt::new(x, y));
        } else {
            outline_lossy = true;
        }
    }
    // Bytes after the outline (holes, in a layout not read) are not read.
    outline_lossy |= !r.is_empty();
    Ok(Region {
        common,
        kind: params.i64("KIND").unwrap_or(0),
        outline,
        params,
        outline_lossy,
    })
}

fn mils(p: &Params, key: &str) -> f64 {
    p.pcb_mils(key).unwrap_or(0.0)
}

fn component(p: &Params) -> Component {
    Component {
        layer: Layer::from_name(p.str("LAYER")).unwrap_or(Layer::TOP),
        position: Pt::new(mils(p, "X"), mils(p, "Y")),
        rotation: p.f64_or("ROTATION", 0.0),
        pattern: p.string("PATTERN"),
        locked: p.bool("LOCKED"),
        unique_id: p.string("UNIQUEID"),
        source_library: p.string("SOURCEFOOTPRINTLIBRARY"),
        description: p.string("FOOTPRINTDESCRIPTION"),
        params: p.clone(),
    }
}

fn vertices(p: &Params) -> Vec<Vertex> {
    let mut out = Vec::new();
    for i in 0.. {
        let (Some(x), Some(y)) = (p.pcb_mils(&format!("VX{i}")), p.pcb_mils(&format!("VY{i}")))
        else {
            break;
        };
        let arc = (p.i64(&format!("KIND{i}")) == Some(1)).then(|| VertexArc {
            center: Pt::new(mils(p, &format!("CX{i}")), mils(p, &format!("CY{i}"))),
            radius: mils(p, &format!("R{i}")),
            start: p.f64_or(&format!("SA{i}"), 0.0),
            end: p.f64_or(&format!("EA{i}"), 0.0),
        });
        out.push(Vertex {
            at: Pt::new(x, y),
            arc,
        });
    }
    out
}

fn polygon(p: &Params) -> Polygon {
    Polygon {
        layer: Layer::from_name(p.str("LAYER")).unwrap_or(Layer::TOP),
        net: p
            .i64("NET")
            .and_then(|n| u16::try_from(n).ok())
            .and_then(index),
        vertices: vertices(p),
        params: p.clone(),
    }
}

fn board(p: &Params) -> Board {
    // Copper order is a linked list: LAYERnNEXT from the top layer.
    let name = |id: u8| {
        let n = p.string(&format!("LAYER{id}NAME"));
        if n.is_empty() {
            format!("Layer {id}")
        } else {
            n
        }
    };
    let mut stack = vec![(Layer::TOP, name(Layer::TOP.0))];
    let mut id = Layer::TOP.0;
    while id != Layer::BOTTOM.0 && stack.len() < 34 {
        let next = p
            .i64(&format!("LAYER{id}NEXT"))
            .and_then(|n| u8::try_from(n).ok())
            .filter(|&n| n != 0 && Layer(n).is_copper())
            .unwrap_or(Layer::BOTTOM.0);
        stack.push((Layer(next), name(next)));
        id = next;
    }
    Board {
        origin: Pt::new(mils(p, "ORIGINX"), mils(p, "ORIGINY")),
        outline: vertices(p),
        copper_stack: stack,
        params: p.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_names() {
        assert_eq!(Layer::from_name("TOP"), Some(Layer::TOP));
        assert_eq!(Layer::from_name("MID3"), Some(Layer(4)));
        assert_eq!(Layer::from_name("MECHANICAL1"), Some(Layer(57)));
        assert_eq!(Layer::from_name("Mechanical 13"), Some(Layer(69)));
        assert_eq!(Layer::from_name("PLANE2"), Some(Layer(40)));
        assert!(Layer(40).is_copper() && !Layer::TOP_OVERLAY.is_copper());
        assert_eq!(Layer::from_name("MECHANICAL250"), None);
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
    fn a_region_with_a_corner_that_is_no_number_or_bytes_after_it_is_lossy() {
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
        assert!(region(&block(&nan, &[]), "t").unwrap().outline_lossy);
        assert!(
            region(&block(&square, &[1, 2, 3]), "t")
                .unwrap()
                .outline_lossy
        );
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
        // #45: an opening region's index counts from 0, 0 included.
        assert_eq!(with("|KIND=0|").pad_index(), Ok(None));
        assert_eq!(with("|PADINDEX=0|").pad_index(), Ok(Some(0)));
        assert_eq!(with("|PADINDEX=7|").pad_index(), Ok(Some(7)));
        assert!(with("|PADINDEX=-1|").pad_index().is_err());
    }
}
