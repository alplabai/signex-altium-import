//! Schematic parameter sets (`RECORD=43`, #78): each set becomes a
//! directive at its foot. A pair set (`DifferentialPair=True`) becomes a
//! Differential Pair; the source puts one on each half of a pair, and
//! Signex lists a pair once per directive, so the two are merged into one
//! at the positive half's set. A set with a `ClassName` becomes a Net
//! Parameters directive, or, on a blanket's outline, gives the blanket its
//! class (inferred: nothing in the file links them). Design note:
//! `docs/CONVERSION.md`, "Parameter sets".

use altium_format::sch::{Pt, SchDoc};
use altium_format::sch_directives::ParameterSet;
use signex_types::schematic::{Point, SchDirective, diff_pair_halves};
use uuid::Uuid;

use super::Frame;
use super::blankets::{Placed, convert_blankets, on_outline};
use crate::report::Report;

const SET_NOT_CARRIED: &str = "parameter set imported as a directive without its flag's \
     orientation, style, colour or label";
const RULE_DROPPED: &str = "rule parameter of a parameter set not imported";
const COMP_CLASS_DROPPED: &str = "component class parameter of a parameter set not imported";
const UNKNOWN_DROPPED: &str = "parameter of a parameter set with a name no directive reads \
     not imported";
const VISIBLE_DROPPED: &str = "visible parameter text of a parameter set not drawn";
const PAIR_MERGED: &str = "differential pair set on the other half of a pair merged into the \
     pair's one directive";
const PAIR_CLASS_MISMATCH: &str = "the two sets of a differential pair name different pair \
     classes: the positive half's is kept";
const BLANKET_CLASS_INFERRED: &str = "net class of a parameter set on a blanket's outline given \
     to the blanket: inferred from where the set stands";

/// The two sets of a pair stand this close in the source (100 mil); a
/// pair set with no named net is paired with the nearest such set within
/// this distance, in mils.
const PAIR_REACH_MILS: f64 = 300.0;

/// Add `doc`'s blankets and parameter sets to `directives`, in that order.
pub(super) fn add_directives(
    doc: &SchDoc,
    frame: &Frame,
    directives: &mut Vec<SchDirective>,
    report: &mut Report,
) {
    let mut blankets = convert_blankets(&doc.blankets, frame, report);
    let mut pairs: Vec<usize> = Vec::new();
    let mut flags: Vec<(usize, SchDirective)> = Vec::new();
    for (i, set) in doc.parameter_sets.iter().enumerate() {
        report_set(set, report);
        let class = child_text(set, "ClassName");
        let pair_class = child_text(set, "DifferentialPairClassName");
        let on_blanket =
            (blankets.iter_mut()).find(|b| on_outline(&b.source.outline, set.location));
        // A class on a blanket's outline is the blanket's; the set itself
        // is then not a directive of its own.
        let (class, took) = match (class, on_blanket) {
            (Some(class), Some(blanket)) => {
                give_class(blanket, &class, report);
                (None, true)
            }
            (class, _) => (class, false),
        };
        let position = frame.world(set.location);
        if set.is_diff_pair() {
            pairs.push(i);
            if let Some(net_class) = class {
                flags.push((i, net_parameters(position, Some(net_class), None)));
            }
        } else if !took || pair_class.is_some() {
            flags.push((i, net_parameters(position, class, pair_class)));
        }
    }
    flags.extend(merged_pairs(doc, &pairs, frame, report));
    flags.sort_by_key(|(i, _)| *i);
    directives.extend(blankets.into_iter().map(|b| b.directive));
    directives.extend(flags.into_iter().map(|(_, d)| d));
}

fn give_class(blanket: &mut Placed<'_>, class: &str, report: &mut Report) {
    if let SchDirective::Blanket { net_class, .. } = &mut blanket.directive
        && net_class.is_none()
    {
        *net_class = Some(class.to_string());
        let detail = serde_json::json!({ "class": class });
        report.warn_detail("sch.blanket_class_inferred", BLANKET_CLASS_INFERRED, detail);
    }
}

fn net_parameters(
    position: Point,
    net_class: Option<String>,
    diff_pair_class: Option<String>,
) -> SchDirective {
    SchDirective::NetParameters {
        uuid: Uuid::new_v4(),
        position,
        net_class,
        diff_pair_class,
        rules: Default::default(),
        show_on_flag: false,
    }
}

/// The trimmed text of `set`'s first child `name`, when not blank.
fn child_text(set: &ParameterSet, name: &str) -> Option<String> {
    let text = set.child(name)?.text.text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Report what the set's flag loses, and each child no directive carries.
fn report_set(set: &ParameterSet, report: &mut Report) {
    let detail = serde_json::json!({
        "name": set.name,
        "orientation": set.orientation,
        "style": if set.style == 1 { "tiny" } else { "large" },
        "color": set.color,
    });
    report.warn_detail("sch.directive_not_carried", SET_NOT_CARRIED, detail);
    for child in &set.children {
        let name = child.name.to_ascii_lowercase();
        let dropped = match name.as_str() {
            "classname" | "differentialpair" | "differentialpairclassname" => None,
            "rule" => Some(("sch.directive_rule_dropped", RULE_DROPPED)),
            "compclassname" => Some(("sch.directive_child_dropped", COMP_CLASS_DROPPED)),
            _ => Some(("sch.directive_child_dropped", UNKNOWN_DROPPED)),
        };
        let detail = serde_json::json!({ "name": child.name, "text": child.text.text });
        if let Some((code, message)) = dropped {
            report.warn_detail(code, message, detail.clone());
        }
        if !child.text.hidden {
            report.warn_detail("sch.directive_text_dropped", VISIBLE_DROPPED, detail);
        }
    }
}

/// One Differential Pair directive per pair of the pair sets `pairs`
/// (indexes into `doc.parameter_sets`), keyed by the kept set's index.
fn merged_pairs(
    doc: &SchDoc,
    pairs: &[usize],
    frame: &Frame,
    report: &mut Report,
) -> Vec<(usize, SchDirective)> {
    let sets = &doc.parameter_sets;
    let nets: Vec<Option<String>> = (pairs.iter())
        .map(|&i| net_at(doc, sets[i].location))
        .collect();
    let mut out = Vec::new();
    for group in pair_groups(doc, pairs, &nets) {
        // The positive half's set, else the first in record order.
        let positive = |&(_, k): &(usize, usize)| {
            nets[k]
                .as_deref()
                .is_some_and(|n| diff_pair_halves(n, true).is_some_and(|h| h.positive == n))
        };
        let kept = group.iter().copied().find(positive).unwrap_or(group[0]);
        let (i, _) = kept;
        let mut class = child_text(&sets[i], "DifferentialPairClassName");
        for &(j, _) in group.iter().filter(|&&m| m != kept) {
            let detail = serde_json::json!({
                "kept": xy(frame.world(sets[i].location)),
                "merged": xy(frame.world(sets[j].location)),
            });
            report.warn_detail("sch.diff_pair_merged", PAIR_MERGED, detail);
            let other = child_text(&sets[j], "DifferentialPairClassName");
            match (&class, other) {
                (Some(kept), Some(dropped)) if *kept != dropped => {
                    let detail = serde_json::json!({ "kept": kept, "dropped": dropped });
                    report.warn_detail("sch.diff_pair_class_mismatch", PAIR_CLASS_MISMATCH, detail);
                }
                (None, Some(named)) => class = Some(named),
                _ => {}
            }
        }
        let directive = SchDirective::DiffPair {
            uuid: Uuid::new_v4(),
            position: frame.world(sets[i].location),
            class,
        };
        out.push((i, directive));
    }
    out
}

fn xy(p: Point) -> [f64; 2] {
    [p.x, p.y]
}

/// The pair sets grouped into pairs, each member as (set index, place in
/// `pairs`): sets whose nets are the two halves of one pair, then the rest
/// each with the nearest unpaired one within [`PAIR_REACH_MILS`], in record
/// order. A set with no partner is a group of its own.
fn pair_groups(doc: &SchDoc, pairs: &[usize], nets: &[Option<String>]) -> Vec<Vec<(usize, usize)>> {
    let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut by_name: Vec<(String, usize)> = Vec::new();
    let mut loose: Vec<(usize, usize)> = Vec::new();
    for (k, &i) in pairs.iter().enumerate() {
        let name = nets[k]
            .as_deref()
            .and_then(|n| diff_pair_halves(n, true))
            .map(|h| h.name);
        match name {
            Some(name) => match by_name.iter().find(|(n, _)| *n == name) {
                Some(&(_, g)) => groups[g].push((i, k)),
                None => {
                    by_name.push((name, groups.len()));
                    groups.push(vec![(i, k)]);
                }
            },
            None => loose.push((i, k)),
        }
    }
    let at = |i: usize| doc.parameter_sets[i].location;
    while !loose.is_empty() {
        let first = loose.remove(0);
        let near = (loose.iter().enumerate())
            .map(|(n, &(j, _))| (n, gap(at(first.0), at(j))))
            .filter(|&(_, d)| d <= PAIR_REACH_MILS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(n, _)| n);
        let mut group = vec![first];
        group.extend(near.map(|n| loose.remove(n)));
        groups.push(group);
    }
    groups
}

fn gap(a: Pt, b: Pt) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// The net name at `p`: the text of a net label on the wire run `p` lies
/// on; `None` when no run or no label there names it.
fn net_at(doc: &SchDoc, p: Pt) -> Option<String> {
    let run = doc.wires.iter().find(|run| on_run(run, p))?;
    let label = doc.net_labels.iter().find(|l| on_run(run, l.location))?;
    Some(label.text.trim().to_string()).filter(|t| !t.is_empty())
}

/// Whether `p` lies on one of the run's segments (a two-point outline is
/// its segment).
fn on_run(run: &[Pt], p: Pt) -> bool {
    run.windows(2).any(|s| on_outline(&[s[0], s[1]], p))
}

#[cfg(test)]
mod tests {
    use altium_format::sch::{Parameter, Text};
    use altium_format::sch_directives::Blanket;

    use super::*;

    const FRAME: Frame = Frame { height: 1000.0 };

    fn child(name: &str, text: &str, hidden: bool) -> Parameter {
        Parameter {
            name: name.into(),
            text: Text {
                text: text.into(),
                hidden,
                ..Default::default()
            },
        }
    }

    fn set(at: (f64, f64), children: Vec<Parameter>) -> ParameterSet {
        ParameterSet {
            location: Pt::new(at.0, at.1),
            name: "DIFFPAIR".into(),
            children,
            ..Default::default()
        }
    }

    fn pair_set(at: (f64, f64), class: Option<&str>) -> ParameterSet {
        let mut children = vec![child("DifferentialPair", "True", true)];
        children.extend(class.map(|c| child("DifferentialPairClassName", c, true)));
        set(at, children)
    }

    /// Two horizontal wires at y = 500 and 400, labelled `labels` (none
    /// when empty), with `sets`.
    fn doc(labels: &[&str], sets: Vec<ParameterSet>) -> SchDoc {
        let mut doc = SchDoc {
            wires: vec![
                vec![Pt::new(0.0, 500.0), Pt::new(1000.0, 500.0)],
                vec![Pt::new(0.0, 400.0), Pt::new(1000.0, 400.0)],
            ],
            parameter_sets: sets,
            ..Default::default()
        };
        for (label, y) in labels.iter().zip([500.0, 400.0]) {
            doc.net_labels.push(Text {
                text: (*label).into(),
                location: Pt::new(100.0, y),
                ..Default::default()
            });
        }
        doc
    }

    fn convert(doc: &SchDoc) -> (Vec<SchDirective>, Report) {
        let mut out = Vec::new();
        let mut report = Report::default();
        add_directives(doc, &FRAME, &mut out, &mut report);
        (out, report)
    }

    fn details(report: &Report, code: &str) -> Vec<serde_json::Value> {
        let items = report.items().iter().filter(|i| i.code == code);
        items.map(|i| i.detail.clone()).collect()
    }

    /// #78: the two sets of a pair are one Differential Pair at the
    /// positive half's set, though the negative one comes first; the other
    /// is reported as merged.
    #[test]
    fn a_pairs_two_sets_are_one_directive_at_the_positive_half() {
        let sets = vec![
            pair_set((500.0, 400.0), Some("USB0")),
            pair_set((500.0, 500.0), Some("USB0")),
        ];
        let (out, report) = convert(&doc(&["USB_P", "USB_N"], sets));
        let [
            SchDirective::DiffPair {
                position, class, ..
            },
        ] = out.as_slice()
        else {
            panic!("{out:?}")
        };
        assert_eq!((position.x, position.y), (12.7, 12.7));
        assert_eq!(class.as_deref(), Some("USB0"));
        let merged = details(&report, "sch.diff_pair_merged");
        assert_eq!(
            merged,
            [serde_json::json!({ "kept": [12.7, 12.7], "merged": [12.7, 15.24] })]
        );
        assert!(details(&report, "sch.diff_pair_class_mismatch").is_empty());
    }

    /// When the two sets name different pair classes, the positive half's
    /// is kept and both are reported.
    #[test]
    fn a_pair_class_mismatch_keeps_the_positive_halfs_class() {
        let sets = vec![
            pair_set((500.0, 500.0), Some("DIFF90")),
            pair_set((500.0, 400.0), Some("USB0")),
        ];
        let (out, report) = convert(&doc(&["CLK_N", "CLK_P"], sets));
        let [
            SchDirective::DiffPair {
                position, class, ..
            },
        ] = out.as_slice()
        else {
            panic!("{out:?}")
        };
        assert_eq!((position.y, class.as_deref()), (15.24, Some("USB0")));
        let mismatch = details(&report, "sch.diff_pair_class_mismatch");
        assert_eq!(
            mismatch,
            [serde_json::json!({ "kept": "USB0", "dropped": "DIFF90" })]
        );
    }

    /// With no net names the halves cannot be told: the first set in
    /// record order is kept; a pair set with no partner near is its own.
    #[test]
    fn unnamed_pairs_keep_the_first_set() {
        let sets = vec![
            pair_set((500.0, 400.0), None),
            pair_set((500.0, 500.0), Some("USB0")),
            pair_set((5000.0, 5000.0), None),
        ];
        let (out, report) = convert(&doc(&[], sets));
        let positions: Vec<(f64, Option<&str>)> = (out.iter())
            .map(|d| match d {
                SchDirective::DiffPair {
                    position, class, ..
                } => (position.y, class.as_deref()),
                other => panic!("{other:?}"),
            })
            .collect();
        // The first keeps its place and takes the other's class.
        assert_eq!(positions, [(15.24, Some("USB0")), (-101.6, None)]);
        assert_eq!(details(&report, "sch.diff_pair_merged").len(), 1);
    }

    /// A class set on a wire is a Net Parameters directive; a pair set
    /// with a class is a pair and a Net Parameters directive. Rule and
    /// visible children are reported; every set's flag is too.
    #[test]
    fn class_sets_are_net_parameters_and_lost_children_are_reported() {
        let class = set(
            (500.0, 500.0),
            vec![child("ClassName", "SDIO", false), child("Rule", "x", true)],
        );
        let mut both = pair_set((900.0, 400.0), None);
        both.children.push(child("ClassName", "HS", true));
        let (out, report) = convert(&doc(&[], vec![class, both]));
        let kinds: Vec<_> = out.iter().map(|d| (d.kind(), d.net_class())).collect();
        use signex_types::schematic::DirectiveKind as K;
        assert_eq!(
            kinds,
            [
                (K::NetParameters, Some("SDIO")),
                (K::NetParameters, Some("HS")),
                (K::DiffPair, None)
            ]
        );
        assert_eq!(details(&report, "sch.directive_not_carried").len(), 2);
        assert_eq!(details(&report, "sch.directive_rule_dropped").len(), 1);
        let shown = details(&report, "sch.directive_text_dropped");
        assert_eq!(
            shown,
            [serde_json::json!({ "name": "ClassName", "text": "SDIO" })]
        );
    }

    /// A class set on a blanket's outline gives the blanket its class,
    /// reported as inferred, and is no directive of its own.
    #[test]
    fn a_class_set_on_a_blanket_edge_classes_the_blanket() {
        let mut d = doc(
            &[],
            vec![set(
                (300.0, 800.0),
                vec![child("ClassName", "CLASS_RAM", true)],
            )],
        );
        let square = [
            (100.0, 800.0),
            (500.0, 800.0),
            (500.0, 600.0),
            (100.0, 600.0),
        ];
        d.blankets.push(Blanket {
            outline: square.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
            ..Default::default()
        });
        let (out, report) = convert(&d);
        let [blanket] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(blanket.net_class(), Some("CLASS_RAM"));
        let inferred = details(&report, "sch.blanket_class_inferred");
        assert_eq!(inferred, [serde_json::json!({ "class": "CLASS_RAM" })]);
    }
}
