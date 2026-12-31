//! #157: the board's differential pair routing rules as pair classes.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::{Rule, Rules};

use super::*;

/// The one-pad board (top and bottom copper) with `rules`.
fn board_with(rules: &[String]) -> PcbDoc {
    let mut doc = crate::pcb::tests::one_pad_board(Layer::TOP, 0.0);
    doc.rules = Rules {
        rules: (rules.iter())
            .map(|p| Rule {
                number: 1,
                params: Params::parse(p.as_bytes()),
            })
            .collect(),
        unread: false,
        error: None,
    };
    doc
}

fn rule(name: &str, priority: u32, s1: &str, rest: &str) -> String {
    format!(
        "|RULEKIND=DiffPairsRouting|ENABLED=TRUE|NAME={name}|PRIORITY={priority}|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION=All{rest}|"
    )
}

fn codes(plan: &Plan) -> Vec<&'static str> {
    plan.notes.iter().map(|n| n.0).collect()
}

/// A rule for a pair class gives the class its width (one value on every
/// copper layer of the board; a layer the board lacks is not read) and
/// its gap; its limits are said.
#[test]
fn a_pair_class_rule_sets_the_class_width_and_gap() {
    let plan = plan(&board_with(&[rule(
        "Usb",
        1,
        "InDifferentialPairClass('USB')",
        "|MINLIMIT=5mil|MAXLIMIT=10mil|MOSTFREQGAP=6mil|TOPLAYER_PREFWIDTH=8mil|BOTTOMLAYER_PREFWIDTH=8mil|MIDLAYER1_PREFWIDTH=20mil",
    )]));
    assert_eq!(plan.classes.len(), 1);
    let class = &plan.classes[0];
    assert_eq!(class.name, "USB");
    assert!((class.width_mm.unwrap() - 0.2032).abs() < 1e-9);
    assert!((class.gap_mm.unwrap() - 0.1524).abs() < 1e-9);
    assert!(class.pair_by_suffix);
    assert_eq!(codes(&plan), ["pcb.pair_rule_class"]);
    assert_eq!(plan.notes[0].2["unheld"][0], "MINLIMIT");
    assert_eq!(plan.notes[0].2["unheld"][1], "MAXLIMIT");
}

/// Widths that differ between copper layers give the class no width; a
/// rule below one for the same class never applies; a rule not for a pair
/// class is not carried.
#[test]
fn differing_layers_shadowed_and_scoped_rules_are_said() {
    let plan = plan(&board_with(&[
        rule(
            "Mixed",
            1,
            "InDifferentialPairClass('USB')",
            "|MOSTFREQGAP=6mil|TOPLAYER_PREFWIDTH=8mil|BOTTOMLAYER_PREFWIDTH=9mil",
        ),
        rule(
            "Below",
            2,
            "InDifferentialPairClass('usb')",
            "|MOSTFREQGAP=7mil",
        ),
        rule("Board", 3, "All", "|MOSTFREQGAP=7mil"),
    ]));
    assert_eq!(plan.classes.len(), 1);
    assert!(plan.classes[0].width_mm.is_none());
    assert!(plan.classes[0].gap_mm.is_some());
    assert_eq!(
        codes(&plan),
        [
            "pcb.pair_rule_layers_differ",
            "pcb.pair_rule_class",
            "pcb.rule_shadowed",
            "pcb.rule_scoped"
        ]
    );
}

/// With no preferred gap, the one per-layer preferred gap is taken; a gap
/// that does not read is said.
#[test]
fn the_gap_falls_back_to_the_layers_and_an_unread_one_is_said() {
    let plan = plan(&board_with(&[
        rule(
            "Layers",
            1,
            "InDifferentialPairClass('A')",
            "|TOPLAYER_PREFGAP=5mil|BOTTOMLAYER_PREFGAP=5mil",
        ),
        rule(
            "Odd",
            1,
            "InDifferentialPairClass('B')",
            "|MOSTFREQGAP=wide|TOPLAYER_PREFWIDTH=8mil",
        ),
    ]));
    assert_eq!(plan.classes.len(), 2);
    assert!((plan.classes[0].gap_mm.unwrap() - 0.127).abs() < 1e-9);
    assert!(plan.classes[1].gap_mm.is_none());
    let unread = (plan.notes.iter())
        .find(|n| n.0 == "pcb.rule_value_unread")
        .unwrap();
    assert_eq!(unread.2["field"], "MOSTFREQGAP");
}

/// A higher rule that gives its class no value still decides the class:
/// a lower rule for it never applies.
#[test]
fn a_rule_with_no_value_still_decides_its_class() {
    let plan = plan(&board_with(&[
        rule(
            "Empty",
            1,
            "InDifferentialPairClass('USB')",
            "|TOPLAYER_PREFWIDTH=8mil|BOTTOMLAYER_PREFWIDTH=9mil",
        ),
        rule(
            "Lower",
            2,
            "InDifferentialPairClass('USB')",
            "|MOSTFREQGAP=7mil|TOPLAYER_PREFWIDTH=8mil",
        ),
    ]));
    assert!(plan.classes.is_empty());
    let shadowed = (plan.notes.iter())
        .find(|n| n.0 == "pcb.rule_shadowed")
        .unwrap();
    assert_eq!(shadowed.2["rule"], "Lower");
}

/// A layer value that does not read is told apart from layers that
/// differ.
#[test]
fn an_unread_layer_value_is_not_said_as_differing_layers() {
    let plan = plan(&board_with(&[rule(
        "Bad",
        1,
        "InDifferentialPairClass('USB')",
        "|MOSTFREQGAP=6mil|TOPLAYER_PREFWIDTH=wide",
    )]));
    assert_eq!(
        codes(&plan),
        ["pcb.rule_value_unread", "pcb.pair_rule_class"]
    );
    assert_eq!(plan.notes[0].2["field"], "PREFWIDTH");
    assert!(plan.classes[0].width_mm.is_none());

    let plan = super::plan(&board_with(&[rule(
        "Gaps",
        1,
        "InDifferentialPairClass('USB')",
        "|TOPLAYER_PREFGAP=5mil|BOTTOMLAYER_PREFGAP=6mil",
    )]));
    let unread = (plan.notes.iter())
        .find(|n| n.0 == "pcb.rule_value_unread")
        .unwrap();
    assert!(unread.1.contains("different values"), "{}", unread.1);
}

/// A disabled pair rule is said, not dropped.
#[test]
fn a_disabled_pair_rule_is_said() {
    let off = "|RULEKIND=DiffPairsRouting|ENABLED=FALSE|NAME=Off|PRIORITY=1|SCOPE1EXPRESSION=InDifferentialPairClass('USB')|SCOPE2EXPRESSION=All|MOSTFREQGAP=6mil|";
    let plan = plan(&board_with(&[off.to_string()]));
    assert!(plan.classes.is_empty());
    assert_eq!(codes(&plan), ["pcb.rule_disabled"]);
    assert_eq!(plan.notes[0].2["rule"], "Off");
}
