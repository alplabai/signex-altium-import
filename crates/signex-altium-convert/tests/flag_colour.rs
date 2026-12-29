//! #147: a parameter set's own flag colour is carried onto its Net
//! Parameters directive, through the native writer and parser; a flag in
//! the source's default red keeps the theme's colour and the sheet's older
//! format token.

use altium_format::sch::{Parameter, Pt, SchDoc, Text};
use altium_format::sch_directives::ParameterSet;
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::format::SnxSchematic;
use signex_types::schematic::SchDirective;
use signex_types::theme::Color;

/// The source's default flag colour, pure red (BGR 255).
const DEFAULT_RED: u32 = 255;

/// One class set in `bgr` on a wire.
fn doc(bgr: u32) -> SchDoc {
    let class = Parameter {
        name: "ClassName".into(),
        text: Text {
            text: "SDIO".into(),
            hidden: true,
            ..Default::default()
        },
        mirrored: false,
    };
    SchDoc {
        wires: vec![vec![Pt::new(0.0, 500.0), Pt::new(1000.0, 500.0)]],
        parameter_sets: vec![ParameterSet {
            location: Pt::new(500.0, 500.0),
            name: "SDIO".into(),
            color: bgr,
            children: vec![class],
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// The sheet's text and its directives read back, with the report.
fn run(bgr: u32) -> (String, Vec<SchDirective>, Report) {
    let mut report = Report::default();
    let sheet = convert(&doc(bgr), &SchOptions::default(), &mut report);
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    let read = SnxSchematic::parse(&text).unwrap().sheet;
    (text, read.directives, report)
}

fn colour_lines(report: &Report) -> usize {
    (report.items().iter())
        .filter(|i| i.code == "sch.directive_look_not_carried")
        .filter(|i| i.detail["look"] == "colour")
        .count()
}

#[test]
fn a_flags_own_colour_survives_the_file_and_is_not_reported() {
    let (text, directives, report) = run(0x00_00_80_FF);
    assert!(text.starts_with("format = \"snxsch/1.15\""), "{text}");
    let [directive] = directives.as_slice() else {
        panic!("{directives:?}")
    };
    assert_eq!(directive.color(), Some(Color::new(0xFF, 0x80, 0, 255)));
    assert_eq!(colour_lines(&report), 0, "{report}");
}

#[test]
fn a_flag_in_the_default_red_keeps_the_theme_colour_and_the_older_token() {
    let (text, directives, report) = run(DEFAULT_RED);
    assert!(!text.starts_with("format = \"snxsch/1.15\""), "{text}");
    assert_eq!(directives.len(), 1, "{directives:?}");
    assert_eq!(directives[0].color(), None);
    assert_eq!(colour_lines(&report), 0, "{report}");
}
