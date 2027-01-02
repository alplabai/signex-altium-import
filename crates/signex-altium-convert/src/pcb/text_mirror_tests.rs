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

/// A layer of no side is not mirrored by Signex, as a top one.
#[test]
fn a_layer_of_no_side_reads_as_unmirrored() {
    assert_eq!(own_mirror(&text(true), "Mechanical1"), Some(true));
    assert_eq!(own_mirror(&text(false), "Mechanical1"), None);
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

/// Strings that all follow their side set no mirror: the board is written
/// as it was before #209, byte for byte, on its older token.
#[test]
fn a_board_whose_strings_follow_their_side_keeps_its_bytes_and_token() {
    let (board, report) = board_of(&[(Layer::BOTTOM_OVERLAY, true), (Layer::TOP_OVERLAY, false)]);
    assert_eq!(board.texts.len(), 2);
    assert!(board.texts.iter().all(|t| t.mirrored.is_none()));
    let text = save(&board);
    let mut unset = board.clone();
    unset.texts.iter_mut().for_each(|t| t.mirrored = None);
    assert_eq!(save(&unset), text, "the same bytes as with no mirror set");
    assert_ne!(token_of(&text), SNXPCB_FORMAT_BOARD_TEXT_MIRROR, "{text}");
    assert!(!text.contains("mirrored"), "{text}");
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
