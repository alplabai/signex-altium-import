//! Board text fonts (#126): a footprint's text other than its designator
//! and comment has no font family, TrueType face or knockout in Signex,
//! and no text has a barcode, so such a text the source draws in a TrueType
//! font, inverted, or as a barcode is drawn with the stroke font. One line
//! per board says how many and which fonts. A free board string (#145) and
//! a designator or comment (#203) keep their TrueType face instead
//! (`text_faces`). Mapping: `docs/CONVERSION.md`, "Board text fonts".

use std::collections::BTreeSet;

use altium_format::pcb::{Text, TextFont};

use crate::report::Report;

/// The end of the board's line: a Signex footprint text other than the
/// designator and comment has no TrueType face or knockout, and no text
/// has a barcode.
const STROKE_FONT_DRAWN: &str = "are drawn with Signex's stroke font";

/// What a board's imported texts hold that Signex draws with the stroke
/// font.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FontTally {
    pub(super) truetype: usize,
    /// The TrueType font names, each once, sorted.
    pub(super) fonts: BTreeSet<String>,
    /// TrueType texts with the inverted (knockout) flag. An inverted stroke
    /// text is drawn plainly by the source too, so it is not counted.
    pub(super) inverted: usize,
    pub(super) barcodes: usize,
    /// Texts whose font kind byte the format does not define; counted with
    /// the TrueType texts, as the reader names their font.
    pub(super) unknown_kinds: usize,
}

impl FontTally {
    #[cfg(test)]
    pub(super) fn of(texts: &[Text]) -> Self {
        let mut tally = Self::default();
        for t in texts {
            tally.add(t);
        }
        tally
    }

    /// Count text `t`, one the board imports that does not keep its face:
    /// a footprint text other than its designator and comment, or a
    /// barcode anywhere.
    pub(super) fn add(&mut self, t: &Text) {
        match t.font {
            TextFont::Stroke => {}
            TextFont::Barcode => self.barcodes += 1,
            TextFont::TrueType | TextFont::Other(_) => {
                self.truetype += 1;
                if matches!(t.font, TextFont::Other(_)) {
                    self.unknown_kinds += 1;
                }
                if let Some(name) = &t.font_name {
                    self.fonts.insert(name.clone());
                }
                if t.inverted {
                    self.inverted += 1;
                }
            }
        }
    }

    /// One line for the board, none for a board of stroke texts only.
    pub(super) fn report(&self, report: &mut Report) {
        if self.truetype == 0 && self.barcodes == 0 {
            return;
        }
        let fonts: Vec<&String> = self.fonts.iter().collect();
        let names: Vec<&str> = fonts.iter().map(|s| s.as_str()).collect();
        let mut parts = Vec::new();
        if self.truetype > 0 {
            let mut what = format!("{}; {} of them inverted", names.join(", "), self.inverted);
            if self.unknown_kinds > 0 {
                what.push_str(&format!(
                    "; {} of them of a font kind the format does not define, read as TrueType",
                    self.unknown_kinds
                ));
            }
            parts.push(format!(
                "{} footprint text(s) in a TrueType font ({what})",
                self.truetype
            ));
        }
        if self.barcodes > 0 {
            parts.push(format!("{} barcode(s)", self.barcodes));
        }
        let message = format!("{} {STROKE_FONT_DRAWN}", parts.join(" and "));
        report.warn_detail(
            "pcb.text_font_stroke",
            message,
            serde_json::json!({
                "truetype": self.truetype,
                "fonts": fonts,
                "inverted": self.inverted,
                "barcodes": self.barcodes,
                "unknown_kinds": self.unknown_kinds,
            }),
        );
    }
}

#[cfg(test)]
#[path = "text_fonts_tests.rs"]
mod tests;
