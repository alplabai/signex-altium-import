//! #105: a part's visible parameters are drawn as shown parameter texts,
//! placed as the designator is; hidden ones stay fields only; what Signex
//! cannot hold is reported per parameter.

use altium_format::sch::{Component, Justification, Parameter, Pt, SchDoc, Text};
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::format::{SNXSCH_FORMAT_FIELD_TEXTS, snxsch_token};
use signex_types::schematic::{SchematicSheet, Symbol};

fn text(words: &str, hidden: bool) -> Text {
    Text {
        text: words.into(),
        location: Pt::new(130.0, 250.0),
        orientation: 1,
        justification: Justification(2),
        font_id: 1,
        hidden,
    }
}

fn parameter(name: &str, words: &str, hidden: bool, mirrored: bool) -> Parameter {
    Parameter {
        name: name.into(),
        text: text(words, hidden),
        mirrored,
    }
}

fn component(orientation: u8, mirrored: bool, parameters: Vec<Parameter>) -> Component {
    Component {
        lib_reference: "PART".into(),
        location: Pt::new(100.0, 200.0),
        orientation,
        mirrored,
        designator: Some(text("U1", false)),
        parameters,
        unique_id: "U1".into(),
        ..Default::default()
    }
}

fn run(components: Vec<Component>, parameters: Vec<Parameter>) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let doc = SchDoc {
        components,
        parameters,
        ..Default::default()
    };
    let sheet = convert(&doc, &SchOptions::default(), &mut report);
    (sheet, report)
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

/// The report lines about part parameters, leaving the value's own lines.
fn parameter_codes(report: &Report) -> Vec<&str> {
    let codes = codes(report).into_iter();
    codes.filter(|c| c.starts_with("sch.parameter")).collect()
}

fn part(parameters: Vec<Parameter>) -> (Symbol, Report) {
    let (sheet, report) = run(vec![component(0, false, parameters)], Vec::new());
    (sheet.symbols[0].clone(), report)
}

/// In all 8 placements a parameter text is placed exactly as a designator
/// with the same source text is: position, angle, size and justification.
#[test]
fn a_parameter_text_is_placed_as_the_designator_in_all_eight_placements() {
    for orientation in 0..4u8 {
        for mirrored in [false, true] {
            let tolerance = parameter("Tolerance", "1%", false, false);
            let (sheet, report) = run(
                vec![component(orientation, mirrored, vec![tolerance])],
                Vec::new(),
            );
            let what = format!("{orientation} {mirrored}");
            let s = &sheet.symbols[0];
            assert_eq!(s.field_texts.len(), 1, "{what}");
            let shown = &s.field_texts[0];
            assert_eq!(shown.name, "Tolerance");
            assert!(!shown.show_name, "no name-shown flag is read");
            assert_eq!(Some(&shown.text), s.ref_text.as_ref(), "{what}");
            assert_eq!(s.fields["Tolerance"], "1%");
            let lines = parameter_codes(&report);
            assert!(lines.is_empty(), "{what}: {lines:?}");
        }
    }
}

#[test]
fn a_hidden_parameter_stays_a_field_only() {
    let (s, report) = part(vec![parameter("Power", "0.1W", true, false)]);
    assert!(s.field_texts.is_empty());
    assert_eq!(s.fields["Power"], "0.1W");
    assert!(parameter_codes(&report).is_empty(), "{:?}", codes(&report));
}

/// A parameter that names a sheet parameter shows the value it resolves to:
/// the text shows the part's field, which holds the resolved value.
#[test]
fn a_parameter_that_names_another_shows_its_resolved_value() {
    let sheet_rating = Parameter {
        name: "Rating".into(),
        text: Text {
            text: "50V".into(),
            hidden: true,
            ..Default::default()
        },
        mirrored: false,
    };
    let (sheet, _) = run(
        vec![component(
            0,
            false,
            vec![parameter("Voltage", "=Rating", false, false)],
        )],
        vec![sheet_rating],
    );
    let s = &sheet.symbols[0];
    assert_eq!(s.field_texts.len(), 1);
    assert_eq!(s.field_texts[0].name, "Voltage");
    assert_eq!(s.fields["Voltage"], "50V");
}

#[test]
fn a_mirrored_parameter_is_drawn_and_reported_unmirrored() {
    let (s, report) = part(vec![parameter("Tolerance", "1%", false, true)]);
    assert_eq!(s.field_texts.len(), 1);
    assert_eq!(
        parameter_codes(&report),
        ["sch.parameter_mirror_not_carried"]
    );
    let item = (report.items().iter())
        .find(|i| i.code == "sch.parameter_mirror_not_carried")
        .unwrap();
    assert_eq!(item.detail["parameter"], "Tolerance");
    assert_eq!(item.detail["owner"], "U1");
}

/// A shown text raises the sheet to the parameter-text token; a sheet whose
/// parameters are all hidden writes no `field_texts` and stays below it.
#[test]
fn only_a_shown_text_raises_the_sheet_token() {
    let (shown, _) = run(
        vec![component(
            0,
            false,
            vec![parameter("Tolerance", "1%", false, false)],
        )],
        Vec::new(),
    );
    assert_eq!(snxsch_token(&shown), SNXSCH_FORMAT_FIELD_TEXTS);

    let (hidden, _) = run(
        vec![component(
            0,
            false,
            vec![parameter("Tolerance", "1%", true, false)],
        )],
        Vec::new(),
    );
    assert!(hidden.symbols.iter().all(|s| s.field_texts.is_empty()));
    assert_ne!(snxsch_token(&hidden), SNXSCH_FORMAT_FIELD_TEXTS);
}

/// The sample sheet's only visible part parameters are values, which the
/// value text takes: it gets no parameter text and stays below the token.
#[test]
fn the_sample_sheet_gets_no_parameter_text() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join("simple.SchDoc");
    let doc = SchDoc::open(path).unwrap();
    let mut report = Report::default();
    let sheet = convert(&doc, &SchOptions::default(), &mut report);
    assert!(sheet.symbols.iter().all(|s| s.field_texts.is_empty()));
    assert_ne!(snxsch_token(&sheet), SNXSCH_FORMAT_FIELD_TEXTS);
}
