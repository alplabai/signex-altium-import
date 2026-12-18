//! Parameter references (`=Name`, `="Name With Spaces"`) in components.

use altium_format::sch::{Component, Parameter, SchDoc, SchLib, Shape, Text};
use signex_altium_convert::Report;
use signex_altium_convert::library::symbol_file;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_library::param::ParamValue;
use signex_types::schematic::{Graphic, SchematicSheet};

fn text(text: &str) -> Text {
    Text {
        text: text.into(),
        ..Default::default()
    }
}

/// Only the comment shows on the sheet, as on a typical part.
fn parameters(list: &[(&str, &str)]) -> Vec<Parameter> {
    list.iter()
        .map(|(name, value)| Parameter {
            name: (*name).into(),
            text: Text {
                hidden: *name != "Comment",
                ..text(value)
            },
        })
        .collect()
}

fn component(list: &[(&str, &str)]) -> Component {
    Component {
        lib_reference: "PART".into(),
        designator: Some(text("U1")),
        parameters: parameters(list),
        ..Default::default()
    }
}

fn sheet(component: Component, opts: &SchOptions) -> (SchematicSheet, Report) {
    let doc = SchDoc {
        components: vec![component],
        parameters: parameters(&[("Board Name", "from the sheet")]),
        ..Default::default()
    };
    let mut report = Report::default();
    (convert(&doc, opts, &mut report), report)
}

#[test]
fn a_quoted_reference_resolves_without_case() {
    let c = component(&[
        ("Comment", "=\"part number\""),
        ("Part Number", "ABC-1"),
        ("Plain", "=Part Number"),
    ]);
    let (sheet, report) = sheet(c, &SchOptions::default());
    assert_eq!(sheet.symbols[0].value, "ABC-1");
    assert_eq!(sheet.symbols[0].fields["Plain"], "ABC-1");
    assert!(report.is_empty(), "{report}");
}

#[test]
fn the_component_comes_before_the_sheet_and_the_project() {
    let opts = SchOptions {
        project_parameters: vec![
            ("Board Name".into(), "from the project".into()),
            ("Project Only".into(), "project".into()),
        ],
        ..Default::default()
    };
    let refs = [("B", "=\"Board Name\""), ("P", "=\"Project Only\"")];
    let (out, _) = sheet(component(&refs), &opts);
    assert_eq!(out.symbols[0].fields["B"], "from the sheet");
    assert_eq!(out.symbols[0].fields["P"], "project");

    let own = [refs[0], ("Board Name", "its own")];
    let (out, _) = sheet(component(&own), &opts);
    assert_eq!(out.symbols[0].fields["B"], "its own");
}

#[test]
fn a_missing_reference_stays_and_is_reported() {
    let c = component(&[("Comment", "=\"No Such\"")]);
    let (sheet, report) = sheet(c, &SchOptions::default());
    assert_eq!(sheet.symbols[0].value, "=\"No Such\"");
    let item = &report.items()[0];
    assert_eq!(report.items().len(), 1);
    assert_eq!(item.code, "sch.reference_unresolved");
    assert!(item.message.contains("=\"No Such\""), "{}", item.message);
    assert_eq!(item.detail["owner"], "U1");
}

#[test]
fn text_drawn_in_a_symbol_resolves() {
    let mut c = component(&[("Part Number", "ABC-1")]);
    c.shapes = vec![(-1, 0, Shape::Label(text("=\"Part Number\"")))];
    let (sheet, _) = sheet(c, &SchOptions::default());
    let lib = sheet.lib_symbols.values().next().unwrap();
    assert!(
        matches!(&lib.graphics[0].graphic, Graphic::Text { text, .. } if text == "ABC-1"),
        "{:?}",
        lib.graphics[0].graphic
    );
}

#[test]
fn a_library_symbol_resolves_against_its_own_parameters() {
    let lib = SchLib {
        components: vec![component(&[
            ("Comment", "=\"Part Number\""),
            ("Part Number", "ABC-1"),
            ("Missing", "=\"No Such\""),
        ])],
        ..Default::default()
    };
    let mut report = Report::default();
    let file = symbol_file(&lib, "lib", &mut report);
    let s = &file.symbols[0];
    assert_eq!(s.comment, "ABC-1");
    assert_eq!(
        s.schematic_params["Missing"],
        ParamValue::Text("=\"No Such\"".into())
    );
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert_eq!(codes, ["symbol.reference_unresolved"]);
}
