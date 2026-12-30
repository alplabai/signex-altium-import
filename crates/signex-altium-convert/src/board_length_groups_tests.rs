//! #107: matched-length rules become length-matching groups with a skew;
//! what cannot become one is reported, and so is every other rule kind.

use altium_format::Params;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_classes::Class;
use altium_format::pcb_diff_pairs::{DIFF_PAIR_CLASS, DiffPair};
use altium_format::pcb_rules::Rule;
use signex_types::pcb_length::LengthGroup;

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
    // Each pair's nets are the board's.
    for p in doc.diff_pairs.pairs.clone() {
        doc.nets.extend([p.positive, p.negative]);
    }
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
    assert_eq!(skew, 0.254);
    // Skew only: no target band.
    assert_eq!((g.target_mm, g.tolerance_mm), (0.0, 0.0));
    assert!(!g.has_target());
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
    let flags = "|CHECKNETSINDIFFPAIR=TRUE|CHECKDIFFPAIRVSDIFFPAIR=TRUE|CHECKOTHERS=TRUE";
    let (groups, report) = run(vec![matched("CP_MATCH", "CP", flags)]);
    assert_eq!(groups.len(), 1, "carried all the same");
    let lines = with_code(&report, "pcb.length_rule_flags");
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].detail["flags"],
        serde_json::json!([
            "CHECKDIFFPAIRVSDIFFPAIR",
            "CHECKNETSINDIFFPAIR",
            "CHECKOTHERS"
        ])
    );
}

/// Nets matched within each pair only: one skew group per pair, named
/// `<rule> <pair>`; the two pair flags are what the groups express, so only
/// the others are said, once for the rule.
#[test]
fn a_rule_matching_within_each_pair_gives_a_group_per_pair() {
    let flags = "|CHECKNETSINDIFFPAIR=TRUE|CHECKDIFFPAIRVSDIFFPAIR=FALSE|CHECKOTHERS=TRUE";
    let (groups, report) = run(vec![matched("USB_MATCH", "USB", flags)]);
    let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["USB_MATCH USB1_D", "USB_MATCH USB2_D"]);
    assert_eq!(groups[0].members, ["USB1_D_P", "USB1_D_N"]);
    assert_eq!(groups[1].members, ["USB2_D_P", "USB2_D_N"]);
    for g in &groups {
        assert_eq!(g.skew_mm, Some(0.254));
        assert!(!g.has_target());
    }
    let lines = with_code(&report, "pcb.length_rule_flags");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].detail["rule"], "USB_MATCH");
    assert_eq!(lines[0].detail["flags"], serde_json::json!(["CHECKOTHERS"]));
    assert!(with_code(&report, "pcb.length_rule_not_carried").is_empty());
}

/// A pair class is named in the rule's scope in any ASCII case.
#[test]
fn the_class_name_of_a_scope_compares_in_any_case() {
    let (groups, report) = run(vec![matched("CP_MATCH", "cp", "")]);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].members, ["CP_D_P", "CP_D_N"]);
    assert!(with_code(&report, "pcb.length_rule_not_carried").is_empty());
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
        rule(
            "RULEKIND=MatchedLengths|ENABLED=FALSE|\
             SCOPE1EXPRESSION=InDifferentialPairClass('CP')|SCOPE2EXPRESSION=All|\
             TOLERANCE=10mil",
        ),
        rule(
            "RULEKIND=MatchedLengths|NAME=ODD|ENABLED=MAYBE|\
             SCOPE1EXPRESSION=InDifferentialPairClass('CP')|SCOPE2EXPRESSION=All|\
             TOLERANCE=10mil",
        ),
        matched("EMPTY", "EMPTY", ""),
        rule(
            "RULEKIND=MatchedLengths|NAME=NEG|ENABLED=TRUE|\
             SCOPE1EXPRESSION=InDifferentialPairClass('CP')|SCOPE2EXPRESSION=All|\
             TOLERANCE=-1mil",
        ),
    ];
    let mut doc = board_with(rules);
    doc.classes.classes.push(missing);
    doc.classes.classes.push(pair_class("EMPTY", &[]));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(board.options.length_groups.is_empty());
    let lines = with_code(&report, "pcb.length_rule_not_carried");
    let named: Vec<(&str, &str)> = (lines.iter())
        .map(|i| {
            (
                i.detail["rule"].as_str().unwrap(),
                i.detail["why"].as_str().unwrap(),
            )
        })
        .collect();
    let rules: Vec<&str> = named.iter().map(|(r, _)| *r).collect();
    assert_eq!(
        rules,
        [
            "NETS",
            "TWO",
            "GHOSTS",
            "NOTOL",
            "OFF",
            "MatchedLengths6",
            "ODD",
            "EMPTY",
            "NEG"
        ]
    );
    let why = |rule: &str| named.iter().find(|(r, _)| *r == rule).unwrap().1;
    assert_eq!(why("OFF"), "it is not enabled");
    assert_eq!(why("ODD"), "its ENABLED does not read as true or false");
    assert_eq!(why("EMPTY"), "its class EMPTY has no net");
    assert_eq!(why("NEG"), "its TOLERANCE is negative");
    assert!(with_code(&report, "pcb.length_rule_renamed").is_empty());
}

/// Classes or pairs that do not read leave every rule's pairs unknown:
/// not imported, the pairs' fault named.
#[test]
fn unread_classes_or_pairs_leave_a_rule_not_imported() {
    let mut doc = board_with(vec![matched("USB_MATCH", "USB", "")]);
    doc.classes.unread = true;
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    let lines = with_code(&report, "pcb.length_rule_not_carried");
    assert_eq!(lines[0].detail["why"], "the board's classes do not read");

    let mut doc = board_with(vec![matched("USB_MATCH", "USB", "")]);
    doc.diff_pairs.unread = true;
    doc.diff_pairs.error = Some("cut short".into());
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(board.options.length_groups.is_empty());
    let lines = with_code(&report, "pcb.length_rule_not_carried");
    assert_eq!(
        lines[0].detail["why"],
        "the board's differential pairs do not read (cut short)"
    );
}

/// A pair with a blank net name is said per pair; with a pair whose two
/// names are one net, or one net left, the class has fewer than two
/// distinct nets and no group is built.
#[test]
fn a_blank_or_repeated_pair_net_is_said_and_leaves_too_few_nets() {
    let half = DiffPair {
        name: "HALF_D".into(),
        positive: "H_P".into(),
        negative: " ".into(),
    };
    let same = DiffPair {
        name: "SAME_D".into(),
        positive: "S".into(),
        negative: "S".into(),
    };
    let mut doc = board_with(vec![
        matched("HALF", "HALF", ""),
        matched("SAME", "SAME", ""),
    ]);
    doc.diff_pairs.pairs.extend([half, same]);
    doc.nets.extend(["H_P".to_string(), "S".to_string()]);
    doc.classes.classes.push(pair_class("HALF", &["HALF_D"]));
    doc.classes.classes.push(pair_class("SAME", &["SAME_D"]));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(board.options.length_groups.is_empty());
    let missing = with_code(&report, "pcb.length_rule_pair_net_missing");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].detail["pair"], "HALF_D");
    assert_eq!(missing[0].detail["side"], "negative");
    let lines = with_code(&report, "pcb.length_rule_not_carried");
    let whys: Vec<&str> = lines
        .iter()
        .map(|i| i.detail["why"].as_str().unwrap())
        .collect();
    assert_eq!(
        whys,
        [
            "its class has fewer than two distinct nets",
            "its class has fewer than two distinct nets"
        ]
    );
}

/// #107 review: a pair net with an overline is a member under the name the
/// board writes for it, so the group's skew is checked on that net; a pair
/// net the board does not have is said and left out; pair names compare in
/// any ASCII case.
#[test]
fn members_are_the_board_nets_a_pair_names() {
    let rst = DiffPair {
        name: "RST_D".into(),
        positive: "RST\\".into(),
        negative: "GONE".into(),
    };
    let mut doc = board_with(vec![matched("RST", "RST", "")]);
    doc.diff_pairs.pairs.push(rst);
    doc.nets.push("RST\\".into());
    doc.classes
        .classes
        .push(pair_class("RST", &["rst_d", "CP_D"]));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let written = crate::overline::name("RST\\");
    assert_ne!(written, "RST\\");
    assert!(board.nets.iter().any(|n| n.name == written));
    let group = &board.options.length_groups[0];
    assert_eq!(group.members, [written.as_str(), "CP_D_P", "CP_D_N"]);
    let missing = with_code(&report, "pcb.length_rule_pair_net_missing");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].detail["side"], "negative");
    assert_eq!(
        missing[0].detail["why"],
        "names negative net GONE, which the board does not have"
    );
}

/// A rule whose nets are all in an earlier group builds no group and
/// takes no name.
#[test]
fn a_rule_left_with_no_net_of_its_own_is_not_imported() {
    let (groups, report) = run(vec![
        matched("ALL", "All Differential Pairs", ""),
        matched("ALL", "CP", ""),
    ]);
    assert_eq!(groups.len(), 1);
    let lines = with_code(&report, "pcb.length_rule_not_carried");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].detail["why"], "every net is in an earlier group");
    assert!(with_code(&report, "pcb.length_rule_renamed").is_empty());
    assert!(with_code(&report, "pcb.length_rule_net_shared").is_empty());
}

/// A matched-length rule over the net class `class` (#163).
fn class_matched(name: &str, class: &str, extra: &str) -> Rule {
    rule(&format!(
        "RULEKIND=MatchedLengths|NAME={name}|ENABLED=TRUE|PRIORITY=1|\
         SCOPE1EXPRESSION=InNetClass('{class}')|SCOPE2EXPRESSION=All|\
         TOLERANCE=10mil{extra}"
    ))
}

fn net_class(name: &str, members: &[&str]) -> Class {
    Class {
        name: name.into(),
        kind: altium_format::pcb_classes::NET_CLASS,
        members: members.iter().map(|m| m.to_string()).collect(),
        superclass: false,
    }
}

/// [`board_with`] plus the net classes EMMC (CP_D_P, CP_D_N, GHOST_NET,
/// which the board lacks) and the built-in all-nets one.
fn class_board(rules: Vec<Rule>) -> (Vec<LengthGroup>, Report) {
    let mut doc = board_with(rules);
    doc.classes
        .classes
        .push(net_class("EMMC", &["CP_D_P", "CP_D_N", "GHOST_NET"]));
    doc.classes.classes.push(Class {
        superclass: true,
        ..net_class("All Nets", &[])
    });
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    (board.options.length_groups, report)
}

/// #163: a rule over a net class becomes one skew group of the class's
/// nets, in the class's order, the class name in any case; a member the
/// board lacks is left out and said once with the rule.
#[test]
fn a_net_class_rule_becomes_a_group_of_the_class_nets() {
    let (groups, report) = class_board(vec![class_matched("EMMC_MATCH", "emmc", "")]);
    assert_eq!(groups.len(), 1);
    let g = &groups[0];
    assert_eq!(g.name, "EMMC_MATCH");
    assert_eq!(g.members, ["CP_D_P", "CP_D_N"]);
    assert_eq!(g.skew_mm, Some(0.254));
    assert!(!g.has_target());
    assert!(with_code(&report, "pcb.length_rule_not_carried").is_empty());
    let missing = with_code(&report, "pcb.length_rule_class_net_missing");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].detail["nets"], serde_json::json!(["GHOST_NET"]));
}

/// #163 review: class members match board nets in any ASCII case, as the
/// class scopes do, and the group keeps the board's spelling.
#[test]
fn net_class_members_match_board_nets_in_any_case() {
    let mut doc = board_with(vec![class_matched("CASE", "LOWER", "")]);
    doc.classes
        .classes
        .push(net_class("LOWER", &["cp_d_p", "Cp_D_n"]));
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let groups = board.options.length_groups;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].members, ["CP_D_P", "CP_D_N"]);
    assert!(with_code(&report, "pcb.length_rule_class_net_missing").is_empty());
}

/// #163: the built-in all-nets class takes every board net; the pair
/// flags do not split a net class rule into pairs (it has none), and a
/// TRUE one is said as not modelled.
#[test]
fn a_net_class_rule_is_one_group_and_the_all_nets_class_takes_every_net() {
    let flags = "|CHECKNETSINDIFFPAIR=TRUE";
    let (groups, report) = class_board(vec![class_matched("ALL", "All Nets", flags)]);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].members.len(), 6);
    assert_eq!(with_code(&report, "pcb.length_rule_flags").len(), 1);
}

/// #163: a net class the board lacks, or a second scope other than All,
/// leaves the rule not imported, with why.
#[test]
fn a_net_class_rule_that_cannot_be_a_group_is_reported() {
    let second = rule(
        "RULEKIND=MatchedLengths|NAME=TWO|ENABLED=TRUE|\
         SCOPE1EXPRESSION=InNetClass('EMMC')|SCOPE2EXPRESSION=InNet('X')|TOLERANCE=10mil",
    );
    let (groups, report) = class_board(vec![class_matched("NONE", "SDIO", ""), second]);
    assert!(groups.is_empty());
    let whys: Vec<&str> = with_code(&report, "pcb.length_rule_not_carried")
        .iter()
        .map(|i| i.detail["why"].as_str().unwrap())
        .collect();
    assert_eq!(
        whys,
        [
            "the board has no net class SDIO",
            "its second scope \"InNet('X')\" is not All"
        ]
    );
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
/// count; the mask, paste, matched-length, clearance, width, via, hole
/// size, spacing and height kinds are not.
#[test]
fn other_rule_kinds_are_reported_once_per_kind() {
    let (_, report) = run(vec![
        rule("RULEKIND=RoutingCorners|NAME=A|ENABLED=TRUE"),
        rule("RULEKIND=RoutingCorners|NAME=B|ENABLED=TRUE"),
        // Kinds compare in any case, as `is_kind` does.
        rule("RULEKIND= routingcorners |NAME=C|ENABLED=TRUE"),
        // Read since #155.
        rule("RULEKIND=Clearance|NAME=G|ENABLED=TRUE"),
        rule("RULEKIND=Width|NAME=W|ENABLED=TRUE"),
        rule("RULEKIND=RoutingVias|NAME=V|ENABLED=TRUE"),
        rule("RULEKIND=MaxMinHoleSize|NAME=H|ENABLED=TRUE"),
        rule("RULEKIND=Height|NAME=T|ENABLED=TRUE"),
        rule("RULEKIND=HoleToHoleClearance|NAME=D|ENABLED=TRUE"),
        rule("RULEKIND=MinimumSolderMaskSliver|NAME=S|ENABLED=TRUE"),
        rule("RULEKIND=SilkToSilkClearance|NAME=L|ENABLED=TRUE"),
        rule("RULEKIND=ComponentClearance|NAME=P|ENABLED=TRUE"),
        // A record with no kind is said too.
        rule("NAME=K|ENABLED=TRUE"),
        rule("RULEKIND=SolderMaskExpansion|NAME=M|ENABLED=TRUE|SCOPE1EXPRESSION=All"),
        matched("USB_MATCH", "USB", ""),
    ]);
    let kinds: Vec<(String, u64)> = (with_code(&report, "pcb.rule_kind_not_imported").iter())
        .map(|i| {
            let kind = i.detail["rule_kind"].as_str().unwrap().to_owned();
            (kind, i.detail["count"].as_u64().unwrap())
        })
        .collect();
    assert_eq!(
        kinds,
        [("(none)".to_owned(), 1), ("RoutingCorners".to_owned(), 3)]
    );
}
