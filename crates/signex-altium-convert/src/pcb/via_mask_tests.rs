//! #169: a board via's solder mask tenting and expansions, side by side.
//! The cases are the spec's ("Via tenting in the binary layout format").

use std::collections::HashMap;

use altium_format::Params;
use altium_format::pcb::{self as apcb, Layer, PcbDoc, ViaMask, parse_primitives};
use altium_format::pcb_rules::Rule;
use altium_format::sch::Pt;
use signex_types::pcb::{PcbBoard, Via};
use signex_types::pcb_route_attrs::{MaskExpansion, ViaMaskSide};

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;
use crate::units::mm;

const TOP_BIT: u8 = 0x20;
const BOTTOM_BIT: u8 = 0x40;

/// A through via of 20 mil with a 10 mil hole whose first flag byte is
/// `flags`, with mask settings `mask`.
fn via(flags: u8, mask: ViaMask) -> apcb::Via {
    let mut v = apcb::Via {
        position: Pt::new(1200.0, 2100.0),
        diameter: 20.0,
        hole: 10.0,
        start_layer: Layer::TOP,
        end_layer: Layer::BOTTOM,
        mask,
        ..Default::default()
    };
    v.common.layer = Layer::MULTI_LAYER;
    v.common.tent_top = flags & TOP_BIT != 0;
    v.common.tent_bottom = flags & BOTTOM_BIT != 0;
    v
}

/// Manual mask settings: `top` mils, and a separate `bottom` if any.
fn manual(top: f64, bottom: Option<f64>) -> ViaMask {
    ViaMask {
        mode: 2,
        top,
        bottom,
        ..Default::default()
    }
}

/// Rule-mode settings with mode byte `mode`, a saved value of `top` mils
/// and the follows-rule byte `follows`.
fn on_rule(mode: u8, top: f64, follows: bool) -> ViaMask {
    ViaMask {
        mode,
        top,
        follows_rule: follows,
        ..Default::default()
    }
}

/// The one pad's board with `vias` and the solder mask rules `rules`
/// (each enabled, with these fields).
fn board(vias: Vec<apcb::Via>, rules: &[&str]) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.primitives.vias = vias;
    doc.rules.rules = (rules.iter())
        .map(|r| Rule {
            number: 0,
            params: Params::parse(
                format!("|RULEKIND=SolderMaskExpansion|ENABLED=TRUE{r}").as_bytes(),
            ),
        })
        .collect();
    doc
}

fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    (board, report)
}

/// The converted board's first via's sides, top then bottom.
fn sides(doc: &PcbDoc) -> [ViaMaskSide; 2] {
    let a = converted(doc).0.vias[0].attributes;
    [a.top, a.bottom]
}

fn side(tented: bool, expansion: MaskExpansion) -> ViaMaskSide {
    ViaMaskSide { expansion, tented }
}

fn mils(v: f64) -> MaskExpansion {
    MaskExpansion::Manual { mm: mm(v) }
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

const ALL_4MIL: &str = "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil";

/// Cases 1 to 4: a Manual via is tented side by side by its own bits, with
/// its own expansion on every side.
#[test]
fn a_manual_via_is_tented_by_its_own_bits() {
    let four = mils(4.0);
    for (flags, tented) in [
        (TOP_BIT | BOTTOM_BIT | 0x0C, [true, true]),
        (TOP_BIT | 0x0C, [true, false]),
        (BOTTOM_BIT, [false, true]),
        (0x80 | 0x0C, [false, false]),
    ] {
        let doc = board(vec![via(flags, manual(4.0, None))], &[]);
        let want = [side(tented[0], four), side(tented[1], four)];
        assert_eq!(sides(&doc), want, "byte 1 = {flags:#04x}");
    }
}

/// Cases 5 to 7: the bottom takes the separate value only where the record
/// has one, and a tented side stays tented whatever its expansion.
#[test]
fn the_bottom_takes_its_separate_value_and_tenting_wins() {
    let copied = board(vec![via(0, manual(4.0, None))], &[]);
    assert_eq!(sides(&copied)[1].expansion, mils(4.0));
    let separate = board(vec![via(0, manual(4.0, Some(-1.5)))], &[]);
    assert_eq!(sides(&separate)[1].expansion, mils(-1.5));
    for value in [500.0, -500.0] {
        let doc = board(vec![via(TOP_BIT | BOTTOM_BIT, manual(value, None))], &[]);
        assert!(sides(&doc).iter().all(|s| s.tented), "{value}");
    }
}

/// The hole-edge flag of a Manual via is carried.
#[test]
fn a_manual_via_measured_from_its_hole_keeps_the_flag() {
    let mask = ViaMask {
        from_hole_edge: true,
        ..manual(4.0, None)
    };
    let (board, report) = converted(&board(vec![via(0, mask)], &[]));
    assert!(board.vias[0].attributes.from_hole_edge);
    assert!(!codes(&report).iter().any(|c| c.starts_with("pcb.via_mask")));
}

/// Case 10: mode byte 0 follows the rule as 1 does; a byte no file shows
/// (7) follows it too, with no saved value, reported via by via.
#[test]
fn mode_zero_follows_the_rule_and_an_unknown_mode_is_reported() {
    let doc = board(
        vec![
            via(0, on_rule(0, 1.0, false)),
            via(0, on_rule(7, 1.0, false)),
        ],
        &[ALL_4MIL],
    );
    let (board, report) = converted(&doc);
    for v in &board.vias {
        let a = v.attributes;
        assert_eq!(
            [a.top.expansion, a.bottom.expansion],
            [MaskExpansion::Rule; 2]
        );
    }
    let unknown: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.via_mask_mode_unknown")
        .collect();
    assert_eq!(unknown.len(), 1, "{:?}", codes(&report));
    assert_eq!(unknown[0].detail["via"], 2);
    assert_eq!(unknown[0].detail["byte"], 7);
}

/// Case 11: a rule that saves top tenting covers both sides (the bottom
/// copies the top), whatever the via's bits; its value is the board's.
#[test]
fn a_tenting_rule_covers_both_sides() {
    let rule = format!("{ALL_4MIL}|ISTENTINGTOP=TRUE");
    let doc = board(vec![via(0, on_rule(1, 4.0, true))], &[&rule]);
    let want = [side(true, MaskExpansion::Rule); 2];
    assert_eq!(sides(&doc), want);
}

/// Case 12: a rule with separate expansions and bottom tenting false opens
/// the bottom with its bottom value, though the top is tented.
#[test]
fn a_rule_with_a_separate_bottom_opens_the_bottom() {
    let rule = format!(
        "{ALL_4MIL}|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=2mil\
         |ISTENTINGTOP=TRUE|ISTENTINGBOTTOM=FALSE"
    );
    let doc = board(
        vec![via(TOP_BIT | BOTTOM_BIT, on_rule(1, 4.0, true))],
        &[&rule],
    );
    let want = [side(true, MaskExpansion::Rule), side(false, mils(2.0))];
    assert_eq!(sides(&doc), want);
}

/// Case 13: a rule with no tenting fields leaves each side to the via's
/// own bit.
#[test]
fn a_rule_without_tenting_leaves_the_bits() {
    let doc = board(vec![via(TOP_BIT, on_rule(1, 4.0, true))], &[ALL_4MIL]);
    let want = [
        side(true, MaskExpansion::Rule),
        side(false, MaskExpansion::Rule),
    ];
    assert_eq!(sides(&doc), want);
}

/// A narrower via rule above the board-wide one covers the via: its value
/// becomes the via's own, as the board's is another.
#[test]
fn a_via_takes_the_narrower_rule_that_covers_it() {
    let narrow = "|SCOPE1EXPRESSION=IsVia|PRIORITY=1|EXPANSION=1mil|ISTENTINGTOP=TRUE";
    let doc = board(vec![via(0, on_rule(1, 4.0, false))], &[ALL_4MIL, narrow]);
    assert_eq!(sides(&doc), [side(true, mils(1.0)); 2]);
}

/// Case 14: with no rule matched, the follows-rule byte opens both sides
/// with the 4 mil default; byte 0 leaves the via its bits and saved value.
#[test]
fn a_via_no_rule_covers_follows_its_byte() {
    let pads_only = "|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=1mil";
    let open = board(
        vec![via(TOP_BIT | BOTTOM_BIT, on_rule(1, 2.0, true))],
        &[pads_only],
    );
    assert_eq!(sides(&open), [side(false, mils(4.0)); 2]);
    let own = board(vec![via(TOP_BIT, on_rule(1, 2.0, false))], &[pads_only]);
    assert_eq!(sides(&own), [side(true, mils(2.0)), side(false, mils(2.0))]);
}

/// A via whose rule is not known keeps its bits and saved values, reported
/// via by via: a skipped rule before the match, or rules that do not read.
#[test]
fn a_via_whose_rule_is_not_known_is_reported() {
    let odd = "|SCOPE1EXPRESSION=Unknown()|PRIORITY=1|EXPANSION=1mil";
    let doc = board(
        vec![via(BOTTOM_BIT, on_rule(1, 3.0, true))],
        &[odd, ALL_4MIL],
    );
    let (board, report) = converted(&doc);
    let a = board.vias[0].attributes;
    assert_eq!(
        [a.top, a.bottom],
        [side(false, mils(3.0)), side(true, mils(3.0))]
    );
    let item = (report.items().iter())
        .find(|i| i.code == "pcb.via_mask_rule_unknown")
        .expect("said");
    assert_eq!(item.detail["why"], "undecided");
    assert_eq!(item.detail["via"], 1);

    let mut doc = self::board(vec![via(0, on_rule(1, 3.0, true))], &[ALL_4MIL]);
    doc.rules.unread = true;
    let (_, report) = converted(&doc);
    let item = (report.items().iter())
        .find(|i| i.code == "pcb.via_mask_rule_unknown")
        .expect("said");
    assert_eq!(item.detail["why"], "unread");
}

/// Case 15: a blind via from the top has no bottom opening, its bottom bit
/// clear; its top follows its bit.
#[test]
fn a_blind_via_opens_only_the_side_it_reaches() {
    let mut v = via(0, manual(4.0, None));
    v.end_layer = Layer(2);
    let doc = board(vec![v], &[]);
    let [top, bottom] = sides(&doc);
    assert!(!top.tented && bottom.tented);
}

/// The corpus evidence (spec, "loz-old-man"), from the record bytes: a
/// 330-byte Manual via with a one-row stack table and 4 mil. Byte 1 =
/// 0x2C is top tented with the bottom open by 0.7112 mm (20 mil + 2 x
/// 4 mil); 0x6C is tented on both sides. Nothing is reported for them.
#[test]
fn corpus_vias_keep_their_open_bottom() {
    let mut doc = board(Vec::new(), &[]);
    let mut data = corpus_record(0x2C, (27233.0, 19295.0));
    data.extend(corpus_record(0x6C, (27300.0, 19295.0)));
    parse_primitives(&data, "Vias6", &HashMap::new(), &mut doc.primitives).expect("parses");
    let (board, report) = converted(&doc);
    let [open, covered]: [&Via; 2] = [&board.vias[0], &board.vias[1]];
    let (top, bottom) = (open.attributes.top, open.attributes.bottom);
    assert!(top.tented && !bottom.tented);
    let MaskExpansion::Manual { mm: grow } = bottom.expansion else {
        panic!("a Manual via keeps its own value: {bottom:?}");
    };
    assert!((open.diameter + 2.0 * grow - 0.7112).abs() < 1e-9);
    assert!(covered.attributes.top.tented && covered.attributes.bottom.tented);
    assert!(!open.attributes.from_hole_edge && !covered.attributes.from_hole_edge);
    assert!(!codes(&report).iter().any(|c| c.starts_with("pcb.via_mask")));
}

/// One corpus via record: type, length, then 330 content bytes.
fn corpus_record(flags: u8, at: (f64, f64)) -> Vec<u8> {
    let units = |mil: f64| ((mil * 10_000.0).round() as i32).to_le_bytes();
    let mut b = vec![0u8; 330];
    (b[0], b[1]) = (74, flags);
    // No net, polygon or component.
    b[3..9].fill(0xFF);
    b[13..17].copy_from_slice(&units(at.0));
    b[17..21].copy_from_slice(&units(at.1));
    b[21..25].copy_from_slice(&units(20.0));
    b[25..29].copy_from_slice(&units(10.0));
    (b[29], b[30]) = (1, 32);
    b[54..58].copy_from_slice(&units(4.0));
    b[66] = 2;
    b[246..250].copy_from_slice(&1u32.to_le_bytes());
    b[250..254].copy_from_slice(&9u32.to_le_bytes());
    // A stack row byte, not the hole-edge flag (that is at 267).
    b[258] = 0x40;
    b[329] = 1;
    let mut data = vec![3u8];
    data.extend((b.len() as u32).to_le_bytes());
    data.extend(b);
    data
}
