//! A CFF face's metrics (#206). A CFF glyph states no box, so each glyph is
//! walked here through Signex's own drawing (its CFF reader and its bounds),
//! and the cap height is the one Signex draws the face at: a glyph's
//! advance over its drawn width. Sizing and placement then follow the
//! TrueType rules (`docs/CONVERSION.md`, "Size and anchor"), except that
//! the line's ink is drawn further along by its drift (#208).

use std::collections::BTreeMap;

use altium_format::pcb::Text;
use pcb_geom::{MAX_BOARD_GLYPH_POINTS, MAX_GLYPH_POINTS, draw_glyphs_counted};
use signex_types::pcb_text_face::{DrawnGlyphs, GlyphSource};
use ttf_parser::{Face, GlyphId};

use super::{GlyphBox, Metrics, Unmeasured, glyph_of};
use crate::units::mm;

/// The largest cap height a glyph is drawn at to be measured, mm. A text
/// with a smaller height is measured at it: Signex flattens curves to
/// 0.001 mm at the drawn size, so a smaller size walks fewer points.
const MEASURE_MM: f64 = 1.0;

/// The most draws one board's CFF texts are measured with. Every draw reads
/// the face again (and walks its "H" when it states no cap height), work
/// the points it gave do not show, so draws are counted on their own.
const MAX_DRAWS: usize = 4096;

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

/// What a character drew as, per face. A drawing is kept with its size and
/// drawn again for a larger text, whose flattening is finer; a refusal is
/// kept with its size, since a smaller size may still draw.
#[derive(Debug, Clone, Copy)]
enum CharDraw {
    Drawn(DrawnChar, f64),
    Missing,
    RefusedAt(f64),
}

/// What a board's CFF texts were measured with. Each character is drawn
/// once per face and size and each line checked once per size. Every draw
/// is charged what Signex's board bound charges it (the points it walked, a
/// refusal its `glyph_charge`) against one board's bound, and
/// counted against [`MAX_DRAWS`]; once either is spent, no more texts are
/// measured.
#[derive(Debug, Clone, Default)]
pub(super) struct CffCache {
    chars: BTreeMap<(FaceAt, char), CharDraw>,
    lines: BTreeMap<(FaceAt, String, u64), bool>,
    points: usize,
    draws: usize,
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

    /// Use up the board's draws, keeping what was drawn.
    #[cfg(test)]
    pub(super) fn use_all_draws(&mut self) {
        self.draws = self.draws.max(MAX_DRAWS);
    }

    /// The draws made so far.
    #[cfg(test)]
    pub(super) fn draws(&self) -> usize {
        self.draws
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

    /// What drawing `content` from face `index` of `bytes` at `size_mm`
    /// charged the board.
    #[cfg(test)]
    pub(super) fn charge_of(
        &mut self,
        bytes: &[u8],
        index: u32,
        content: &str,
        size_mm: f64,
    ) -> usize {
        let before = self.points;
        self.draw(bytes, index, content, size_mm);
        self.points - before
    }

    /// `content` drawn from face `index` of `bytes` at cap height
    /// `size_mm`, charged to the board.
    fn draw(&mut self, bytes: &[u8], index: u32, content: &str, size_mm: f64) -> Draw {
        if self.points >= MAX_BOARD_GLYPH_POINTS || self.draws >= MAX_DRAWS {
            return Draw::Refused;
        }
        self.draws += 1;
        let source = GlyphSource {
            content: content.into(),
            family: String::new(),
            bold: false,
            italic: false,
            size_mm,
        };
        // Charged as Signex's board bound charges it: the points walked, a
        // refusal its `glyph_charge`. Drawn within a whole string's bound,
        // as Signex draws a string it owes on a later pass.
        let (drawn, charged) = draw_glyphs_counted(bytes, index, source, MAX_GLYPH_POINTS);
        self.points = (self.points).saturating_add(charged);
        let Ok(glyphs) = drawn else {
            return Draw::Refused;
        };
        match glyphs.miss {
            Some(_) => Draw::Missing,
            None => Draw::Drawn(Box::new(glyphs)),
        }
    }

    /// Character `c` of face `at`, drawn at `size_mm` unless it was drawn
    /// before at that size or a larger one, or refused at that size or a
    /// smaller one. A drawing at a smaller size that cannot be redrawn at
    /// this one stands, kept at this size so it is not tried again.
    fn char_of(&mut self, bytes: &[u8], at: &FaceAt, c: char, size_mm: f64) -> Option<DrawnChar> {
        let key = (at.clone(), c);
        let before = match self.chars.get(&key) {
            Some(CharDraw::Drawn(drawn, drawn_at)) if *drawn_at >= size_mm => return Some(*drawn),
            Some(CharDraw::Drawn(drawn, _)) => Some(*drawn),
            Some(CharDraw::Missing) => return None,
            Some(CharDraw::RefusedAt(refused)) if *refused <= size_mm => return None,
            _ => None,
        };
        let drawn = match (self.draw(bytes, at.1, &c.to_string(), size_mm), before) {
            (Draw::Drawn(glyphs), _) => CharDraw::Drawn(per_mm(&glyphs, size_mm), size_mm),
            (Draw::Missing, _) => CharDraw::Missing,
            (Draw::Refused, Some(drawn)) => CharDraw::Drawn(drawn, size_mm),
            (Draw::Refused, None) => CharDraw::RefusedAt(size_mm),
        };
        self.chars.insert(key, drawn);
        match drawn {
            CharDraw::Drawn(drawn, _) => Some(drawn),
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
    // The source lays a CFF line out as a TrueType one, then draws its ink
    // as if the pen stood at the face's box left edge (#208).
    let x_min = f64::from(face.global_bounding_box().x_min);
    let drift = if metrics.inked {
        metrics.lead - x_min
    } else {
        0.0
    };
    let metrics = Metrics { drift, ..metrics };
    let drawn_size = mm(t.height * metrics.cap / metrics.cell);
    if !cache.line_draws(bytes, at, &t.text, drawn_size) {
        return Err(Unmeasured::OutlinesRefused);
    }
    Ok(metrics)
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
