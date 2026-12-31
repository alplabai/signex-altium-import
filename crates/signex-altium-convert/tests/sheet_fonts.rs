//! #106: a sheet text carries its font's family when it is not the sheet's
//! default; what Signex cannot hold of the font (the family on a symbol
//! body's text frame, underline, a font rotation where it is not folded) is
//! reported per text; a body text keeps bold and italic. #129: every sheet
//! text keeps bold and italic too, and a part's texts and free text take a
//! quarter-turn font rotation into their orientation. #135: a sheet
//! symbol's name, file name and entries keep their font's family, size,
//! bold and italic, and a body text its family.

use std::collections::HashMap;

use altium_format::sch::{
    Component, Font, Parameter, Port, PowerPort, Pt, SchDoc, Shape, SheetEntry, SheetSetup,
    SheetSymbol, Text,
};
use altium_format::sch_directives::Note;
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::format::SnxSchematic;
use signex_types::schematic::{Graphic, SchematicSheet, SheetTextFont, TextStyle};

/// The point size of Signex's schematic text (1.27 mm), the size every
/// font of `setup` has.
fn fixed_pt() -> f64 {
    signex_types::schematic::SCHEMATIC_TEXT_MM / signex_types::schematic::SCHEMATIC_PT_TO_MM
}

/// Font 1 Times New Roman bold, font 2 Calibri (the default), font 3 Arial
/// italic, underlined and turned, font 4 calibri bold italic; all at the
/// fixed size, so only a test that wants it reports a size.
fn setup() -> SheetSetup {
    let font = |family: &str| Font {
        size: fixed_pt(),
        family: family.into(),
        ..Default::default()
    };
    let fonts = HashMap::from([
        (
            1,
            Font {
                bold: true,
                ..font("Times New Roman")
            },
        ),
        (2, font("Calibri")),
        (
            3,
            Font {
                italic: true,
                underline: true,
                rotation: 90,
                ..font("Arial")
            },
        ),
        (
            4,
            Font {
                bold: true,
                italic: true,
                ..font("calibri")
            },
        ),
    ]);
    SheetSetup {
        fonts,
        system_font: Some(2),
        ..Default::default()
    }
}

fn text(words: &str, font_id: i64) -> Text {
    Text {
        text: words.into(),
        location: Pt::new(120.0, 240.0),
        font_id,
        ..Default::default()
    }
}

fn parameter(name: &str, words: &str, font_id: i64) -> Parameter {
    Parameter {
        name: name.into(),
        text: text(words, font_id),
        mirrored: false,
    }
}

fn run(doc: &SchDoc) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let sheet = convert(doc, &SchOptions::default(), &mut report);
    (sheet, report)
}

/// The style lines, as (`kind`, `lost`), in report order.
fn lost(report: &Report) -> Vec<(String, Vec<String>)> {
    (report.items().iter())
        .filter(|i| i.code == "sch.text_style_not_carried")
        .map(|i| {
            let list = i.detail["lost"].as_array().unwrap();
            let kind = i.detail["kind"].as_str().unwrap().to_owned();
            (
                kind,
                list.iter()
                    .map(|v| v.as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect()
}

fn line(kind: &str, lost: &[&str]) -> (String, Vec<String>) {
    (kind.into(), lost.iter().map(|s| s.to_string()).collect())
}

/// A part with a designator in `designator_font`, a visible value and a
/// visible tolerance parameter in `field_font`, and `shapes` in its body.
fn part(
    designator_font: i64,
    field_font: i64,
    hidden_designator: bool,
    shapes: Vec<(i32, i32, Shape)>,
) -> Component {
    Component {
        lib_reference: "PART".into(),
        location: Pt::new(100.0, 200.0),
        designator: Some(Text {
            hidden: hidden_designator,
            ..text("U1", designator_font)
        }),
        parameters: vec![
            parameter("Value", "10k", field_font),
            parameter("Tolerance", "1%", field_font),
        ],
        shapes,
        unique_id: "U1".into(),
        ..Default::default()
    }
}

fn note(font_id: i64) -> Note {
    Note {
        low: Pt::new(100.0, 100.0),
        high: Pt::new(300.0, 200.0),
        text: "a note".into(),
        font_id,
        ..Default::default()
    }
}

/// A sheet of every converted text kind, all in font `font_id`.
fn every_text(font_id: i64) -> SchDoc {
    SchDoc {
        setup: setup(),
        components: vec![part(font_id, font_id, false, Vec::new())],
        net_labels: vec![text("CLK", font_id)],
        shapes: vec![
            Shape::Label(text("free text", font_id)),
            Shape::TextFrame {
                a: Pt::new(500.0, 500.0),
                b: Pt::new(700.0, 400.0),
                text: "framed".into(),
                filled: false,
                font_id,
            },
        ],
        notes: vec![note(font_id)],
        power_ports: vec![
            power_port("IN2", true, true, font_id),
            power_port("VCC", false, true, font_id),
            power_port("GND", false, false, font_id),
        ],
        ports: vec![Port {
            name: "DATA".into(),
            location: Pt::new(600.0, 300.0),
            width: 500.0,
            height: 100.0,
            font_id,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn power_port(net: &str, cross_sheet: bool, show_net_name: bool, font_id: i64) -> PowerPort {
    PowerPort {
        text: net.into(),
        location: Pt::new(400.0, 400.0),
        show_net_name,
        cross_sheet,
        font_id,
        ..Default::default()
    }
}

#[test]
fn every_sheet_text_carries_a_non_default_family() {
    let (sheet, _) = run(&every_text(3));
    let s = &sheet.symbols[0];
    let arial = Some("Arial");
    assert_eq!(s.ref_text.as_ref().unwrap().font_family.as_deref(), arial);
    assert_eq!(s.val_text.as_ref().unwrap().font_family.as_deref(), arial);
    let shown = &s.field_texts[0].text;
    assert_eq!(shown.font_family.as_deref(), arial);
    assert!(
        sheet
            .labels
            .iter()
            .all(|l| l.font_family.as_deref() == arial)
    );
    assert_eq!(
        sheet.labels.len(),
        3,
        "net label, off-sheet connector, port"
    );
    assert_eq!(sheet.text_notes.len(), 3, "free text, frame, note");
    assert!(
        sheet
            .text_notes
            .iter()
            .all(|n| n.font_family.as_deref() == arial)
    );
    let power_names = (sheet.symbols.iter().skip(1)).map(|p| p.val_text.as_ref().unwrap());
    assert!(power_names.clone().count() == 2, "two power port symbols");
    assert!(
        power_names
            .into_iter()
            .all(|t| t.font_family.as_deref() == arial)
    );
}

#[test]
fn every_sheet_text_reports_what_its_font_loses() {
    let (_, report) = run(&every_text(3));
    // Italic is carried everywhere (#129); the quarter-turn rotation is
    // folded into a part's texts and free text, not into a flag or a box.
    let turned = ["underline"];
    let flat = ["underline", "rotation"];
    let mut kinds: Vec<(String, Vec<String>)> = lost(&report);
    kinds.sort();
    let mut want = vec![
        line("designator", &turned),
        line("value", &turned),
        line("parameter", &turned),
        line("net label", &flat),
        line("off-sheet connector", &flat),
        line("power port", &flat),
        line("port", &flat),
        line("text", &turned),
        line("text frame", &flat),
        line("note", &flat),
    ];
    want.sort();
    assert_eq!(
        kinds, want,
        "a power port with a hidden net name says nothing"
    );
    let port = (report.items().iter())
        .find(|i| i.code == "sch.text_style_not_carried" && i.detail["kind"] == "port")
        .unwrap();
    assert_eq!(port.detail["text"], "DATA");
    assert_eq!(port.detail["font"], "Arial");
}

/// Every sheet text written in a bold italic font is bold and italic, and
/// one in a plain font is plain (#129).
#[test]
fn every_sheet_text_keeps_bold_and_italic() {
    let bold_italic = TextStyle {
        bold: true,
        italic: true,
    };
    for (font_id, want) in [(4, bold_italic), (2, TextStyle::default())] {
        let (sheet, report) = run(&every_text(font_id));
        let s = &sheet.symbols[0];
        assert_eq!(s.ref_text.as_ref().unwrap().style, want, "{font_id}");
        assert_eq!(s.val_text.as_ref().unwrap().style, want, "{font_id}");
        assert_eq!(s.field_texts[0].text.style, want, "{font_id}");
        assert!(sheet.labels.iter().all(|l| l.style == want), "{font_id}");
        assert!(
            sheet.text_notes.iter().all(|n| n.style == want),
            "{font_id}"
        );
        let power_names = (sheet.symbols.iter().skip(1)).map(|p| p.val_text.as_ref().unwrap());
        assert!(
            power_names.into_iter().all(|t| t.style == want),
            "{font_id}"
        );
        assert!(lost(&report).is_empty(), "{font_id}: {:?}", lost(&report));
    }
}

/// `t` in font 2 (plain, unturned) with `quarters` added to its orientation.
fn quarter_turned(t: &Text, quarters: u8) -> Text {
    Text {
        orientation: (t.orientation + quarters) & 3,
        font_id: 2,
        ..t.clone()
    }
}

/// A part's texts and free text in a font turned by a quarter turn are
/// placed as the same texts turned by that quarter in a plain font: angle
/// and justification both (#129).
#[test]
fn a_quarter_turned_font_turns_part_texts_and_free_text() {
    for orientation in 0..4u8 {
        let mut turned = every_text(3);
        let base = |t: &mut Text| t.orientation = orientation;
        let part = &mut turned.components[0];
        base(part.designator.as_mut().unwrap());
        part.parameters.iter_mut().for_each(|p| base(&mut p.text));
        let Shape::Label(free) = &mut turned.shapes[0] else {
            unreachable!()
        };
        base(free);
        let mut plain = turned.clone();
        let part = &mut plain.components[0];
        let d = part.designator.as_mut().unwrap();
        *d = quarter_turned(d, 1);
        (part.parameters.iter_mut()).for_each(|p| p.text = quarter_turned(&p.text, 1));
        let Shape::Label(free) = &mut plain.shapes[0] else {
            unreachable!()
        };
        *free = quarter_turned(free, 1);
        let (a, _) = run(&turned);
        let (b, _) = run(&plain);
        let place = |p: &signex_types::schematic::TextProp| {
            (p.rotation, p.justify_h, p.justify_v, p.position)
        };
        let (sa, sb) = (&a.symbols[0], &b.symbols[0]);
        assert_eq!(
            place(sa.ref_text.as_ref().unwrap()),
            place(sb.ref_text.as_ref().unwrap()),
            "{orientation}"
        );
        assert_eq!(
            place(sa.val_text.as_ref().unwrap()),
            place(sb.val_text.as_ref().unwrap()),
            "{orientation}"
        );
        assert_eq!(
            place(&sa.field_texts[0].text),
            place(&sb.field_texts[0].text),
            "{orientation}"
        );
        let note = |s: &SchematicSheet| {
            let n = (s.text_notes.iter())
                .find(|n| n.text == "free text")
                .unwrap();
            (n.rotation, n.justify_h, n.justify_v, n.position)
        };
        assert_eq!(note(&a), note(&b), "{orientation}");
    }
}

/// A font turned between quarter turns is not folded: the text keeps its
/// own orientation, and the rotation is reported.
#[test]
fn a_font_turned_between_quarters_is_reported() {
    let mut doc = every_text(3);
    doc.setup.fonts.get_mut(&3).unwrap().rotation = 45;
    let (turned, report) = run(&doc);
    let (plain, _) = run(&every_text(2));
    let angle = |s: &SchematicSheet| s.symbols[0].ref_text.as_ref().unwrap().rotation;
    assert_eq!(angle(&turned), angle(&plain));
    let designator = (lost(&report).into_iter()).find(|(kind, _)| kind == "designator");
    assert_eq!(
        designator,
        Some(line("designator", &["underline", "rotation"]))
    );
}

/// The sheet as Signex reads it back after a save.
fn saved_and_read(sheet: SchematicSheet) -> SchematicSheet {
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    SnxSchematic::parse(&text).unwrap().sheet
}

/// A sheet symbol named `Power` with its name in `name_font`, its file name
/// in `file_font` and one entry `VIN` in `entry_font`.
fn sheet_symbol(name_font: i64, file_font: i64, entry_font: i64) -> SheetSymbol {
    SheetSymbol {
        location: Pt::new(100.0, 500.0),
        size: Pt::new(200.0, 100.0),
        name: "Power".into(),
        file_name: "Power.SchDoc".into(),
        name_font_id: name_font,
        file_name_font_id: file_font,
        entries: vec![SheetEntry {
            name: "VIN".into(),
            font_id: entry_font,
            ..Default::default()
        }],
        unique_id: "S1".into(),
    }
}

/// No text reports a font of another size than Signex's: a sheet symbol's
/// texts (#135), a port, a power port's net name and an off-sheet connector
/// (#129) take their font's size, as a net label does.
#[test]
fn no_sheet_text_reports_another_font_size() {
    let mut doc = every_text(2);
    // 8 pt, not Signex's 10 pt (`fixed_pt`).
    doc.setup.fonts.get_mut(&2).unwrap().size = 8.0;
    doc.sheet_symbols = vec![sheet_symbol(2, 2, 2)];
    let (_, report) = run(&doc);
    assert!(lost(&report).is_empty(), "{:?}", lost(&report));
}

/// A sheet symbol's name, file name and entry are written in their font's
/// size, and a save and read keeps it (#135).
#[test]
fn a_sheet_symbols_texts_take_their_fonts_size() {
    let mut doc = every_text(2);
    doc.setup.fonts.get_mut(&2).unwrap().size = 8.0;
    doc.sheet_symbols = vec![sheet_symbol(2, 2, 2)];
    let (sheet, _) = run(&doc);
    let read = saved_and_read(sheet);
    let child = &read.child_sheets[0];
    let eight_pt = 8.0 * signex_types::schematic::SCHEMATIC_PT_TO_MM;
    let sizes = [
        child.name_font.size,
        child.filename_font.size,
        child.pins[0].font.size,
    ];
    for size in sizes {
        let size = size.expect("a size of its own");
        assert!((size - eight_pt).abs() < 1e-6, "{size}");
    }
}

/// A sheet symbol's name, file name and entry keep their font's family,
/// bold and italic through a save and read (#135); the sheet's default
/// family is no family of its own.
#[test]
fn a_sheet_symbols_fonts_survive_a_save() {
    let doc = SchDoc {
        setup: setup(),
        sheet_symbols: vec![sheet_symbol(1, 3, 4)],
        ..Default::default()
    };
    let (sheet, _) = run(&doc);
    let read = saved_and_read(sheet);
    let child = &read.child_sheets[0];
    let fixed = Some(signex_types::schematic::SCHEMATIC_TEXT_MM);
    let font = |family: Option<&str>, bold, italic| SheetTextFont {
        family: family.map(str::to_owned),
        size: fixed,
        style: TextStyle { bold, italic },
    };
    let close = |a: &SheetTextFont, b: &SheetTextFont| {
        a.family == b.family
            && a.style == b.style
            && (a.size.unwrap() - b.size.unwrap()).abs() < 1e-6
    };
    let want_name = font(Some("Times New Roman"), true, false);
    assert!(close(&child.name_font, &want_name), "{:?}", child.name_font);
    let want_file = font(Some("Arial"), false, true);
    assert!(
        close(&child.filename_font, &want_file),
        "{:?}",
        child.filename_font
    );
    let want_entry = font(None, true, true);
    let entry = &child.pins[0].font;
    assert!(close(entry, &want_entry), "{entry:?}");
}

/// A sheet symbol text in a font the sheet's table lacks keeps no font of
/// its own, and the sheet writes no sheet symbol font.
#[test]
fn a_sheet_symbol_text_in_an_unknown_font_keeps_none() {
    let doc = SchDoc {
        setup: setup(),
        sheet_symbols: vec![sheet_symbol(9, 9, 9)],
        ..Default::default()
    };
    let (sheet, report) = run(&doc);
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    assert!(!text.contains("sheet_name_fonts"), "{text}");
    let read = SnxSchematic::parse(&text).unwrap().sheet;
    let child = &read.child_sheets[0];
    assert!(child.name_font.is_default());
    assert!(child.filename_font.is_default());
    assert!(child.pins[0].font.is_default());
    assert!(lost(&report).is_empty(), "{:?}", lost(&report));
}

/// A port, an off-sheet connector and a power port's net name are written
/// at their font's size, not the fixed one (#129).
#[test]
fn ports_and_power_port_names_take_their_fonts_size() {
    let mut doc = every_text(2);
    doc.setup.fonts.get_mut(&2).unwrap().size = 8.0;
    let (sheet, _) = run(&doc);
    let eight_pt = 8.0 * signex_types::schematic::SCHEMATIC_PT_TO_MM;
    let size_of = |text: &str| {
        let label = sheet.labels.iter().find(|l| l.text == text);
        label.unwrap_or_else(|| panic!("no label {text}")).font_size
    };
    assert!((size_of("DATA") - eight_pt).abs() < 1e-9, "port");
    assert!(
        (size_of("IN2") - eight_pt).abs() < 1e-9,
        "off-sheet connector"
    );
    let powers: Vec<f64> = (sheet.symbols.iter())
        .filter(|s| s.is_power)
        .map(|s| s.val_text.as_ref().expect("a net name").font_size)
        .collect();
    assert_eq!(powers.len(), 2, "VCC and GND");
    for size in powers {
        assert!((size - eight_pt).abs() < 1e-9, "power port net name {size}");
    }
}

#[test]
fn a_hidden_designator_reports_nothing() {
    let doc = SchDoc {
        setup: setup(),
        components: vec![part(1, 2, true, Vec::new())],
        ..Default::default()
    };
    let (_, report) = run(&doc);
    assert!(lost(&report).is_empty(), "{:?}", lost(&report));
}

/// Masks every id-shaped token, so two conversions compare by content.
fn masked(text: &str) -> String {
    let is_id = |w: &str| {
        w.len() == 36
            && w.char_indices().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => c == '-',
                _ => c.is_ascii_hexdigit(),
            })
    };
    let mut out = String::new();
    let mut i = 0;
    while i < text.len() {
        if text.is_char_boundary(i) && i + 36 <= text.len() && is_id(&text[i..i + 36]) {
            out.push_str("<id>");
            i += 36;
        } else {
            let c = text[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// A sheet whose texts all use the default family writes the same bytes as
/// one whose font table names no family at all, ids aside.
#[test]
fn a_sheet_of_default_family_texts_writes_the_same_bytes() {
    let write = |doc: &SchDoc| {
        let (sheet, _) = run(doc);
        masked(&SnxSchematic::new(sheet).write_string().unwrap())
    };
    let default_only = every_text(2);
    let mut no_families = every_text(2);
    for font in no_families.setup.fonts.values_mut() {
        font.family.clear();
    }
    let bytes = write(&default_only);
    assert!(!bytes.contains("font_family"), "{bytes}");
    assert_eq!(bytes, write(&no_families));
    let (_, report) = run(&default_only);
    assert!(lost(&report).is_empty(), "{:?}", lost(&report));
}

/// The same sheet with a sheet symbol, all in the plain default font, is
/// not byte-identical: its texts carry their source size (#135), so it is
/// written as `snxsch/1.19` and the fonts read back with the size only.
#[test]
fn a_sheet_with_a_sheet_symbol_writes_its_fonts_and_the_newer_token() {
    let mut doc = every_text(2);
    doc.sheet_symbols = vec![sheet_symbol(2, 2, 2)];
    let (sheet, _) = run(&doc);
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    let token = signex_types::format::SNXSCH_FORMAT_SHEET_FONTS;
    assert!(text.contains(&format!("\"{token}\"")), "{text}");
    let read = SnxSchematic::parse(&text).unwrap().sheet;
    let child = &read.child_sheets[0];
    let fixed = signex_types::schematic::SCHEMATIC_TEXT_MM;
    for font in [&child.name_font, &child.filename_font, &child.pins[0].font] {
        assert_eq!(font.family, None, "{font:?}");
        assert!(font.style.is_plain(), "{font:?}");
        let size = font.size.expect("the source size");
        assert!((size - fixed).abs() < 1e-6, "{size}");
    }
}

/// A symbol body's text keeps its family (#135), bold and italic through a
/// save and read; the default family is no family of its own. A body text
/// frame holds no family: another family is reported, once per library
/// body however many parts use it.
#[test]
fn a_body_text_keeps_its_family_and_a_text_frame_reports_it_once() {
    let shapes = || {
        vec![
            (-1, 0, Shape::Label(text("body", 4))),
            (-1, 0, Shape::Label(text("other", 1))),
            (
                -1,
                0,
                Shape::TextFrame {
                    a: Pt::new(0.0, 0.0),
                    b: Pt::new(100.0, -50.0),
                    text: "framed".into(),
                    filled: false,
                    font_id: 1,
                },
            ),
        ]
    };
    let mut second = part(2, 2, false, shapes());
    second.designator = Some(text("U2", 2));
    second.unique_id = "U2".into();
    let doc = SchDoc {
        setup: setup(),
        components: vec![part(2, 2, false, shapes()), second],
        ..Default::default()
    };
    let (sheet, report) = run(&doc);
    let read = saved_and_read(sheet);
    let body = read.body_of(&read.symbols[0]).unwrap();
    let styles: Vec<(bool, bool, Option<&str>)> = (body.graphics.iter())
        .filter_map(|g| match &g.graphic {
            Graphic::Text {
                bold,
                italic,
                font_family,
                ..
            } => Some((*bold, *italic, font_family.as_deref())),
            _ => None,
        })
        .collect();
    assert_eq!(
        styles,
        [(true, true, None), (true, false, Some("Times New Roman"))]
    );
    assert_eq!(lost(&report), [line("symbol text frame", &["family"])]);
}

/// A sheet symbol's name, file name and entries keep their fonts' family,
/// bold and italic (#135); an underline and a font rotation are still
/// reported.
#[test]
fn a_sheet_symbols_texts_report_only_underline_and_rotation() {
    let doc = SchDoc {
        setup: setup(),
        sheet_symbols: vec![sheet_symbol(1, 2, 3)],
        ..Default::default()
    };
    let (_, report) = run(&doc);
    assert_eq!(
        lost(&report),
        [line("sheet entry", &["underline", "rotation"])]
    );
}

/// A sheet that names no default font (or one its table lacks) takes font
/// 1 as the default, says so once, and still carries other families.
#[test]
fn with_no_default_font_named_font_one_is_the_default() {
    for system_font in [None, Some(9)] {
        let mut doc = every_text(2);
        doc.setup.system_font = system_font;
        let (sheet, report) = run(&doc);
        let assumed: Vec<&str> = (report.items().iter())
            .map(|i| i.code)
            .filter(|c| *c == "sch.default_font_assumed")
            .collect();
        assert_eq!(assumed.len(), 1, "{system_font:?}");
        let family = sheet.labels[0].font_family.as_deref();
        assert_eq!(
            family,
            Some("Calibri"),
            "{system_font:?}: font 1 is Times New Roman"
        );
    }
}

/// With no default font named and no font 1 either, no family is carried,
/// and the one line says so.
#[test]
fn with_no_default_font_and_no_font_one_no_family_is_carried() {
    let mut doc = every_text(3);
    doc.setup.system_font = None;
    doc.setup.fonts.remove(&1);
    let (sheet, report) = run(&doc);
    assert!(sheet.labels.iter().all(|l| l.font_family.is_none()));
    let line = (report.items().iter())
        .find(|i| i.code == "sch.default_font_assumed")
        .unwrap();
    assert!(
        line.message.contains("no font family is carried"),
        "{}",
        line.message
    );
}

/// Our sample: its off-sheet connector `IN2` is in font 1 (Times New
/// Roman, not the default Calibri) and carries it. Its only italic text, a
/// text frame in font 6, belongs to the sheet template (the title block's
/// artwork, not imported), so nothing reports its italic.
#[test]
fn the_sample_sheet_carries_its_fonts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join("simple.SchDoc");
    let doc = SchDoc::open(path).unwrap();
    let (sheet, report) = run(&doc);
    let in2 = sheet.labels.iter().find(|l| l.text == "IN2").unwrap();
    assert_eq!(in2.font_family.as_deref(), Some("Times New Roman"));
    assert!(
        !(sheet.text_notes.iter()).any(|n| n.text.starts_with("Notice:")),
        "the template's text frame is not imported"
    );
    let italic = line("text frame", &["italic"]);
    assert!(!lost(&report).contains(&italic), "{:?}", lost(&report));
}
