//! The record parsers of [`super`]: text records, wide strings and the
//! binary primitive records.

use super::*;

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
pub(super) fn wide_strings(data: Option<&[u8]>) -> HashMap<u32, String> {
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

pub(super) fn body(b: &[u8], s: &str) -> Result<Body> {
    let mut r = Reader::new(b, s);
    let mut common = common(&mut r)?;
    r.skip(5, "body reserved")?;
    let params = Params::parse(r.block("body parameters")?);
    // A body on Mechanical 17 and up names it in `V7_LAYER` (#80).
    if let Some(layer) = super::layer_ids::token_layer(&params, &["V7_LAYER"]) {
        common.layer = layer;
    }
    Ok(Body { common, params })
}

/// A region's keepout restriction mask (#3), from its properties: the
/// `KEEPOUTRESTRICTIONS` key when present, else the truncated
/// `KEEPOUTRESTRIC` some writers use. `None` when neither is present;
/// `Err` with the text when the one present is no 32-bit mask (the reader
/// then takes the mask of a region without one).
pub fn region_restrictions(params: &Params) -> Option<std::result::Result<u32, String>> {
    let keys = ["KEEPOUTRESTRICTIONS", "KEEPOUTRESTRIC"];
    let raw = keys.iter().find_map(|k| params.get(k))?;
    Some(raw.trim().parse::<u32>().map_err(|_| raw.to_string()))
}

/// Whether a track, arc, fill or region is a keepout (#3): its second flag
/// byte is exactly 2 (a via's is a bit of it, read in [`common`]).
fn is_keepout(b: &[u8]) -> bool {
    b.get(2) == Some(&2)
}

/// What a keepout without a stored mask blocks: everything when it is
/// one, nothing else.
fn unstored_mask(keepout: bool) -> u32 {
    if keepout { ALL_RESTRICTIONS } else { 0 }
}

/// The keepout flag and restriction mask (#3) of a track, arc or fill
/// whose main subrecord `b` stores the mask as 32 bits at `at`, when it is
/// long enough; an older, shorter subrecord has none.
fn keepout_of(common: &mut Common, b: &[u8], at: usize) {
    common.keepout = is_keepout(b);
    let stored = b.get(at..at + 4).and_then(|m| <[u8; 4]>::try_from(m).ok());
    common.restrictions = stored.map_or(unstored_mask(common.keepout), u32::from_le_bytes);
}

/// The side field of a track, arc or fill (#80): a saved layer id at
/// `at`, read only from the full subrecord of `len` bytes (track 49, arc
/// 60, fill 50); the older shorter form has none.
fn side_id(common: &mut Common, b: &[u8], at: usize, len: usize) {
    super::layer_ids::apply_side_id(common, b, at, len);
}

pub(super) fn track(b: &[u8], s: &str) -> Result<Track> {
    let mut r = Reader::new(b, s);
    let mut common = common(&mut r)?;
    keepout_of(&mut common, b, 45);
    side_id(&mut common, b, 41, 49);
    Ok(Track {
        common,
        a: pt(&mut r, "track start")?,
        b: pt(&mut r, "track end")?,
        width: coord(&mut r, "track width")?,
    })
}

pub(super) fn arc(b: &[u8], s: &str) -> Result<Arc> {
    let mut r = Reader::new(b, s);
    let mut common = common(&mut r)?;
    keepout_of(&mut common, b, 56);
    side_id(&mut common, b, 52, 60);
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
    let start_layer = Layer(u32::from(r.u8("via start layer")?));
    let end_layer = Layer(u32::from(r.u8("via end layer")?));
    Ok(Via {
        common,
        position,
        diameter,
        hole,
        start_layer,
        end_layer,
        removed_rings: ring_map(b, VIA_RING_MAP_AT),
        mask: super::via_mask::read(b),
    })
}

pub(super) fn fill(b: &[u8], s: &str) -> Result<Fill> {
    let mut r = Reader::new(b, s);
    let mut common = common(&mut r)?;
    keepout_of(&mut common, b, 46);
    side_id(&mut common, b, 42, 50);
    Ok(Fill {
        common,
        a: pt(&mut r, "fill a")?,
        b: pt(&mut r, "fill b")?,
        rotation: r.f64_finite("fill rotation")?,
        expansion_bytes_set: fill_expansion_bytes_set(b),
    })
}

/// Whether a fill record's i32 at 37..41 or its u8 at 41 (newer files) is
/// not zero. They look like solder and paste expansions but do not decide
/// the fill's openings; their meaning is not settled (`docs/FORMAT_NOTES.md`,
/// "Primitive mask and paste openings").
fn fill_expansion_bytes_set(b: &[u8]) -> bool {
    let word = b.get(37..41).is_some_and(|w| w.iter().any(|&x| x != 0));
    let byte = b.get(41).is_some_and(|&x| x != 0);
    word || byte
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
        // Read whether or not the block's geometry reads whole: the map
        // has its own place, and a shorter block removes nothing.
        removed_rings: ring_map(shape_block, PAD_RING_MAP_AT),
        stack_mode: PadStackMode::from_code(main.get(PAD_STACK_MODE_AT).copied()),
        layer_table: super::pad_table::layer_table(shape_block),
        ..Default::default()
    };
    // A short or odd block leaves the pad as the main block has it, and
    // says so: the caller judges.
    if !shape_block.is_empty() && apply_size_and_shape(shape_block, &mut pad).is_err() {
        pad.size_and_shape_unread = true;
    }
    // The side field (#80) at 114 of the main block, the record's fifth
    // (the samples' pads hold their layer's id there); a pad on Mechanical
    // 17 and up is not seen (Medium).
    side_id(&mut pad.common, main, 114, 118);
    Ok(pad)
}

/// Offsets in the pad main block of the paste and mask mode bytes and of
/// the expansions they qualify. Layout: `docs/FORMAT_NOTES.md`, "Pad mask
/// and paste expansion".
pub(super) const PASTE_MODE_AT: usize = 101;
pub(super) const PASTE_VALUE_AT: usize = 86;
pub(super) const MASK_MODE_AT: usize = 102;
pub(super) const MASK_VALUE_AT: usize = 90;

/// Mode byte 1: the stored expansion is the value the rule gave the pad.
pub(super) const MODE_RULE: u8 = 1;
/// Mode byte 2 (manual): the stored expansion is the pad's own.
const MODE_MANUAL: u8 = 2;

/// The pad's own paste expansion in mils, when it sets one: mode byte 2
/// (manual) at offset 101 of the main block, the value an `i32` coordinate
/// at 86. `None` when the pad follows the rule or the block is too short.
pub(super) fn manual_paste_expansion(main: &[u8]) -> Option<f64> {
    expansion_in_mode(main, PASTE_MODE_AT, PASTE_VALUE_AT, MODE_MANUAL)
}

/// The pad's own solder mask expansion in mils, as the paste one: mode byte
/// at offset 102, value at 90.
pub(super) fn manual_mask_expansion(main: &[u8]) -> Option<f64> {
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
pub(super) fn manual_bottom_mask_expansion(main: &[u8]) -> Option<f64> {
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
pub(super) fn manual_mask_from_hole(main: &[u8]) -> bool {
    main.get(MASK_MODE_AT) == Some(&MODE_MANUAL)
        && main.get(MASK_FROM_HOLE_AT).is_some_and(|b| b & 0x01 != 0)
}

/// The expansion at `value_at` in mils when the mode byte at `mode_at` is
/// `mode`; `None` otherwise or in a block too short to hold either.
pub(super) fn expansion_in_mode(
    main: &[u8],
    mode_at: usize,
    value_at: usize,
    mode: u8,
) -> Option<f64> {
    if *main.get(mode_at)? != mode {
        return None;
    }
    let raw: [u8; 4] = main.get(value_at..value_at + 4)?.try_into().ok()?;
    Some(f64::from(i32::from_le_bytes(raw)) / 10_000.0)
}

/// The optional per-layer block: 29 mid-layer sizes and shapes, the hole
/// shape, slot length, per-layer offsets, then per-layer alternate shapes
/// and corner radii (index 0 = top).
pub(super) fn apply_size_and_shape(b: &[u8], pad: &mut Pad) -> Result<()> {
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
    crate::pcb_pad_corners::apply_corners(pad, has_alt.then_some(alt.as_slice()), &radius);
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
    let mut common = common(&mut r)?;
    // The side field (#80), in the block from 137, when the main block is
    // 230 bytes or more.
    side_id(&mut common, main, 226, 230);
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
    let (font, font_name, inverted) = text_font_fields(main);
    let face = text_face_fields(main);
    Ok(Text {
        font,
        font_name,
        inverted,
        bold: face.bold,
        italic: face.italic,
        inverted_margin: face.inverted_margin,
        inverted_box: face.inverted_box,
        anchor: text_anchor_fields(main),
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

/// The head every region record starts with, straight-segment or
/// shape-based (`b` the record, read by `r` from its start): the common
/// header, its hole count and its parameters, the layer `V7_LAYER` names
/// and the keepout's restrictions applied.
pub(super) fn region_head(b: &[u8], r: &mut Reader) -> Result<(Common, u16, Params)> {
    let mut common = common(r)?;
    r.skip(1, "region reserved")?;
    let hole_count = r.u16("region hole count")?;
    r.skip(2, "region reserved")?;
    let params = Params::parse(r.block("region params")?);
    // A region on Mechanical 17 and up by `V7_LAYER` (#80; not seen: Medium).
    if let Some(layer) = super::layer_ids::token_layer(&params, &["V7_LAYER"]) {
        common.layer = layer;
    }
    common.keepout = is_keepout(b);
    common.restrictions = match region_restrictions(&params) {
        Some(Ok(mask)) => mask,
        _ => unstored_mask(common.keepout),
    };
    Ok((common, hole_count, params))
}

pub(super) fn region(b: &[u8], s: &str) -> Result<Region> {
    let mut r = Reader::new(b, s);
    let (common, hole_count, params) = region_head(b, &mut r)?;
    let body = &b[r.pos()..];
    let n = r.u32("region vertex count")? as usize;
    let mut outline = Vec::with_capacity(n.min(r.remaining() / 16));
    let mut outline_unread = false;
    for _ in 0..n {
        let x = r.f64("region x")? / 10_000.0;
        let y = r.f64("region y")? / 10_000.0;
        if x.is_finite() && y.is_finite() {
            outline.push(Pt::new(x, y));
        } else {
            outline_unread = true;
        }
    }
    let mut outline_lossy = outline_unread;
    // The holes follow the outline (#34), then bytes of unknown meaning,
    // kept as a count. A hole that does not read leaves no holes.
    let read = region_holes(&mut r, hole_count);
    let holes_unread = read.is_none();
    let mut trailing_bytes = r.remaining();
    let mut holes = read.map(usable_holes).unwrap_or_default();
    // A library record may hold its outline as the 37-byte corners of the
    // shape-based twin: the 16-byte reading does not end with the record,
    // and that one does. It is not read whole.
    let twin_layout = (holes_unread || trailing_bytes > 0) && fits_twin_layout(body, hole_count);
    if twin_layout {
        holes.clear();
        trailing_bytes = 0;
    }
    outline_lossy |= holes_unread || twin_layout || !holes.is_empty();
    Ok(Region {
        common,
        kind: params.i64("KIND").unwrap_or(0),
        outline,
        params,
        outline_lossy,
        holes,
        holes_unread: holes_unread && !twin_layout,
        outline_unread: outline_unread && !twin_layout,
        twin_layout,
        trailing_bytes,
    })
}

/// Whether `body` (a region record from its outline's count on) holds,
/// exactly to its end, a count C, C + 1 corners of 37 bytes and `holes`
/// holes of 16-byte corners: the shape-based twin's layout.
fn fits_twin_layout(body: &[u8], holes: u16) -> bool {
    fn corners(r: &mut Reader<'_>, size: usize, extra: usize) -> Option<()> {
        let n = r.u32("corner count").ok()? as usize;
        let bytes = n.checked_add(extra)?.checked_mul(size)?;
        r.skip(bytes, "corners").ok()
    }
    let mut r = Reader::new(body, "region");
    corners(&mut r, 37, 1).is_some()
        && (0..holes).all(|_| corners(&mut r, 16, 0).is_some())
        && r.is_empty()
}

/// `count` holes after a region's outline, each a `u32` corner count and
/// that many (f64 x, f64 y) corners in 1/10000 mil; `None` when one runs
/// past the record or has a corner that is no number.
pub(super) fn region_holes(r: &mut Reader, count: u16) -> Option<Vec<Vec<Pt>>> {
    let mut holes = Vec::with_capacity(usize::from(count).min(r.remaining() / 4));
    for _ in 0..count {
        let n = r.u32("region hole corner count").ok()? as usize;
        let mut hole = Vec::with_capacity(n.min(r.remaining() / 16));
        for _ in 0..n {
            let x = r.f64("region hole x").ok()? / 10_000.0;
            let y = r.f64("region hole y").ok()? / 10_000.0;
            if !(x.is_finite() && y.is_finite()) {
                return None;
            }
            hole.push(Pt::new(x, y));
        }
        holes.push(hole);
    }
    Some(holes)
}

/// The holes that cut copper: a closing corner and repeated corners
/// dropped, a ring stored as several identical laps taken once. A hole
/// whose corners all lie on one line (within one unit of the file, as the
/// nearly coincident corners some pours save) cuts nothing and is left
/// out; a ring that crosses itself is kept.
fn usable_holes(holes: Vec<Vec<Pt>>) -> Vec<Vec<Pt>> {
    (holes.into_iter())
        .map(|mut ring| {
            ring.dedup();
            if ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            one_lap(ring)
        })
        .filter(|ring| !on_one_line(ring))
        .collect()
}

/// Whether every corner of `ring` lies within one unit of the file
/// (1/10000 mil) of one line: the line from the corner furthest from the
/// first to the corner furthest from that one (the two ends, when the
/// corners are on a line). A ring of fewer than 3 corners always does.
fn on_one_line(ring: &[Pt]) -> bool {
    const TOLERANCE_MIL: f64 = 1e-4;
    let dist = |a: Pt, b: Pt| (a.x - b.x).hypot(a.y - b.y);
    let furthest =
        |from: Pt| (ring.iter().copied()).max_by(|&p, &q| dist(from, p).total_cmp(&dist(from, q)));
    if ring.len() < 3 {
        return true;
    }
    let Some(a) = furthest(ring[0]) else {
        return true;
    };
    let Some(b) = furthest(a) else {
        return true;
    };
    let length = dist(a, b);
    if length <= TOLERANCE_MIL {
        return true;
    }
    ring.iter().all(|p| {
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        (cross / length).abs() <= TOLERANCE_MIL
    })
}

/// `ring` with a repeat of its first lap left out, when the whole ring is
/// that lap stored several times.
fn one_lap(ring: Vec<Pt>) -> Vec<Pt> {
    let n = ring.len();
    let lap = (3..n)
        .filter(|&p| n.is_multiple_of(p))
        .find(|&p| (p..n).all(|i| ring[i] == ring[i % p]));
    match lap {
        Some(p) => ring[..p].to_vec(),
        None => ring,
    }
}

fn mils(p: &Params, key: &str) -> f64 {
    p.pcb_mils(key).unwrap_or(0.0)
}

pub(super) fn component(p: &Params) -> Component {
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

pub(super) fn polygon(p: &Params) -> Polygon {
    // `LAYER_V7` beside `LAYER=UNKNOWN` names Mechanical 17 and up (#80;
    // not seen: Medium).
    let v7 = super::layer_ids::token_layer(p, &["LAYER_V7"]);
    Polygon {
        layer: v7
            .or_else(|| Layer::from_name(p.str("LAYER")))
            .unwrap_or(Layer::TOP),
        net: p
            .i64("NET")
            .and_then(|n| u16::try_from(n).ok())
            .and_then(index),
        vertices: vertices(p),
        params: p.clone(),
    }
}

pub(super) fn board(p: &Params) -> Board {
    // The stack from the newest row family present (#86).
    let stack = super::stack::read_stack(p);
    Board {
        origin: Pt::new(mils(p, "ORIGINX"), mils(p, "ORIGINY")),
        outline: vertices(p),
        copper_stack: stack.copper(),
        stack,
        mechanical_pairs: super::mechanical_pairs(p),
        params: p.clone(),
    }
}
