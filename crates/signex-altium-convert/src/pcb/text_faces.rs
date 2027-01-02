//! Board string faces (#145): a free board text the source draws in a
//! TrueType font keeps its family, bold, italic and knockout on the Signex
//! board string (`BoardText::face`). Signex reads font files from the
//! project's own fonts folder, so one line per board names the families to
//! add there: those a project import did not copy from the board's
//! embedded fonts (#168). Mapping: `docs/CONVERSION.md`, "Board text
//! fonts".

use std::collections::BTreeSet;

use altium_format::pcb::{Text, TextFont};
use signex_types::pcb_text_face::{BoardTextFace, MAX_INVERTED_MARGIN_MM};

use crate::report::Report;
use crate::units::mm;

/// Whether board string `t` is carried with its face: a TrueType text, or
/// one of a font kind the format does not define, which is read as
/// TrueType. A stroke text and a barcode keep the stroke font.
pub(super) fn carried(t: &Text) -> bool {
    matches!(t.font, TextFont::TrueType | TextFont::Other(_))
}

/// What board strings carried with a face need or lose, one board.
#[derive(Debug, Default, PartialEq)]
pub(super) struct FaceTally {
    pub(super) strings: usize,
    /// Footprint designators and comments carried with a face (#203).
    pub(super) texts: usize,
    /// The families, each once, sorted.
    pub(super) families: BTreeSet<String>,
    pub(super) unknown_kinds: usize,
    /// Inverted strings whose knockout box is the saved text box.
    pub(super) saved_box: usize,
    /// Inverted strings whose margin was more than Signex draws.
    pub(super) margin_capped: usize,
    /// Of the texts counted in `saved_box` or `margin_capped`, the board
    /// strings and the designators or comments: the knockout line names
    /// only these.
    knockout_strings: usize,
    knockout_texts: usize,
}

impl FaceTally {
    /// The face of board string `t`: its family, bold and italic, and for
    /// an inverted string the knockout with its margin. A text that is not
    /// [`carried`] has the default face; an inverted stroke text is drawn
    /// plainly by the source, so it is not inverted here either.
    pub(super) fn face(&mut self, t: &Text) -> BoardTextFace {
        if carried(t) {
            self.strings += 1;
        }
        let face = self.face_of(t);
        self.knockout_strings += usize::from(self.knockout_differs(t));
        face
    }

    /// The face of footprint designator or comment `t`, by the same rules
    /// as a board string's (#203).
    pub(super) fn footprint_face(&mut self, t: &Text) -> BoardTextFace {
        if carried(t) {
            self.texts += 1;
        }
        let face = self.face_of(t);
        self.knockout_texts += usize::from(self.knockout_differs(t));
        face
    }

    /// Whether carried text `t`'s knockout is drawn differently: counted
    /// in `saved_box` or `margin_capped` by [`face_of`](Self::face_of).
    fn knockout_differs(&self, t: &Text) -> bool {
        let capped = t
            .inverted_margin
            .map(mm)
            .is_some_and(|m| m > MAX_INVERTED_MARGIN_MM);
        carried(t) && t.inverted && (t.inverted_box || capped)
    }

    fn face_of(&mut self, t: &Text) -> BoardTextFace {
        if !carried(t) {
            return BoardTextFace::default();
        }
        if matches!(t.font, TextFont::Other(_)) {
            self.unknown_kinds += 1;
        }
        if let Some(name) = &t.font_name {
            self.families.insert(name.clone());
        }
        let mut face = BoardTextFace {
            font: t.font_name.clone(),
            bold: t.bold,
            italic: t.italic,
            ..BoardTextFace::default()
        };
        if t.inverted {
            face.inverted = true;
            // A margin the record lacks, or one over what Signex draws,
            // is left unset: Signex's own share of the text height.
            let margin = t.inverted_margin.map(mm);
            if margin.is_some_and(|m| m > MAX_INVERTED_MARGIN_MM) {
                self.margin_capped += 1;
            }
            face.inverted_margin = margin.filter(|m| *m <= MAX_INVERTED_MARGIN_MM);
            if t.inverted_box {
                self.saved_box += 1;
            }
        }
        face
    }

    /// The board's lines: the families to add to the project's fonts, and
    /// any knockout drawn differently. None for a board with no such string.
    /// A family in `carried` (trimmed, lower case), which the project's
    /// fonts hold (#168), is not named; with none left there is no
    /// families line.
    pub(super) fn report(&self, carried: &BTreeSet<String>, report: &mut Report) {
        if self.strings + self.texts == 0 {
            return;
        }
        let (held, families): (Vec<&str>, Vec<&str>) = (self.families.iter())
            .map(String::as_str)
            .partition(|f| carried.contains(&f.trim().to_lowercase()));
        if !families.is_empty() {
            self.report_families(&families, &held, report);
        }
        self.report_knockouts(report);
    }

    fn report_families(&self, families: &[&str], held: &[&str], report: &mut Report) {
        let mut message = format!(
            "{} keep their TrueType face ({}); Signex reads font files only from the \
             project's fonts folder, so add these families there or they are drawn with \
             the stroke font",
            counted(self.strings, self.texts),
            families.join(", ")
        );
        if self.unknown_kinds > 0 {
            message.push_str(&format!(
                "; {} of them of a font kind the format does not define, read as TrueType",
                self.unknown_kinds
            ));
        }
        let mut detail = serde_json::json!({
            "strings": self.strings,
            "families": families,
            "unknown_kinds": self.unknown_kinds,
        });
        if self.texts > 0 {
            detail["footprint_texts"] = serde_json::json!(self.texts);
        }
        if !held.is_empty() {
            message.push_str(&format!(
                "; the project's fonts already hold {}",
                held.join(", ")
            ));
            detail["carried"] = serde_json::json!(held);
        }
        report.warn_detail("pcb.text_font_families", message, detail);
    }

    fn report_knockouts(&self, report: &mut Report) {
        let mut parts = Vec::new();
        if self.saved_box > 0 {
            parts.push(format!(
                "{} have a saved knockout box, drawn as the glyphs plus the margin",
                self.saved_box
            ));
        }
        if self.margin_capped > 0 {
            parts.push(format!(
                "{} a margin over {MAX_INVERTED_MARGIN_MM} mm, drawn with Signex's default \
                 margin instead",
                self.margin_capped
            ));
        }
        if !parts.is_empty() {
            report.warn_detail(
                "pcb.text_knockout_box",
                format!("inverted {}: {}", self.subjects(), parts.join("; ")),
                serde_json::json!({
                    "saved_box": self.saved_box,
                    "margin_capped": self.margin_capped,
                }),
            );
        }
    }

    /// What the texts whose knockout differs are, as the line names them.
    fn subjects(&self) -> &'static str {
        match (self.knockout_strings, self.knockout_texts) {
            (_, 0) => "board strings",
            (0, _) => "designator or comment texts",
            _ => "board strings and designator or comment texts",
        }
    }
}

/// `strings` board strings and `texts` footprint designators or comments,
/// as a line counts them; each kind named only when there is one.
pub(super) fn counted(strings: usize, texts: usize) -> String {
    match (strings, texts) {
        (s, 0) => format!("{s} board string(s)"),
        (0, t) => format!("{t} designator or comment text(s)"),
        (s, t) => format!("{s} board string(s) and {t} designator or comment text(s)"),
    }
}

#[cfg(test)]
#[path = "text_faces_tests.rs"]
mod tests;
