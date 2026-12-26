//! Schematic notes (`RECORD=209`, #78): a sticky note becomes a framed text
//! note. A plain note ignores the frame and box, so the note is a rich
//! (Typst) note whose source is the note's text with Typst's markup
//! characters escaped; it reads as the plain text it was.

use altium_format::sch::SheetSetup;
use altium_format::sch_directives::Note;
use signex_types::schematic::{
    HAlign, NoteFrame, NoteSize, RichNoteLayout, SchematicSheet, TextNote, TextNoteFormat, VAlign,
};
use uuid::Uuid;

use super::Frame;
use crate::report::Report;
use crate::units::{MM_PER_PT, mm};

const NOTE_NOT_CARRIED: &str = "note imported as a framed text note without its author, \
     collapsed state, own fill, border and text colours, folded corner or shadow";

/// The sheet's paper when its record stores no colour: white.
const WHITE: u32 = 0x00FF_FFFF;

/// Add `doc`'s notes to `sheet`, each reported for what it loses.
pub(super) fn add_notes(
    notes: &[Note],
    setup: &SheetSetup,
    frame: &Frame,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    for n in notes {
        sheet.text_notes.push(text_note(n, setup, frame));
        let detail = serde_json::json!({
            "author": n.author,
            "collapsed": n.collapsed,
            "fill": hex(n.area_color),
            "border": hex(n.color),
            "text_color": hex(n.text_color),
            "word_wrap": n.word_wrap,
            "clip": n.clip,
        });
        report.warn_detail("sch.note_not_carried", NOTE_NOT_CARRIED, detail);
    }
    if !notes.is_empty() {
        sheet.record_typst_release();
    }
}

fn text_note(n: &Note, setup: &SheetSetup, frame: &Frame) -> TextNote {
    let top_left = altium_format::sch::Pt::new(n.low.x, n.high.y);
    // A fill the paper does not show reads as a bordered note.
    let frame_kind = if n.area_color == WHITE {
        NoteFrame::Border
    } else {
        NoteFrame::Filled
    };
    TextNote {
        uuid: Uuid::new_v4(),
        text: typst_escaped(&n.text),
        position: frame.world(top_left),
        rotation: 0.0,
        font_size: setup.font_size(n.font_id) * MM_PER_PT,
        font_family: None,
        justify_h: alignment(n.alignment),
        justify_v: VAlign::Top,
        locked: false,
        format: TextNoteFormat::Typst,
        rich: RichNoteLayout {
            frame: frame_kind,
            border_mm: None,
            padding_mm: mm(n.margin),
            size: NoteSize::FixedBox,
            width_mm: mm(n.high.x - n.low.x),
            height_mm: mm(n.high.y - n.low.y),
        },
    }
}

/// A note's `Alignment`: 0 centred, 1 left, 2 right. One description of
/// the format numbers 0 left and 1 centre; the source draws by this one.
fn alignment(code: i64) -> HAlign {
    match code {
        1 => HAlign::Left,
        2 => HAlign::Right,
        _ => HAlign::Center,
    }
}

/// A BGR colour as `#RRGGBB`.
fn hex(bgr: u32) -> String {
    let (r, g, b) = (bgr & 0xFF, (bgr >> 8) & 0xFF, (bgr >> 16) & 0xFF);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Plain text as Typst markup that shows it as written: each markup
/// character is escaped with a backslash, and each line break is a forced
/// break (`\` at the end of the line), as a bare newline is a space there.
pub(crate) fn typst_escaped(text: &str) -> String {
    const SPECIAL: &str = "\\#*_`$<>@[]~/=-+.:'\"";
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            for c in line.chars() {
                if SPECIAL.contains(c) {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        })
        .collect();
    lines.join("\\\n")
}

#[cfg(test)]
mod tests {
    use altium_format::sch::Pt;

    use super::*;

    fn note() -> Note {
        Note {
            low: Pt::new(1000.0, 1000.0),
            high: Pt::new(3000.0, 2000.0),
            text: "Hi #1\n\n@U1 a_b".into(),
            font_id: 1,
            area_color: 15_790_320,
            margin: 50.0,
            alignment: 1,
            word_wrap: true,
            clip: true,
            author: "Author".into(),
            ..Default::default()
        }
    }

    fn convert(n: &Note) -> (SchematicSheet, Report) {
        let mut sheet = SchematicSheet::default();
        let mut report = Report::default();
        let frame = Frame { height: 7600.0 };
        add_notes(
            std::slice::from_ref(n),
            &SheetSetup::default(),
            &frame,
            &mut sheet,
            &mut report,
        );
        (sheet, report)
    }

    /// #78: a note is a fixed-box rich note at its frame's top-left, the
    /// margin as padding, its text escaped so it reads as written.
    #[test]
    fn a_note_is_a_framed_rich_note() {
        let (sheet, report) = convert(&note());
        let [t] = sheet.text_notes.as_slice() else {
            panic!("{:?}", sheet.text_notes)
        };
        assert_eq!(t.position.x, 25.4);
        assert!((t.position.y - (7600.0 - 2000.0) * 0.0254).abs() < 1e-9);
        assert_eq!(t.format, TextNoteFormat::Typst);
        assert_eq!(t.rich.frame, NoteFrame::Filled);
        assert_eq!(t.rich.size, NoteSize::FixedBox);
        assert!((t.rich.width_mm - 50.8).abs() < 1e-9);
        assert!((t.rich.height_mm - 25.4).abs() < 1e-9);
        assert!((t.rich.padding_mm - 1.27).abs() < 1e-9);
        assert_eq!(t.justify_v, VAlign::Top);
        assert_eq!(t.text, "Hi \\#1\\\n\\\n\\@U1 a\\_b");
        assert!(sheet.typst_release.is_some());
        let [item] = report.items() else {
            panic!("{:?}", report.items())
        };
        assert_eq!(item.code, "sch.note_not_carried");
        assert_eq!(item.detail["fill"], "#F0F0F0");
        assert_eq!(item.detail["author"], "Author");
    }

    /// The spec's test (#78): a stored Alignment of 1 is left-aligned,
    /// though one description of the format numbers 1 centre; 0 is centred
    /// and 2 right.
    #[test]
    fn a_stored_alignment_of_1_is_left_aligned() {
        for (code, want) in [(1, HAlign::Left), (0, HAlign::Center), (2, HAlign::Right)] {
            let n = Note {
                alignment: code,
                ..note()
            };
            assert_eq!(convert(&n).0.text_notes[0].justify_h, want, "{code}");
        }
    }

    /// A white fill on the default white paper is a bordered note.
    #[test]
    fn a_white_note_is_bordered() {
        let n = Note {
            area_color: WHITE,
            ..note()
        };
        assert_eq!(convert(&n).0.text_notes[0].rich.frame, NoteFrame::Border);
    }

    #[test]
    fn colours_are_bgr() {
        assert_eq!(hex(255), "#FF0000");
        assert_eq!(hex(11_516_134), "#E6B8AF");
    }
}
