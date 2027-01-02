//! Board string faces (#145): a free board text the source draws in a
//! TrueType font keeps its family, bold, italic and knockout on the Signex
//! board string (`BoardText::face`). Signex reads font files from the
//! project's own fonts folder, so one line per board names the families to
//! add there: those a project import did not copy from the board's
//! embedded fonts (#168). Mapping: `docs/CONVERSION.md`, "Board text
//! fonts".

use std::collections::BTreeSet;

use altium_format::pcb::{Text, TextFont};
use signex_types::pcb_text_face::{BoardTextFace, InvertedBox, MAX_INVERTED_MARGIN_MM};

use super::footprint_texts::justification;
use crate::report::Report;
use crate::units::mm;

/// Whether board string `t` is carried with its face: a TrueType text, or
/// one of a font kind the format does not define, which is read as
/// TrueType. A stroke text and a barcode keep the stroke font.
pub(super) fn carried(t: &Text) -> bool {
    matches!(t.font, TextFont::TrueType | TextFont::Other(_))
}

/// The kinds of text a board's text lines count apart: board strings,
/// designators and comments (#203), footprint free texts (#214).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextKind {
    #[default]
    BoardString,
    DesignatorOrComment,
    FreeText,
}

impl TextKind {
    const ALL: [TextKind; 3] = [
        TextKind::BoardString,
        TextKind::DesignatorOrComment,
        TextKind::FreeText,
    ];

    /// The kind as a line names several of it.
    pub(super) fn plural(self) -> &'static str {
        match self {
            TextKind::BoardString => "board strings",
            TextKind::DesignatorOrComment => "designator or comment texts",
            TextKind::FreeText => "footprint free texts",
        }
    }

    /// `n` texts of the kind, as a line counts them.
    fn counted(self, n: usize) -> String {
        match self {
            TextKind::BoardString => format!("{n} board string(s)"),
            TextKind::DesignatorOrComment => format!("{n} designator or comment text(s)"),
            TextKind::FreeText => format!("{n} footprint free text(s)"),
        }
    }
}

/// What board strings carried with a face need or lose, one board.
#[derive(Debug, Default, PartialEq)]
pub(super) struct FaceTally {
    /// Texts carried with a face, by [`TextKind`].
    carried: [usize; 3],
    /// The families, each once, sorted.
    pub(super) families: BTreeSet<String>,
    pub(super) unknown_kinds: usize,
    /// Inverted strings whose knockout box is the saved text box.
    pub(super) saved_box: usize,
    /// Of `saved_box`, those whose box is carried as the face's
    /// `inverted_box`.
    pub(super) box_carried: usize,
    /// Of `saved_box`, those with a box Signex draws that is not carried
    /// because their justification is not in [`MEASURED_BOX_PLACES`].
    pub(super) box_unmeasured_justification: usize,
    /// Inverted strings whose margin was more than Signex draws.
    pub(super) margin_capped: usize,
    /// Of the texts counted in `saved_box` or `margin_capped`, those of
    /// each [`TextKind`]: the knockout line names only these.
    knockouts: [usize; 3],
}

impl FaceTally {
    /// The face of board string `t`: its family, bold and italic, and for
    /// an inverted string the knockout with its margin. A text that is not
    /// [`carried`] has the default face; an inverted stroke text is drawn
    /// plainly by the source, so it is not inverted here either.
    pub(super) fn face(&mut self, t: &Text) -> BoardTextFace {
        self.face_as(t, TextKind::BoardString)
    }

    /// The face of footprint designator or comment `t`, by the same rules
    /// as a board string's (#203).
    pub(super) fn footprint_face(&mut self, t: &Text) -> BoardTextFace {
        self.face_as(t, TextKind::DesignatorOrComment)
    }

    /// The face of footprint free text `t`, by the same rules (#214).
    pub(super) fn free_text_face(&mut self, t: &Text) -> BoardTextFace {
        self.face_as(t, TextKind::FreeText)
    }

    fn face_as(&mut self, t: &Text, kind: TextKind) -> BoardTextFace {
        self.carried[kind as usize] += usize::from(carried(t));
        self.knockouts[kind as usize] += usize::from(self.knockout_differs(t));
        self.face_of(t)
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
                face.inverted_box = self.saved_box_of(t);
            }
        }
        face
    }

    /// The saved box inverted text `t` carries, counted: its usable frame
    /// when its justification is one of [`MEASURED_BOX_PLACES`], else None.
    fn saved_box_of(&mut self, t: &Text) -> Option<InvertedBox> {
        self.saved_box += 1;
        let saved = saved_box(t);
        let measured = justification(t.anchor.justification)
            .is_some_and(|place| MEASURED_BOX_PLACES.contains(&place));
        let carried = saved.filter(|_| measured);
        self.box_carried += usize::from(carried.is_some());
        self.box_unmeasured_justification += usize::from(saved.is_some() && !measured);
        carried
    }

    /// The board's lines: the families to add to the project's fonts, and
    /// any knockout drawn differently. None for a board with no such string.
    /// A family in `carried` (trimmed, lower case), which the project's
    /// fonts hold (#168), is not named; with none left there is no
    /// families line.
    pub(super) fn report(&self, carried: &BTreeSet<String>, report: &mut Report) {
        if self.carried.iter().sum::<usize>() == 0 {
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
            self.counted(),
            families.join(", ")
        );
        let [strings, texts, free_texts] = self.carried;
        if self.unknown_kinds > 0 {
            message.push_str(&format!(
                "; {} of them of a font kind the format does not define, read as TrueType",
                self.unknown_kinds
            ));
        }
        let mut detail = serde_json::json!({
            "strings": strings,
            "families": families,
            "unknown_kinds": self.unknown_kinds,
        });
        if texts > 0 {
            detail["footprint_texts"] = serde_json::json!(texts);
        }
        if free_texts > 0 {
            detail["free_texts"] = serde_json::json!(free_texts);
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
            parts.push(self.saved_box_part());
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
                    "box_carried": self.box_carried,
                    "box_unmeasured_justification": self.box_unmeasured_justification,
                    "margin_capped": self.margin_capped,
                }),
            );
        }
    }

    /// The knockout line's part for the saved boxes: those carried are
    /// drawn as the box centred on the ink; those of a justification not
    /// measured yet, and the rest (unframed, or a box Signex does not
    /// draw), as the glyphs plus the margin. Only the counts above 0 are
    /// named; one that covers them all reads "N have ..., drawn as ...".
    fn saved_box_part(&self) -> String {
        let (all, carried) = (self.saved_box, self.box_carried);
        let unmeasured = self.box_unmeasured_justification;
        let groups = [
            (carried, "that box centred on the ink"),
            (
                unmeasured,
                "the glyphs plus the margin (their justification is not yet measured)",
            ),
            (all - carried - unmeasured, "the glyphs plus the margin"),
        ];
        let head = format!("{all} have a saved knockout box");
        let shown: Vec<_> = groups.into_iter().filter(|(n, _)| *n > 0).collect();
        if let [(_, how)] = shown.as_slice() {
            return format!("{head}, drawn as {how}");
        }
        let parts: Vec<String> = (shown.iter().enumerate())
            .map(|(i, (n, how))| match i {
                0 => format!("{n} drawn as {how}"),
                _ => format!("{n} as {how}"),
            })
            .collect();
        format!("{head}, {}", listed(&parts))
    }

    /// What the texts whose knockout differs are, as the line names them.
    fn subjects(&self) -> String {
        let kinds = TextKind::ALL.into_iter();
        let shown = kinds.filter(|k| self.knockouts[*k as usize] > 0);
        let names: Vec<String> = shown.map(|k| k.plural().to_string()).collect();
        if names.is_empty() {
            return TextKind::BoardString.plural().into();
        }
        listed(&names)
    }

    /// The texts carried with a face, as a line counts them; each kind
    /// named only when there is one.
    fn counted(&self) -> String {
        let kinds = TextKind::ALL.into_iter();
        let counts = kinds.map(|k| (k, self.carried[k as usize]));
        let parts: Vec<String> = (counts.filter(|(_, n)| *n > 0))
            .map(|(k, n)| k.counted(n))
            .collect();
        listed(&parts)
    }
}

/// The justifications, as (column, row) of [`justification`], whose saved
/// box is carried: centre-middle (5) and centre-bottom (6). Measured: the
/// knockout is centred on the ink, as Signex draws the box. The others are
/// not measured yet, so their box is not carried.
const MEASURED_BOX_PLACES: [(u8, u8); 2] = [(1, 1), (1, 2)];

/// The saved knockout box of inverted text `t`, mm: its frame (width at
/// 124 along the line, height at 128 across it). None when the text is not
/// framed, or the box is one Signex does not draw
/// ([`InvertedBox::is_usable`]).
fn saved_box(t: &Text) -> Option<InvertedBox> {
    let (width, height) = t.anchor.frame?;
    let saved = InvertedBox {
        width: mm(width),
        height: mm(height),
    };
    saved.is_usable().then_some(saved)
}

/// `parts` as a sentence lists them: "a", "a and b", "a, b and c".
fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
#[path = "text_faces_tests.rs"]
mod tests;
