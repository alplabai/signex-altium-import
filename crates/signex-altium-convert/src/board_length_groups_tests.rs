//! #107: matched-length rules become length-matching groups with a skew;
//! what cannot become one is reported, and so is every other rule kind.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_classes::Class;
use altium_format::pcb_diff_pairs::{DIFF_PAIR_CLASS, DiffPair};
use altium_format::pcb_rules::Rule;
use signex_types::pcb_length::LengthGroup;

use super::SKEW_ONLY_BAND_MM;
use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

fn rule(fields: &str) -> Rule {
    Rule {
        number: 0,
        params: Params::parse(format!("|{fields}|").as_bytes()),
    }
}

fn matched(name: &str, class: &str, extra: &str) -> Rule {
    rule(&format!(
        "RULEKIND=MatchedLengths|NAME={name}|ENABLED=TRUE|PRIORITY=1|\
         SCOPE1EXPRESSION=InDifferentialPairClass('{class}')|SCOPE2EXPRESSION=All|\
         TOLERANCE=10mil{extra}"
    ))
}

fn pair(name: &str) -> DiffPair {
    DiffPair {
        name: name.into(),
        positive: format!("{name}_P"),
        negative: format!("{name}_N"),
    }
}

fn pair_class(name: &str, members: &[&str]) -> Class {
    Class {
        name: name.into(),
        kind: DIFF_PAIR_CLASS,
        members: members.iter().map(|m| m.to_string()).collect(),
        superclass: false,
    }
}

/// A board with `rules`, the pairs USB1_D, USB2_D and CP_D, and the pair
/// classes USB (USB1_D, USB2_D), CP (CP_D) and the built-in all-pairs one.
fn board_with(rules: Vec<Rule>) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    doc.rules.rules = rules;
    doc.diff_pairs.pairs = vec![pair("USB1_D"), pair("USB2_D"), pair("CP_D")];
    doc.classes.classes = vec![
        pair_class("USB", &["USB1_D", "USB2_D"]),
        pair_class("CP", &["CP_D"]),
        Class {
            superclass: true,
            ..pair_class("All Differential Pairs", &[])
        },
    ];
    doc
}

fn run(rules: Vec<Rule>) -> (Vec<LengthGroup>, Report) {
    let mut report = Report::default();
    let board = convert(&board_with(rules), &mut report).expect("converts");
    (board.options.length_groups, report)
}

fn with_code<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
    report.items().iter().filter(|i| i.code == code).collect()
}

#[test]
fn a_rule_becomes_a_skew_group_of_its_class_pairs_nets() {
    let (groups, report) = run(vec![matched("USB_MATCH", "USB", "")]);
    assert_eq!(groups.len(), 1);
    let g = &groups[0];
    assert_eq!(g.name, "USB_MATCH");
    assert_eq!(g.members, ["USB1_D_P", "USB1_D_N", "USB2_D_P", "USB2_D_N"]);
    let skew = g.skew_mm.expect("a skew");
    assert!((skew - 0.254).abs() < 1e-9, "{skew}");
    assert_eq!(
        (g.target_mm, g.tolerance_mm),
        (SKEW_ONLY_BAND_MM, SKEW_ONLY_BAND_MM)
    );
    assert!(with_code(&report, "pcb.length_rule_not_carried").is_empty());
    assert!(with_code(&report, "pcb.length_rule_flags").is_empty());
}

#[test]
fn the_all_pairs_class_takes_every_pair() {
    let (groups, _) = run(vec![matched("ALL", "All Differential Pairs", "")]);
    assert_eq!(groups[0].members.len(), 6);
}

#[test]
fn a_true_check_flag_is_reported_as_not_modelled() {
    let flags = "|CHECKNETSINDIFFPAIR=TRUE|CHECKDIFFPAIRVSDIFFPAIR=FALSE|CHECKOTHERS=TRUE";
    let (groups, report) = run(vec![matched("CP_MATCH", "CP", flags)]);
    assert_eq!(groups.len(), 1, "carried all the same");
    let lines = with_code(&report, "pcb.length_rule_flags");
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].detail["flags"],
        serde_json::json!(["CHECKNETSINDIFFPAIR", "CHECKOTHERS"])
    );
}

/// A scope that is not a pair class, a second scope that is not All, a
/// class naming a pair the board lacks, an unreadable tolerance and a
/// disabled rule: each not imported, said with why.
#[test]
fn a_rule_that_cannot_be_a_group_is_reported() {
    let mut missing = board_with(Vec::new()).classes.classes[0].clone();
    missing.name = "GHOST".into();
    missing.members = vec!["NOPE_D".into()];
    let rules = vec![
        rule(
            "RULEKIND=MatchedLengths|NAME=NETS|ENABLED=TRUE|SCOPE1EXPRESSION=InNet('A')|\
             SCOPE2EXPRESSION=All|TOLERANCE=10mil",
        ),
        rule(
            "RULEKIND=MatchedLengths|NAME=TWO|ENABLED=TRUE|\
             SCOPE1EXPRESSION=InDifferentialPairClass('USB')|SCOPE2EXPRESSION=InNet('X')|\
             TOLERANCE=10mil",
        ),
        matched("GHOSTS", "GHOST", ""),
        rule(
            "RULEKIND=MatchedLengths|NAME=NOTOL|ENABLED=TRUE|\
             SCOPE1EXPRESSION=InDifferentialPairClass('CP')|SCOPE2EXPRESSION=All",
        ),
        rule(
            "RULEKIND=MatchedLengths|NAME=OFF|ENABLED=FALSE|\
             SCOPE1EXPRESSION=InDifferentialPairClass('CP')|SCOPE2EXPRESSION=All|\
             TOLERANCE=10mil",
        ),
    ];
    let mut doc = board_with(rules);
    doc.classes.classes.push(missing);
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(board.options.length_groups.is_empty());
    let named: Vec<&str> = (with_code(&report, "pcb.length_rule_not_carried").iter())
        .map(|i| i.detail["rule"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["NETS", "TWO", "GHOSTS", "NOTOL", "OFF"]);
}

/// A net is in one group only: a later rule over the same pairs leaves it
/// out and says so; a repeated rule name takes a number.
#[test]
fn a_shared_net_stays_in_the_first_group_and_a_repeated_name_is_numbered() {
    let (groups, report) = run(vec![
        matched("MATCH", "USB", ""),
        matched("MATCH", "All Differential Pairs", ""),
    ]);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1].name, "MATCH (2)");
    assert_eq!(groups[1].members, ["CP_D_P", "CP_D_N"]);
    assert_eq!(with_code(&report, "pcb.length_rule_net_shared").len(), 4);
    assert_eq!(with_code(&report, "pcb.length_rule_renamed").len(), 1);
}

/// Every rule kind the importer does not read is said once, with its
/// count; the mask, paste and matched-length kinds are not.
#[test]
fn other_rule_kinds_are_reported_once_per_kind() {
    let (_, report) = run(vec![
        rule("RULEKIND=Clearance|NAME=A|ENABLED=TRUE"),
        rule("RULEKIND=Clearance|NAME=B|ENABLED=TRUE"),
        rule("RULEKIND=Width|NAME=W|ENABLED=TRUE"),
        rule("RULEKIND=SolderMaskExpansion|NAME=M|ENABLED=TRUE|SCOPE1EXPRESSION=All"),
        matched("USB_MATCH", "USB", ""),
    ]);
    let kinds: Vec<(String, u64)> = (with_code(&report, "pcb.rule_kind_not_imported").iter())
        .map(|i| {
            let kind = i.detail["kind"].as_str().unwrap().to_owned();
            (kind, i.detail["count"].as_u64().unwrap())
        })
        .collect();
    assert_eq!(
        kinds,
        [("Clearance".to_owned(), 2), ("Width".to_owned(), 1)]
    );
}
