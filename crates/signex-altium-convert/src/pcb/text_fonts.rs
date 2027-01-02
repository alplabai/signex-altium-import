//! Board text fonts (#126): no Signex text has a barcode, so a text the
//! source draws as a barcode is drawn with the stroke font. One line per
//! board says how many. A TrueType board string (#145), designator or
//! comment (#203) and footprint free text (#214) keep their face instead
//! (`text_faces`). Mapping: `docs/CONVERSION.md`, "Board text fonts".

use altium_format::pcb::{Text, TextFont};

use crate::report::Report;

/// What a board's imported texts hold that Signex draws with the stroke
/// font: barcodes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FontTally {
    pub(super) barcodes: usize,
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
    /// a stroke text or a barcode.
    pub(super) fn add(&mut self, t: &Text) {
        if matches!(t.font, TextFont::Barcode) {
            self.barcodes += 1;
        }
    }

    /// One line for the board, none for a board with no barcode.
    pub(super) fn report(&self, report: &mut Report) {
        if self.barcodes == 0 {
            return;
        }
        report.warn_detail(
            "pcb.text_font_stroke",
            format!(
                "{} barcode(s) are drawn with Signex's stroke font",
                self.barcodes
            ),
            serde_json::json!({ "barcodes": self.barcodes }),
        );
    }
}

#[cfg(test)]
#[path = "text_fonts_tests.rs"]
mod tests;
