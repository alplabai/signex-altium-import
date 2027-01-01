//! Schematic notes (`RECORD=209`, #78): a sticky note becomes a framed text
//! note. A plain note ignores the frame and box, so the note is a rich
//! (Typst) note whose source is the note's text with Typst's markup
//! characters escaped; it reads as the plain text it was.

use altium_format::sch::SheetSetup;
use altium_format::sch_directives::Note;
use signex_types::schematic::{
    HAlign, NoteFrame, NoteSize, RichNoteLayout, SchematicSheet, TextNote, TextNoteFormat, VAlign,
};
use signex_types::theme::Color;
use uuid::Uuid;

use super::Frame;
use crate::report::Report;
use crate::units::{MM_PER_PT, mm};

/// What every note loses: Signex has no folded corner or shadow (#109).
const NOTE_ALWAYS_LOST: &str = "folded corner and shadow";
const NOTE_TABS: &str = "note text with tabs imported with each tab as a space: tab stops are \
     not kept";

/// The sheet's paper when its record stores no colour: white.
const WHITE: u32 = 0x00FF_FFFF;
/// A note's border and text colour by default, and when none is stored:
/// black (docs/FORMAT_NOTES.md, "Note (209)").
const DEFAULT_INK: u32 = 0;
/// The fill a new note gets in the source: pale yellow, BGR 9895935
/// (docs/FORMAT_NOTES.md, "Note (209)").
const DEFAULT_FILL: u32 = 9_895_935;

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
        let holds = crate::sheet_text::Holds::Style;
        let what = ("note", n.text.as_str());
        crate::sheet_text::report_style(setup, n.font_id, holds, what, report);
        if n.text.contains('\t') {
            report.warn_detail("sch.note_tabs", NOTE_TABS, serde_json::json!({}));
        }
        report_lost(n, report);
    }
    if !notes.is_empty() {
        sheet.record_typst_release();
    }
}

/// Say what note `n` loses (#109): its collapsed state when collapsed,
/// its word-wrap switch when off (Signex wraps a note's text in its box),
/// and on every note the folded corner and shadow.
fn report_lost(n: &Note, report: &mut Report) {
    let mut lost = Vec::new();
    lost.extend(n.collapsed.then_some("collapsed state"));
    lost.extend((!n.word_wrap).then_some("word-wrap switch (off)"));
    lost.push(NOTE_ALWAYS_LOST);
    let detail = serde_json::json!({
        "collapsed": n.collapsed,
        "word_wrap": n.word_wrap,
        "clip": n.clip,
        "lost": lost,
    });
    let message = format!(
        "note imported as a framed text note without its {}",
        lost.join(", ")
    );
    report.warn_detail("sch.note_not_carried", message, detail);
}

/// An object's own colour `bgr`, or `None` when it is the `default` (an
/// absent key reads as 0, so the value is compared, not the key). Notes and
/// parameter set flags (#147) read their colours with it.
pub(super) fn own(bgr: u32, default: u32) -> Option<Color> {
    (bgr != default).then(|| colour(bgr))
}

/// A BGR colour as an opaque Signex colour.
fn colour(bgr: u32) -> Color {
    let channel = |shift: u32| ((bgr >> shift) & 0xFF) as u8;
    Color::new(channel(0), channel(8), channel(16), 255)
}

fn text_note(n: &Note, setup: &SheetSetup, frame: &Frame) -> TextNote {
    // Signex moves the box from its anchor by the alignment: the anchor is
    // the top's left end, middle or right end.
    let justify_h = alignment(n.alignment);
    let x = match justify_h {
        HAlign::Left => n.low.x,
        HAlign::Center => (n.low.x + n.high.x) / 2.0,
        HAlign::Right => n.high.x,
    };
    // A fill the paper does not show reads as a bordered note.
    let frame_kind = if n.area_color == setup.paper.unwrap_or(WHITE) {
        NoteFrame::Border
    } else {
        NoteFrame::Filled
    };
    // Text that is not clipped stays visible: the box grows with it.
    let size = if n.clip {
        NoteSize::FixedBox
    } else {
        NoteSize::FixedWidth
    };
    TextNote {
        uuid: Uuid::new_v4(),
        text: typst_escaped(&n.text),
        position: frame.world(altium_format::sch::Pt::new(x, n.high.y)),
        rotation: 0.0,
        font_size: setup.font_size(n.font_id) * MM_PER_PT,
        font_family: crate::sheet_text::family(setup, n.font_id),
        style: crate::sheet_text::style(setup, n.font_id),
        justify_h,
        justify_v: VAlign::Top,
        locked: false,
        format: TextNoteFormat::Typst,
        rich: RichNoteLayout {
            frame: frame_kind,
            border_mm: None,
            padding_mm: mm(n.margin),
            size,
            width_mm: mm(n.high.x - n.low.x),
            height_mm: mm(n.high.y - n.low.y),
        },
        // A colour on its default is left unset, so the note follows the
        // theme; a fill of the paper's colour is the Border frame already
        // (#109).
        fill: own(n.area_color, DEFAULT_FILL).filter(|_| frame_kind == NoteFrame::Filled),
        border_color: own(n.color, DEFAULT_INK),
        text_color: own(n.text_color, DEFAULT_INK),
        author: Some(n.author.clone()).filter(|a| !a.trim().is_empty()),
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
pub(super) fn hex(bgr: u32) -> String {
    let (r, g, b) = (bgr & 0xFF, (bgr >> 8) & 0xFF, (bgr >> 16) & 0xFF);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Plain text as Typst markup that shows it as written: each markup
/// character is escaped with a backslash, each line break is a forced
/// break (`\` at the end of the line), as a bare newline is a space there,
/// and spaces Typst would collapse (a line's leading ones and each after
/// the first of a run) are non-breaking (`~`). A tab is a space.
pub(crate) fn typst_escaped(text: &str) -> String {
    const SPECIAL: &str = "\\#*_`$<>@[]~/=-+.:'\"";
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            // Whether the last character written was a space, or the line
            // has had nothing yet.
            let mut after_space = true;
            for c in line.chars() {
                if c == ' ' || c == '\t' {
                    out.push(if after_space { '~' } else { ' ' });
                    after_space = true;
                    continue;
                }
                if SPECIAL.contains(c) {
                    out.push('\\');
                }
                out.push(c);
                after_space = false;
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
        assert_eq!(
            item.message,
            "note imported as a framed text note without its folded corner and shadow"
        );
    }

    /// #109: a note keeps its own fill, border and text colours (BGR in the
    /// source) and its author.
    #[test]
    fn a_note_keeps_its_colours_and_author() {
        let n = Note {
            color: 255,
            text_color: 0x00FF_0000,
            ..note()
        };
        let t = &convert(&n).0.text_notes[0];
        assert_eq!(t.fill, Some(Color::new(0xF0, 0xF0, 0xF0, 255)));
        assert_eq!(t.border_color, Some(Color::new(255, 0, 0, 255)));
        assert_eq!(t.text_color, Some(Color::new(0, 0, 255, 255)));
        assert_eq!(t.author.as_deref(), Some("Author"));
        assert!(t.has_own_style());
    }

    /// #109 review: a note on the source's default colours (black border
    /// and text, read also when no colour is stored, and the new-note
    /// yellow fill) keeps no colour of its own and follows the theme.
    #[test]
    fn a_note_on_the_default_colours_keeps_none() {
        let n = Note {
            area_color: DEFAULT_FILL,
            color: 0,
            text_color: 0,
            author: String::new(),
            ..note()
        };
        let t = &convert(&n).0.text_notes[0];
        assert_eq!(t.rich.frame, NoteFrame::Filled);
        assert_eq!((t.fill, t.border_color, t.text_color), (None, None, None));
        assert!(!t.has_own_style());
    }

    /// #109: a fill of the paper's colour is the Border frame, not an own
    /// fill; a blank author is no author.
    #[test]
    fn a_papers_fill_and_a_blank_author_are_not_kept() {
        let n = Note {
            area_color: WHITE,
            author: "  ".into(),
            ..note()
        };
        let t = &convert(&n).0.text_notes[0];
        assert_eq!(t.rich.frame, NoteFrame::Border);
        assert_eq!(t.fill, None);
        assert_eq!(t.author, None);
    }

    /// #109: the report names only what the note loses: a collapsed note
    /// and one whose word-wrap is off say so; every note loses its folded
    /// corner and shadow.
    #[test]
    fn the_report_names_what_each_note_loses() {
        let n = Note {
            collapsed: true,
            word_wrap: false,
            ..note()
        };
        let (_, report) = convert(&n);
        let [item] = report.items() else {
            panic!("{:?}", report.items())
        };
        assert_eq!(
            item.message,
            "note imported as a framed text note without its collapsed state, \
             word-wrap switch (off), folded corner and shadow"
        );
        assert_eq!(item.detail["collapsed"], true);
        assert_eq!(item.detail["word_wrap"], false);
    }

    /// The spec's test (#78): a stored Alignment of 1 is left-aligned,
    /// though one description of the format numbers 1 centre; 0 is centred
    /// and 2 right. The anchor is the top's left end, middle or right end,
    /// so the box stays on the frame (x 1000 to 3000 mil).
    #[test]
    fn a_stored_alignment_of_1_is_left_aligned() {
        let cases = [
            (1, HAlign::Left, 25.4),
            (0, HAlign::Center, 50.8),
            (2, HAlign::Right, 76.2),
        ];
        for (code, want, x) in cases {
            let n = Note {
                alignment: code,
                ..note()
            };
            let t = &convert(&n).0.text_notes[0];
            assert_eq!((t.justify_h, t.position.x), (want, x), "{code}");
        }
    }

    /// A fill of the paper's colour is a bordered note: white on the
    /// default paper, or the sheet's own paper colour.
    #[test]
    fn a_note_of_the_papers_colour_is_bordered() {
        let n = Note {
            area_color: WHITE,
            ..note()
        };
        assert_eq!(convert(&n).0.text_notes[0].rich.frame, NoteFrame::Border);
        let mut sheet = SchematicSheet::default();
        let setup = SheetSetup {
            paper: Some(15_790_320),
            ..Default::default()
        };
        let frame = Frame { height: 7600.0 };
        add_notes(
            &[note()],
            &setup,
            &frame,
            &mut sheet,
            &mut Report::default(),
        );
        assert_eq!(sheet.text_notes[0].rich.frame, NoteFrame::Border);
    }

    /// Review of #78: spaces Typst would collapse are non-breaking; a note
    /// with tabs is reported; one that does not clip grows with its text.
    #[test]
    fn spaces_tabs_and_unclipped_notes() {
        assert_eq!(typst_escaped("  a  b\tc"), "~~a ~b c");
        assert_eq!(typst_escaped("x \n y"), "x \\\n~y");
        let n = Note {
            text: "a\tb".into(),
            clip: false,
            ..note()
        };
        let (sheet, report) = convert(&n);
        assert_eq!(sheet.text_notes[0].rich.size, NoteSize::FixedWidth);
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert_eq!(codes, ["sch.note_tabs", "sch.note_not_carried"]);
    }

    #[test]
    fn colours_are_bgr() {
        assert_eq!(hex(255), "#FF0000");
        assert_eq!(hex(11_516_134), "#E6B8AF");
    }
}
