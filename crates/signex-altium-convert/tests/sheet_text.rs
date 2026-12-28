//! What text of a part shows, and where flags point.

use altium_format::sch::{Component, Parameter, Port, PowerPort, Pt, SchDoc, Shape, Text};
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert, part_values};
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
        mirrored: false,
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
            unique_id: "U1".into(),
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

/// Unit `id` of the two-unit part U1.
fn unit(id: i32, designator: &str, parameters: Vec<Parameter>) -> Component {
    Component {
        lib_reference: "GATE".into(),
        part_count: 2,
        current_part_id: id,
        designator: Some(Text {
            text: designator.into(),
            ..Default::default()
        }),
        parameters,
        // The part's source id; its units share it (#89).
        unique_id: designator.into(),
        ..Default::default()
    }
}

/// A hidden `Value` of 10k, and a `Comment` that shows or not.
fn texts(comment_hidden: bool) -> Vec<Parameter> {
    vec![
        parameter("Value", "10k", true, 100.0),
        parameter("Comment", "PART-10", comment_hidden, 200.0),
    ]
}

fn on_sheet(components: Vec<Component>) -> SchDoc {
    SchDoc {
        components,
        ..Default::default()
    }
}

#[test]
fn the_units_of_a_part_get_one_value() {
    // The comment shows on one unit only, whichever comes first.
    for shown in [1, 2] {
        let units = [1, 2].map(|id| unit(id, "U1", texts(id != shown)));
        let (sheet, _) = run(&on_sheet(units.to_vec()));
        for s in &sheet.symbols {
            assert_eq!(s.value, "PART-10", "unit {}, shown on {shown}", s.unit);
            assert_eq!(s.fields["SourceValue"], "10k");
        }
    }
}

#[test]
fn the_units_of_a_part_on_two_sheets_get_one_value() {
    let one = on_sheet(vec![unit(1, "U1", texts(true))]);
    let two = on_sheet(vec![unit(2, "U1", texts(false))]);
    let mut opts = SchOptions::default();
    opts.part_values = Some(part_values([&one, &two], &opts));
    for doc in [&one, &two] {
        let sheet = convert(doc, &opts, &mut Report::default());
        assert_eq!(sheet.symbols[0].value, "PART-10");
    }
}

#[test]
fn a_unit_with_its_own_value_keeps_it_in_a_field() {
    let value = |text: &str| vec![parameter("Value", text, false, 100.0)];
    let units = vec![unit(1, "U1", value("10k")), unit(2, "U1", value("22k"))];
    let (sheet, report) = run(&on_sheet(units));
    let values: Vec<&str> = sheet.symbols.iter().map(|s| s.value.as_str()).collect();
    assert_eq!(values, ["10k", "10k"]);
    assert_eq!(sheet.symbols[1].fields["SourceValue"], "22k");
    assert_eq!(codes(&report), ["sch.unit_value_replaced"]);
}

#[test]
fn a_unit_whose_own_comment_is_not_shown_is_reported() {
    let comment = |text: &str| parameter("Comment", text, false, 200.0);
    let hidden = |text: &str| parameter("Value", text, true, 100.0);
    // Without a Value, with the part's value hidden, and with another one.
    for (own, reports) in [
        (None, &["sch.unit_value_replaced"][..]),
        (Some("DUAL-A"), &["sch.unit_value_replaced"]),
        (
            Some("10k"),
            &["sch.value_from_comment", "sch.unit_value_replaced"],
        ),
    ] {
        let mut second = vec![comment("DUAL-B")];
        second.extend(own.map(hidden));
        let units = vec![
            unit(1, "U1", vec![comment("DUAL-A")]),
            unit(2, "U1", second),
        ];
        let (sheet, report) = run(&on_sheet(units));
        let values: Vec<&str> = sheet.symbols.iter().map(|s| s.value.as_str()).collect();
        assert_eq!(values, ["DUAL-A", "DUAL-A"]);
        assert_eq!(sheet.symbols[1].fields["Comment"], "DUAL-B");
        assert_eq!(codes(&report), reports, "{own:?}");
        let detail = &report.items().last().unwrap().detail;
        assert_eq!(detail["owner"], "U1");
        assert_eq!(detail["value"], "DUAL-A");
        assert_eq!(detail["comment"], "DUAL-B");
    }
}

#[test]
fn a_unit_whose_hidden_comment_was_its_value_is_reported() {
    let first = || unit(1, "U1", vec![parameter("Value", "10k", false, 100.0)]);
    let hidden = |text: &str| vec![parameter("Comment", text, true, 200.0)];
    let (sheet, report) = run(&on_sheet(vec![first(), unit(2, "U1", hidden("DUAL-B"))]));
    assert_eq!(sheet.symbols[1].value, "10k");
    assert_eq!(sheet.symbols[1].fields["Comment"], "DUAL-B");
    assert_eq!(codes(&report), ["sch.unit_value_replaced"]);
    let detail = &report.items()[0].detail;
    assert_eq!(detail["value"], "10k");
    assert_eq!(detail["comment"], "DUAL-B");

    // A unit that says nothing, or whose own Value is the part's, loses none.
    let mut same = hidden("DUAL-B");
    same.push(parameter("Value", "10k", true, 100.0));
    for parameters in [vec![], hidden("*"), same] {
        let (_, report) = run(&on_sheet(vec![first(), unit(2, "U1", parameters)]));
        assert!(report.is_empty(), "{report}");
    }
}

#[test]
fn parts_that_only_share_a_designator_keep_their_values() {
    // Two of the same unit, and two that are not numbered yet.
    for (ids, designator) in [([1, 1], "U1"), ([1, 2], "U?")] {
        let units = [(ids[0], true), (ids[1], false)];
        let units = units.map(|(id, hidden)| unit(id, designator, texts(hidden)));
        let (sheet, _) = run(&on_sheet(units.to_vec()));
        let values: Vec<&str> = sheet.symbols.iter().map(|s| s.value.as_str()).collect();
        assert_eq!(values, ["10k", "PART-10"], "{designator}");
    }
}

#[test]
fn a_source_value_field_of_the_part_is_not_the_hidden_value() {
    let mut parameters = texts(false);
    parameters.push(parameter("SourceValue", "mine", true, 0.0));
    let (s, _) = part(parameters);
    assert_eq!(s.value, "PART-10");
    assert_eq!(s.fields["SourceValue"], "mine");
    assert_eq!(s.fields["SourceValue_2"], "10k");
}

/// #105: a visible parameter other than the value is kept as a field and
/// drawn as a shown parameter text; a hidden one stays a field only.
#[test]
fn other_visible_parameters_are_kept_and_drawn() {
    let (s, report) = part(vec![
        parameter("Value", "10k", false, 100.0),
        parameter("Tolerance", "1%", false, 300.0),
        parameter("Power", "0.1W", true, 400.0),
    ]);
    assert_eq!(s.fields["Tolerance"], "1%");
    assert_eq!(s.fields["Power"], "0.1W");
    let names: Vec<&str> = s.field_texts.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Tolerance"]);
    assert!(codes(&report).is_empty(), "{:?}", codes(&report));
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
                    unique_id: "U1".into(),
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
