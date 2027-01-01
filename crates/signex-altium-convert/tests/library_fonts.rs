//! #174: a library symbol's text and text frame take their font's family
//! (when it is not the library's default) and size from the library's font
//! table, and survive a save; what a library text cannot hold of its font
//! (bold, italic, underline, a rotation) is reported per text.

use std::collections::HashMap;

use altium_format::sch::{Component, Font, Justification, Pt, SchLib, Shape, SheetSetup, Text};
use signex_altium_convert::Report;
use signex_altium_convert::library::symbol_file;
use signex_library::primitive::symbol::{SymbolFile, SymbolGraphicKind};

/// Millimetres per point of a schematic text, as every imported text.
const MM_PER_PT: f64 = signex_types::schematic::SCHEMATIC_PT_TO_MM;

/// Font 1 Times New Roman 10 pt (the default), font 2 Arial 8 pt bold,
/// font 3 Courier New 12 pt italic, underlined and turned.
fn setup() -> SheetSetup {
    let font = |family: &str, size: f64| Font {
        size,
        family: family.into(),
        ..Default::default()
    };
    let fonts = HashMap::from([
        (1, font("Times New Roman", 10.0)),
        (
            2,
            Font {
                bold: true,
                ..font("Arial", 8.0)
            },
        ),
        (
            3,
            Font {
                italic: true,
                underline: true,
                rotation: 90,
                ..font("Courier New", 12.0)
            },
        ),
    ]);
    SheetSetup {
        fonts,
        system_font: Some(1),
        ..Default::default()
    }
}

fn text(words: &str, font_id: i64) -> Text {
    Text {
        text: words.into(),
        location: Pt::new(100.0, 200.0),
        font_id,
        ..Default::default()
    }
}

/// One symbol with a text in each font, a text frame in font 3 and a
/// hidden text in font 2.
fn library(setup: SheetSetup) -> SchLib {
    let frame = Shape::TextFrame {
        a: Pt::new(0.0, 0.0),
        b: Pt::new(300.0, 100.0),
        text: "frame".into(),
        filled: false,
        font_id: 3,
    };
    let hidden = Text {
        hidden: true,
        ..text("hidden", 2)
    };
    let shapes = vec![
        (-1, 0, Shape::Label(text("plain", 1))),
        (-1, 0, Shape::Label(text("arial", 2))),
        (-1, 0, frame),
        (-1, 0, Shape::Label(hidden)),
    ];
    SchLib {
        components: vec![Component {
            lib_reference: "PART".into(),
            shapes,
            ..Default::default()
        }],
        setup,
        ..Default::default()
    }
}

/// The library converted and saved, the saved text and its texts read back
/// as (content, size, family).
fn saved(lib: &SchLib, report: &mut Report) -> (String, Vec<(String, f64, Option<String>)>) {
    let text = symbol_file(lib, "lib", report).to_toml_string().unwrap();
    let back = SymbolFile::from_toml_str(&text).unwrap();
    let texts = (back.symbols.iter())
        .flat_map(|s| &s.graphics)
        .filter_map(|g| match &g.kind {
            SymbolGraphicKind::Text {
                content,
                size,
                font_family,
                ..
            } => Some((content.clone(), *size, font_family.clone())),
            _ => None,
        })
        .collect();
    (text, texts)
}

/// The style lines, as (`kind`, `lost`), in report order.
fn lost(report: &Report) -> Vec<(String, Vec<String>)> {
    (report.items().iter())
        .filter(|i| i.code == "sch.text_style_not_carried")
        .map(|i| {
            let list = i.detail["lost"].as_array().unwrap();
            let words = list.iter().map(|v| v.as_str().unwrap().to_owned());
            (
                i.detail["kind"].as_str().unwrap().to_owned(),
                words.collect(),
            )
        })
        .collect()
}

#[test]
fn a_library_text_takes_its_fonts_family_and_size() {
    let (text, texts) = saved(&library(setup()), &mut Report::default());
    let find = |words: &str| texts.iter().find(|t| t.0 == words).unwrap().clone();
    let near = |size: f64, pt: f64| (size - pt * MM_PER_PT).abs() < 1e-9;

    let (_, size, family) = find("plain");
    assert!(near(size, 10.0), "{size}");
    assert_eq!(family, None, "the default family is not written");
    let (_, size, family) = find("arial");
    assert!(near(size, 8.0), "{size}");
    assert_eq!(family.as_deref(), Some("Arial"));
    let (_, size, family) = find("frame");
    assert!(near(size, 12.0), "{size}");
    assert_eq!(family.as_deref(), Some("Courier New"));
    assert!(text.contains("snxsym/v7"), "a family needs the v7 token");
}

#[test]
fn a_library_of_default_font_texts_writes_no_family() {
    let mut lib = library(setup());
    for (_, _, shape) in &mut lib.components[0].shapes {
        match shape {
            Shape::Label(t) => t.font_id = 1,
            Shape::TextFrame { font_id, .. } => *font_id = 1,
            _ => {}
        }
    }
    let (text, texts) = saved(&lib, &mut Report::default());
    assert!(texts.iter().all(|t| t.2.is_none()));
    assert!(!text.contains("font_family"));
    assert!(!text.contains("snxsym/v7"));
}

#[test]
fn a_library_without_a_font_table_keeps_ten_points() {
    let (_, texts) = saved(&library(SheetSetup::default()), &mut Report::default());
    for (words, size, family) in texts {
        assert!((size - 10.0 * MM_PER_PT).abs() < 1e-9, "{words}: {size}");
        assert_eq!(family, None, "{words}");
    }
}

#[test]
fn a_library_text_reports_what_its_font_loses() {
    let mut report = Report::default();
    saved(&library(setup()), &mut report);
    let line = |kind: &str, lost: &[&str]| {
        let lost: Vec<String> = lost.iter().map(|s| s.to_string()).collect();
        (kind.to_string(), lost)
    };
    assert_eq!(
        lost(&report),
        [
            line("symbol text", &["bold"]),
            line("symbol text frame", &["italic", "underline", "rotation"]),
        ],
        "a hidden text reports nothing"
    );
}

/// #178: the library's visible texts turned or justified other than
/// left-bottom are counted on one line; hidden ones and plain ones are not.
#[test]
fn a_library_counts_its_turned_and_justified_texts_once() {
    let mut lib = library(setup());
    let placed = |words: &str, orientation: u8, justification: u8| {
        let t = Text {
            orientation,
            justification: Justification(justification),
            ..text(words, 1)
        };
        (-1, 0, Shape::Label(t))
    };
    let shapes = &mut lib.components[0].shapes;
    shapes.push(placed("turned", 1, 0));
    shapes.push(placed("centred", 0, 4));
    shapes.push(placed("both", 3, 8));
    if let (_, _, Shape::Label(hidden)) = &mut shapes[3] {
        hidden.orientation = 2;
    }
    let mut report = Report::default();
    saved(&lib, &mut report);
    let lines: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "symbol.text_placement_not_carried")
        .collect();
    assert_eq!(lines.len(), 1, "one line for the library");
    assert_eq!(
        lines[0].detail,
        serde_json::json!({"texts": 3, "turned": 2, "justified": 2, "items": 3})
    );
}

/// The sample library's texts are in its font 2, Calibri 8 pt, beside the
/// default Times New Roman.
#[test]
fn the_sample_librarys_texts_keep_calibri_at_eight_points() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/samples/simple.SchLib");
    let lib = SchLib::open(path).unwrap();
    let mut report = Report::default();
    let (_, texts) = saved(&lib, &mut report);
    let shown = texts.iter().find(|t| t.0 == "Test Text String").unwrap();
    assert!((shown.1 - 8.0 * MM_PER_PT).abs() < 1e-9, "{}", shown.1);
    assert_eq!(shown.2.as_deref(), Some("Calibri"));
    assert!(lost(&report).is_empty(), "a plain font loses nothing");
}
