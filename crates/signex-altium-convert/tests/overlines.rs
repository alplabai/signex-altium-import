//! Overlined names (#30): `E\N\` is written `_~EN~_` wherever it names a
//! net, so both ends of every net keep one name.

use altium_format::sch::{
    Component, Pin, Port, PowerPort, Pt, SchDoc, SchLib, SheetEntry, SheetSymbol, Text,
};
use signex_altium_convert::Report;
use signex_altium_convert::library::symbol_file;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::schematic::SchematicSheet;

fn text(t: &str, x: f64) -> Text {
    Text {
        text: t.into(),
        location: Pt::new(x, 1000.0),
        ..Default::default()
    }
}

fn port(name: &str, x: f64) -> Port {
    Port {
        name: name.into(),
        location: Pt::new(x, 2000.0),
        width: 500.0,
        ..Default::default()
    }
}

fn sheet(doc: &SchDoc) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let out = convert(doc, &SchOptions::default(), &mut report);
    (out, report)
}

fn label_texts(out: &SchematicSheet) -> Vec<&str> {
    out.labels.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn a_label_and_a_port_of_one_overlined_name_are_one_name() {
    let (out, report) = sheet(&SchDoc {
        net_labels: vec![text("E\\N\\", 100.0), text("EN", 3000.0)],
        ports: vec![port("E\\N\\", 100.0)],
        ..Default::default()
    });
    let texts = label_texts(&out);
    assert_eq!(
        texts.iter().filter(|t| **t == "_~EN~_").count(),
        2,
        "{texts:?}"
    );
    assert!(texts.contains(&"EN"));
    let joined = report
        .items()
        .iter()
        .filter(|i| i.code == "sch.overline_names_joined");
    assert_eq!(joined.count(), 0);
}

#[test]
fn a_sheet_entry_keeps_matching_its_childs_port() {
    let parent = SchDoc {
        sheet_symbols: vec![SheetSymbol {
            location: Pt::new(1000.0, 3000.0),
            size: Pt::new(1000.0, 1000.0),
            file_name: "child.SchDoc".into(),
            unique_id: "S1".into(),
            entries: vec![SheetEntry {
                name: "C\\S\\".into(),
                distance: 1.0,
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let (out, _) = sheet(&parent);
    let pins: Vec<&str> = out.child_sheets[0]
        .pins
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(pins, ["_~CS~_"]);
    let (child, _) = sheet(&SchDoc {
        ports: vec![port("C\\S\\", 100.0)],
        ..Default::default()
    });
    assert_eq!(label_texts(&child), ["_~CS~_"]);
}

#[test]
fn power_ports_and_off_sheet_connectors_take_the_overbar() {
    let power = |cross_sheet: bool| PowerPort {
        text: "V\\D\\D\\".into(),
        cross_sheet,
        unique_id: if cross_sheet { "OFF1" } else { "PWR1" }.into(),
        ..Default::default()
    };
    let (out, _) = sheet(&SchDoc {
        power_ports: vec![power(false), power(true)],
        ..Default::default()
    });
    let values: Vec<&str> = out.symbols.iter().map(|s| s.value.as_str()).collect();
    assert_eq!(values, ["_~VDD~_"]);
    assert_eq!(label_texts(&out), ["_~VDD~_"]);
}

/// `N\` and `N\\` are two nets in the source and one name when written.
#[test]
fn two_names_written_as_one_are_reported() {
    let (out, report) = sheet(&SchDoc {
        net_labels: vec![text("N\\", 100.0), text("N\\\\", 3000.0)],
        ..Default::default()
    });
    assert_eq!(label_texts(&out), ["_~N~_", "_~N~_"]);
    let joined: Vec<_> = report
        .items()
        .iter()
        .filter(|i| i.code == "sch.overline_names_joined")
        .collect();
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].detail["written"], "_~N~_");
}

fn pin_part() -> Component {
    Component {
        lib_reference: "U".into(),
        part_count: 1,
        current_part_id: 1,
        unique_id: "U1".into(),
        designator: Some(Text {
            text: "U1".into(),
            ..Default::default()
        }),
        pins: vec![Pin {
            designator: "1\\".into(),
            name: "C\\S\\".into(),
            length: 200.0,
            owner_part_id: 1,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// A pin name takes the overbar, on a sheet and in a library; its number,
/// never.
#[test]
fn a_pin_name_takes_the_overbar_and_its_number_does_not() {
    let (out, _) = sheet(&SchDoc {
        components: vec![pin_part()],
        ..Default::default()
    });
    let lib = out.body_of(&out.symbols[0]).unwrap();
    let pin = &lib.pins[0].pin;
    assert_eq!((pin.name.as_str(), pin.number.as_str()), ("_~CS~_", "1\\"));

    let lib = SchLib {
        components: vec![pin_part()],
        ..Default::default()
    };
    let mut report = Report::default();
    let file = symbol_file(&lib, "lib", &mut report);
    let pin = &file.symbols[0].pins[0];
    assert_eq!((pin.name.as_str(), pin.number.as_str()), ("_~CS~_", "1\\"));
}

/// A name is converted trimmed: ` \E\` on a label and `\E\` on a port are
/// one name once Signex trims them, so one net.
#[test]
fn a_name_with_outer_spaces_is_the_same_name() {
    let (out, _) = sheet(&SchDoc {
        net_labels: vec![text(" \\E\\", 100.0)],
        ports: vec![port("\\E\\", 100.0)],
        ..Default::default()
    });
    let texts: Vec<&str> = out.labels.iter().map(|l| l.text.trim()).collect();
    assert_eq!(texts, ["_~E~_", "_~E~_"]);
}

/// A board net and a sheet label of one overlined name are written alike.
#[test]
fn board_nets_are_written_as_the_schematic_writes_them() {
    let doc = altium_format::pcb::PcbDoc {
        nets: vec!["E\\N\\".into()],
        ..Default::default()
    };
    let mut report = Report::default();
    let board = signex_altium_convert::pcb::convert(&doc, &mut report).expect("converts");
    let (out, _) = sheet(&SchDoc {
        net_labels: vec![text("E\\N\\", 100.0)],
        ..Default::default()
    });
    assert_eq!(board.nets[0].name, out.labels[0].text);
    assert_eq!(board.nets[0].name, "_~EN~_");
}

/// Board nets `N\` and `N\\` are one name when written: reported once.
#[test]
fn two_board_nets_written_as_one_are_reported() {
    let doc = altium_format::pcb::PcbDoc {
        nets: vec!["N\\".into(), "N\\\\".into(), "M".into()],
        ..Default::default()
    };
    let mut report = Report::default();
    signex_altium_convert::pcb::convert(&doc, &mut report).expect("converts");
    let items = report.items().iter();
    let joined: Vec<_> = items
        .filter(|i| i.code == "pcb.overline_names_joined")
        .collect();
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].detail["written"], "_~N~_");
}
