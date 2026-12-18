//! What text of a part shows, and where flags point.

use altium_format::sch::{Component, Parameter, Port, PowerPort, Pt, SchDoc, Shape, Text};
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::schematic::{
    HAlign, SchematicDefaults, SchematicSheet, Symbol, SymbolPrimitive, VAlign,
    field_effective_style, lower_symbol,
};

fn parameter(name: &str, text: &str, hidden: bool, x: f64) -> Parameter {
    Parameter {
        name: name.into(),
        text: Text {
            text: text.into(),
            location: Pt::new(x, 0.0),
            hidden,
            ..Default::default()
        },
    }
}

fn run(doc: &SchDoc) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let sheet = convert(doc, &SchOptions::default(), &mut report);
    (sheet, report)
}

fn part(parameters: Vec<Parameter>) -> (Symbol, Report) {
    let (sheet, report) = run(&SchDoc {
        components: vec![Component {
            lib_reference: "PART".into(),
            designator: Some(Text {
                text: "U1".into(),
                ..Default::default()
            }),
            parameters,
            ..Default::default()
        }],
        ..Default::default()
    });
    (sheet.symbols[0].clone(), report)
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

#[track_caller]
fn shown(symbol: &Symbol, value: &str, x_mm: f64) {
    let text = symbol.val_text.as_ref().unwrap();
    assert_eq!(symbol.value, value);
    assert!(!text.hidden);
    assert!((text.position.x - x_mm).abs() < 1e-6, "{}", text.position.x);
}

#[test]
fn a_visible_comment_shows_the_hidden_value_it_names() {
    let (s, report) = part(vec![
        parameter("Value", "10k", true, 100.0),
        parameter("Comment", "=Value", false, 200.0),
    ]);
    shown(&s, "10k", 5.08);
    assert!(report.is_empty(), "{report}");
}

#[test]
fn a_visible_comment_replaces_another_hidden_value_and_says_so() {
    let (s, report) = part(vec![
        parameter("Value", "10k", true, 100.0),
        parameter("Comment", "PART-10", false, 200.0),
    ]);
    shown(&s, "PART-10", 5.08);
    assert_eq!(s.fields["SourceValue"], "10k");
    assert_eq!(codes(&report), ["sch.value_from_comment"]);
    let detail = &report.items()[0].detail;
    assert_eq!(detail["value"], "PART-10");
    assert_eq!(detail["hidden"], "10k");
}

#[test]
fn a_comment_that_resolves_to_nothing_does_not_replace_the_value() {
    let (s, report) = part(vec![
        parameter("Value", "10k", true, 100.0),
        parameter("Comment", "=\"No Such\"", false, 200.0),
    ]);
    assert_eq!(s.value, "10k");
    assert!(codes(&report).contains(&"sch.reference_unresolved"));
    assert!(codes(&report).contains(&"sch.parameter_not_drawn"));
}

#[test]
fn a_visible_value_wins_over_the_comment() {
    let (s, _) = part(vec![
        parameter("Comment", "PART-10", true, 200.0),
        parameter("Value", "10k", false, 100.0),
    ]);
    shown(&s, "10k", 2.54);
    assert_eq!(s.fields["Comment"], "PART-10");
}

#[test]
fn other_visible_parameters_are_kept_and_reported() {
    let (s, report) = part(vec![
        parameter("Value", "10k", false, 100.0),
        parameter("Tolerance", "1%", false, 300.0),
        parameter("Power", "0.1W", true, 400.0),
    ]);
    assert_eq!(s.fields["Tolerance"], "1%");
    assert_eq!(codes(&report), ["sch.parameter_not_drawn"]);
    assert_eq!(report.items()[0].detail["parameter"], "Tolerance");
}

/// A level designator, left and bottom, and level text in the body.
#[test]
fn level_text_is_level_in_all_eight_placements() {
    for orientation in 0..4u8 {
        for mirrored in [false, true] {
            let text = |text: &str| Text {
                text: text.into(),
                location: Pt::new(120.0, 240.0),
                ..Default::default()
            };
            let (sheet, _) = run(&SchDoc {
                components: vec![Component {
                    lib_reference: "PART".into(),
                    location: Pt::new(100.0, 200.0),
                    orientation,
                    mirrored,
                    designator: Some(text("U1")),
                    shapes: vec![(-1, 0, Shape::Label(text("body")))],
                    ..Default::default()
                }],
                ..Default::default()
            });
            let s = &sheet.symbols[0];
            let what = format!("{orientation} {mirrored}");
            let level = (0.0, HAlign::Left, VAlign::Bottom);
            let field = s.ref_text.as_ref().unwrap();
            assert_eq!(field_effective_style(field, s), level, "{what}");

            let lib = sheet.body_of(s).unwrap();
            let body = lower_symbol(lib, s, &SchematicDefaults::default());
            let Some(SymbolPrimitive::Text {
                position,
                rotation_deg,
                h_align,
                v_align,
                ..
            }) = body.first()
            else {
                panic!("{body:?}");
            };
            assert_eq!((*rotation_deg, *h_align, *v_align), level, "{what}");
            assert_eq!(position.um_key(), field.position.um_key(), "{what}");
        }
    }
}

#[test]
fn flags_run_the_way_their_source_bodies_do() {
    // A port wired at its left end, one wired at its right end, and an
    // off-sheet connector pointing up.
    let port = |x: f64| Port {
        name: "P".into(),
        location: Pt::new(x, 100.0),
        width: 500.0,
        ..Default::default()
    };
    let (sheet, _) = run(&SchDoc {
        wires: vec![
            vec![Pt::new(0.0, 100.0), Pt::new(1000.0, 100.0)],
            vec![Pt::new(3500.0, 100.0), Pt::new(4000.0, 100.0)],
        ],
        ports: vec![port(1000.0), port(3000.0)],
        power_ports: vec![PowerPort {
            text: "S".into(),
            orientation: 1,
            cross_sheet: true,
            ..Default::default()
        }],
        ..Default::default()
    });
    let flag = |text: &str, n: usize| {
        let mut named = sheet.labels.iter().filter(|l| l.text == text);
        let l = named.nth(n).unwrap();
        let um = l.position.um_key().0;
        (um, l.rotation, l.justify)
    };
    assert_eq!(flag("P", 0), (25_400, 0.0, HAlign::Left));
    assert_eq!(flag("P", 1), (88_900, 180.0, HAlign::Right));
    assert_eq!(flag("S", 0).1, 270.0);
}
