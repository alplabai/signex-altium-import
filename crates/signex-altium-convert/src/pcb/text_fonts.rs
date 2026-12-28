//! Board text fonts (#126): a Signex board text has no font family,
//! TrueType face or knockout, so a text the source draws in a TrueType
//! font, inverted, or as a barcode is drawn with the stroke font. One line
//! per board says how many and which fonts. Mapping: `docs/CONVERSION.md`,
//! "Board text fonts".

use std::collections::BTreeSet;

use altium_format::pcb::{Text, TextFont};

use crate::report::Report;

/// The end of the board's line: Signex board text has no TrueType face,
/// knockout or barcode.
const STROKE_FONT_DRAWN: &str = "are drawn with Signex's stroke font";

/// What a board's texts hold that Signex draws with the stroke font.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FontTally {
    pub(super) truetype: usize,
    /// The TrueType font names, each once, sorted.
    pub(super) fonts: BTreeSet<String>,
    /// TrueType texts with the inverted (knockout) flag. An inverted stroke
    /// text is drawn plainly by the source too, so it is not counted.
    pub(super) inverted: usize,
    pub(super) barcodes: usize,
}

impl FontTally {
    pub(super) fn of(texts: &[Text]) -> Self {
        let mut tally = Self::default();
        for t in texts {
            match t.font {
                TextFont::Stroke => {}
                TextFont::Barcode => tally.barcodes += 1,
                TextFont::TrueType | TextFont::Other(_) => {
                    tally.truetype += 1;
                    if let Some(name) = &t.font_name {
                        tally.fonts.insert(name.clone());
                    }
                    if t.inverted {
                        tally.inverted += 1;
                    }
                }
            }
        }
        tally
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
            parts.push(format!(
                "{} board text(s) in a TrueType font ({}), {} of them inverted,",
                self.truetype,
                names.join(", "),
                self.inverted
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
            }),
        );
    }
}

#[cfg(test)]
#[path = "text_fonts_tests.rs"]
mod tests;
