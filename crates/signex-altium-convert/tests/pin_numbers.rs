//! Grouped pin numbers (#30): `1,10` is one stacked pin per pad.

use altium_format::sch::{Component, Pin, Pt, SchDoc, SchLib, Text};
use signex_altium_convert::Report;
use signex_altium_convert::library::symbol_file;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::schematic::{LibPin, SchematicSheet, SymbolTransform};

fn pin(designator: &str, unit: i32, mode: i32) -> Pin {
    Pin {
        designator: designator.into(),
        name: "GND".into(),
        location: Pt::new(1000.0, 1000.0),
        length: 200.0,
        owner_part_id: unit,
        display_mode: mode,
        show_name: true,
        show_designator: true,
        ..Default::default()
    }
}

fn part(pins: Vec<Pin>) -> Component {
    Component {
        lib_reference: "J".into(),
        part_count: 2,
        current_part_id: 1,
        location: Pt::new(1000.0, 1000.0),
        designator: Some(Text {
            text: "U3".into(),
            ..Default::default()
        }),
        pins,
        ..Default::default()
    }
}

fn sheet(doc: &SchDoc) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let out = convert(doc, &SchOptions::default(), &mut report);
    (out, report)
}

/// The lib pins of the sheet's first symbol.
fn lib_pins(out: &SchematicSheet) -> Vec<LibPin> {
    out.body_of(&out.symbols[0]).unwrap().pins.clone()
}

fn numbers(pins: &[LibPin]) -> Vec<&str> {
    pins.iter().map(|p| p.pin.number.as_str()).collect()
}

fn items<'a>(report: &'a Report, code: &str) -> Vec<&'a signex_altium_convert::report::Item> {
    report.items().iter().filter(|i| i.code == code).collect()
}

fn one_pin_sheet(designator: &str) -> (SchematicSheet, Report) {
    sheet(&SchDoc {
        components: vec![part(vec![pin(designator, 1, 0)])],
        ..Default::default()
    })
}

#[test]
fn a_grouped_pin_is_one_stacked_pin_per_pad() {
    let (out, report) = one_pin_sheet("1,10");
    let pins = lib_pins(&out);
    assert_eq!(numbers(&pins), ["1", "10"]);
    let (first, other) = (&pins[0], &pins[1]);
    assert!(first.pin.visible && first.pin.number_visible && first.pin.name_visible);
    assert!(!other.pin.visible);
    assert_eq!(first.pin.position, other.pin.position);
    assert_eq!(
        (first.pin.name.as_str(), first.unit),
        (other.pin.name.as_str(), other.unit)
    );
    assert_eq!(first.pin.direction, other.pin.direction);
    assert_eq!(first.pin.rotation, other.pin.rotation);
    let split = items(&report, "sch.pin_numbers_split");
    assert_eq!(split.len(), 1);
    assert_eq!(split[0].detail["pads"], serde_json::json!(["1", "10"]));
    assert_eq!(split[0].detail["designator"], "U3");
    assert_eq!(split[0].detail["pin"], "1,10");
}

#[test]
fn designators_split_as_written() {
    for (d, want) in [
        ("A6, B6", &["A6", "B6"][..]),
        ("1,7,33,SCREW", &["1", "7", "33", "SCREW"]),
        ("5,", &["5"]),
        (",5", &["5"]),
        ("2,2,3", &["2", "3"]),
    ] {
        let (out, report) = one_pin_sheet(d);
        assert_eq!(numbers(&lib_pins(&out)), want, "{d}");
        let split = items(&report, "sch.pin_numbers_split");
        assert_eq!(split.len(), 1, "{d}");
        if want.len() == 1 {
            assert!(
                split[0].message.contains("written as pin 5"),
                "{}",
                split[0].message
            );
        }
    }
    let (out, report) = one_pin_sheet("A4B9");
    assert_eq!(numbers(&lib_pins(&out)), ["A4B9"]);
    assert!(items(&report, "sch.pin_numbers_split").is_empty());
}

/// Every stacked pin ends where the source pin does, so a wire that ends
/// there is on the net of pads 1 and 10.
#[test]
fn a_wire_on_a_grouped_pin_reaches_every_pad() {
    let mut doc = SchDoc {
        components: vec![part(vec![pin("1,10", 1, 0)])],
        ..Default::default()
    };
    let end = doc.components[0].pins[0].hot_end();
    doc.wires = vec![vec![end, Pt::new(end.x + 500.0, end.y)]];
    let (out, _) = sheet(&doc);
    let s = &out.symbols[0];
    let t = SymbolTransform::from_symbol(s);
    let wire_start = out.wires[0].start.um_key();
    for p in lib_pins(&out) {
        assert_eq!(
            t.apply(p.pin.position).um_key(),
            wire_start,
            "{}",
            p.pin.number
        );
    }
}

#[test]
fn a_split_number_another_pin_has_is_reported() {
    let (out, report) = sheet(&SchDoc {
        components: vec![part(vec![pin("1,10", 1, 0), pin("10", 1, 0)])],
        ..Default::default()
    });
    assert_eq!(numbers(&lib_pins(&out)), ["1", "10", "10"]);
    let dup = items(&report, "sch.pin_number_duplicate");
    assert_eq!(dup.len(), 1);
    assert_eq!(dup[0].detail["number"], "10");
}

/// A pin of another unit splits the same way and keeps its unit.
#[test]
fn a_grouped_pin_of_another_unit_keeps_its_unit() {
    let (out, _) = sheet(&SchDoc {
        components: vec![part(vec![pin("3,4", 2, 0)])],
        ..Default::default()
    });
    let pins = lib_pins(&out);
    assert_eq!(numbers(&pins), ["3", "4"]);
    assert!(pins.iter().all(|p| p.unit == 2));
}

#[test]
fn a_library_symbol_splits_a_grouped_pin() {
    let lib = SchLib {
        components: vec![part(vec![pin("2,74", 1, 0)])],
        ..Default::default()
    };
    let mut report = Report::default();
    let file = symbol_file(&lib, "lib", &mut report);
    let pins = &file.symbols[0].pins;
    let got: Vec<(&str, bool)> = pins.iter().map(|p| (p.number.as_str(), p.hidden)).collect();
    assert_eq!(got, [("2", false), ("74", true)]);
    assert_eq!(pins[0].position, pins[1].position);
    let split = items(&report, "symbol.pin_numbers_split");
    assert_eq!(split.len(), 1);
    assert_eq!(split[0].detail["pads"], serde_json::json!(["2", "74"]));
}
