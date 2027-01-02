//! A CFF face's metrics (#206). A CFF glyph states no box, so each glyph is
//! walked here through Signex's own drawing (its CFF reader and its bounds),
//! and the cap height is the one Signex draws the face at: the line's
//! advance over its drawn width. Sizing and placement then follow the
//! TrueType rules unchanged (`docs/CONVERSION.md`, "Size and anchor").

use std::collections::BTreeMap;

use altium_format::pcb::Text;
use pcb_geom::draw_glyphs;
use signex_types::pcb_text_face::{DrawnGlyphs, GlyphSource};
use ttf_parser::{Face, GlyphId};

use super::{GlyphBox, Metrics, Unmeasured, glyph_of};
use crate::units::mm;

/// The cap height the glyphs are drawn at to be measured, mm. Signex
/// flattens curves to 0.001 mm, a thousandth of it.
const MEASURE_MM: f64 = 1.0;

/// `t`'s metrics in CFF face `face`, face `index` of font file `bytes`.
/// `OutlinesRefused` when Signex does not draw the line from the face, at
/// the measuring size or at the size it is drawn at.
pub(super) fn metrics(
    face: &Face<'_>,
    bytes: &[u8],
    index: u32,
    t: &Text,
) -> Result<Metrics, Unmeasured> {
    let line = drawn(bytes, index, &t.text, MEASURE_MM).ok_or(Unmeasured::OutlinesRefused)?;
    let advance: f64 = (t.text.chars())
        .map(|c| glyph_of(face, c).unwrap_or(GlyphId(0)))
        .map(|id| f64::from(face.glyph_hor_advance(id).unwrap_or(0)))
        .sum();
    // Font units per mm of cap height, times the cap drawn: the cap height.
    let cap = advance / line.width_mm * MEASURE_MM;
    if !(cap.is_finite() && cap > 0.0) {
        return Err(Unmeasured::OutlinesRefused);
    }
    let mut boxes: BTreeMap<char, Option<GlyphBox>> = BTreeMap::new();
    let box_of =
        |_: GlyphId, c: char| *(boxes.entry(c)).or_insert_with(|| glyph_box(bytes, index, c, cap));
    let metrics = Metrics::laid_out(face, &t.text, cap, box_of).ok_or(Unmeasured::ZeroCell)?;
    // Signex's bounds on a string hang on its size: it must draw there too.
    let size = mm(t.height * metrics.cap / metrics.cell);
    drawn(bytes, index, &t.text, size).ok_or(Unmeasured::OutlinesRefused)?;
    Ok(metrics)
}

/// `content` drawn from face `index` of `bytes` at cap height `size_mm`, as
/// Signex draws a board string; `None` when Signex draws it in the stroke
/// font instead.
fn drawn(bytes: &[u8], index: u32, content: &str, size_mm: f64) -> Option<DrawnGlyphs> {
    let source = GlyphSource {
        content: content.into(),
        family: String::new(),
        bold: false,
        italic: false,
        size_mm,
    };
    draw_glyphs(bytes, index, source)
        .ok()
        .filter(|glyphs| glyphs.miss.is_none())
}

/// Glyph `c`'s ink box in font units (face cap height `cap`), from the
/// regions Signex draws it with; `None` for a glyph with no ink (a space).
/// Signex draws a line centred on its advance and its cap height, y down.
fn glyph_box(bytes: &[u8], index: u32, c: char, cap: f64) -> Option<GlyphBox> {
    let glyph = drawn(bytes, index, &c.to_string(), MEASURE_MM)?;
    let points = (glyph.regions.iter()).flat_map(|region| region.outline.iter());
    let (xs, ys): (Vec<f64>, Vec<f64>) = points.map(|p| (p.x, p.y)).unzip();
    let low = |v: &[f64]| v.iter().copied().reduce(f64::min);
    let high = |v: &[f64]| v.iter().copied().reduce(f64::max);
    let (start, half, units) = (-glyph.width_mm / 2.0, MEASURE_MM / 2.0, cap / MEASURE_MM);
    Some(GlyphBox {
        x_min: (low(&xs)? - start) * units,
        x_max: (high(&xs)? - start) * units,
        y_min: (half - high(&ys)?) * units,
        y_max: (half - low(&ys)?) * units,
    })
}
