//! Footprint designator and comment texts (#160). The source keeps each
//! component's designator and comment as a text record, shown or hidden by
//! the component's `NAMEON` / `COMMENTON` switch. Each becomes the Signex
//! footprint's `Reference` / `Value` property with its place, turn,
//! height, layer and shown state; a hidden one is kept hidden, so turning
//! it on shows the saved text. Mapping: `docs/CONVERSION.md`, "Designator
//! and comment texts".

use altium_format::pcb::{Component, Text, TextFont};
use altium_format::sch::Pt;
use pcb_geom::{BoardTextField, local_text_position, local_text_rotation, text_stroke_width_mm};
use signex_types::pcb::Footprint;
use signex_types::property::PcbProperty;
use signex_types::schematic::HAlign;

use super::text_faces::{FaceTally, carried};
use super::text_sizes::{Measured, TrueTypeSizes, margin_of};
use super::{Frame, LayerNames};
use crate::report::Report;
use crate::units::{deg, mm};

/// A stroke width this close to Signex's own, mm, is the same.
const STROKE_TOLERANCE_MM: f64 = 0.001;

/// The footprint text record `t` is, if any.
pub(super) fn field_of(t: &Text) -> Option<BoardTextField> {
    if t.is_designator {
        Some(BoardTextField::Designator)
    } else if t.is_comment {
        Some(BoardTextField::Comment)
    } else {
        None
    }
}

/// Whether component `c` shows `field`, and whether its switch is absent.
/// An absent switch shows the designator and hides the comment.
pub(super) fn shown(c: &Component, field: BoardTextField) -> (bool, bool) {
    let (key, default) = match field {
        BoardTextField::Designator => ("NAMEON", true),
        BoardTextField::Comment => ("COMMENTON", false),
    };
    match c.params.get(key) {
        None => (default, true),
        Some(raw) => {
            let off = ["FALSE", "0", "NO", "OFF"];
            (
                !off.iter().any(|w| raw.trim().eq_ignore_ascii_case(w)),
                false,
            )
        }
    }
}

/// What a designator or comment takes its face and TrueType size from
/// (#203): the board's face tally, shared with its board strings, and the
/// sizes measured for footprint texts.
pub(super) struct TextFaces<'a> {
    pub(super) tally: &'a mut FaceTally,
    pub(super) sizes: &'a mut TrueTypeSizes,
}

/// What the board's designator and comment texts carry or lose.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FootprintTexts {
    pub(super) designators: usize,
    pub(super) comments: usize,
    pub(super) hidden: usize,
    /// Carried texts whose component has no shown switch for them.
    pub(super) switch_absent: usize,
    /// Shown texts mirrored other than their footprint's side.
    pub(super) mirror_differs: usize,
    /// Shown stroke texts whose stroke width is not Signex's.
    pub(super) stroke_differs: usize,
    pub(super) framed: usize,
    pub(super) multi_line: usize,
    /// A justification byte past 9: placed by the baseline start.
    pub(super) unknown_justification: usize,
    /// A second designator or comment text of one component.
    pub(super) extra: usize,
    /// A text whose place or turn the footprint cannot hold.
    pub(super) unplaced: usize,
}

impl FootprintTexts {
    /// Add `t`, the `field` text of component `c`, to footprint `fp` as its
    /// property, with its face (#203). A TrueType text Signex can measure
    /// is sized by its cap height and centred on its anchor, as a board
    /// string is (#180); any other keeps its saved height and the stroke
    /// anchor.
    pub(super) fn place(
        &mut self,
        fp: &mut Footprint,
        c: &Component,
        t: &Text,
        field: BoardTextField,
        (frame, names): (&Frame, &LayerNames),
        faces: TextFaces<'_>,
    ) {
        if pcb_geom::property_index(fp, field).is_some() {
            self.extra += 1;
            return;
        }
        let drawn = drawn_text(fp, t, field);
        let measured = carried(t).then(|| faces.sizes.measure(&drawn));
        let (anchor, justify, height) = self.placement(t, measured.as_ref());
        let local = local_text_position(fp, frame.world(anchor));
        let rotation = local_text_rotation(fp, deg(-t.rotation));
        let (Ok(local), Ok(rotation)) = (local, rotation) else {
            self.unplaced += 1;
            return;
        };
        let (is_shown, absent) = shown(c, field);
        if let Some(measured) = &measured {
            self.count_measured(&drawn, measured, is_shown, faces.sizes);
        }
        self.switch_absent += usize::from(absent);
        match field {
            BoardTextField::Designator => self.designators += 1,
            BoardTextField::Comment => self.comments += 1,
        }
        if is_shown {
            self.count_drawn(fp, t);
        } else {
            self.hidden += 1;
        }
        let height = mm(height);
        fp.properties.push(PcbProperty {
            key: field.key().into(),
            value: drawn.text,
            position: Some(local),
            rotation,
            layer: Some(names.of(t.common.layer)),
            font_size: (height.is_finite() && height > 0.0).then_some(height),
            hidden: !is_shown,
            justify,
            face: faces.tally.footprint_face(t),
            drawn_glyphs: None,
        });
    }

    /// The anchor (source coordinates), justification and height of `t`:
    /// measured, centred at its cap height (#203); else the stroke anchor
    /// and the saved height.
    fn placement(&mut self, t: &Text, measured: Option<&Measured>) -> (Pt, HAlign, f64) {
        match measured.and_then(Measured::placed) {
            Some((at, cap)) => (at, HAlign::Center, cap),
            None => {
                let (anchor, justify) = self.anchor(t);
                (anchor, justify, t.height)
            }
        }
    }

    /// Count placed TrueType text `drawn`, measured as `measured`: an
    /// unknown justification it is placed by, and, when it is shown, the
    /// board's size lines (a hidden text is not drawn, #160).
    fn count_measured(
        &mut self,
        drawn: &Text,
        measured: &Measured,
        is_shown: bool,
        sizes: &mut TrueTypeSizes,
    ) {
        if measured.placed().is_some() && measured.unknown_justification() {
            self.unknown_justification += 1;
        }
        if is_shown {
            sizes.count(drawn, measured);
        }
    }

    /// What a shown text draws other than the source.
    fn count_drawn(&mut self, fp: &Footprint, t: &Text) {
        if t.mirrored != (fp.layer == "BottomCopper") {
            self.mirror_differs += 1;
        }
        let ours = text_stroke_width_mm(mm(t.height));
        let stroke = matches!(t.font, altium_format::pcb::TextFont::Stroke);
        if stroke && (mm(t.stroke_width) - ours).abs() > STROKE_TOLERANCE_MM {
            self.stroke_differs += 1;
        }
    }

    /// The Signex anchor of `t`, in source coordinates, and its line's
    /// justification. Signex centres the cap height on the anchor; the
    /// source's position is the baseline start, or the frame's lower-left
    /// corner, unless the snap point holds the point the justification
    /// names on the text's box (`docs/FORMAT_NOTES.md`, "Board text
    /// anchor").
    fn anchor(&mut self, t: &Text) -> (Pt, HAlign) {
        if t.text.contains('\n') || t.text.contains('\r') {
            self.multi_line += 1;
        }
        let a = &t.anchor;
        let Some((col, row)) = justification(a.justification) else {
            self.unknown_justification += 1;
            return (turned(t, t.position, 0.0, t.height / 2.0), HAlign::Left);
        };
        let point = match (a.snap, a.frame) {
            (Some(snap), frame) => {
                self.framed += usize::from(frame.is_some());
                snap
            }
            (None, Some((w, h))) => {
                self.framed += 1;
                // Row 0 is the top: the frame's row from the bottom is 2 - row.
                let up = h * f64::from(2 - row) / 2.0;
                turned(t, t.position, w * f64::from(col) / 2.0, up)
            }
            (None, None) => return (turned(t, t.position, 0.0, t.height / 2.0), HAlign::Left),
        };
        // From the named point on the box to Signex's anchor: the box is the
        // ink grown on every side by half the stroke (strokes are
        // centrelines), and by the margin (`box_margin`). Across the line,
        // to the middle of the cap height; along it, to the start or end of
        // the line for a left or right column.
        let grow = t.stroke_width / 2.0 + box_margin(t);
        let half = t.height / 2.0 + grow;
        let up = match row {
            0 => -half,
            1 => 0.0,
            _ => half,
        };
        let (along, justify) = match col {
            0 => (grow, HAlign::Left),
            1 => (0.0, HAlign::Center),
            _ => (-grow, HAlign::Right),
        };
        (turned(t, point, along, up), justify)
    }

    /// The board's lines; none for a board with no such text.
    pub(super) fn report(&self, report: &mut Report) {
        let carried = self.designators + self.comments;
        if carried > 0 {
            let mut message = format!(
                "{} designator and {} comment text(s) carried onto their footprints, \
                 {} of them hidden as in the source",
                self.designators, self.comments, self.hidden
            );
            if self.switch_absent > 0 {
                message.push_str(&format!(
                    "; {} text(s) whose component has no shown switch, taken as \
                     designator shown and comment hidden",
                    self.switch_absent
                ));
            }
            report.warn_detail(
                "pcb.footprint_text",
                message,
                serde_json::json!({
                    "designators": self.designators,
                    "comments": self.comments,
                    "hidden": self.hidden,
                    "switch_absent": self.switch_absent,
                }),
            );
        }
        self.report_approximated(report);
        if self.extra + self.unplaced > 0 {
            report.warn_detail(
                "pcb.footprint_text_dropped",
                format!(
                    "{} designator or comment text(s) not carried: {} a second one of \
                     the same component, {} at a place or turn the footprint cannot hold",
                    self.extra + self.unplaced,
                    self.extra,
                    self.unplaced
                ),
                serde_json::json!({ "extra": self.extra, "unplaced": self.unplaced }),
            );
        }
    }

    fn report_approximated(&self, report: &mut Report) {
        let mut parts = Vec::new();
        let mut say = |n: usize, what: &str| {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        };
        say(
            self.mirror_differs,
            "mirrored other than their footprint's side, drawn as the side mirrors",
        );
        say(
            self.stroke_differs,
            "with a stroke width other than Signex's, drawn with Signex's",
        );
        say(
            self.framed,
            "in a frame, drawn as one line at the frame's justified point",
        );
        say(self.multi_line, "of several lines, drawn as one line");
        say(
            self.unknown_justification,
            "with a justification the format does not define, placed by the baseline start",
        );
        if !parts.is_empty() {
            report.warn_detail(
                "pcb.footprint_text_approximated",
                format!("designator and comment texts: {}", parts.join("; ")),
                serde_json::json!({
                    "mirror_differs": self.mirror_differs,
                    "stroke_differs": self.stroke_differs,
                    "framed": self.framed,
                    "multi_line": self.multi_line,
                    "unknown_justification": self.unknown_justification,
                }),
            );
        }
    }
}

/// `t` with the text Signex draws for `field` of `fp`: the property's
/// value, which can differ from the record's (a source designator, a
/// comment's parameter), so it is the value that is measured (#203).
fn drawn_text(fp: &Footprint, t: &Text, field: BoardTextField) -> Text {
    let value = match field {
        BoardTextField::Designator => &fp.reference,
        BoardTextField::Comment => &fp.value,
    };
    Text {
        text: value.clone(),
        ..t.clone()
    }
}

/// The margin `t`'s box grows by, mils, past half the stroke. A TrueType
/// text takes a board string's margin, inverted or not (#191,
/// [`margin_of`]). A stroke text keeps the rule it had, as no margin fact
/// is known for a stroke box: the margin when it is not inverted, none
/// when it is.
fn box_margin(t: &Text) -> f64 {
    match t.font {
        TextFont::TrueType => margin_of(t).unwrap_or(0.0),
        _ if t.inverted => 0.0,
        _ => t.inverted_margin.unwrap_or(0.0),
    }
}

/// The column (0 left, 1 centre, 2 right) and row (0 top, 1 middle,
/// 2 bottom) of justification byte `j`: 0 is left-bottom, past 9 none.
pub(super) fn justification(j: u8) -> Option<(u8, u8)> {
    match j {
        0 => Some((0, 2)),
        1..=9 => Some(((j - 1) / 3, (j - 1) % 3)),
        _ => None,
    }
}

/// `from` moved `along` the text's line and `up` across it, in the
/// source's frame (Y up, turned counter-clockwise, mirrored along the line).
pub(super) fn turned(t: &Text, from: Pt, along: f64, up: f64) -> Pt {
    let along = if t.mirrored { -along } else { along };
    let (sin, cos) = t.rotation.to_radians().sin_cos();
    Pt::new(
        from.x + along * cos - up * sin,
        from.y + along * sin + up * cos,
    )
}

#[cfg(test)]
#[path = "footprint_texts_tests.rs"]
mod tests;
