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
            mirrored: false,
        })
        .collect()
}

fn component(list: &[(&str, &str)]) -> Component {
    Component {
        lib_reference: "PART".into(),
        designator: Some(text("U1")),
        parameters: parameters(list),
        // A source id, as every placed part has (#89).
        unique_id: "U1".into(),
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

fn codes(report: &Report) -> Vec<&'static str> {
    report.items().iter().map(|i| i.code).collect()
}

/// The library symbol of a component `RX` with these parameters.
fn library_symbol(list: &[(&str, &str)]) -> (signex_library::Symbol, Report) {
    let lib = SchLib {
        components: vec![Component {
            lib_reference: "RX".into(),
            ..component(list)
        }],
        ..Default::default()
    };
    let mut report = Report::default();
    let mut file = symbol_file(&lib, "lib", &mut report);
    (file.symbols.remove(0), report)
}

/// #56: a Comment of `=Value` with no Value is the source's "no value yet":
/// the symbol keeps the comment an empty Comment gives, and it is info.
#[test]
fn a_library_comment_of_value_with_no_value_keeps_the_default() {
    let (empty, _) = library_symbol(&[("Comment", "")]);
    for comment in ["=Value", "=value", "= Value ", "=\"Value\""] {
        let (s, report) = library_symbol(&[("Comment", comment)]);
        assert_eq!(s.comment, empty.comment, "{comment}");
        assert!(s.comment_pos.is_some(), "{comment}");
        assert_eq!(codes(&report), ["symbol.comment_value_unset"], "{comment}");
        assert_eq!(report.items()[0].detail["owner"], "RX");
    }
    // Through a chain that ends on the missing Value. The Alias field
    // itself is still an unresolved reference, kept as it is.
    let (s, report) = library_symbol(&[("Comment", "=Alias"), ("Alias", "=Value")]);
    assert_eq!(s.comment, empty.comment);
    assert_eq!(
        codes(&report),
        ["symbol.comment_value_unset", "symbol.reference_unresolved"]
    );
    let alias = ParamValue::Text("=Value".into());
    assert_eq!(s.schematic_params["Alias"], alias);
    let message = &report.items()[0].message;
    assert!(message.contains("the symbol has no Value"), "{message}");
}

/// A Value that exists answers, even an empty one; another missing name is
/// still unresolved and kept.
#[test]
fn a_library_comment_that_resolves_or_names_another_parameter_is_unchanged() {
    let (s, report) = library_symbol(&[("Comment", "=Value"), ("Value", "4k7")]);
    assert_eq!(s.comment, "4k7");
    assert!(report.is_empty(), "{report}");

    let (s, report) = library_symbol(&[("Comment", "=Value"), ("Value", "")]);
    assert_eq!(s.comment, "");
    assert!(report.is_empty(), "{report}");

    let (s, report) = library_symbol(&[("Comment", "=Valu")]);
    assert_eq!(s.comment, "=Valu");
    assert_eq!(codes(&report), ["symbol.reference_unresolved"]);
}

fn comment(text: &str, hidden: bool) -> Parameter {
    Parameter {
        name: "Comment".into(),
        text: Text {
            hidden,
            ..self::text(text)
        },
        mirrored: false,
    }
}

fn placed(designator: &str, parameters: Vec<Parameter>) -> Component {
    Component {
        designator: Some(text(designator)),
        parameters,
        unique_id: designator.into(),
        ..component(&[])
    }
}

/// On a sheet the Comment counts as blank: no value, no `Comment` field.
#[test]
fn a_placed_comment_of_value_with_no_value_leaves_the_value_empty() {
    for hidden in [true, false] {
        let c = placed("U7", vec![comment("=Value", hidden)]);
        let (out, report) = sheet(c, &SchOptions::default());
        let s = &out.symbols[0];
        assert_eq!(s.value, "", "hidden {hidden}");
        assert!(!s.fields.contains_key("Comment"), "{:?}", s.fields);
        let codes = codes(&report);
        assert_eq!(codes, ["sch.comment_value_unset"], "hidden {hidden}");
        assert_eq!(report.items()[0].detail["owner"], "U7");
    }
}

/// #100: a component's `=Value` is answered by its own `Value` only, as
/// the format's compiled value: a sheet or project `Value` does not
/// answer it (before #100 the sheet's did).
#[test]
fn a_sheet_or_project_value_does_not_answer_a_placed_comment_of_value() {
    let doc = SchDoc {
        components: vec![placed("U7", vec![comment("=Value", false)])],
        parameters: parameters(&[("Value", "from sheet")]),
        ..Default::default()
    };
    let opts = SchOptions {
        project_parameters: vec![("Value".into(), "from the project".into())],
        ..Default::default()
    };
    // The sheet's Value; then the project's alone, on a sheet with none.
    let project_only = SchDoc {
        parameters: Vec::new(),
        ..doc.clone()
    };
    for (doc, opts) in [(&doc, SchOptions::default()), (&project_only, opts)] {
        let mut report = Report::default();
        let out = convert(doc, &opts, &mut report);
        assert_eq!(out.symbols[0].value, "");
        assert_eq!(codes(&report), ["sch.comment_value_unset"]);
    }
    // Text that is no component's still reads the sheet's Value.
    let mut label = doc.clone();
    label.components.clear();
    label.shapes = vec![Shape::Label(text("=Value"))];
    let mut report = Report::default();
    let out = convert(&label, &SchOptions::default(), &mut report);
    let shown: Vec<&str> = (out.text_notes.iter()).map(|t| t.text.as_str()).collect();
    assert!(shown.contains(&"from sheet"), "{shown:?}");
}

/// #100: only the part's value is its own; a field `=Value` on a part with
/// no Value still shows the sheet's Value, without a warning.
#[test]
fn a_field_of_value_still_reads_the_sheet_value() {
    let field = Parameter {
        name: "Shown".into(),
        text: text("=Value"),
        mirrored: false,
    };
    let doc = SchDoc {
        components: vec![placed("U7", vec![field])],
        parameters: parameters(&[("Value", "from sheet")]),
        ..Default::default()
    };
    let mut report = Report::default();
    let out = convert(&doc, &SchOptions::default(), &mut report);
    assert_eq!(out.symbols[0].fields["Shown"], "from sheet");
    assert!(
        !codes(&report).contains(&"sch.reference_unresolved"),
        "{report}"
    );
}

/// #100: several parts with no value yet are one line for the sheet,
/// naming them (up to eight, then "and N more").
#[test]
fn parts_with_no_value_yet_are_one_line_per_sheet() {
    let doc = |n: usize| SchDoc {
        components: (1..=n)
            .map(|i| placed(&format!("U{i}"), vec![comment("=Value", false)]))
            .collect(),
        ..Default::default()
    };
    let mut report = Report::default();
    let out = convert(&doc(3), &SchOptions::default(), &mut report);
    assert!(out.symbols.iter().all(|s| s.value.is_empty()));
    assert_eq!(codes(&report), ["sch.comment_value_unset"]);
    let item = &report.items()[0];
    assert_eq!(
        item.message,
        "3 parts have no value yet (Comment is =Value and no Value parameter; their values are left empty): U1, U2, U3"
    );
    assert_eq!(item.detail["owners"], serde_json::json!(["U1", "U2", "U3"]));
    assert_eq!(item.detail["items"], 3);
    let mut report = Report::default();
    convert(&doc(10), &SchOptions::default(), &mut report);
    assert_eq!(report.items().len(), 1);
    assert!(
        report.items()[0].message.ends_with("U7, U8 and 2 more"),
        "{}",
        report.items()[0].message
    );
    // Two single-unit parts not yet numbered are two parts, as are two
    // that share a designator by mistake.
    let mut unnumbered = doc(2);
    for c in &mut unnumbered.components {
        c.designator = Some(text("U?"));
    }
    let mut report = Report::default();
    convert(&unnumbered, &SchOptions::default(), &mut report);
    let message = &report.items()[0].message;
    assert!(
        message.starts_with("2 parts have no value yet"),
        "{message}"
    );
    assert!(message.ends_with(": U?, U?"), "{message}");
    let mut shared = doc(2);
    for c in &mut shared.components {
        c.designator = Some(text("U5"));
    }
    let mut report = Report::default();
    convert(&shared, &SchOptions::default(), &mut report);
    let message = &report.items()[0].message;
    assert!(
        message.starts_with("2 parts have no value yet"),
        "{message}"
    );
    // The two units of one part are one part, named once.
    let unit = |id: i32| Component {
        part_count: 2,
        current_part_id: id,
        ..placed("U9", vec![comment("=Value", false)])
    };
    let two_units = SchDoc {
        components: vec![unit(1), unit(2)],
        ..Default::default()
    };
    let mut report = Report::default();
    convert(&two_units, &SchOptions::default(), &mut report);
    assert_eq!(codes(&report), ["sch.comment_value_unset"]);
    let item = &report.items()[0];
    assert!(
        item.message.starts_with("1 part has no value yet"),
        "{}",
        item.message
    );
    assert!(item.message.ends_with(": U9"), "{}", item.message);
    assert_eq!(item.detail["owners"], serde_json::json!(["U9"]));
}

/// #100: a library's symbols with no value yet are one line, naming them.
#[test]
fn symbols_with_no_value_yet_are_one_line_per_library() {
    let symbol = |name: &str| Component {
        lib_reference: name.into(),
        ..component(&[("Comment", "=Value")])
    };
    let lib = SchLib {
        components: vec![
            symbol("RX"),
            symbol("RY"),
            component(&[("Comment", "=Valu")]),
        ],
        ..Default::default()
    };
    let mut report = Report::default();
    symbol_file(&lib, "lib", &mut report);
    assert_eq!(
        codes(&report),
        ["symbol.comment_value_unset", "symbol.reference_unresolved"]
    );
    let item = &report.items()[0];
    assert!(
        item.message.starts_with("2 symbols have no value yet"),
        "{}",
        item.message
    );
    assert!(item.message.ends_with(": RX, RY"), "{}", item.message);
    assert_eq!(item.detail["owners"], serde_json::json!(["RX", "RY"]));

    // The library-contract path too: one line, each symbol's scope and id
    // kept in the detail.
    let ids = [uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2)];
    let lib = SchLib {
        components: vec![symbol("RX"), symbol("RY")],
        ..Default::default()
    };
    let mut report = Report::default();
    signex_altium_convert::library::symbols_scoped(&lib, "lib", &ids, &mut report);
    assert_eq!(codes(&report), ["symbol.comment_value_unset"]);
    let item = &report.items()[0];
    assert!(item.message.ends_with(": RX, RY"), "{}", item.message);
    assert_eq!(
        item.detail["sources"],
        serde_json::json!(["lib:RX", "lib:RY"])
    );
    assert_eq!(item.detail["ids"].as_array().map(Vec::len), Some(2));
    // The line is the library's, not its first symbol's.
    assert_eq!(item.source, "lib");
    assert_eq!(item.id, None);
}

/// #100: `=Description` reads the component's own description after its
/// parameters, before the sheet's; on a library symbol too.
#[test]
fn description_is_the_component_s_own_after_its_parameters() {
    let with_description = |list: &[(&str, &str)]| Component {
        description: "IC BUS BUFFER".into(),
        ..component(list)
    };
    let doc = SchDoc {
        components: vec![with_description(&[("Comment", "=Description")])],
        parameters: parameters(&[("Description", "from the sheet")]),
        ..Default::default()
    };
    let mut report = Report::default();
    let out = convert(&doc, &SchOptions::default(), &mut report);
    assert_eq!(out.symbols[0].value, "IC BUS BUFFER");
    assert!(report.is_empty(), "{report}");
    // Its own parameter of that name comes first.
    let own = with_description(&[("Comment", "=Description"), ("Description", "own")]);
    let (out, _) = sheet(own, &SchOptions::default());
    assert_eq!(out.symbols[0].value, "own");
    let lib = SchLib {
        components: vec![with_description(&[("Comment", "=Description")])],
        ..Default::default()
    };
    let mut report = Report::default();
    let file = symbol_file(&lib, "lib", &mut report);
    assert_eq!(file.symbols[0].comment, "IC BUS BUFFER");
    assert!(report.is_empty(), "{report}");
}

/// #100: a `=Name` other than Value that nothing answers keeps its
/// warning, one per reference.
#[test]
fn another_unresolved_name_keeps_its_warning() {
    let doc = SchDoc {
        components: vec![
            placed("U1", vec![comment("=PartNo", false)]),
            placed("U2", vec![comment("=PartNo", false)]),
        ],
        ..Default::default()
    };
    let mut report = Report::default();
    convert(&doc, &SchOptions::default(), &mut report);
    assert_eq!(
        codes(&report),
        ["sch.reference_unresolved", "sch.reference_unresolved"]
    );
}

/// A unit whose Comment is the marker is a unit with a blank Comment: the
/// other unit's Value is the part's, and replaces nothing.
#[test]
fn a_unit_with_a_comment_of_value_takes_the_other_units_value() {
    let unit = |id: i32, parameters: Vec<Parameter>| Component {
        part_count: 2,
        current_part_id: id,
        ..placed("U9", parameters)
    };
    let value = Parameter {
        name: "Value".into(),
        text: text("100n"),
        mirrored: false,
    };
    let doc = SchDoc {
        components: vec![
            unit(1, vec![comment("=Value", false)]),
            unit(2, vec![value]),
        ],
        ..Default::default()
    };
    let mut report = Report::default();
    let out = convert(&doc, &SchOptions::default(), &mut report);
    let values: Vec<&str> = out.symbols.iter().map(|s| s.value.as_str()).collect();
    assert_eq!(values, ["100n", "100n"]);
    let codes = codes(&report);
    assert!(!codes.contains(&"sch.unit_value_replaced"), "{codes:?}");
    assert!(!codes.contains(&"sch.reference_unresolved"), "{codes:?}");
    assert!(codes.contains(&"sch.comment_value_unset"), "{codes:?}");
}
