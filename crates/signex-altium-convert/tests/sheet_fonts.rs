//! #106: a sheet text carries its font's family when it is not the sheet's
//! default; what Signex cannot hold of the font (bold and italic on a sheet
//! text, the family on a symbol body's text, underline, a font rotation) is
//! reported per text; a body text keeps bold and italic.

use std::collections::HashMap;

use altium_format::sch::{Component, Font, Pt, SchDoc, Shape, SheetSetup, Text};
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::schematic::{Graphic, SchematicSheet};

/// Font 1 Times New Roman bold, font 2 Calibri (the default), font 3 Arial
/// italic, underlined and turned, font 4 calibri bold italic.
fn setup() -> SheetSetup {
    let font = |family: &str| Font {
        size: 10.0,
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

fn run(doc: SchDoc) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let sheet = convert(&doc, &SchOptions::default(), &mut report);
    (sheet, report)
}

/// The `lost` list of each style line, in report order.
fn lost(report: &Report) -> Vec<Vec<String>> {
    (report.items().iter())
        .filter(|i| i.code == "sch.text_style_not_carried")
        .map(|i| {
            let list = i.detail["lost"].as_array().unwrap();
            list.iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        })
        .collect()
}

fn part(designator_font: i64, shapes: Vec<(i32, i32, Shape)>) -> SchDoc {
    SchDoc {
        setup: setup(),
        components: vec![Component {
            lib_reference: "PART".into(),
            location: Pt::new(100.0, 200.0),
            designator: Some(text("U1", designator_font)),
            shapes,
            unique_id: "U1".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn a_part_text_carries_its_family_and_reports_bold() {
    let (sheet, report) = run(part(1, Vec::new()));
    let field = sheet.symbols[0].ref_text.as_ref().unwrap();
    assert_eq!(field.font_family.as_deref(), Some("Times New Roman"));
    assert_eq!(lost(&report), [["bold"]]);
    let line = (report.items().iter())
        .find(|i| i.code == "sch.text_style_not_carried")
        .unwrap();
    assert_eq!(line.detail["kind"], "designator");
    assert_eq!(line.detail["text"], "U1");
    assert_eq!(line.detail["font"], "Times New Roman");
}

#[test]
fn a_default_font_text_carries_no_family_and_reports_nothing() {
    let (sheet, report) = run(part(2, Vec::new()));
    let field = sheet.symbols[0].ref_text.as_ref().unwrap();
    assert_eq!(field.font_family, None);
    assert!(lost(&report).is_empty());
}

#[test]
fn a_net_label_reports_italic_underline_and_rotation() {
    let (sheet, report) = run(SchDoc {
        setup: setup(),
        net_labels: vec![text("CLK", 3)],
        ..Default::default()
    });
    assert_eq!(sheet.labels[0].font_family.as_deref(), Some("Arial"));
    assert_eq!(lost(&report), [["italic", "underline", "rotation"]]);
}

/// A symbol body's text holds bold and italic but no family: the default
/// family loses nothing, another family is reported.
#[test]
fn a_body_text_keeps_bold_and_italic_and_reports_another_family() {
    let shapes = vec![
        (-1, 0, Shape::Label(text("body", 4))),
        (-1, 0, Shape::Label(text("other", 1))),
    ];
    let (sheet, report) = run(part(2, shapes));
    let body = sheet.body_of(&sheet.symbols[0]).unwrap();
    let styles: Vec<(bool, bool)> = (body.graphics.iter())
        .filter_map(|g| match &g.graphic {
            Graphic::Text { bold, italic, .. } => Some((*bold, *italic)),
            _ => None,
        })
        .collect();
    assert_eq!(styles, [(true, true), (true, false)]);
    assert_eq!(lost(&report), [["family"]]);
}

/// A sheet whose texts all use the default family writes no family, so it
/// saves as it did before.
#[test]
fn a_sheet_of_default_font_texts_writes_no_family() {
    let mut doc = part(2, vec![(-1, 0, Shape::Label(text("body", 2)))]);
    doc.net_labels = vec![text("CLK", 2)];
    let (sheet, report) = run(doc);
    assert!(
        sheet
            .symbols
            .iter()
            .all(|s| { s.ref_text.as_ref().is_none_or(|t| t.font_family.is_none()) })
    );
    assert!(sheet.labels.iter().all(|l| l.font_family.is_none()));
    assert!(lost(&report).is_empty());
}
