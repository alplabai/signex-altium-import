use super::*;
use altium_format::Params;

const KIND: &str = "SolderMaskExpansion";

fn rule(fields: &str) -> Rule {
    let text = format!("|RULEKIND={KIND}|{fields}|");
    Rule {
        number: 13,
        params: Params::parse(text.as_bytes()),
    }
}

fn gnd_pad() -> PadFacts {
    PadFacts {
        via: false,
        net: Some(Some("GND".into())),
        owner: Owner::Placed(Some("U1".into()), Some("SOT23".into())),
        class: Some(LayerClass::Signal),
        position: Position::Top,
        classes: [None, None, None],
    }
}

fn choice(rules: &[Rule], f: &PadFacts) -> (Choice, Report) {
    let mut report = Report::default();
    let mut c = RuleChoice::new(rules, KIND, "solder_mask");
    let chosen = c.choose(f);
    c.report_skips(&mut report);
    (chosen, report)
}

fn reasons(report: &Report) -> Vec<String> {
    (report.items().iter())
        .filter(|i| i.code == "pcb.rule_scope_skipped")
        .map(|i| {
            let field = |k: &str| i.detail[k].as_str().unwrap_or("").to_string();
            format!("{}:{}", field("rule"), field("reason"))
        })
        .collect()
}

/// The first rule in ascending priority whose scope holds wins; ties keep
/// the saved order; a priority is truncated.
#[test]
fn the_highest_priority_matching_rule_wins() {
    let rules = [
        rule("NAME=All|ENABLED=TRUE|PRIORITY=3|SCOPE1EXPRESSION=All"),
        rule("NAME=Gnd|ENABLED=TRUE|PRIORITY=2.9|SCOPE1EXPRESSION=InNet('GND')"),
        rule("NAME=Gnd2|ENABLED=TRUE|PRIORITY=2|SCOPE1EXPRESSION=InNet('GND')"),
    ];
    assert_eq!(choice(&rules, &gnd_pad()).0, Choice::Rule(1));
    let vcc = PadFacts {
        net: Some(Some("VCC".into())),
        ..gnd_pad()
    };
    assert_eq!(choice(&rules, &vcc).0, Choice::Rule(0));
}

/// A disabled rule is dropped quietly; one whose ENABLED or PRIORITY does
/// not read is left out, said once.
#[test]
fn disabled_and_unreadable_rules_are_left_out() {
    let rules = [
        rule("NAME=Off|ENABLED=no|PRIORITY=1|SCOPE1EXPRESSION=All"),
        rule("NAME=Odd|ENABLED=maybe|PRIORITY=1|SCOPE1EXPRESSION=All"),
        rule("NAME=NoPri|ENABLED=Yes|SCOPE1EXPRESSION=All"),
        rule("NAME=Zero|ENABLED=T|PRIORITY=0|SCOPE1EXPRESSION=All"),
        rule("NAME=Last|ENABLED=1|PRIORITY=9|SCOPE1EXPRESSION=IsVia"),
    ];
    // A rule whose ENABLED or PRIORITY does not read may apply (first,
    // when its priority is not known): a skip, so nothing matching after
    // it leaves the pad undecided, not the default.
    let (chosen, report) = choice(&rules, &gnd_pad());
    assert_eq!(chosen, Choice::Undecided);
    assert_eq!(reasons(&report), ["NoPri:field", "Zero:field", "Odd:field"]);
    // A match before such a rule stands.
    let first = rule("NAME=First|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=All");
    let odd = rule("NAME=Odd|ENABLED=maybe|PRIORITY=2|SCOPE1EXPRESSION=All");
    assert_eq!(choice(&[first, odd], &gnd_pad()).0, Choice::Rule(0));
}

/// A skip before a match leaves the pad undecided; so does nothing
/// matching after a skip. Only nothing matching and nothing skipped takes
/// the default. Each skipped rule is said once.
#[test]
fn a_skip_leaves_the_choice_undecided() {
    let narrow = rule("NAME=Class|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=InNetClass('Power')");
    let all = rule("NAME=All|ENABLED=TRUE|PRIORITY=2|SCOPE1EXPRESSION=All");
    let (chosen, report) = choice(&[narrow.clone(), all], &gnd_pad());
    assert_eq!(chosen, Choice::Undecided);
    assert_eq!(reasons(&report), ["Class:unresolved"]);
    let via_only = rule("NAME=Via|ENABLED=TRUE|PRIORITY=2|SCOPE1EXPRESSION=IsVia");
    let after_skip = choice(&[narrow, via_only.clone()], &gnd_pad()).0;
    assert_eq!(after_skip, Choice::Undecided);
    assert_eq!(choice(&[via_only], &gnd_pad()).0, Choice::Default);
}

/// A scope that does not parse, is outside the subset, is missing or is
/// quoted is skipped, said once even with many pads; a skip after the
/// match does not matter.
#[test]
fn bad_scopes_are_skipped_once_per_rule() {
    let all = rule("NAME=All|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION=All");
    let rules = [
        all,
        rule("NAME=Syn|ENABLED=TRUE|PRIORITY=2|SCOPE1EXPRESSION=IsPad and"),
        rule("NAME=Cmp|ENABLED=TRUE|PRIORITY=3|SCOPE1EXPRESSION=IsPad and Net = 'GND'"),
        rule("NAME=Empty|ENABLED=TRUE|PRIORITY=4"),
        rule("NAME=Quoted|ENABLED=TRUE|PRIORITY=5|SCOPE1EXPRESSION='All'"),
    ];
    let mut report = Report::default();
    let mut c = RuleChoice::new(&rules, KIND, "solder_mask");
    for _ in 0..3 {
        assert_eq!(c.choose(&gnd_pad()), Choice::Rule(0));
    }
    c.report_skips(&mut report);
    let want = ["Syn:syntax", "Cmp:unsupported", "Empty:syntax"];
    assert_eq!(reasons(&report)[..3], want);
    assert_eq!(reasons(&report)[3..], ["Quoted:unsupported"]);
}

/// The kind is compared trimmed and case-folded; `all` is read without
/// parsing, in any case and spacing.
#[test]
fn kinds_and_the_all_scope_fold() {
    let r = Rule {
        number: 13,
        params: Params::parse(b"|RULEKIND= soldermaskexpansion |NAME=A|ENABLED=TRUE|PRIORITY=1|SCOPE1EXPRESSION= aLL |"),
    };
    assert_eq!(choice(&[r], &gnd_pad()).0, Choice::Rule(0));
}

#[test]
fn a_pad_s_layer_facts() {
    use LayerClass::{MultiLayer, NonCopper, Plane, Signal};
    for (layer, class, position) in [
        (Layer::MULTI_LAYER, Some(MultiLayer), Position::MultiLayer),
        (Layer(5), Some(Signal), Position::Mid),
        (Layer(40), Some(Plane), Position::Other),
        (Layer::TOP_OVERLAY, Some(NonCopper), Position::Silkscreen),
        (Layer::TOP_PASTE, Some(NonCopper), Position::Other),
        (Layer(200), None, Position::Other),
        // #80: Mechanical 24 by saved id.
        (Layer::mechanical_n(24), Some(NonCopper), Position::Other),
        // #82: Mid 31 and Plane 17 by saved id.
        (Layer(0x0100_0020), Some(Signal), Position::Mid),
        (Layer(0x0101_0011), Some(Plane), Position::Other),
    ] {
        assert_eq!(layer_facts(layer), (class, position), "{layer:?}");
    }
}
