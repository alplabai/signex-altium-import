//! A CFF face's metrics (#206). A CFF glyph states no box, so each glyph is
//! walked here through Signex's own drawing (its CFF reader and its bounds),
//! and the cap height is the one Signex draws the face at: a glyph's
//! advance over its drawn width. Sizing and placement then follow the
//! TrueType rules unchanged (`docs/CONVERSION.md`, "Size and anchor").

use std::collections::BTreeMap;

use altium_format::pcb::Text;
use pcb_geom::{MAX_BOARD_GLYPH_POINTS, MAX_GLYPH_POINTS, draw_glyphs};
use signex_types::pcb_text_face::{DrawnGlyphs, GlyphRegion, GlyphSource};
use ttf_parser::{Face, GlyphId};

use super::{GlyphBox, Metrics, Unmeasured, glyph_of};
use crate::units::mm;

/// The largest cap height a glyph is drawn at to be measured, mm. A text
/// with a smaller height is measured at it: Signex flattens curves to
/// 0.001 mm at the drawn size, so a smaller size walks fewer points.
const MEASURE_MM: f64 = 1.0;

/// The points every draw is charged at the least, for the face read (and
/// an "H" walk, when the face states no cap height) it pays even when it
/// draws nothing. (Signex's own count of the points walked is not public.)
const DRAW_CHARGE: usize = 1024;

/// The points every draw is charged per character on top of the points it
/// gave: the outline walk that leaves no point behind.
const CHAR_CHARGE: usize = 64;

/// The most characters Signex draws one string with; a longer one it draws
/// in the stroke font.
const MAX_CHARS: usize = 512;

/// A face file and the index of a face in it.
type FaceAt = (String, u32);

/// One character as Signex draws it, per mm of cap height: its advance and
/// its ink box (left, right, top, bottom, in the drawn frame, y down).
#[derive(Debug, Clone, Copy)]
struct DrawnChar {
    width: f64,
    ink: Option<[f64; 4]>,
}

/// What one draw gave.
enum Draw {
    Drawn(Box<DrawnGlyphs>),
    /// The face lacks a character: at any size.
    Missing,
    /// Past Signex's bounds, or the board's bound is spent: at this size.
    Refused,
}

/// What a character drew as: each is drawn once per face, and a refusal is
/// kept with its size, since a smaller size may still draw.
#[derive(Debug, Clone, Copy)]
enum CharDraw {
    Drawn(DrawnChar),
    Missing,
    RefusedAt(f64),
}

/// What a board's CFF texts were measured with. Each character is drawn
/// once per face and each line checked once per size, and every draw is
/// charged what it drew (a refused one the most a string may walk) against
/// one board's bound, as Signex bounds a board's glyphs; once that is
/// spent, no more texts are measured.
#[derive(Debug, Clone, Default)]
pub(super) struct CffCache {
    chars: BTreeMap<(FaceAt, char), CharDraw>,
    lines: BTreeMap<(FaceAt, String, u64), bool>,
    points: usize,
}

impl CffCache {
    /// A cache with `points` of the board's bound already spent.
    #[cfg(test)]
    pub(super) fn spent(points: usize) -> Self {
        Self {
            points,
            ..Self::default()
        }
    }

    /// Spend the rest of the board's bound, keeping what was drawn.
    #[cfg(test)]
    pub(super) fn spend_all(&mut self) {
        self.points = self.points.max(MAX_BOARD_GLYPH_POINTS);
    }

    /// The points charged so far.
    #[cfg(test)]
    pub(super) fn points(&self) -> usize {
        self.points
    }

    /// `content` drawn from face `index` of `bytes` at cap height
    /// `size_mm`, charged to the board.
    fn draw(&mut self, bytes: &[u8], index: u32, content: &str, size_mm: f64) -> Draw {
        if self.points >= MAX_BOARD_GLYPH_POINTS {
            return Draw::Refused;
        }
        let source = GlyphSource {
            content: content.into(),
            family: String::new(),
            bold: false,
            italic: false,
            size_mm,
        };
        let floor = (content.chars().count())
            .saturating_mul(CHAR_CHARGE)
            .saturating_add(DRAW_CHARGE);
        let Ok(glyphs) = draw_glyphs(bytes, index, source) else {
            self.points = (self.points).saturating_add(MAX_GLYPH_POINTS.max(floor));
            return Draw::Refused;
        };
        let charge = points_of(&glyphs).max(floor);
        self.points = (self.points).saturating_add(charge);
        match glyphs.miss {
            Some(_) => Draw::Missing,
            None => Draw::Drawn(Box::new(glyphs)),
        }
    }

    /// Character `c` of face `at`, drawn at `size_mm` unless it was drawn
    /// before, or refused at that size or a smaller one.
    fn char_of(&mut self, bytes: &[u8], at: &FaceAt, c: char, size_mm: f64) -> Option<DrawnChar> {
        let key = (at.clone(), c);
        match self.chars.get(&key) {
            Some(CharDraw::Drawn(drawn)) => return Some(*drawn),
            Some(CharDraw::Missing) => return None,
            Some(CharDraw::RefusedAt(refused)) if *refused <= size_mm => return None,
            _ => {}
        }
        let drawn = match self.draw(bytes, at.1, &c.to_string(), size_mm) {
            Draw::Drawn(glyphs) => CharDraw::Drawn(per_mm(&glyphs, size_mm)),
            Draw::Missing => CharDraw::Missing,
            Draw::Refused => CharDraw::RefusedAt(size_mm),
        };
        self.chars.insert(key, drawn);
        match drawn {
            CharDraw::Drawn(drawn) => Some(drawn),
            _ => None,
        }
    }

    /// Whether Signex draws `content` from face `at` at `size_mm`, once per
    /// size: its bounds on a string hang on the size.
    fn line_draws(&mut self, bytes: &[u8], at: &FaceAt, content: &str, size_mm: f64) -> bool {
        let key = (at.clone(), content.to_string(), size_mm.to_bits());
        if let Some(draws) = self.lines.get(&key) {
            return *draws;
        }
        let draws = matches!(self.draw(bytes, at.1, content, size_mm), Draw::Drawn(_));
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
    if t.text.chars().count() > MAX_CHARS {
        return Err(Unmeasured::OutlinesRefused);
    }
    let size = MEASURE_MM.min(mm(t.height));
    let mut chars = BTreeMap::new();
    for c in t.text.chars() {
        // A character the face lacks is refused before any draw, as Signex
        // finds it missing; no draw, no charge.
        if glyph_of(face, c).is_none_or(|id| id == GlyphId(0)) {
            return Err(Unmeasured::OutlinesRefused);
        }
        let drawn = (cache.char_of(bytes, at, c, size)).ok_or(Unmeasured::OutlinesRefused)?;
        chars.insert(c, drawn);
    }
    // Font units per mm of cap height, times the cap drawn: the cap height.
    let cap_of = |(c, drawn): (&char, &DrawnChar)| {
        let id = glyph_of(face, *c).unwrap_or(GlyphId(0));
        let advance = f64::from(face.glyph_hor_advance(id).unwrap_or(0));
        Some(advance / drawn.width).filter(|cap| cap.is_finite() && *cap > 0.0)
    };
    let cap = (chars.iter().find_map(cap_of)).ok_or(Unmeasured::OutlinesRefused)?;
    let box_of = |_: GlyphId, c: char| chars.get(&c).and_then(|drawn| glyph_box(drawn, cap));
    let metrics = Metrics::laid_out(face, &t.text, cap, box_of).ok_or(Unmeasured::ZeroCell)?;
    let drawn_size = mm(t.height * metrics.cap / metrics.cell);
    if !cache.line_draws(bytes, at, &t.text, drawn_size) {
        return Err(Unmeasured::OutlinesRefused);
    }
    Ok(metrics)
}

/// The outline points of `glyphs`' regions.
fn points_of(glyphs: &DrawnGlyphs) -> usize {
    let region = |r: &GlyphRegion| r.outline.len() + r.holes.iter().map(Vec::len).sum::<usize>();
    glyphs.regions.iter().map(region).sum()
}

/// A character drawn at cap height `size_mm`, per mm of cap height.
fn per_mm(glyphs: &DrawnGlyphs, size_mm: f64) -> DrawnChar {
    let points = (glyphs.regions.iter()).flat_map(|region| region.outline.iter());
    let (xs, ys): (Vec<f64>, Vec<f64>) = points.map(|p| (p.x, p.y)).unzip();
    let low = |v: &[f64]| v.iter().copied().reduce(f64::min);
    let high = |v: &[f64]| v.iter().copied().reduce(f64::max);
    let ink = || Some([low(&xs)?, high(&xs)?, low(&ys)?, high(&ys)?]);
    DrawnChar {
        width: glyphs.width_mm / size_mm,
        ink: ink().map(|edges| edges.map(|v| v / size_mm)),
    }
}

/// A drawn character's box in font units (face cap height `cap`), from its
/// pen and the baseline. Signex draws a line centred on its advance and its
/// cap height, y down.
fn glyph_box(drawn: &DrawnChar, cap: f64) -> Option<GlyphBox> {
    let [left, right, top, bottom] = drawn.ink?;
    let (start, half) = (-drawn.width / 2.0, 0.5);
    Some(GlyphBox {
        x_min: (left - start) * cap,
        x_max: (right - start) * cap,
        y_min: (half - bottom) * cap,
        y_max: (half - top) * cap,
    })
}
