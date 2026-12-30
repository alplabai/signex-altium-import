//! Where Signex reads the kept width, via and hole rules differently from
//! the source (#155). The source applies to an object the first rule by
//! priority that covers its net, with all of that rule's limits. Signex
//! takes each limit apart from the most specific written rule that sets it
//! (the net's own, then its class, the first the project lists, then the
//! board-wide one; a rule's line for one layer above its own line), the
//! strictest among equals (`signex-drc`, `UserRule::wins_over`). Each way
//! a net reads is compared on each layer a rule names, and elsewhere.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::{Kept, Kind, Limit, Names, Plan, Shape, length, same_mm};

/// How one net reads against the kept rules.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct NetRead {
    /// Per kept rule: whether it covers the net in the source.
    covers: Vec<bool>,
    /// The class Signex gives the net: its place in the project's list.
    class: Option<usize>,
}

fn class_place(names: &Names, class: &str) -> Option<usize> {
    let key = class.to_ascii_lowercase();
    names.order.iter().position(|c| *c == key)
}

/// Each way a net reads, with one of the board's nets that reads so; `""`
/// stands for copper of no net.
fn reads(kept: &[Kept], names: &Names) -> BTreeMap<NetRead, String> {
    let mut first: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, c) in names.order.iter().enumerate() {
        for m in &names.classes[c].1 {
            first.entry(m.as_str()).or_insert(i);
        }
    }
    let mut out = BTreeMap::new();
    for net in names.nets.values().map(String::as_str).chain([""]) {
        let folded = net.to_ascii_lowercase();
        let covers = (kept.iter())
            .map(|k| match &k.shape {
                Shape::Board => true,
                Shape::Net(n) => n.eq_ignore_ascii_case(net),
                Shape::Class(c) => names.members(c).contains(&folded),
                Shape::ClassPair(..) => false,
            })
            .collect();
        let read = NetRead {
            covers,
            class: first.get(folded.as_str()).copied(),
        };
        out.entry(read).or_insert_with(|| net.to_string());
    }
    out
}

/// The value of limit `key` in `limits`.
fn value_of(limits: &[Limit], key: (&str, bool)) -> Option<f64> {
    (limits.iter())
        .find(|l| (l.field, l.at_most) == key)
        .map(|l| l.mm)
}

/// Whether `a` asks more than `b` of a limit that is a maximum or not.
fn stricter(at_most: bool, a: f64, b: f64) -> bool {
    !same_mm(a, b) && if at_most { a < b } else { a > b }
}

/// The written rule Signex takes for limit `key` of a net read `net` on
/// `layer`, with its value.
fn signex_limit(
    kept: &[Kept],
    places: &[Option<usize>],
    net: &NetRead,
    layer: Option<&str>,
    key: (&str, bool),
) -> Option<(usize, f64)> {
    let mut best: Option<((u8, u8), usize, f64)> = None;
    for (k, rule) in kept.iter().enumerate() {
        let scope = match &rule.shape {
            Shape::Board => 0,
            Shape::Class(_) if net.class.is_some() && places[k] == net.class => 2,
            Shape::Net(_) if net.covers[k] => 3,
            _ => continue,
        };
        if rule.read.held_apart() {
            continue;
        }
        let own = value_of(&rule.read.limits, key).map(|v| ((scope, 0), v));
        let on_layer = (rule.read.layers.iter())
            .find(|(t, _)| Some(t.as_str()) == layer)
            .and_then(|(_, limits)| value_of(limits, key))
            .map(|v| ((scope, 1), v));
        for (rank, v) in own.into_iter().chain(on_layer) {
            let wins =
                best.is_none_or(|(r, _, held)| rank > r || (rank == r && stricter(key.1, v, held)));
            if wins {
                best = Some((rank, k, v));
            }
        }
    }
    best.map(|(_, k, v)| (k, v))
}

fn shown(field: &str, at_most: bool, v: Option<f64>) -> String {
    let op = if at_most { "<=" } else { ">=" };
    v.map_or("no limit".to_string(), |mm| {
        format!("{field} {op} {}mm", length(mm))
    })
}

/// Say where Signex asks more or less of an object than the source
/// applies: once per limit, rule the source applies and rule Signex
/// applies, with one net and layer for an example. `kept` is highest
/// priority first.
pub(super) fn compare(plan: &mut Plan, kind: Kind, kept: &[Kept], names: &Names) {
    if kept.is_empty() {
        return;
    }
    let places: Vec<Option<usize>> = (kept.iter())
        .map(|k| match &k.shape {
            Shape::Class(c) => class_place(names, c),
            _ => None,
        })
        .collect();
    let mut keys: BTreeSet<(&str, bool)> = BTreeSet::new();
    let mut layers: BTreeSet<Option<&str>> = BTreeSet::from([None]);
    for k in kept {
        keys.extend(k.read.limits.iter().map(|l| (l.field, l.at_most)));
        for (token, limits) in &k.read.layers {
            layers.insert(Some(token.as_str()));
            keys.extend(limits.iter().map(|l| (l.field, l.at_most)));
        }
    }
    type Found<'a> = BTreeMap<
        ((&'a str, bool), Option<usize>, Option<usize>),
        (Option<f64>, Option<f64>, &'a str, Option<&'a str>),
    >;
    let mut found: Found = BTreeMap::new();
    // (limit, source percent rule, rule Signex applies) -> one net for an
    // example.
    type Percent<'a> = BTreeMap<((&'a str, bool), usize, Option<usize>), &'a str>;
    let mut percent: Percent = BTreeMap::new();
    let groups = reads(kept, names);
    for (net, example) in &groups {
        let Some(source) = net.covers.iter().position(|c| *c) else {
            continue;
        };
        if kept[source].read.held_apart() {
            // The source checks these nets in percent (or in a mode that
            // does not read), which Signex has no field for; Signex takes
            // the next absolute rule, if any.
            for &key in &keys {
                let sig = signex_limit(kept, &places, net, None, key).map(|s| s.0);
                (percent.entry((key, source, sig))).or_insert(example.as_str());
            }
            continue;
        }
        for &layer in &layers {
            for &key in &keys {
                let src = value_of(kept[source].read.on(layer), key);
                // A limit written as 0 is known to be no limit. One the
                // source rule does not hold otherwise has no known value
                // (a via rule's missing size; a value that does not read;
                // a width rule refused for its minimum above its maximum),
                // each said apart.
                if src.is_none() && !kept[source].read.written_zero(layer, key) {
                    continue;
                }
                let sig = signex_limit(kept, &places, net, layer, key);
                let same = match (src, sig) {
                    (None, None) => true,
                    (Some(a), Some((_, b))) => same_mm(a, b),
                    _ => false,
                };
                if same {
                    continue;
                }
                (found.entry((key, Some(source), sig.map(|s| s.0)))).or_insert((
                    src,
                    sig.map(|s| s.1),
                    example.as_str(),
                    layer,
                ));
            }
        }
    }
    let rule = |k: Option<usize>| k.map(|k| kept[k].rule.as_str());
    for ((key, source, signex), net) in percent {
        let at = if net.is_empty() {
            "copper of no net".to_string()
        } else {
            format!("net {net}")
        };
        let limit = format!("{} {}", key.0, if key.1 { "<=" } else { ">=" });
        let how = if kept[source].read.percent {
            "in percent of the land"
        } else {
            "whose ABSOLUTEVALUES does not read"
        };
        plan.note(
            "pcb.hole_rule_percent_replaced",
            format!(
                "hole size rules: for {at} the source applies rule {} {how}, and Signex takes {limit} from {}",
                kept[source].rule,
                rule(signex).map_or("no rule".to_string(), |r| format!("rule {r}")),
            ),
            json!({ "limit": limit, "rule": kept[source].rule, "signex_rule": rule(signex), "net": net }),
        );
    }
    for ((key, source, signex), (src, sig, net, layer)) in found {
        let more = match (src, sig) {
            (Some(a), Some(b)) => stricter(key.1, b, a),
            (None, Some(_)) => true,
            _ => false,
        };
        let (code, word) = if more {
            ("pcb.rule_stricter", "more")
        } else {
            ("pcb.rule_looser", "less")
        };
        let at = if net.is_empty() {
            "copper of no net".to_string()
        } else {
            format!("net {net}")
        };
        let on = layer.map_or(String::new(), |t| format!(" on {t}"));
        plan.note(
            code,
            format!(
                "{} rules: for {at}{on} the source applies rule {} ({}) and Signex applies {}, asking {word} ({})",
                kind.word(),
                rule(source).unwrap_or(""),
                shown(key.0, key.1, src),
                rule(signex).map_or("no rule".to_string(), |r| format!("rule {r}")),
                shown(key.0, key.1, sig),
            ),
            json!({
                "rule_kind": kind.rule_kind(),
                "limit": format!("{} {}", key.0, if key.1 { "<=" } else { ">=" }),
                "rule": rule(source),
                "signex_rule": rule(signex),
                "source_mm": src,
                "signex_mm": sig,
                "net": net,
                "layer": layer,
            }),
        );
    }
}
