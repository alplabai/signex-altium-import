//! A TrueType board string's size and anchor (#180). The source sizes such
//! a string by its face's cell height and places it by the left end of its
//! baseline (a plain string's first ink), or in its frame; Signex sizes it
//! by its cap height and centres
//! its line on the anchor. Each string is converted with the metrics of the
//! face Signex draws it from, found by Signex's own lookup over the font
//! files at hand. The cap height rule ([`cap_of`]) mirrors pcb-geom's
//! `cap_height_units`, which is not public, and must move in step with it.
//! Mapping: `docs/CONVERSION.md`, "Board text fonts".

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use altium_format::pcb::Text;
use altium_format::sch::Pt;
use pcb_geom::{
    FaceLookup, FaceWanted, ListedFile, ProjectFace, draw_glyphs, listed_family,
    project_face_lookup, project_faces,
};
use signex_types::pcb_text_face::{GlyphSource, MAX_INVERTED_MARGIN_MM};
use ttf_parser::{Face, GlyphId, PlatformId, Tag};

use super::footprint_texts::{justification, turned};
use crate::board_fonts::FontAsset;
use crate::report::Report;
use crate::units::mm;

/// The cap height of a face that states none and has no "H" to measure,
/// as a share of its em: the share Signex draws such a face with.
const CAP_HEIGHT_EM: f64 = 0.7;

/// Where `usWinAscent` and `usWinDescent` sit in an `OS/2` table.
const WIN_ASCENT_AT: usize = 74;

/// Why a string was not measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unmeasured {
    /// No face of the font files registers its family.
    NoFace,
    /// The face has neither TrueType nor CFF outlines, so Signex draws the
    /// stroke font.
    NoOutlines,
    /// Signex does not draw the string from the face's CFF outlines (a
    /// glyph past its bounds, or a character the face lacks), so it draws
    /// the stroke font.
    OutlinesRefused,
    /// The face's cell height is not above 0.
    ZeroCell,
    /// Its height is not above 0, or its height or rotation not finite.
    UnusableValues,
    /// It has several lines, which Signex draws as one.
    MultiLine,
}

impl Unmeasured {
    fn key(self) -> &'static str {
        match self {
            Unmeasured::NoFace => "no_face",
            Unmeasured::NoOutlines => "no_outlines",
            Unmeasured::OutlinesRefused => "outlines_refused",
            Unmeasured::ZeroCell => "zero_cell",
            Unmeasured::UnusableValues => "unusable_values",
            Unmeasured::MultiLine => "multi_line",
        }
    }
}

/// The faces of the font files at hand, and what one board's strings
/// could not be measured with.
#[derive(Default)]
pub(super) struct TrueTypeSizes {
    /// Each file's faces and the families its records list it under.
    files: Vec<(Vec<ProjectFace>, Vec<String>)>,
    /// Each file's bytes, by its project path.
    bytes: BTreeMap<String, Arc<Vec<u8>>>,
    /// Whether each face's "H" may be walked ([`h_walkable`]), by file and
    /// index.
    walkable: BTreeMap<(String, u32), bool>,
    /// The CFF characters drawn so far and the board's glyph bound (#206),
    /// one for the board strings and the footprint texts alike.
    cff: Rc<RefCell<cff::CffCache>>,
    unmeasured: BTreeMap<Unmeasured, usize>,
    families: BTreeSet<String>,
    unknown_justification: usize,
    /// Bold strings drawn from a face that is not bold, and their families.
    bold_drawn_regular: usize,
    bold_families: BTreeSet<String>,
    /// Whether the texts measured are footprint designators and comments
    /// (#203), not board strings: the lines name them so.
    footprint_texts: bool,
}

/// One TrueType text measured ([`TrueTypeSizes::measure`]), and what it
/// adds to the board's lines once it is counted.
pub(super) struct Measured {
    /// The anchor (mils, board space) and cap height, or why not.
    placed: Result<(Pt, f64), Unmeasured>,
    /// Bold, drawn from a face that is not bold.
    bold_regular: bool,
    /// Placed by a justification the format does not define.
    unknown_justification: bool,
}

impl Measured {
    /// The anchor and cap height; `None` when the text keeps its saved
    /// height and position.
    pub(super) fn placed(&self) -> Option<(Pt, f64)> {
        self.placed.as_ref().ok().copied()
    }

    /// Whether it is placed by a justification the format does not define.
    pub(super) fn unknown_justification(&self) -> bool {
        self.unknown_justification
    }
}

/// How far a line's ink is in from its advance box at each end, mils.
#[derive(Debug, Clone, Copy, Default)]
struct InkEnds {
    /// From the pen's start to the first glyph's left edge.
    lead: f64,
    /// From the last glyph's right edge to the line's end.
    trail: f64,
}

impl TrueTypeSizes {
    /// The faces of `files`, read as Signex reads a project's font list.
    pub(super) fn of(files: &[FontAsset]) -> Self {
        let mut sizes = Self::default();
        for file in files {
            let faces = project_faces(&file.path, Arc::clone(&file.bytes));
            let listed = (file.faces.iter()).map(|face| listed_family(&face.family));
            sizes.files.push((faces, listed.collect()));
            sizes
                .bytes
                .insert(file.path.clone(), Arc::clone(&file.bytes));
        }
        sizes
    }

    /// Sizes over the same faces, with nothing counted yet, for footprint
    /// designators and comments (#203): the files are not read again.
    pub(super) fn for_footprint_texts(&self) -> Self {
        Self {
            files: self.files.clone(),
            bytes: self.bytes.clone(),
            walkable: self.walkable.clone(),
            // Shared, not copied: both passes spend the one board bound.
            cff: Rc::clone(&self.cff),
            footprint_texts: true,
            ..Self::default()
        }
    }

    /// What the measured texts are, as the lines name them.
    fn subjects(&self) -> &'static str {
        if self.footprint_texts {
            "designator or comment texts"
        } else {
            "board strings"
        }
    }

    /// The anchor (mils, board space) and cap height (mils) Signex draws
    /// TrueType string `t` with, so its ink falls where the source's does;
    /// `None` when it cannot be measured, and the string keeps its saved
    /// height and position. Those are counted for the report.
    pub(super) fn place(&mut self, t: &Text) -> Option<(Pt, f64)> {
        let measured = self.measure(t);
        self.count(t, &measured);
        measured.placed()
    }

    /// `t` measured as [`place`](Self::place) measures it, counted in no
    /// line: [`count`](Self::count) adds it once it is drawn.
    pub(super) fn measure(&mut self, t: &Text) -> Measured {
        let placed = self.measured(t);
        // A measured text with a frame or a snap point is placed by its
        // justification; one the format does not define is taken as
        // left-bottom.
        let justified = t.anchor.frame.is_some() || t.anchor.snap.is_some();
        let unknown_justification =
            placed.is_ok() && justified && justification(t.anchor.justification).is_none();
        let bold_regular = placed.as_ref().is_ok_and(|&(_, _, regular)| regular);
        Measured {
            placed: placed.map(|(at, cap, _)| (at, cap)),
            bold_regular,
            unknown_justification,
        }
    }

    /// Count measured text `t` in the board's lines. A designator's or
    /// comment's unknown justification is the footprint texts' to count
    /// (`pcb.footprint_text_approximated`).
    pub(super) fn count(&mut self, t: &Text, measured: &Measured) {
        let why = match measured.placed {
            Ok(_) => {
                if measured.bold_regular {
                    self.bold_drawn_regular += 1;
                    self.bold_families.extend(t.font_name.clone());
                }
                if measured.unknown_justification && !self.footprint_texts {
                    self.unknown_justification += 1;
                }
                return;
            }
            Err(why) => why,
        };
        // Only a missing face names a font to add.
        if matches!(why, Unmeasured::NoFace)
            && let Some(family) = &t.font_name
        {
            self.families.insert(family.clone());
        }
        *self.unmeasured.entry(why).or_default() += 1;
    }

    /// The anchor, the cap height, and whether a bold text is drawn from
    /// a face that is not bold.
    fn measured(&mut self, t: &Text) -> Result<(Pt, f64, bool), Unmeasured> {
        if t.text.contains(['\n', '\r']) {
            return Err(Unmeasured::MultiLine);
        }
        let usable = t.height.is_finite() && t.height > 0.0 && t.rotation.is_finite();
        if !usable {
            return Err(Unmeasured::UnusableValues);
        }
        let wanted = FaceWanted {
            family: listed_family(t.font_name.as_deref().ok_or(Unmeasured::NoFace)?),
            bold: t.bold,
            italic: t.italic,
        };
        let listed = (self.files.iter()).map(|(faces, listed)| ListedFile { faces, listed });
        let FaceLookup::Ready(picked) = project_face_lookup(listed, &wanted) else {
            return Err(Unmeasured::NoFace);
        };
        let (file, index) = (picked.id().file.clone(), picked.id().index);
        // Read before measuring: `picked` borrows the file list.
        let picked_bold = picked.is_bold();
        let bytes = Arc::clone(self.bytes.get(&file).ok_or(Unmeasured::NoFace)?);
        let face = Face::parse(&bytes, index).map_err(|_| Unmeasured::NoOutlines)?;
        let metrics = self.metrics_of(&face, &bytes, (file, index), t)?;
        // Mils per font unit: the cell height is drawn at the text's height.
        let scale = t.height / metrics.cell;
        let (width, cap) = (metrics.advance * scale, metrics.cap * scale);
        // Signex draws the face as it is; the source emboldens one that is
        // not bold.
        let bold_regular = t.bold && !picked_bold;
        let ink = metrics.inked.then_some(InkEnds {
            lead: metrics.lead * scale,
            trail: metrics.trail * scale,
        });
        let (along, up) = Self::line_centre(t, width, cap, ink);
        // Unframed, the first ink starts at the origin, not the pen,
        // inverted or not (#192); framed, the origin is the frame's corner.
        let lead = match t.anchor.frame {
            None => metrics.lead * scale,
            Some(_) => 0.0,
        };
        // A justified string is placed from its snap point (#190), any
        // other from its position.
        let origin = snapped_origin(t, &metrics, scale).unwrap_or(t.position);
        // A CFF line's ink is drawn further along than its layout (#208).
        let along = along - lead + metrics.drift * scale;
        Ok((turned(t, origin, along, up), cap, bold_regular))
    }

    /// `t`'s metrics in `face`, face `at` (file and index) of font file
    /// `bytes`: from its TrueType glyphs' stated boxes, else from its CFF
    /// glyphs as Signex draws them (#206); `NoOutlines` when it has
    /// neither.
    fn metrics_of(
        &mut self,
        face: &Face<'_>,
        bytes: &[u8],
        at: (String, u32),
        t: &Text,
    ) -> Result<Metrics, Unmeasured> {
        if face.tables().glyf.is_none() {
            if face.tables().cff.is_none() {
                return Err(Unmeasured::NoOutlines);
            }
            return cff::metrics(&mut self.cff.borrow_mut(), face, bytes, &at, t);
        }
        // The "H" is drawn once per face, and only when its cap height is
        // not stated.
        let stated = face.capital_height().is_some_and(|h| h > 0);
        let index = at.1;
        let walkable = stated
            || *(self.walkable)
                .entry(at)
                .or_insert_with(|| h_walkable(bytes, index));
        Metrics::of(face, &t.text, walkable).ok_or(Unmeasured::ZeroCell)
    }

    /// The centre of the line's box (its advance width by its cap height)
    /// in the text's own frame, mils from its position, up positive, before
    /// the mirror and the turn. Unframed, the position is the left end of
    /// the baseline, the pen's start here; framed, the frame's lower-left
    /// corner, and the line sits in the frame by the justification
    /// (`docs/FORMAT_NOTES.md`, "Board text anchor"), inverted or not: by
    /// its ink across (`ink`, the first glyph's left edge to the last one's
    /// right edge) and its cap height up, inset by its margin on the
    /// justified sides (#189). A line with no ink (`None`) sits by its box,
    /// with no margin, and a margin over the knockout's cap is taken as 0,
    /// as the knockout takes it. A justification the format does not define
    /// is taken as left-bottom ([`measure`](Self::measure) counts it).
    fn line_centre(t: &Text, width: f64, cap: f64, ink: Option<InkEnds>) -> (f64, f64) {
        let Some((frame_w, frame_h)) = t.anchor.frame else {
            return (width / 2.0, cap / 2.0);
        };
        let (column, row) = justification(t.anchor.justification).unwrap_or((0, 2));
        let inset = ink.and(margin_of(t)).unwrap_or(0.0);
        let ink = ink.unwrap_or_default();
        let along = match column {
            0 => inset + width / 2.0 - ink.lead,
            1 => (frame_w - ink.lead + ink.trail) / 2.0,
            _ => frame_w - inset - width / 2.0 + ink.trail,
        };
        let up = match row {
            0 => frame_h - inset - cap / 2.0,
            1 => frame_h / 2.0,
            _ => inset + cap / 2.0,
        };
        (along, up)
    }

    /// One line for the board's TrueType strings that keep their saved
    /// height and position, and those placed with an unknown
    /// justification.
    pub(super) fn report(&self, report: &mut Report) {
        let strings: usize = self.unmeasured.values().sum();
        if strings == 0 && self.unknown_justification == 0 {
            return;
        }
        let mut parts = Vec::new();
        if strings > 0 {
            let reasons: Vec<String> = (self.unmeasured.iter())
                .map(|(why, n)| format!("{} {n}", why.key()))
                .collect();
            let mut part = format!(
                "{strings} keep their saved height and position, so they may draw larger \
                 than in the source and off its baseline ({})",
                reasons.join(", ")
            );
            if !self.families.is_empty() {
                let families: Vec<&str> = self.families.iter().map(String::as_str).collect();
                part.push_str(&format!("; no face at hand for {}", families.join(", ")));
            }
            parts.push(part);
        }
        if self.unknown_justification > 0 {
            parts.push(format!(
                "{} have a justification the format does not define, placed from their \
                 frame's lower-left corner, or unframed from their position",
                self.unknown_justification
            ));
        }
        let why: serde_json::Map<String, serde_json::Value> = (self.unmeasured.iter())
            .map(|(why, n)| (why.key().to_string(), serde_json::json!(n)))
            .collect();
        report.warn_detail(
            "pcb.text_truetype_unmeasured",
            format!("TrueType {}: {}", self.subjects(), parts.join("; ")),
            serde_json::json!({
                "strings": strings,
                "families": self.families,
                "why": why,
                "unknown_justification": self.unknown_justification,
            }),
        );
    }

    /// One line for the board's bold TrueType strings drawn from a face
    /// that is not bold: the project has no bold face of their family, so
    /// Signex draws them regular where the source draws them emboldened.
    pub(super) fn report_bold(&self, report: &mut Report) {
        if self.bold_drawn_regular == 0 {
            return;
        }
        let families: Vec<&str> = self.bold_families.iter().map(String::as_str).collect();
        report.warn_detail(
            "pcb.text_bold_drawn_regular",
            format!(
                "{} bold TrueType {} are drawn regular: no bold face of {} is in the \
                 project's fonts, and Signex does not embolden a face",
                self.bold_drawn_regular,
                self.subjects(),
                families.join(", ")
            ),
            serde_json::json!({
                "strings": self.bold_drawn_regular,
                "families": self.bold_families,
            }),
        );
    }
}

/// Whether Signex may walk face `index`'s "H" for its cap height: it draws
/// within the glyph bounds, as Signex's own check of the glyph's parts
/// asks. Signex bounds only the parts there; a glyph of more outline points
/// than one string may give is not walked here.
fn h_walkable(bytes: &[u8], index: u32) -> bool {
    let source = GlyphSource {
        content: "H".into(),
        family: String::new(),
        bold: false,
        italic: false,
        size_mm: 1.0,
    };
    draw_glyphs(bytes, index, source).is_ok()
}

/// A glyph's ink box, font units: across from its pen, up from the
/// baseline.
#[derive(Debug, Clone, Copy, PartialEq)]
struct GlyphBox {
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
}

/// What a string's size and anchor are worked out from, in font units.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Metrics {
    /// The cell height the source's text height is: ascent plus descent.
    cell: f64,
    /// The cap height Signex sizes the string by.
    cap: f64,
    /// The line's advance width, the width Signex centres on the anchor.
    advance: f64,
    /// How far the line's ink starts past the pen: the left edge of the
    /// first glyph that states a box, past the advances before it; 0 when
    /// no glyph states one.
    lead: f64,
    /// How far along its line the source draws the line's ink past where
    /// its layout (box, frame, snap point) puts it: 0 in a TrueType glyph
    /// face; in a CFF face, `lead` less the left edge of the face's box,
    /// and 0 for a line with no ink, framed or not (#208).
    drift: f64,
    /// How far the line's end is past its ink: the advances past the right
    /// edge of the last glyph that states a box; 0 when none states one.
    trail: f64,
    /// Whether any glyph of the line states a box.
    inked: bool,
    /// The line's box across, from the pen's start: the left and right
    /// edges of its glyphs' boxes, widened over each glyph with no box (a
    /// space) from its pen to its advance; (0, 0) for an empty line.
    span: (f64, f64),
    /// The bottom and top of its glyphs' boxes, up from the baseline; (0,
    /// 0) when none states one.
    rise: (f64, f64),
}

impl Metrics {
    /// `face`'s metrics for a line of `content`, its "H" measured only
    /// when `h_walkable`; `None` when its cell height is not above zero.
    fn of(face: &Face<'_>, content: &str, h_walkable: bool) -> Option<Self> {
        // The box each glyph states, as `cap_of` reads it: walking its
        // outline here would skip Signex's bound on its parts.
        let glyf = face.tables().glyf;
        let stated = |id: GlyphId, _: char| {
            let b = glyf?.bbox(id)?;
            let [x_min, x_max, y_min, y_max] = [b.x_min, b.x_max, b.y_min, b.y_max].map(f64::from);
            Some(GlyphBox {
                x_min,
                x_max,
                y_min,
                y_max,
            })
        };
        Self::laid_out(face, content, cap_of(face, h_walkable), stated)
    }

    /// `face`'s metrics for a line of `content` with cap height `cap`, each
    /// glyph's box (font units, from its pen and the baseline) from
    /// `box_of`; `None` when its cell height is not above zero.
    fn laid_out(
        face: &Face<'_>,
        content: &str,
        cap: f64,
        mut box_of: impl FnMut(GlyphId, char) -> Option<GlyphBox>,
    ) -> Option<Self> {
        let (ascent, descent) = cell_of(face);
        let cell = ascent + descent.max(0.0);
        if cell <= 0.0 {
            return None;
        }
        // Each glyph's pen start and the left and right edges of its box. A
        // glyph with no box (a space) has no ink.
        let mut advance = 0.0;
        let mut inked: Option<(f64, f64)> = None;
        let mut span: Option<(f64, f64)> = None;
        let mut rise: Option<(f64, f64)> = None;
        let widen = |at: Option<(f64, f64)>, low: f64, high: f64| {
            Some(at.map_or((low, high), |(l, h)| (l.min(low), h.max(high))))
        };
        for c in content.chars() {
            let id = glyph_of(face, c).unwrap_or(GlyphId(0));
            let pen_advance = f64::from(face.glyph_hor_advance(id).unwrap_or(0));
            if let Some(ink) = box_of(id, c) {
                let (left, right) = (advance + ink.x_min, advance + ink.x_max);
                inked = Some(inked.map_or((left, right), |(first, _)| (first, right)));
                span = widen(span, left, right);
                rise = widen(rise, ink.y_min, ink.y_max);
            } else {
                span = widen(span, advance, advance + pen_advance);
            }
            advance += pen_advance;
        }
        // No glyph with a box: the ink is taken to fill the advances.
        let (lead, trail) = inked.map_or((0.0, 0.0), |(left, right)| (left, advance - right));
        Some(Self {
            cell,
            cap,
            advance,
            lead,
            drift: 0.0,
            trail,
            inked: inked.is_some(),
            span: span.unwrap_or_default(),
            rise: rise.unwrap_or_default(),
        })
    }
}

/// The face's ascent and descent: the `OS/2` table's Windows ones, else
/// (no `OS/2` table, or one too short to hold them) the `hhea` table's,
/// which every face has. Both are counted up from the baseline and down
/// from it; a negative descent is taken as 0 by the caller.
fn cell_of(face: &Face<'_>) -> (f64, f64) {
    let os2 = face.raw_face().table(Tag::from_bytes(b"OS/2"));
    let win = os2.and_then(|table| table.get(WIN_ASCENT_AT..WIN_ASCENT_AT + 4));
    match win {
        Some(b) => (
            f64::from(u16::from_be_bytes([b[0], b[1]])),
            f64::from(u16::from_be_bytes([b[2], b[3]])),
        ),
        None => {
            let hhea = face.tables().hhea;
            (f64::from(hhea.ascender), -f64::from(hhea.descender))
        }
    }
}

/// The face's cap height as Signex reads it: the one it states, else the
/// top of its "H" as the glyph states it (when it may be walked), else a
/// share of its em.
fn cap_of(face: &Face<'_>, h_walkable: bool) -> f64 {
    let stated = face.capital_height().filter(|h| *h > 0).map(f64::from);
    let of_h = || {
        let id = glyph_of(face, 'H').filter(|_| h_walkable)?;
        let top = face.tables().glyf?.bbox(id)?.y_max;
        (top > 0).then_some(f64::from(top))
    };
    stated
        .or_else(of_h)
        .unwrap_or(f64::from(face.units_per_em()) * CAP_HEIGHT_EM)
}

/// The source's internal units per mil, in which it rounds a justified
/// text's offset to its snap point.
const UNITS_PER_MIL: f64 = 10_000.0;

/// The text's margin, mils: a negative one, or one over the knockout's
/// cap, is taken as none, as the knockout takes it. The one margin every
/// justified text's box grows by, board strings and footprint texts alike
/// (#191).
pub(super) fn margin_of(t: &Text) -> Option<f64> {
    (t.inverted_margin).filter(|m| m.is_finite() && *m >= 0.0 && mm(*m) <= MAX_INVERTED_MARGIN_MM)
}

/// The text's box the justification names a point on, mils, as left,
/// bottom, width and height from its origin, before the mirror and the
/// turn: a frame's rectangle from its corner; else the line's glyph boxes
/// and spaces from its first ink and baseline, grown by the margin on
/// every side, inverted or not (`docs/CONVERSION.md`, "Size and anchor").
fn text_box(t: &Text, metrics: &Metrics, scale: f64) -> (f64, f64, f64, f64) {
    if let Some((w, h)) = t.anchor.frame {
        return (0.0, 0.0, w, h);
    }
    let m = margin_of(t).unwrap_or(0.0);
    let left = (metrics.span.0 - metrics.lead) * scale - m;
    let right = (metrics.span.1 - metrics.lead) * scale + m;
    let (bottom, top) = (metrics.rise.0 * scale - m, metrics.rise.1 * scale + m);
    (left, bottom, right - left, top - bottom)
}

/// The origin of a justified text (#190): its snap point less the offset
/// to the point its justification names on its box ([`text_box`]), half
/// widths and heights floored in internal units, mirrored and turned with
/// the text, then rounded. `None` without a snap point or with a
/// justification the format does not define: the text is placed from its
/// position.
fn snapped_origin(t: &Text, metrics: &Metrics, scale: f64) -> Option<Pt> {
    let snap = t.anchor.snap?;
    let (column, row) = justification(t.anchor.justification)?;
    let (left, bottom, w, h) = text_box(t, metrics, scale);
    let part = |len: f64, halves: u8| (len * UNITS_PER_MIL * f64::from(halves) / 2.0).floor();
    let jx = left + part(w, column) / UNITS_PER_MIL;
    let jy = bottom + part(h, 2 - row) / UNITS_PER_MIL;
    let j = turned(t, Pt::new(0.0, 0.0), jx, jy);
    let rounded = |v: f64| (v * UNITS_PER_MIL).round() / UNITS_PER_MIL;
    Some(Pt::new(snap.x - rounded(j.x), snap.y - rounded(j.y)))
}

/// Where a symbol font keeps its characters in its symbol subtable.
const SYMBOL_BASE: u32 = 0xF000;

/// `c`'s glyph in `face` as Signex looks it up (Signex #4535): through the
/// face's Unicode subtables when it has one; else, for a code below
/// U+0100, at U+F000 plus the code in its Windows symbol subtable
/// (platform 3, encoding 0), where a symbol font keeps it.
fn glyph_of(face: &Face<'_>, c: char) -> Option<GlyphId> {
    let subtables = face.tables().cmap?.subtables;
    if subtables.into_iter().any(|s| s.is_unicode()) {
        return face.glyph_index(c);
    }
    let code = u32::from(c);
    if code >= 0x100 {
        return None;
    }
    (subtables.into_iter())
        .filter(|s| s.platform_id == PlatformId::Windows && s.encoding_id == 0)
        .find_map(|s| s.glyph_index(SYMBOL_BASE + code))
}

#[path = "text_sizes_cff.rs"]
mod cff;

#[cfg(test)]
#[path = "text_sizes_tests.rs"]
mod tests;
