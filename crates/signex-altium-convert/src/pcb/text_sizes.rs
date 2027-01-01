//! A TrueType board string's size and anchor (#180). The source sizes such
//! a string by its face's cell height and places it by the left end of its
//! baseline, or in its frame; Signex sizes it by its cap height and centres
//! its line on the anchor. Each string is converted with the metrics of the
//! project's copy of its face, the face Signex draws it from. Mapping:
//! `docs/CONVERSION.md`, "Board text fonts".

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use altium_format::pcb::Text;
use altium_format::sch::Pt;
use pcb_geom::{FaceBytes, FaceWanted, faces_in_file, pick_face};
use ttf_parser::{Face, GlyphId, Tag};

use crate::board_fonts::FontAsset;
use crate::report::Report;

/// The cap height of a face that states none and has no "H" to measure,
/// as a share of its em: the share Signex draws such a face with.
const CAP_HEIGHT_EM: f64 = 0.7;

/// The most faces read from one font file: a collection may count more.
const MAX_FACES_PER_FILE: u32 = 64;

/// Where `usWinAscent` and `usWinDescent` sit in an `OS/2` table.
const WIN_ASCENT_AT: usize = 74;

/// The faces of a project's font files, and the strings of one board that
/// found none to be measured with.
#[derive(Default)]
pub(super) struct TrueTypeSizes {
    /// Each family's faces, by family trimmed and lower case.
    faces: BTreeMap<String, Vec<FaceBytes>>,
    /// Each file's bytes, by its project path.
    bytes: BTreeMap<String, Arc<Vec<u8>>>,
    unmeasured: usize,
    families: BTreeSet<String>,
}

impl TrueTypeSizes {
    /// The faces of `files`, each listed under every family its records
    /// name, as the project's font list lists them. A file, or a face of a
    /// collection, that Signex does not draw from is left out.
    pub(super) fn of(files: &[FontAsset]) -> Self {
        let mut sizes = Self::default();
        for file in files {
            let bytes = Arc::new(file.bytes.clone());
            let count = faces_in_file(&bytes).min(MAX_FACES_PER_FILE);
            let faces: Vec<FaceBytes> = (0..count)
                .filter_map(|index| FaceBytes::checked(&file.path, bytes.clone(), index).ok())
                .collect();
            if faces.is_empty() {
                continue;
            }
            for family in &file.faces {
                let key = family.family.trim().to_lowercase();
                let listed = sizes.faces.entry(key).or_default();
                for face in &faces {
                    if !listed.iter().any(|held| held.id() == face.id()) {
                        listed.push(face.clone());
                    }
                }
            }
            sizes.bytes.insert(file.path.clone(), bytes);
        }
        sizes
    }

    /// The anchor (mils, board space) and cap height (mils) Signex draws
    /// TrueType string `t` with, so its ink falls where the source's does;
    /// `None` when no face of the project measures it, and the string keeps
    /// its saved height and position. Those are counted for the report.
    pub(super) fn place(&mut self, t: &Text) -> Option<(Pt, f64)> {
        let placed = self.measured(t);
        if placed.is_none() {
            self.unmeasured += 1;
            if let Some(family) = &t.font_name {
                self.families.insert(family.clone());
            }
        }
        placed
    }

    fn measured(&self, t: &Text) -> Option<(Pt, f64)> {
        let family = t.font_name.as_deref()?.trim().to_lowercase();
        let faces: Vec<&FaceBytes> = self.faces.get(&family)?.iter().collect();
        let wanted = FaceWanted {
            family,
            bold: t.bold,
            italic: t.italic,
        };
        let picked = pick_face(&faces, &wanted)?;
        let bytes = self.bytes.get(&picked.id().file)?;
        let face = Face::parse(bytes, picked.id().index).ok()?;
        let metrics = Metrics::of(&face, &t.text)?;
        // Mils per font unit: the cell height is drawn at the text's height.
        let scale = t.height / metrics.cell;
        if !(scale.is_finite() && scale > 0.0 && t.rotation.is_finite()) {
            return None;
        }
        let (width, cap) = (metrics.advance * scale, metrics.cap * scale);
        let (along, up) = line_centre(t, width, cap);
        Some((turned(t, along, up), cap))
    }

    /// One line for the board's strings that keep their saved height and
    /// position: no face of the project measured them.
    pub(super) fn report(&self, report: &mut Report) {
        if self.unmeasured == 0 {
            return;
        }
        let families: Vec<&str> = self.families.iter().map(String::as_str).collect();
        report.warn_detail(
            "pcb.text_truetype_unmeasured",
            format!(
                "{} TrueType board string(s) keep their saved height and position: the \
                 project holds no copy of their font ({}) to measure, so they may draw \
                 larger than in the source and off its baseline",
                self.unmeasured,
                families.join(", ")
            ),
            serde_json::json!({"strings": self.unmeasured, "families": families}),
        );
    }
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
}

impl Metrics {
    /// `face`'s metrics for a line of `content`; `None` when its cell
    /// height is not above zero.
    fn of(face: &Face<'_>, content: &str) -> Option<Self> {
        let (ascent, descent) = cell_of(face);
        let cell = ascent + descent.max(0.0);
        if cell <= 0.0 {
            return None;
        }
        let advance = (content.chars())
            .map(|c| face.glyph_index(c).unwrap_or(GlyphId(0)))
            .map(|id| f64::from(face.glyph_hor_advance(id).unwrap_or(0)))
            .sum();
        Some(Self {
            cell,
            cap: cap_of(face),
            advance,
        })
    }
}

/// The face's ascent and descent: the `OS/2` table's Windows ones, else
/// (no `OS/2` table, or one too short to hold them) the `hhea` table's.
/// Both are counted up from the baseline and down from it.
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
/// top of its "H" as the glyph states it, else a share of its em.
fn cap_of(face: &Face<'_>) -> f64 {
    let stated = face.capital_height().filter(|h| *h > 0).map(f64::from);
    let of_h = || {
        let id = face.glyph_index('H')?;
        let top = face.tables().glyf?.bbox(id)?.y_max;
        (top > 0).then_some(f64::from(top))
    };
    stated
        .or_else(of_h)
        .unwrap_or(f64::from(face.units_per_em()) * CAP_HEIGHT_EM)
}

/// The centre of the line's box (its advance width by its cap height) in
/// the text's own frame, mils from its position, up positive, before the
/// mirror and the turn. Unframed, the position is the left end of the
/// baseline; framed, the frame's lower-left corner, and the line sits in
/// the frame by the justification (`docs/FORMAT_NOTES.md`, "Board text
/// anchor"; 0 or a value past 9 is left-bottom).
fn line_centre(t: &Text, width: f64, cap: f64) -> (f64, f64) {
    let Some((frame_w, frame_h)) = t.anchor.frame else {
        return (width / 2.0, cap / 2.0);
    };
    let j = t.anchor.justification;
    let (column, row) = match j {
        1..=9 => ((j - 1) / 3, (j - 1) % 3),
        _ => (0, 2),
    };
    let along = match column {
        0 => width / 2.0,
        1 => frame_w / 2.0,
        _ => frame_w - width / 2.0,
    };
    let up = match row {
        0 => frame_h - cap / 2.0,
        1 => frame_h / 2.0,
        _ => cap / 2.0,
    };
    (along, up)
}

/// `(along, up)` of the text's own frame in board space: mirrored first
/// (the text's own x negated), then turned counter-clockwise by the
/// rotation, about the position.
fn turned(t: &Text, along: f64, up: f64) -> Pt {
    let along = if t.mirrored { -along } else { along };
    let (sin, cos) = t.rotation.to_radians().sin_cos();
    Pt::new(
        t.position.x + along * cos - up * sin,
        t.position.y + along * sin + up * cos,
    )
}

#[cfg(test)]
#[path = "text_sizes_tests.rs"]
mod tests;
