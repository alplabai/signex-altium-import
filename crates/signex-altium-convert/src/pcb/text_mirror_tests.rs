//! #209: a free board string carries its source mirror only where it
//! differs from its layer's side, and a board that needs none keeps its
//! older token and bytes.

use altium_format::pcb::{Common, Layer, Text};
use altium_format::sch::Pt;
use signex_types::format::{SNXPCB_FORMAT_BOARD_TEXT_MIRROR, SnxPcb};
use signex_types::pcb::PcbBoard;

use super::own_mirror;
use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

fn text(mirrored: bool) -> Text {
    Text {
        mirrored,
        ..Default::default()
    }
}

/// All four side and flag cases: only a flag other than the side's is set.
#[test]
fn only_a_flag_other_than_the_side_is_carried() {
    let cases = [
        ("BottomSilkscreen", false, Some(false)),
        ("BottomSilkscreen", true, None),
        ("TopSilkscreen", true, Some(true)),
        ("TopSilkscreen", false, None),
    ];
    for (layer, flag, want) in cases {
        assert_eq!(own_mirror(&text(flag), layer), want, "{layer} {flag}");
    }
}

/// A layer of no side (mechanical, inner copper, a board-wide technical
/// layer) is not mirrored by Signex, as a top one.
#[test]
fn a_layer_of_no_side_reads_as_unmirrored() {
    for layer in ["Mechanical1", "Inner1Copper", "Dimensions"] {
        assert_eq!(own_mirror(&text(true), layer), Some(true), "{layer}");
        assert_eq!(own_mirror(&text(false), layer), None, "{layer}");
    }
}

/// The one-pad board with free strings `(layer, mirrored)`, converted.
fn board_of(strings: &[(Layer, bool)]) -> (PcbBoard, Report) {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives
        .texts
        .extend(strings.iter().map(|&(layer, mirrored)| Text {
            common: Common {
                layer,
                ..Default::default()
            },
            position: Pt::new(500.0, 500.0),
            height: 60.0,
            mirrored,
            text: "logo".into(),
            ..Default::default()
        }));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    (board, report)
}

fn save(board: &PcbBoard) -> String {
    SnxPcb::new(board.clone()).write_string().expect("writes")
}

fn token_of(text: &str) -> &str {
    let first = text.lines().next().unwrap_or_default();
    first.split('"').nth(1).unwrap_or_default()
}

/// `text` with each UUID, which the converter makes at random, numbered
/// in order of first sight.
fn numbered_uuids(text: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let candidate = rest.get(..36).filter(|s| uuid::Uuid::try_parse(s).is_ok());
        if let Some(id) = candidate {
            let n = seen.iter().position(|s| *s == id).unwrap_or_else(|| {
                seen.push(id);
                seen.len() - 1
            });
            out.push_str(&format!("<uuid{n}>"));
            rest = &rest[36..];
        } else {
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// The strings-by-their-side board as the importer saved it at b0867ea,
/// before #209 and on the vendored crates of signex trunk faa533940, its
/// UUIDs numbered. A vendor bump that moves its bytes shows here.
const BY_SIDE_GOLDEN: &str = include_str!("text_mirror_by_side.golden");

/// The token that board was saved on at b0867ea.
const BY_SIDE_TOKEN: &str = "snxpcb/1.4";

/// Strings that all follow their side set no mirror: the board is written
/// as it was before #209, byte for byte, on its older token.
#[test]
fn a_board_whose_strings_follow_their_side_keeps_its_bytes_and_token() {
    let (board, report) = board_of(&[(Layer::BOTTOM_OVERLAY, true), (Layer::TOP_OVERLAY, false)]);
    assert_eq!(board.texts.len(), 2);
    assert!(board.texts.iter().all(|t| t.mirrored.is_none()));
    let text = save(&board);
    assert_eq!(token_of(&text), BY_SIDE_TOKEN, "{text}");
    assert!(!text.contains("mirrored"), "{text}");
    assert_eq!(
        numbered_uuids(&text),
        BY_SIDE_GOLDEN,
        "the bytes of b0867ea"
    );
    assert!(!report.items().iter().any(|i| i.code.contains("mirror")));
}

/// One unmirrored string on a bottom layer saves `snxpcb/1.33` with its
/// own mirror, reads it back, and re-saves byte for byte.
#[test]
fn one_string_against_its_side_saves_the_mirror_token_and_round_trips() {
    let (board, report) = board_of(&[(Layer::BOTTOM_OVERLAY, false), (Layer::TOP_OVERLAY, false)]);
    let text = save(&board);
    assert_eq!(token_of(&text), SNXPCB_FORMAT_BOARD_TEXT_MIRROR, "{text}");
    assert_eq!(text.matches("mirrored = false").count(), 1, "{text}");
    let back = SnxPcb::parse(&text).expect("parses").board;
    let own: Vec<_> = back.texts.iter().map(|t| t.mirrored).collect();
    assert_eq!(own, [Some(false), None]);
    assert_eq!(back.texts, board.texts);
    assert_eq!(save(&back), text, "a re-save is byte-identical");
    assert!(!report.items().iter().any(|i| i.code.contains("mirror")));
}

/// The footprint text count of a one-pad part on `side` with own texts
/// `(mirrored, text)`, none a designator or comment.
fn footprint_mirrors_said(side: Layer, texts: &[(bool, &str)]) -> Vec<serde_json::Value> {
    let mut doc = one_pad_board(side, 0.0);
    doc.primitives
        .texts
        .extend(texts.iter().map(|&(mirrored, text)| Text {
            common: Common {
                layer: Layer::TOP_OVERLAY,
                component: Some(0),
                ..Default::default()
            },
            height: 60.0,
            mirrored,
            text: text.into(),
            ..Default::default()
        }));
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    (report.items().iter())
        .filter(|i| i.code == "pcb.footprint_text_mirror_differs")
        .map(|i| i.detail.clone())
        .collect()
}

/// A footprint's own text sets no mirror: one mirrored other than its
/// part's side is counted once per board; one by its side, or empty, is not.
#[test]
fn a_footprint_text_mirrored_against_its_part_is_counted() {
    let by_side = [(true, "B"), (false, "")];
    assert!(footprint_mirrors_said(Layer::BOTTOM, &by_side).is_empty());
    assert!(footprint_mirrors_said(Layer::TOP, &[(false, "T")]).is_empty());
    let against = [(false, "B"), (false, "C"), (true, "D")];
    let said = footprint_mirrors_said(Layer::BOTTOM, &against);
    assert_eq!(said, [serde_json::json!({ "texts": 2 })]);
    let said = footprint_mirrors_said(Layer::TOP, &[(true, "T")]);
    assert_eq!(said, [serde_json::json!({ "texts": 1 })]);
}
