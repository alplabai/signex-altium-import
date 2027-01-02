//! A CFF face's metrics (#206). A CFF glyph states no box, so each glyph is
//! walked here through Signex's own drawing (its CFF reader and its bounds),
//! and the cap height is the one Signex draws the face at: a glyph's
//! advance over its drawn width. Sizing and placement then follow the
//! TrueType rules unchanged (`docs/CONVERSION.md`, "Size and anchor").

use std::collections::BTreeMap;

use altium_format::pcb::Text;
use pcb_geom::{MAX_BOARD_GLYPH_POINTS, MAX_GLYPH_POINTS, draw_glyphs};
use signex_types::pcb_text_face::{DrawnGlyphs, GlyphSource};
use ttf_parser::{Face, GlyphId};

use super::{GlyphBox, Metrics, Unmeasured, glyph_of};
use crate::units::mm;

/// The cap height a glyph is drawn at to be measured, mm. Signex flattens
/// curves to 0.001 mm, a thousandth of it.
const MEASURE_MM: f64 = 1.0;

/// A face file and the index of a face in it.
type FaceAt = (String, u32);

/// One character drawn at [`MEASURE_MM`]: its advance and its ink box
/// (left, right, top, bottom, mm in the drawn frame, y down).
#[derive(Debug, Clone, Copy)]
struct DrawnChar {
    width_mm: f64,
    ink_mm: Option<[f64; 4]>,
}

/// What a board's CFF texts were measured with. Each character is drawn
/// once per face and each line checked once per size, and every draw is
/// charged the outline points it gave (a refused one the most a string may
/// give) against one board's bound, as Signex bounds a board's glyphs;
/// once that is spent, no more texts are measured.
#[derive(Debug, Clone, Default)]
pub(super) struct CffCache {
    chars: BTreeMap<(FaceAt, char), Option<DrawnChar>>,
    lines: BTreeMap<(FaceAt, String, u64), bool>,
    points: usize,
}

impl CffCache {
    /// `content` drawn from face `index` of `bytes` at cap height
    /// `size_mm`, charged to the board; `None` when Signex draws it in the
    /// stroke font, or the board's bound is spent.
    fn draw(
        &mut self,
        bytes: &[u8],
        index: u32,
        content: &str,
        size_mm: f64,
    ) -> Option<DrawnGlyphs> {
        if self.points >= MAX_BOARD_GLYPH_POINTS {
            return None;
        }
        let source = GlyphSource {
            content: content.into(),
            family: String::new(),
            bold: false,
            italic: false,
            size_mm,
        };
        let Ok(glyphs) = draw_glyphs(bytes, index, source) else {
            self.points += MAX_GLYPH_POINTS;
            return None;
        };
        self.points += points_of(&glyphs);
        glyphs.miss.is_none().then_some(glyphs)
    }

    /// Character `c` of face `at` drawn at [`MEASURE_MM`], once per face.
    fn char_of(&mut self, bytes: &[u8], at: &FaceAt, c: char) -> Option<DrawnChar> {
        let key = (at.clone(), c);
        if let Some(drawn) = self.chars.get(&key) {
            return *drawn;
        }
        let drawn = (self.draw(bytes, at.1, &c.to_string(), MEASURE_MM)).map(|g| DrawnChar {
            width_mm: g.width_mm,
            ink_mm: ink_of(&g),
        });
        self.chars.insert(key, drawn);
        drawn
    }

    /// Whether Signex draws `content` from face `at` at `size_mm`, once per
    /// size: its bounds on a string hang on the size.
    fn line_draws(&mut self, bytes: &[u8], at: &FaceAt, content: &str, size_mm: f64) -> bool {
        let key = (at.clone(), content.to_string(), size_mm.to_bits());
        if let Some(draws) = self.lines.get(&key) {
            return *draws;
        }
        let draws = self.draw(bytes, at.1, content, size_mm).is_some();
        self.lines.insert(key, draws);
        draws
    }
}

/// `t`'s metrics in CFF face `face`, face `at` of font file `bytes`.
/// `OutlinesRefused` when Signex does not draw the line from the face (a
/// character it lacks, a glyph past its bounds, at the measuring size or at
/// the size the text is drawn at), or the board's bound is spent.
pub(super) fn metrics(
    cache: &mut CffCache,
    face: &Face<'_>,
    bytes: &[u8],
    at: &FaceAt,
    t: &Text,
) -> Result<Metrics, Unmeasured> {
    let mut chars = BTreeMap::new();
    for c in t.text.chars() {
        let drawn = cache
            .char_of(bytes, at, c)
            .ok_or(Unmeasured::OutlinesRefused)?;
        chars.insert(c, drawn);
    }
    // Font units per mm of cap height, times the cap drawn: the cap height.
    let cap_of = |(c, drawn): (&char, &DrawnChar)| {
        let id = glyph_of(face, *c).unwrap_or(GlyphId(0));
        let advance = f64::from(face.glyph_hor_advance(id).unwrap_or(0));
        Some(advance / drawn.width_mm * MEASURE_MM).filter(|cap| cap.is_finite() && *cap > 0.0)
    };
    let cap = chars
        .iter()
        .find_map(cap_of)
        .ok_or(Unmeasured::OutlinesRefused)?;
    let box_of = |_: GlyphId, c: char| chars.get(&c).and_then(|drawn| glyph_box(drawn, cap));
    let metrics = Metrics::laid_out(face, &t.text, cap, box_of).ok_or(Unmeasured::ZeroCell)?;
    let size = mm(t.height * metrics.cap / metrics.cell);
    if !cache.line_draws(bytes, at, &t.text, size) {
        return Err(Unmeasured::OutlinesRefused);
    }
    Ok(metrics)
}

/// The outline points of `glyphs`' regions.
fn points_of(glyphs: &DrawnGlyphs) -> usize {
    let region = |r: &signex_types::pcb_text_face::GlyphRegion| {
        r.outline.len() + r.holes.iter().map(Vec::len).sum::<usize>()
    };
    glyphs.regions.iter().map(region).sum()
}

/// The ink box of a drawn character, mm in the drawn frame; `None` for one
/// with no ink (a space).
fn ink_of(glyphs: &DrawnGlyphs) -> Option<[f64; 4]> {
    let points = (glyphs.regions.iter()).flat_map(|region| region.outline.iter());
    let (xs, ys): (Vec<f64>, Vec<f64>) = points.map(|p| (p.x, p.y)).unzip();
    let low = |v: &[f64]| v.iter().copied().reduce(f64::min);
    let high = |v: &[f64]| v.iter().copied().reduce(f64::max);
    Some([low(&xs)?, high(&xs)?, low(&ys)?, high(&ys)?])
}

/// A drawn character's box in font units (face cap height `cap`), from its
/// pen and the baseline. Signex draws a line centred on its advance and its
/// cap height, y down.
fn glyph_box(drawn: &DrawnChar, cap: f64) -> Option<GlyphBox> {
    let [left, right, top, bottom] = drawn.ink_mm?;
    let (start, half, units) = (-drawn.width_mm / 2.0, MEASURE_MM / 2.0, cap / MEASURE_MM);
    Some(GlyphBox {
        x_min: (left - start) * units,
        x_max: (right - start) * units,
        y_min: (half - bottom) * units,
        y_max: (half - top) * units,
    })
}
