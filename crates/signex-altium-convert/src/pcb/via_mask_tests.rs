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
        top: Some(top),
        bottom,
        ..Default::default()
    }
}

/// Rule-mode settings with mode byte `mode`, a saved value of `top` mils
/// and the follows-rule byte `follows`.
fn on_rule(mode: u8, top: f64, follows: bool) -> ViaMask {
    ViaMask {
        mode,
        top: Some(top),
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
/// A rule for pads only: on a board with it alone, no rule covers a via.
const PADS_ONLY: &str = "|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=1mil";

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
/// with the 4 mil default; byte 0 leaves the via its bits, side by side,
/// and takes the 4 mil default too, not its saved 2 mil (#196: the saved
/// value is only a cache). A Manual via keeps its own 2 mil.
#[test]
fn a_via_no_rule_covers_follows_its_byte() {
    let open = board(
        vec![via(TOP_BIT | BOTTOM_BIT, on_rule(1, 2.0, true))],
        &[PADS_ONLY],
    );
    assert_eq!(sides(&open), [side(false, mils(4.0)); 2]);
    for (flags, want) in [
        (TOP_BIT, [true, false]),
        (BOTTOM_BIT, [false, true]),
        (TOP_BIT | BOTTOM_BIT, [true, true]),
    ] {
        let own = board(vec![via(flags, on_rule(1, 2.0, false))], &[PADS_ONLY]);
        let got = sides(&own);
        assert_eq!(got, want.map(|t| side(t, mils(4.0))), "{flags:#x}");
    }
    let manual = board(vec![via(TOP_BIT, manual(2.0, None))], &[PADS_ONLY]);
    assert_eq!(
        sides(&manual),
        [side(true, mils(2.0)), side(false, mils(2.0))]
    );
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

    // Rules that do not read: said once with a count, not via by via; a
    // via on its own settings is not counted.
    let vias = vec![
        via(0, on_rule(1, 3.0, true)),
        via(0, on_rule(0, 3.0, false)),
        via(0, manual(3.0, None)),
    ];
    let mut doc = self::board(vias, &[ALL_4MIL]);
    doc.rules.unread = true;
    let (_, report) = converted(&doc);
    let items: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.via_mask_rule_unknown")
        .collect();
    assert_eq!(items.len(), 1, "{:?}", codes(&report));
    assert_eq!(items[0].detail["why"], "unread");
    assert_eq!(items[0].detail["count"], 2);
}

/// The `why` of each `pcb.via_mask_rule_unknown` line of `doc`.
fn unknown_whys(doc: &PcbDoc) -> Vec<String> {
    let (_, report) = converted(doc);
    (report.items().iter())
        .filter(|i| i.code == "pcb.via_mask_rule_unknown")
        .map(|i| i.detail["why"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// A covering rule whose tenting field does not read leaves the via its
/// own bit there, said via by via with the rule's name.
#[test]
fn a_rule_whose_tenting_does_not_read_is_reported_per_via() {
    let rule = format!("{ALL_4MIL}|NAME=Odd|ISTENTINGTOP=maybe");
    let doc = board(vec![via(BOTTOM_BIT, on_rule(1, 4.0, true))], &[&rule]);
    let want = [
        side(false, MaskExpansion::Rule),
        side(true, MaskExpansion::Rule),
    ];
    assert_eq!(sides(&doc), want);
    assert_eq!(unknown_whys(&doc), ["tenting_unread"]);
    let (_, report) = converted(&doc);
    let item = (report.items().iter())
        .find(|i| i.code == "pcb.via_mask_rule_unknown")
        .expect("said");
    assert_eq!(item.detail["rule"], "Odd");
}

/// A covering rule's separate bottom value that does not read: the bottom
/// keeps the via's saved value, not the rule's top one, and it is said.
#[test]
fn a_rule_whose_bottom_does_not_read_keeps_the_saved_bottom() {
    let rule = format!("{ALL_4MIL}|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=wide");
    let mask = ViaMask {
        bottom: Some(2.0),
        ..on_rule(1, 4.0, true)
    };
    let doc = board(vec![via(0, mask)], &[&rule]);
    let want = [side(false, MaskExpansion::Rule), side(false, mils(2.0))];
    assert_eq!(sides(&doc), want);
    assert_eq!(unknown_whys(&doc), ["bottom_unread"]);
    // A rule whose bottom reads says nothing.
    let good = format!("{ALL_4MIL}|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=1mil");
    assert!(unknown_whys(&board(vec![via(0, mask)], &[&good])).is_empty());
}

/// A rule-mode via measured from its hole drops the flag, said via by via;
/// a Manual via keeps it and says nothing.
#[test]
fn a_rule_mode_via_from_its_hole_is_reported() {
    let rule_mode = ViaMask {
        from_hole_edge: true,
        ..on_rule(1, 4.0, true)
    };
    let (board, report) = converted(&board(vec![via(0, rule_mode)], &[ALL_4MIL]));
    assert!(!board.vias[0].attributes.from_hole_edge);
    let dropped: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.via_mask_from_hole_dropped")
        .collect();
    assert_eq!(dropped.len(), 1, "{:?}", codes(&report));
    assert_eq!(dropped[0].detail["via"], 1);
}

/// A rule-mode via whose record saves no top value (it ends before byte
/// 58) takes no invented 0 mm: with no rule matched and byte 0, both
/// sides take the 4 mil default, as any via no rule covers (#196; they
/// stayed on the board's rule before).
#[test]
fn a_via_with_no_saved_value_takes_the_default() {
    let unsaved = ViaMask {
        top: None,
        ..on_rule(0, 0.0, false)
    };
    let doc = board(vec![via(0, unsaved)], &[PADS_ONLY]);
    assert_eq!(sides(&doc), [side(false, mils(4.0)); 2]);
    // A mode byte no file shows (7) keeps no saved value: no rule covering
    // it, it takes the default too, its bits deciding.
    let unknown = board(vec![via(TOP_BIT, on_rule(7, 1.0, false))], &[PADS_ONLY]);
    assert_eq!(
        sides(&unknown),
        [side(true, mils(4.0)), side(false, mils(4.0))]
    );
}

/// The `pcb.via_mask_cache_differs` lines a conversion of `vias` under
/// `rules` reports.
fn cache_lines(vias: Vec<apcb::Via>, rules: &[&str]) -> Vec<crate::report::Item> {
    let (_, report) = converted(&board(vias, rules));
    (report.items().iter())
        .filter(|i| i.code == "pcb.via_mask_cache_differs")
        .cloned()
        .collect()
}

/// #197: a via that follows the rules but saved another expansion than
/// the one it takes (its rule's, or the default where no rule covers it)
/// is counted, once for the board, as information.
#[test]
fn a_saved_expansion_other_than_the_rules_is_reported_once() {
    let lines = cache_lines(
        vec![
            via(0, on_rule(1, 2.0, false)),
            via(0, on_rule(0, 4.0, false)),
            via(0, on_rule(0, 3.0, false)),
        ],
        &[ALL_4MIL],
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].severity, crate::report::Severity::Info);
    assert_eq!(lines[0].detail["count"], 2);
    assert_eq!(
        lines[0].message,
        "2 via(s) follow the solder mask rules but saved a different expansion; the rules' value is used"
    );
    let uncovered = cache_lines(vec![via(0, on_rule(0, 2.0, false))], &[PADS_ONLY]);
    assert_eq!(uncovered.len(), 1, "against the 4 mil default");
    assert_eq!(uncovered[0].detail["count"], 1);
    // Only the separate saved bottom differs from the rule's value.
    let bottom = ViaMask {
        bottom: Some(2.0),
        ..on_rule(1, 4.0, false)
    };
    let lines = cache_lines(vec![via(0, bottom)], &[ALL_4MIL]);
    assert_eq!(lines.len(), 1, "the bottom alone");
    assert_eq!(lines[0].detail["count"], 1);
}

/// A saved value equal to the one taken, a Manual via, a via with no
/// saved value and one in a mode byte no file shows are not counted.
#[test]
fn a_saved_expansion_the_via_takes_is_not_reported() {
    const METRIC: &str = "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0.1mm";
    let unsaved = ViaMask {
        top: None,
        ..on_rule(0, 0.0, false)
    };
    let quiet = [
        (vec![via(0, on_rule(1, 4.0, false))], ALL_4MIL),
        (vec![via(0, on_rule(0, 4.0, true))], PADS_ONLY),
        (vec![via(0, manual(2.0, Some(1.0)))], ALL_4MIL),
        (vec![via(0, unsaved)], ALL_4MIL),
        (vec![via(0, unsaved)], PADS_ONLY),
        (vec![via(0, on_rule(7, 1.0, false))], ALL_4MIL),
        // A metric rule against the saved 3.937 mil (39370 units): the
        // same within the tolerance.
        (vec![via(0, on_rule(1, 3.937, false))], METRIC),
    ];
    for (i, (vias, rule)) in quiet.into_iter().enumerate() {
        assert!(cache_lines(vias, &[rule]).is_empty(), "case {i}");
    }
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

/// #4469: Signex reads a via side with no cell as covered and writes
/// `false` only for an open side. Each side the source leaves open stays
/// open through a save and a load, and each tented side stays covered:
/// own bits on every combination, a rule-mode via the follows-rule byte
/// opens, and a blind via whose bottom it does not reach.
#[test]
fn via_sides_keep_their_tenting_through_a_save_and_a_load() {
    use signex_types::format::SnxPcb;
    let mut blind = via(0, manual(4.0, None));
    blind.end_layer = Layer(2);
    let mut vias: Vec<apcb::Via> = [TOP_BIT | BOTTOM_BIT, TOP_BIT, BOTTOM_BIT, 0]
        .into_iter()
        .map(|flags| via(flags, manual(4.0, None)))
        .collect();
    vias.push(via(TOP_BIT | BOTTOM_BIT, on_rule(1, 2.0, true)));
    vias.push(blind);
    let want = [
        [true, true],
        [true, false],
        [false, true],
        [false, false],
        [false, false],
        [false, true],
    ];
    let (board, _) = converted(&board(vias, &[PADS_ONLY]));
    let tenting = |b: &PcbBoard| -> Vec<[bool; 2]> {
        (b.vias.iter())
            .map(|v| [v.attributes.top.tented, v.attributes.bottom.tented])
            .collect()
    };
    assert_eq!(tenting(&board), want, "as converted");
    let text = SnxPcb::new(board).write_string().expect("writes");
    let back = SnxPcb::parse(&text).expect("reads back").board;
    assert_eq!(tenting(&back), want, "read back: {text}");
    assert!(back.vias.iter().all(|v| v.unknown_columns.is_empty()));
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
