//! Schematic parameter sets (`RECORD=43`, #78): each set becomes a
//! directive at its foot. A pair set (`DifferentialPair=True`) becomes a
//! Differential Pair (`diff_pairs`). A set with a `ClassName` becomes a Net
//! Parameters directive, or, on a blanket's outline and on no wire, gives
//! the blanket its class (inferred: nothing in the file links them).
//! Design note: `docs/CONVERSION.md`, "Notes, parameter sets and blankets".

use altium_format::sch::SchDoc;
use altium_format::sch_directives::ParameterSet;
use signex_types::schematic::{Point, SchDirective};
use uuid::Uuid;

use super::Frame;
use super::blankets::{Placed, convert_blankets, on_outline};
use super::diff_pairs::{on_run, pair_directives, xy};
use super::notes::hex;
use crate::report::Report;

const SET_NOT_CARRIED: &str = "parameter set imported as a directive without its flag's \
     orientation, style, colour or label";
const RULE_DROPPED: &str = "rule parameter of a parameter set not imported";
const COMP_CLASS_DROPPED: &str = "component class parameter of a parameter set not imported";
const UNKNOWN_DROPPED: &str = "parameter of a parameter set with a name no directive reads \
     not imported";
const VISIBLE_DROPPED: &str = "visible parameter text of a parameter set not drawn";
const BLANKET_CLASS_INFERRED: &str = "net class of a parameter set on a blanket's outline given \
     to the blanket: inferred from where the set stands";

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
        let position = frame.world(set.location);
        // A class set on a blanket's outline, and on no wire, gives the
        // blanket its class and is then not a directive of its own. A
        // blanket that has a class already leaves the set as it is.
        let on_wire = doc.wires.iter().any(|run| on_run(run, set.location));
        let on_blanket = (blankets.iter_mut())
            .filter(|_| !on_wire)
            .find(|b| on_outline(&b.source.outline, set.location));
        let took = match (&class, on_blanket) {
            (Some(class), Some(blanket)) => give_class(blanket, class, position, report),
            _ => false,
        };
        let class = if took { None } else { class };
        if set.is_diff_pair() {
            pairs.push(i);
            if let Some(net_class) = class {
                flags.push((i, net_parameters(position, Some(net_class), None)));
            }
        } else if !took || pair_class.is_some() {
            flags.push((i, net_parameters(position, class, pair_class)));
        }
    }
    flags.extend(pair_directives(doc, &pairs, frame, report));
    flags.sort_by_key(|(i, _)| *i);
    directives.extend(blankets.into_iter().map(|b| b.directive));
    directives.extend(flags.into_iter().map(|(_, d)| d));
}

/// Give `blanket` net class `class` from a set at `at`; `false` when it
/// has one already.
fn give_class(blanket: &mut Placed<'_>, class: &str, at: Point, report: &mut Report) -> bool {
    let SchDirective::Blanket {
        net_class,
        start,
        end,
        ..
    } = &mut blanket.directive
    else {
        return false;
    };
    if net_class.is_some() {
        return false;
    }
    *net_class = Some(class.to_string());
    let detail = serde_json::json!({
        "class": class,
        "position": xy(at),
        "blanket": [xy(*start), xy(*end)],
    });
    report.warn_detail("sch.blanket_class_inferred", BLANKET_CLASS_INFERRED, detail);
    true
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
pub(super) fn child_text(set: &ParameterSet, name: &str) -> Option<String> {
    let text = set.child(name)?.text.text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Report what the set's flag loses, and each child no directive carries.
fn report_set(set: &ParameterSet, report: &mut Report) {
    let detail = serde_json::json!({
        "name": set.name,
        "orientation": set.orientation,
        "style": if set.style == 1 { "tiny" } else { "large" },
        "color": hex(set.color),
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

#[cfg(test)]
mod tests {
    use altium_format::sch::{Parameter, Pt, Text};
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

    /// Four lanes at y = 0, 100, 200 and 300 with a pair set each, in the
    /// record order D0_N, D1_P, D0_P, D1_N; with `labelled`, each lane's
    /// net is named, lane 0's by a label on a stub wire that meets it.
    fn four_lanes(labelled: bool) -> SchDoc {
        let lanes = [0.0, 100.0, 200.0, 300.0];
        let mut doc = SchDoc {
            wires: (lanes.iter())
                .map(|&y| vec![Pt::new(0.0, y), Pt::new(1000.0, y)])
                .collect(),
            parameter_sets: lanes.iter().map(|&y| pair_set((500.0, y), None)).collect(),
            ..Default::default()
        };
        if labelled {
            doc.wires
                .push(vec![Pt::new(800.0, 0.0), Pt::new(800.0, -50.0)]);
            let names = [("D0_N", 800.0, -50.0), ("D1_P", 100.0, 100.0)];
            let more = [("D0_P", 100.0, 200.0), ("D1_N", 100.0, 300.0)];
            for (text, x, y) in names.into_iter().chain(more) {
                doc.net_labels.push(Text {
                    text: text.into(),
                    location: Pt::new(x, y),
                    ..Default::default()
                });
            }
        }
        doc
    }

    fn pair_places(out: &[SchDirective]) -> Vec<f64> {
        (out.iter())
            .map(|d| match d {
                SchDirective::DiffPair { position, .. } => position.y,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Review of #78: with no net names the halves cannot be told, so no
    /// set is merged: four lanes give four pairs, each reported, and no
    /// lane's pair is lost to a wrong merge.
    #[test]
    fn unnamed_pair_sets_each_stay_a_directive() {
        let (out, report) = convert(&four_lanes(false));
        assert_eq!(pair_places(&out), [25.4, 22.86, 20.32, 17.78]);
        assert!(details(&report, "sch.diff_pair_merged").is_empty());
        assert_eq!(details(&report, "sch.diff_pair_unmerged").len(), 4);
    }

    /// The same lanes named, lane 0 through a stub wire that meets it: two
    /// pairs, each at its positive half's set (D1_P, D0_P).
    #[test]
    fn named_pair_sets_merge_by_their_connected_nets() {
        let (out, report) = convert(&four_lanes(true));
        assert_eq!(pair_places(&out), [22.86, 20.32]);
        assert_eq!(details(&report, "sch.diff_pair_merged").len(), 2);
        assert!(details(&report, "sch.diff_pair_unmerged").is_empty());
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

    /// A sheet with a blanket over (100, 600)-(500, 800) and class sets at
    /// `sets`, each (x, y, class).
    fn blanket_sheet(sets: &[(f64, f64, &str)]) -> SchDoc {
        let sets = (sets.iter())
            .map(|&(x, y, class)| set((x, y), vec![child("ClassName", class, true)]))
            .collect();
        let mut d = doc(&[], sets);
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
        d
    }

    /// A class set on a blanket's outline gives the blanket its class,
    /// reported as inferred with the set's place and the blanket's box, and
    /// is no directive of its own.
    #[test]
    fn a_class_set_on_a_blanket_edge_classes_the_blanket() {
        let (out, report) = convert(&blanket_sheet(&[(300.0, 800.0, "CLASS_RAM")]));
        let [blanket] = out.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(blanket.net_class(), Some("CLASS_RAM"));
        let inferred = details(&report, "sch.blanket_class_inferred");
        let want = serde_json::json!({
            "class": "CLASS_RAM",
            "position": [7.62, 5.08],
            "blanket": [[2.54, 5.08], [12.7, 10.16]],
        });
        assert_eq!(inferred, [want]);
    }

    /// Review of #78: a second class set on a blanket that has a class is
    /// kept as a Net Parameters directive, not lost.
    #[test]
    fn a_second_class_set_on_a_classed_blanket_stays_a_directive() {
        let sheet = blanket_sheet(&[(300.0, 800.0, "A"), (100.0, 700.0, "B")]);
        let (out, report) = convert(&sheet);
        let kinds: Vec<_> = out.iter().map(|d| (d.kind(), d.net_class())).collect();
        use signex_types::schematic::DirectiveKind as K;
        assert_eq!(
            kinds,
            [(K::Blanket, Some("A")), (K::NetParameters, Some("B"))]
        );
        assert_eq!(details(&report, "sch.blanket_class_inferred").len(), 1);
    }

    /// Review of #78: a class set on a blanket's outline that also stands
    /// on a wire marks that wire's net: no inference.
    #[test]
    fn a_class_set_on_a_wire_does_not_class_the_blanket() {
        let mut sheet = blanket_sheet(&[(300.0, 800.0, "A")]);
        sheet
            .wires
            .push(vec![Pt::new(0.0, 800.0), Pt::new(1000.0, 800.0)]);
        let (out, report) = convert(&sheet);
        let kinds: Vec<_> = out.iter().map(|d| (d.kind(), d.net_class())).collect();
        use signex_types::schematic::DirectiveKind as K;
        assert_eq!(kinds, [(K::Blanket, None), (K::NetParameters, Some("A"))]);
        assert!(details(&report, "sch.blanket_class_inferred").is_empty());
    }
}
