//! #155: the board's hole to hole, sliver, silk to silk, component
//! clearance and height rules.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::{Rule, Rules};

use super::*;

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

/// An enabled rule of `kind`: name, priority, both scopes and its fields.
fn rule(kind: &str, name: &str, priority: u32, s1: &str, s2: &str, rest: &str) -> String {
    format!(
        "|RULEKIND={kind}|ENABLED=TRUE|NAME={name}|PRIORITY={priority}|SCOPE1EXPRESSION={s1}|SCOPE2EXPRESSION={s2}{rest}|"
    )
}

fn codes(plan: &Plan) -> Vec<&'static str> {
    plan.notes.iter().map(|n| n.0).collect()
}

fn note<'a>(plan: &'a Plan, code: &str) -> &'a Value {
    let found = plan.notes.iter().find(|n| n.0 == code);
    &found
        .unwrap_or_else(|| panic!("no {code} in {:?}", codes(plan)))
        .2
}

/// The rule text compiles in Signex: it parses, and every rule in it is
/// applied with no error, or kept as written disabled.
fn compiles(text: &str) {
    let compiled = signex_drc_dsl::compile(text);
    assert!(!compiled.unparsed, "does not parse: {text}");
    let errors: Vec<_> = (compiled.diagnostics.iter())
        .filter(|d| matches!(d.level, signex_drc_dsl::Level::Error))
        .collect();
    assert!(errors.is_empty(), "{errors:?} in {text}");
    assert_eq!(compiled.not_applied, 0, "{text}");
    assert_eq!(
        compiled.rules.len() + compiled.disabled,
        text.lines().count(),
        "{text}"
    );
}

/// Each board-wide kind becomes its line, and every line compiles.
#[test]
fn each_board_wide_kind_becomes_its_line() {
    let plan = plan(&board_with(&[
        rule(
            "HoleToHoleClearance",
            "Holes",
            1,
            "All",
            "All",
            "|GAP=12mil",
        ),
        rule(
            "MinimumSolderMaskSliver",
            "Sliver",
            1,
            "All",
            "All",
            "|MINSOLDERMASKWIDTH=4mil",
        ),
        rule(
            "SilkToSilkClearance",
            "Silk",
            1,
            "All",
            "All",
            "|SILKTOSILKCLEARANCE=5mil",
        ),
        rule(
            "ComponentClearance",
            "Parts",
            1,
            "All",
            "All",
            "|GAP=10mil|VERTICALGAP=10mil",
        ),
        rule("Height", "Tall", 1, "All", "All", "|MAXHEIGHT=1000mil"),
    ]));
    assert_eq!(
        plan.lines,
        [
            "rule hole_holes on hole require spacing >= 0.3048mm then error",
            "rule mask_sliver on mask require sliver >= 0.1016mm then error",
            "rule silk_silk on silk require spacing >= 0.127mm then error",
            "rule courtyard_parts on courtyard require spacing >= 0.254mm then error",
            "rule component_tall on component require height <= 25.4mm then error",
        ]
    );
    assert_eq!(
        codes(&plan),
        [
            "pcb.component_clearance_courtyard",
            "pcb.height_rule_bodies"
        ]
    );
    assert_eq!(note(&plan, "pcb.height_rule_bodies")["rule"], "Tall");
    compiles(&plan.lines.join("\n"));
}

/// A silk to solder mask rule becomes Signex's silk to pad clearance, said
/// as measured to pad copper; the exposed copper gap is not carried. With
/// silk to silk it is a second limit on silk, and both compile.
#[test]
fn a_silk_to_mask_rule_becomes_the_silk_pad_clearance() {
    let plan = plan(&board_with(&[
        rule(
            "SilkToSolderMaskClearance",
            "Mask",
            1,
            "All",
            "All",
            "|MINSILKSCREENTOMASKGAP=4mil|CLEARANCETOEXPOSEDCOPPER=2mil",
        ),
        rule(
            "SilkToSilkClearance",
            "Silk",
            1,
            "All",
            "All",
            "|SILKTOSILKCLEARANCE=5mil",
        ),
    ]));
    assert_eq!(
        plan.lines,
        [
            "rule silk_silk on silk require spacing >= 0.127mm then error",
            "rule silk_mask on silk require pad_clearance >= 0.1016mm then error",
        ]
    );
    let said = note(&plan, "pcb.silk_mask_as_pad");
    assert_eq!(said["rule"], "Mask");
    assert_eq!(said["exposed_copper_unheld"], true);
    compiles(&plan.lines.join("\n"));
}

/// A silk to silk gap of 0 is still written: Signex's limit at 0 still
/// finds silk that overlaps, and with no line it would check no silk.
#[test]
fn a_silk_to_silk_gap_of_0_is_still_written() {
    let plan = plan(&board_with(&[rule(
        "SilkToSilkClearance",
        "Touch",
        1,
        "All",
        "All",
        "|SILKTOSILKCLEARANCE=0mil",
    )]));
    assert_eq!(
        plan.lines,
        ["rule silk_touch on silk require spacing >= 0mm then error"]
    );
    assert!(codes(&plan).is_empty(), "{:?}", codes(&plan));
    compiles(&plan.lines.join("\n"));
}

/// A silk to solder mask gap of 0 is still written, as for silk to silk:
/// Signex's silk to pad limit at 0 still finds silk on pad copper.
#[test]
fn a_silk_to_mask_gap_of_0_is_still_written() {
    let plan = plan(&board_with(&[rule(
        "SilkToSolderMaskClearance",
        "Touch",
        1,
        "All",
        "All",
        "|MINSILKSCREENTOMASKGAP=0mil",
    )]));
    assert_eq!(
        plan.lines,
        ["rule silk_touch on silk require pad_clearance >= 0mm then error"]
    );
    assert_eq!(codes(&plan), ["pcb.silk_mask_as_pad"]);
    compiles(&plan.lines.join("\n"));
}

/// A side height rule that writes no line still holds its side in the
/// source; Signex applies the board-wide line there, and that is said.
#[test]
fn a_side_rule_with_no_line_says_the_board_rule_applies() {
    let plan = plan(&board_with(&[
        rule("Height", "Top", 1, "OnTop", "All", "|MAXHEIGHT=0mil"),
        rule("Height", "Bottom", 2, "OnBottom", "All", "|MAXHEIGHT=tall"),
        rule("Height", "Board", 3, "All", "All", "|MAXHEIGHT=1000mil"),
    ]));
    assert_eq!(
        plan.lines,
        ["rule component_board on component require height <= 25.4mm then error"]
    );
    let replaced: Vec<(&str, &str, &str)> = (plan.notes.iter())
        .filter(|n| n.0 == "pcb.rule_side_replaced")
        .map(|n| {
            let s = |k: &str| n.2[k].as_str().unwrap();
            (s("rule"), s("side"), s("signex_rule"))
        })
        .collect();
    assert_eq!(
        replaced,
        [
            ("Top", "TopCopper", "Board"),
            ("Bottom", "BottomCopper", "Board")
        ]
    );
    compiles(&plan.lines.join("\n"));

    // With no board-wide line, nothing replaces the side.
    let plan = super::plan(&board_with(&[rule(
        "Height",
        "Top",
        1,
        "OnTop",
        "All",
        "|MAXHEIGHT=0mil",
    )]));
    assert!(plan.notes.iter().all(|n| n.0 != "pcb.rule_side_replaced"));
}

/// A hole to hole rule with no gap takes 10 mil; stacked microvias are
/// said; a gap of 0 checks nothing.
#[test]
fn hole_to_hole_defaults_and_stacked_vias() {
    let plan = plan(&board_with(&[rule(
        "HoleToHoleClearance",
        "Holes",
        1,
        "All",
        "All",
        "|ALLOWSTACKEDMICROVIAS=TRUE",
    )]));
    assert_eq!(
        plan.lines,
        ["rule hole_holes on hole require spacing >= 0.254mm then error"]
    );
    assert_eq!(note(&plan, "pcb.hole_spacing_stacked")["rule"], "Holes");
    compiles(&plan.lines.join("\n"));

    let plan = super::plan(&board_with(&[rule(
        "HoleToHoleClearance",
        "None",
        1,
        "All",
        "All",
        "|GAP=0mil",
    )]));
    assert!(plan.lines.is_empty());
    assert_eq!(codes(&plan), ["pcb.rule_not_checked"]);
}

/// Height rules for one side: a line each, above the board-wide one; the
/// smallest height is said; a rule below one for the same side never
/// applies, and names the highest such rule.
#[test]
fn height_rules_for_a_side() {
    let plan = plan(&board_with(&[
        rule("Height", "Top", 1, "OnTopLayer", "All", "|MAXHEIGHT=200mil"),
        rule(
            "MaxMinHeight",
            "Bottom",
            2,
            "OnBottom",
            "All",
            "|MINHEIGHT=10mil|MAXHEIGHT=100mil",
        ),
        rule("Height", "Board", 3, "All", "All", "|MAXHEIGHT=1000mil"),
        rule("Height", "Below", 4, "OnTop", "All", "|MAXHEIGHT=50mil"),
    ]));
    assert_eq!(
        plan.lines,
        [
            "rule component_top_topcopper on component when layer == TopCopper require height <= 5.08mm then error",
            "rule component_bottom_bottomcopper on component when layer == BottomCopper require height <= 2.54mm then error",
            "rule component_board on component require height <= 25.4mm then error",
        ]
    );
    assert_eq!(note(&plan, "pcb.height_rule_min")["rule"], "Bottom");
    let shadowed = note(&plan, "pcb.rule_shadowed");
    assert_eq!(shadowed["rule"], "Below");
    assert_eq!(shadowed["by"], "Top");
    compiles(&plan.lines.join("\n"));
}

/// Other scopes are not carried; a missing value with no default, an
/// unread value, an unknown rank and a disabled rule.
#[test]
fn scopes_values_and_states_said() {
    let off = "|RULEKIND=SilkToSilkClearance|ENABLED=FALSE|NAME=Off|PRIORITY=2|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|SILKTOSILKCLEARANCE=6mil|";
    let maybe = "|RULEKIND=MinimumSolderMaskSliver|ENABLED=MAYBE|NAME=Maybe|PRIORITY=1|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|MINSOLDERMASKWIDTH=4mil|";
    let plan = plan(&board_with(&[
        rule(
            "SilkToSilkClearance",
            "Net",
            1,
            "InNet('GND')",
            "All",
            "|SILKTOSILKCLEARANCE=5mil",
        ),
        rule("ComponentClearance", "Bare", 1, "All", "All", ""),
        rule("Height", "Odd", 1, "All", "All", "|MAXHEIGHT=tall"),
        rule(
            "Height",
            "Room",
            2,
            "InComponent('U1')",
            "All",
            "|MAXHEIGHT=5mil",
        ),
        off.to_string(),
        maybe.to_string(),
    ]));
    let scoped: Vec<&str> = (plan.notes.iter())
        .filter(|n| n.0 == "pcb.rule_scoped")
        .map(|n| n.2["rule"].as_str().unwrap())
        .collect();
    assert_eq!(scoped, ["Net", "Room"]);
    let unread: Vec<(&str, &str)> = (plan.notes.iter())
        .filter(|n| n.0 == "pcb.rule_value_unread")
        .map(|n| {
            (
                n.2["rule"].as_str().unwrap(),
                n.2["field"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(unread, [("Bare", "GAP"), ("Odd", "MAXHEIGHT")]);
    assert_eq!(note(&plan, "pcb.rule_uncertain")["rule"], "Maybe");
    assert_eq!(
        plan.lines,
        ["disabled rule silk_off on silk require spacing >= 0.1524mm then error"]
    );
    compiles(&plan.lines.join("\n"));
}

/// The project's rule text holds these lines after the others, and a
/// board imported alone counts them.
#[test]
fn the_project_text_and_a_board_alone() {
    let doc = board_with(&[rule(
        "HoleToHoleClearance",
        "Holes",
        1,
        "All",
        "All",
        "|GAP=12mil",
    )]);
    let text = crate::pcb::project_rule_text(&doc, &mut crate::report::Report::default());
    assert_eq!(
        text.as_deref(),
        Some("rule hole_holes on hole require spacing >= 0.3048mm then error")
    );
    let mut report = crate::report::Report::default();
    crate::pcb::routing_rules::report_without_project(&doc, &mut report);
    let items = report.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].code, "pcb.rule_no_project");
    assert_eq!(items[0].detail["rule_lines"], 1);
    assert_eq!(items[0].detail["setup_minimums"], false);
}
