//! #147: a parameter set's own flag colour is carried onto its Net
//! Parameters directive, through the native writer and parser; a flag in
//! the source's default red keeps the theme's colour and the sheet's older
//! format token. #149: so is the way the flag points; up keeps the older
//! token.

use altium_format::sch::{Parameter, Pt, SchDoc, Text};
use altium_format::sch_directives::ParameterSet;
use signex_altium_convert::Report;
use signex_altium_convert::sch::{SchOptions, convert};
use signex_types::format::{SNXSCH_FORMAT_DIRECTIVE_LOOK, SNXSCH_FORMAT_REFINEMENT, SnxSchematic};
use signex_types::schematic::{FlagDirection, SchDirective};
use signex_types::theme::Color;

/// The source's default flag colour, pure red (BGR 255).
const DEFAULT_RED: u32 = 255;

/// The source's orientation of a flag pointing up, Signex's default.
const UP: u8 = 1;

/// One class set in `bgr`, turned `orientation`, on a wire.
fn doc(bgr: u32, orientation: u8) -> SchDoc {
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
            orientation,
            children: vec![class],
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// The sheet's text and its directives read back, with the report.
fn run(bgr: u32, orientation: u8) -> (String, Vec<SchDirective>, Report) {
    let mut report = Report::default();
    let sheet = convert(&doc(bgr, orientation), &SchOptions::default(), &mut report);
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    let read = SnxSchematic::parse(&text).unwrap().sheet;
    (text, read.directives, report)
}

/// The format token on the sheet text's first line.
fn token(text: &str) -> &str {
    let first = text.lines().next().unwrap_or_default();
    first
        .strip_prefix("format = \"")
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(first)
}

fn colour_lines(report: &Report) -> usize {
    (report.items().iter())
        .filter(|i| i.code == "sch.directive_look_not_carried")
        .filter(|i| i.detail["look"] == "colour")
        .count()
}

fn look_lines(report: &Report) -> usize {
    (report.items().iter())
        .filter(|i| i.code == "sch.directive_look_not_carried")
        .count()
}

#[test]
fn a_flags_own_colour_survives_the_file_and_is_not_reported() {
    let (text, directives, report) = run(0x00_00_80_FF, UP);
    assert_eq!(token(&text), SNXSCH_FORMAT_DIRECTIVE_LOOK, "{text}");
    let [directive] = directives.as_slice() else {
        panic!("{directives:?}")
    };
    assert_eq!(directive.color(), Some(Color::new(0xFF, 0x80, 0, 255)));
    assert_eq!(colour_lines(&report), 0, "{report}");
}

#[test]
fn a_flag_in_the_default_red_keeps_the_theme_colour_and_the_older_token() {
    let (text, directives, report) = run(DEFAULT_RED, UP);
    // A Net Parameters directive always needs the refinement token
    // (SchDirective::needs_format_1_3); no net parameter rows, no flag look.
    assert_eq!(token(&text), SNXSCH_FORMAT_REFINEMENT, "{text}");
    assert_eq!(directives.len(), 1, "{directives:?}");
    assert_eq!(directives[0].color(), None);
    assert!(directives[0].flag_direction().is_up());
    assert_eq!(colour_lines(&report), 0, "{report}");
}

/// #149: each of the four ways a flag points survives the file; only up
/// keeps the older token; none is said lost.
#[test]
fn a_flags_direction_survives_the_file_and_is_not_reported() {
    let cases = [
        (0, FlagDirection::Right),
        (UP, FlagDirection::Up),
        (2, FlagDirection::Left),
        (3, FlagDirection::Down),
    ];
    for (orientation, want) in cases {
        let (text, directives, report) = run(DEFAULT_RED, orientation);
        let [directive] = directives.as_slice() else {
            panic!("{directives:?}")
        };
        assert_eq!(directive.flag_direction(), want, "{orientation}");
        let format = if want.is_up() {
            SNXSCH_FORMAT_REFINEMENT
        } else {
            SNXSCH_FORMAT_DIRECTIVE_LOOK
        };
        assert_eq!(token(&text), format, "{orientation}: {text}");
        assert_eq!(look_lines(&report), 0, "{orientation}: {report}");
    }
}
