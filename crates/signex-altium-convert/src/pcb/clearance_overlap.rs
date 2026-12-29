//! Where Signex reads the kept clearance rules differently from the source
//! (#155). The source applies, to a pair of objects, the first rule by
//! priority that covers the pair. Signex takes, on each side of the pair,
//! the most specific rule for that side's net (its own net, then a pair of
//! classes, then a class) and keeps the larger side; and it gives a net in
//! more than one class the class the project lists first. Each pair of
//! nets is read both ways; nets that both read alike are compared once.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::{Kept, MAX_CLEARANCE_MM, Names, Plan, Shape, length, same_mm};

/// The most ways of reading the nets that are compared.
const MAX_WAYS: usize = 512;

/// How one net reads against the kept rules.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Read {
    /// Per kept rule: the net is its net, or in its (first) class.
    first_side: Vec<bool>,
    /// Per kept rule: the net is in its second class.
    second_side: Vec<bool>,
    /// The class Signex gives the net: its place in the project's list.
    class: Option<usize>,
}

/// The nets a rule covers, folded; `None` for the whole board.
fn covered(shape: &Shape, names: &Names) -> Option<BTreeSet<String>> {
    let class = |c: &str| names.members(c).iter().cloned().collect::<BTreeSet<_>>();
    match shape {
        Shape::Board => None,
        Shape::Net(n) => Some(BTreeSet::from([n.to_ascii_lowercase()])),
        Shape::Class(c) => Some(class(c)),
        Shape::ClassPair(a, b) => Some(class(a).union(&class(b)).cloned().collect()),
    }
}

/// Whether two rules cover copper of a net in common.
pub(super) fn overlaps(a: &Shape, b: &Shape, names: &Names) -> bool {
    match (covered(a, names), covered(b, names)) {
        (Some(x), Some(y)) => !x.is_disjoint(&y),
        _ => true,
    }
}

fn class_place(names: &Names, class: &str) -> Option<usize> {
    let key = class.to_ascii_lowercase();
    names.order.iter().position(|c| *c == key)
}

/// Each way a net reads, with up to two of the board's nets that read so;
/// `""` stands for copper of no net, which no rule names.
fn reads(kept: &[Kept], names: &Names) -> BTreeMap<Read, Vec<String>> {
    let members = |c: &str| names.members(c).iter().cloned().collect::<BTreeSet<_>>();
    let sides: Vec<(BTreeSet<String>, BTreeSet<String>)> = (kept.iter())
        .map(|k| match &k.shape {
            Shape::Board => (BTreeSet::new(), BTreeSet::new()),
            Shape::Net(n) => (BTreeSet::from([n.to_ascii_lowercase()]), BTreeSet::new()),
            Shape::Class(c) => (members(c), BTreeSet::new()),
            Shape::ClassPair(a, b) => (members(a), members(b)),
        })
        .collect();
    let mut first: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, c) in names.order.iter().enumerate() {
        for m in &names.classes[c].1 {
            first.entry(m.as_str()).or_insert(i);
        }
    }
    let mut out: BTreeMap<Read, Vec<String>> = BTreeMap::new();
    for net in names.nets.values().map(String::as_str).chain([""]) {
        let folded = net.to_ascii_lowercase();
        let read = Read {
            first_side: sides.iter().map(|s| s.0.contains(&folded)).collect(),
            second_side: sides.iter().map(|s| s.1.contains(&folded)).collect(),
            class: first.get(folded.as_str()).copied(),
        };
        let nets = out.entry(read).or_default();
        if nets.len() < 2 {
            nets.push(net.to_string());
        }
    }
    out
}

/// The kept rule the source applies between nets `a` and `b`; `None` for
/// the board's.
fn source_rule(kept: &[Kept], a: &Read, b: &Read) -> Option<usize> {
    (0..kept.len()).find(|&k| match kept[k].shape {
        Shape::Board => true,
        Shape::ClassPair(..) => {
            (a.first_side[k] && b.second_side[k]) || (a.second_side[k] && b.first_side[k])
        }
        Shape::Net(_) | Shape::Class(_) => a.first_side[k] || b.first_side[k],
    })
}

/// The written rule Signex takes on side `s` against side `o`; `None` for
/// the board's. `places` holds each rule's classes by their place in the
/// project's list. A pair of classes covers a side in either order, as
/// Signex resolves it (`signex-drc`, `ScopedRule::covers_partner`).
fn signex_side(
    kept: &[Kept],
    places: &[(Option<usize>, Option<usize>)],
    s: &Read,
    o: &Read,
) -> Option<usize> {
    let pick = |fits: &dyn Fn(usize) -> bool| {
        (0..kept.len()).find(|&k| kept[k].gap <= MAX_CLEARANCE_MM && fits(k))
    };
    let own = s.class.is_some();
    pick(&|k| matches!(kept[k].shape, Shape::Net(_)) && s.first_side[k])
        .or_else(|| {
            pick(&|k| {
                matches!(kept[k].shape, Shape::ClassPair(..))
                    && own
                    && (places[k] == (s.class, o.class) || places[k] == (o.class, s.class))
            })
        })
        .or_else(|| {
            pick(&|k| matches!(kept[k].shape, Shape::Class(_)) && own && places[k].0 == s.class)
        })
}

/// The name of kept rule `k`, else of the board-wide rule; `None` for the
/// board setup's own value.
fn rule_name<'a>(
    kept: &'a [Kept],
    board_rule: Option<&'a str>,
    k: Option<usize>,
) -> Option<&'a str> {
    k.map_or(board_rule, |k| Some(kept[k].rule.as_str()))
}

fn shown_rule(name: Option<&str>) -> String {
    name.map_or("the board setup's clearance".to_string(), |n| {
        format!("clearance rule {n}")
    })
}

/// Say where, between two nets, Signex asks more or less than the source
/// applies: once per pair of the rule the source applies and the rule
/// Signex applies, with one pair of nets for an example. `kept` is highest
/// priority first; `board` is the board's clearance, from the board-wide
/// rule `board_rule` if there is one.
pub(super) fn compare(
    plan: &mut Plan,
    kept: &[Kept],
    names: &Names,
    board: f64,
    board_rule: Option<&str>,
) {
    if kept.is_empty() {
        return;
    }
    let places: Vec<(Option<usize>, Option<usize>)> = (kept.iter())
        .map(|k| match &k.shape {
            Shape::Class(c) => (class_place(names, c), None),
            Shape::ClassPair(a, b) => (class_place(names, a), class_place(names, b)),
            Shape::Board | Shape::Net(_) => (None, None),
        })
        .collect();
    let groups = reads(kept, names);
    // Every pair of ways is read against every rule: past the cap that is
    // too slow for one import, so it is said and left.
    if groups.len() > MAX_WAYS {
        plan.note(
            "pcb.clearance_reading_skipped",
            format!(
                "the board's nets read the clearance rules in {} ways, more than {MAX_WAYS}; where Signex reads them apart from the source is not compared",
                groups.len()
            ),
            json!({ "ways": groups.len() }),
        );
        return;
    }
    let reps: Vec<(&Read, &str)> = (groups.iter()).map(|(r, n)| (r, n[0].as_str())).collect();
    let mut pairs = Vec::new();
    for (i, a) in reps.iter().enumerate() {
        for b in &reps[i + 1..] {
            pairs.push((*a, *b));
        }
    }
    for (r, n) in groups.iter().filter(|(_, n)| n.len() == 2) {
        pairs.push(((r, n[0].as_str()), (r, n[1].as_str())));
    }
    let value = |k: Option<usize>| k.map_or(board, |k| kept[k].gap);
    // (rule the source applies, rule Signex applies) -> their values and
    // one pair of nets for an example.
    type Found<'a> = BTreeMap<(Option<usize>, Option<usize>), (f64, f64, [&'a str; 2])>;
    let mut found: Found = BTreeMap::new();
    for ((ra, na), (rb, nb)) in pairs {
        let source = source_rule(kept, ra, rb);
        let sa = signex_side(kept, &places, ra, rb);
        let sb = signex_side(kept, &places, rb, ra);
        let signex = if value(sa) >= value(sb) { sa } else { sb };
        if !same_mm(value(source), value(signex)) {
            (found.entry((source, signex))).or_insert((value(source), value(signex), [na, nb]));
        }
    }
    let shown = |n: &str| {
        if n.is_empty() {
            "copper of no net".to_string()
        } else {
            format!("net {n}")
        }
    };
    for ((source, signex), (source_mm, signex_mm, nets)) in found {
        let (code, word) = if signex_mm > source_mm {
            ("pcb.clearance_rule_stricter", "more")
        } else {
            ("pcb.clearance_rule_looser", "less")
        };
        let source = rule_name(kept, board_rule, source);
        let signex = rule_name(kept, board_rule, signex);
        plan.note(
            code,
            format!(
                "between {} and {} the source applies {} ({} mm) and Signex applies {}, asking {word}: {} mm",
                shown(nets[0]),
                shown(nets[1]),
                shown_rule(source),
                length(source_mm),
                shown_rule(signex),
                length(signex_mm)
            ),
            json!({ "rule": source, "signex_rule": signex, "source_mm": source_mm, "signex_mm": signex_mm, "nets": nets }),
        );
    }
}

/// Say the nets of a kept class rule that are also in a class the project
/// lists before it: Signex gives them that class's rules.
pub(super) fn report_class_overlap(plan: &mut Plan, kept: &Kept, names: &Names) {
    let mut classes: Vec<&String> = match &kept.shape {
        Shape::Class(c) => vec![c],
        Shape::ClassPair(a, b) => vec![a, b],
        Shape::Board | Shape::Net(_) => return,
    };
    classes.dedup();
    // Members are folded; say them by the board's names.
    let shown: BTreeMap<String, &String> = (names.nets.values())
        .map(|n| (n.to_ascii_lowercase(), n))
        .collect();
    for class in classes {
        let Some(at) = class_place(names, class) else {
            continue;
        };
        let own: BTreeSet<&String> = names.members(class).iter().collect();
        for earlier in &names.order[..at] {
            let nets: Vec<&String> = (names.members(earlier).iter())
                .filter(|n| own.contains(n))
                .map(|n| shown.get(n).copied().unwrap_or(n))
                .collect();
            if nets.is_empty() {
                continue;
            }
            let earlier = &names.classes[earlier].0;
            plan.note(
                "pcb.clearance_class_overlap",
                format!(
                    "clearance rule {}: nets of class {class} are also in class {earlier}, listed before it, so Signex gives them {earlier}'s class rules",
                    kept.rule
                ),
                json!({ "rule": kept.rule, "class": class, "earlier": earlier, "nets": nets }),
            );
        }
    }
}
