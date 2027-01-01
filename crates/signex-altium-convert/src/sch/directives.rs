//! Schematic parameter sets (`RECORD=43`, #78): each set becomes a
//! directive at its foot. A pair set (`DifferentialPair=True`) becomes a
//! Differential Pair (`diff_pairs`). A set with a `ClassName` becomes a Net
//! Parameters directive, or, on a blanket's outline and on no wire, gives
//! the blanket its class (inferred: nothing in the file links them).
//! Design note: `docs/CONVERSION.md`, "Notes, parameter sets and blankets".

use altium_format::sch::SchDoc;
use altium_format::sch_directives::ParameterSet;
use signex_types::schematic::{FlagDirection, Point, SchDirective};
use uuid::Uuid;

use super::Frame;
use super::blankets::{Placed, convert_blankets, on_outline};
use super::diff_pairs::{on_run, pair_directives, xy};
use super::notes::hex;
use crate::report::Report;

/// Said only of a pair's glyph and of a set folded into a blanket (#149).
const DIRECTION_NOT_CARRIED: &str =
    "parameter set's flag direction not carried: Signex draws this directive in one direction";
const COLOUR_NOT_CARRIED: &str = "parameter set's flag colour not carried: the set became a \
     blanket's net class, which has no colour of its own";
const TINY_NOT_CARRIED: &str = "parameter set's tiny flag style not carried";
const LABEL_NOT_CARRIED: &str =
    "parameter set's flag label not carried: Signex draws the class in its place";
/// The colour a new flag gets in the source (pure red, BGR 255); a flag in
/// it keeps the theme's directive colour (#147).
pub(super) const DEFAULT_COLOUR: u32 = 255;
const RULE_DROPPED: &str = "rule parameter of a parameter set not imported";
const COMP_CLASS_DROPPED: &str = "component class parameter of a parameter set not imported";
const UNKNOWN_DROPPED: &str = "parameter of a parameter set with a name no directive reads \
     not imported";
const VISIBLE_DROPPED: &str = "visible parameter text of a parameter set not drawn";
const BLANKET_CLASS_INFERRED: &str = "net class of a parameter set on a blanket's outline given \
     to the blanket: inferred from where the set stands";

/// The flag colour of `set` a directive keeps: its own, or `None` (the
/// theme's) when it is the source's default.
pub(super) fn flag_colour(set: &ParameterSet) -> Option<signex_types::theme::Color> {
    super::notes::own(set.color, DEFAULT_COLOUR)
}

/// The way `set`'s flag points (#149): its orientation's low two bits, in
/// quarter turns counter-clockwise from +X (docs/FORMAT_NOTES.md).
fn flag_direction(set: &ParameterSet) -> FlagDirection {
    match set.orientation & 3 {
        0 => FlagDirection::Right,
        1 => FlagDirection::Up,
        2 => FlagDirection::Left,
        _ => FlagDirection::Down,
    }
}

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
        let folded_class = class.clone().filter(|_| took);
        let class = if took { None } else { class };
        // A visible pair-class child of a Net Parameters flag is shown by
        // the flag itself (`show_on_flag`), not dropped (#102).
        let shown_pair_class = !set.is_diff_pair()
            && pair_class.is_some()
            && set
                .child("DifferentialPairClassName")
                .is_some_and(|c| !c.text.hidden);
        let became = if set.is_diff_pair() {
            pairs.push(i);
            if let Some(net_class) = class.clone() {
                let flag = net_parameters(position, Some(net_class), None, false);
                flags.push((i, with_colour(flag, set)));
            }
            Became::DiffPair
        } else if !took || pair_class.is_some() {
            let flag = net_parameters(position, class.clone(), pair_class, shown_pair_class);
            let mut flag = with_colour(flag, set);
            // Its own flag points the set's way (#149); a pair set's class
            // flag above keeps pointing up, where its glyph is the look.
            flag.set_flag_direction(flag_direction(set));
            flags.push((i, flag));
            Became::NetParameters
        } else {
            Became::BlanketClass
        };
        // The looks are judged by what the set became (#102).
        let drawn = match became {
            Became::BlanketClass => folded_class,
            _ => class,
        };
        report_looks(set, became, drawn.as_deref(), position, doc, report);
        report_children(set, shown_pair_class, report);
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
    show_on_flag: bool,
) -> SchDirective {
    SchDirective::NetParameters {
        uuid: Uuid::new_v4(),
        position,
        net_class,
        diff_pair_class,
        rules: Default::default(),
        show_on_flag,
        display: Default::default(),
        // The theme's directive colour until `with_colour` gives the set's
        // own; an upward flag until the caller gives the set's direction.
        color: None,
        direction: Default::default(),
    }
}

/// `directive` in `set`'s own flag colour, if it has one (#147).
fn with_colour(mut directive: SchDirective, set: &ParameterSet) -> SchDirective {
    directive.set_color(flag_colour(set));
    directive
}

/// What a parameter set became.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Became {
    NetParameters,
    DiffPair,
    BlanketClass,
}

impl Became {
    fn name(self) -> &'static str {
        match self {
            Self::NetParameters => "net_parameters",
            Self::DiffPair => "diff_pair",
            Self::BlanketClass => "blanket_class",
        }
    }
}

/// Report each look of `set`'s flag that the source sets away from its
/// default and Signex has no home for, one line per look (#102). `drawn`
/// is the class Signex draws where the flag's label was.
fn report_looks(
    set: &ParameterSet,
    became: Became,
    drawn: Option<&str>,
    at: Point,
    doc: &SchDoc,
    report: &mut Report,
) {
    let mut look = |name: &str, value: serde_json::Value, message: &'static str| {
        let detail = serde_json::json!({
            "look": name,
            "value": value,
            "position": xy(at),
            "became": became.name(),
        });
        report.warn_detail("sch.directive_look_not_carried", message, detail);
    };
    let pair = became == Became::DiffPair;
    let tiny = set.style == 1;
    // A Net Parameters flag points the set's way (#149). Signex draws a
    // pair's glyph as the source's 0, and no flag for a folded set.
    let orientation = set.orientation & 3;
    let direction_lost = match became {
        Became::NetParameters => false,
        Became::DiffPair | Became::BlanketClass => orientation != 0,
    };
    if direction_lost {
        look("orientation", orientation.into(), DIRECTION_NOT_CARRIED);
    }
    // A pair set's style has no visible effect in the source.
    if tiny && !pair {
        look("style", "tiny".into(), TINY_NOT_CARRIED);
    }
    // A Net Parameters flag and a Differential Pair keep the colour (#147);
    // a merged pair's other half is judged in `diff_pairs`.
    if became == Became::BlanketClass && set.color != DEFAULT_COLOUR {
        look("colour", hex(set.color).into(), COLOUR_NOT_CARRIED);
    }
    // Only a large ordinary flag draws its label.
    if !pair && !tiny {
        let label = shown_label(&set.name, doc);
        if !label.is_empty() && drawn != Some(label.as_str()) {
            look("label", label.into(), LABEL_NOT_CARRIED);
        }
    }
}

/// The flag's label as the source shows it: a `=Name` formula reads the
/// sheet parameter of that name, case ignored; an empty result shows the
/// stored text.
fn shown_label(name: &str, doc: &SchDoc) -> String {
    let stored = name.trim();
    let found = stored.strip_prefix('=').and_then(|key| {
        (doc.parameters.iter())
            .find(|p| p.name.trim().eq_ignore_ascii_case(key.trim()))
            .map(|p| p.text.text.trim())
            .filter(|t| !t.is_empty())
    });
    found.unwrap_or(stored).to_string()
}

/// The trimmed text of `set`'s first child `name`, when not blank.
pub(super) fn child_text(set: &ParameterSet, name: &str) -> Option<String> {
    let text = set.child(name)?.text.text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Report each child no directive carries, and each visible child the
/// directive does not draw; a pair class the flag shows is drawn.
fn report_children(set: &ParameterSet, shown_pair_class: bool, report: &mut Report) {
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
        let on_flag = shown_pair_class && name == "differentialpairclassname";
        if !child.text.hidden && !on_flag {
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
            mirrored: false,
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
    /// visible children are reported. Each set's flag colour (black here,
    /// not the source's default red) is carried onto its directives and not
    /// reported (#147).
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
        let black = Some(signex_types::theme::Color::new(0, 0, 0, 255));
        assert!(out.iter().all(|d| d.color() == black), "{out:?}");
        let looks = details(&report, "sch.directive_look_not_carried");
        assert_eq!(looks.iter().filter(|d| d["look"] == "colour").count(), 0);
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

    /// A class set at the source's defaults (orientation 0, red, large, its
    /// label the class) on the wire at y = 500, then `change`d.
    fn class_set(change: impl FnOnce(&mut ParameterSet)) -> ParameterSet {
        let mut s = set((500.0, 500.0), vec![child("ClassName", "SDIO", true)]);
        s.name = "SDIO".into();
        s.color = DEFAULT_COLOUR;
        change(&mut s);
        s
    }

    /// The look lines of `report`: (look, value, became).
    fn looks(report: &Report) -> Vec<(String, serde_json::Value, String)> {
        (details(report, "sch.directive_look_not_carried").into_iter())
            .map(|d| {
                let text = |k: &str| d[k].as_str().unwrap_or_default().to_string();
                (text("look"), d["value"].clone(), text("became"))
            })
            .collect()
    }

    /// #102: a set at its defaults says nothing about its flag; #149: its
    /// orientation 0 is its flag pointing right.
    #[test]
    fn a_set_at_its_defaults_reports_no_look() {
        for orientation in [0, 1] {
            let s = class_set(|s| s.orientation = orientation);
            let (_, report) = convert(&doc(&[], vec![s]));
            assert!(looks(&report).is_empty(), "{orientation}: {report}");
        }
    }

    /// #149: a Net Parameters flag points the set's way, counter-clockwise
    /// quarter turns from +X, only the low two bits counting; up, the
    /// source's 1, is Signex's default and needs no newer format. Nothing
    /// is said of any of them.
    #[test]
    fn a_net_parameters_flag_keeps_its_direction() {
        let cases = [
            (0, FlagDirection::Right),
            (1, FlagDirection::Up),
            (2, FlagDirection::Left),
            (3, FlagDirection::Down),
            (5, FlagDirection::Up),
        ];
        for (orientation, want) in cases {
            let s = class_set(|s| s.orientation = orientation);
            let (out, report) = convert(&doc(&[], vec![s]));
            assert_eq!(out.len(), 1, "{out:?}");
            assert_eq!(out[0].flag_direction(), want, "{orientation}");
            assert_eq!(out[0].needs_look_format(), !want.is_up(), "{orientation}");
            assert!(looks(&report).is_empty(), "{orientation}: {report}");
        }
    }

    /// #149: a pair set's class flag keeps pointing up (its glyph is the
    /// set's look), and its turned glyph is still said.
    #[test]
    fn a_pair_sets_class_flag_points_up() {
        let mut pair = pair_set((500.0, 500.0), Some("USB0"));
        pair.children.push(child("ClassName", "HS", true));
        pair.color = DEFAULT_COLOUR;
        pair.orientation = 3;
        let (out, report) = convert(&doc(&["USB_P"], vec![pair]));
        assert!(out.iter().all(|d| d.flag_direction().is_up()), "{out:?}");
        let got = looks(&report);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].0.as_str(), got[0].2.as_str()),
            ("orientation", "diff_pair")
        );
    }

    /// #147: a Net Parameters flag keeps a colour of its own (an absent
    /// colour reads black, a real colour too) and says nothing of it; the
    /// source's default red keeps the theme's colour.
    #[test]
    fn a_net_parameters_flag_keeps_its_own_colour() {
        use signex_types::theme::Color;
        let cases = [
            (4_408_131, Some(Color::new(0x43, 0x43, 0x43, 255))),
            (0, Some(Color::new(0, 0, 0, 255))),
            (0x00_FF_00_00, Some(Color::new(0, 0, 0xFF, 255))),
            (DEFAULT_COLOUR, None),
        ];
        for (bgr, want) in cases {
            let (out, report) = convert(&doc(&[], vec![class_set(|s| s.color = bgr)]));
            assert_eq!(out.len(), 1, "{out:?}");
            assert_eq!(out[0].color(), want, "{bgr}");
            assert!(looks(&report).is_empty(), "{bgr}: {report}");
        }
    }

    /// #147: a pair set's colour is its Differential Pair's, and a pair set
    /// that also names a net class gives it to its Net Parameters flag too.
    #[test]
    fn a_pair_set_keeps_its_colour_on_each_directive() {
        let mut pair = pair_set((500.0, 500.0), Some("USB0"));
        pair.children.push(child("ClassName", "HS", true));
        pair.color = 0x00_00_FF_00;
        let (out, report) = convert(&doc(&["USB_P"], vec![pair]));
        let green = Some(signex_types::theme::Color::new(0, 0xFF, 0, 255));
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().all(|d| d.color() == green), "{out:?}");
        assert!(looks(&report).is_empty(), "{report}");
    }

    /// #147: a merged pair draws in the positive half's colour; the other
    /// half's own colour, when different, is said lost. Same colours, or the
    /// other at the default, say nothing.
    #[test]
    fn a_merged_pair_keeps_the_positive_halfs_colour() {
        let sets = |negative: u32, positive: u32| {
            let mut n = pair_set((500.0, 400.0), Some("USB0"));
            n.color = negative;
            let mut p = pair_set((500.0, 500.0), Some("USB0"));
            p.color = positive;
            vec![n, p]
        };
        let blue = 0x00_FF_00_00;
        let (out, report) = convert(&doc(&["USB_P", "USB_N"], sets(0, blue)));
        let want = Some(signex_types::theme::Color::new(0, 0, 0xFF, 255));
        assert_eq!(out[0].color(), want, "{out:?}");
        let got = looks(&report);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].0.as_str(), &got[0].1, got[0].2.as_str()),
            ("colour", &serde_json::json!("#000000"), "diff_pair")
        );
        for (negative, positive) in [(blue, blue), (DEFAULT_COLOUR, blue)] {
            let (_, report) = convert(&doc(&["USB_P", "USB_N"], sets(negative, positive)));
            assert!(looks(&report).is_empty(), "{negative}: {report}");
        }
    }

    /// #147: a set folded into a blanket's class has no directive to draw
    /// in its colour, so a colour of its own is still said lost.
    #[test]
    fn a_folded_sets_colour_is_still_reported() {
        let mut sheet = blanket_sheet(&[(300.0, 800.0, "CLASS_RAM")]);
        let s = &mut sheet.parameter_sets[0];
        s.color = 4_408_131;
        s.name = "CLASS_RAM".into();
        let (_, report) = convert(&sheet);
        let want = (
            "colour".to_string(),
            serde_json::json!("#434343"),
            "blanket_class".to_string(),
        );
        assert_eq!(looks(&report), [want]);
    }

    /// #102: a pair set's style and label have no visible effect: nothing
    /// is said; its turned glyph is.
    #[test]
    fn a_pair_sets_style_and_label_are_never_reported() {
        let mut pair = pair_set((500.0, 500.0), Some("USB0"));
        pair.style = 1;
        pair.name = "SOMETHING ELSE".into();
        pair.color = DEFAULT_COLOUR;
        let (_, report) = convert(&doc(&["USB_P"], vec![pair.clone()]));
        assert!(looks(&report).is_empty(), "{report}");
        pair.orientation = 2;
        let (_, report) = convert(&doc(&["USB_P"], vec![pair]));
        let got = looks(&report);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].0.as_str(), got[0].2.as_str()),
            ("orientation", "diff_pair")
        );
    }

    /// #102: a set folded into a blanket's class has no flag: a turned
    /// one gives one direction line.
    #[test]
    fn a_folded_set_reports_its_turned_flag() {
        let mut sheet = blanket_sheet(&[(300.0, 800.0, "CLASS_RAM")]);
        let s = &mut sheet.parameter_sets[0];
        s.orientation = 1;
        s.color = DEFAULT_COLOUR;
        s.name = "CLASS_RAM".into();
        let (_, report) = convert(&sheet);
        let want = (
            "orientation".to_string(),
            serde_json::json!(1),
            "blanket_class".to_string(),
        );
        assert_eq!(looks(&report), [want]);
    }

    /// #102: a tiny flag's style is said (no `display` here yet); a label
    /// that is not the class is said only on a large flag.
    #[test]
    fn style_and_label_are_said_where_they_show() {
        let (_, report) = convert(&doc(&[], vec![class_set(|s| s.style = 1)]));
        assert_eq!(looks(&report)[0].0, "style");
        let (_, report) = convert(&doc(&[], vec![class_set(|s| s.name = "Memory".into())]));
        let got = looks(&report);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].0.as_str(), &got[0].1),
            ("label", &serde_json::json!("Memory"))
        );
        let tiny = class_set(|s| {
            s.style = 1;
            s.name = "Memory".into();
        });
        let (_, report) = convert(&doc(&[], vec![tiny]));
        let names: Vec<String> = looks(&report).into_iter().map(|l| l.0).collect();
        assert_eq!(names, ["style"]);
    }

    /// #102: a visible pair class on a Net Parameters flag is shown on the
    /// flag, not dropped.
    #[test]
    fn a_visible_pair_class_is_shown_on_the_flag() {
        let s = class_set(|s| {
            s.children
                .push(child("DifferentialPairClassName", "D90", false))
        });
        let (out, report) = convert(&doc(&[], vec![s]));
        let [
            SchDirective::NetParameters {
                show_on_flag,
                diff_pair_class,
                ..
            },
        ] = out.as_slice()
        else {
            panic!("{out:?}")
        };
        assert!(*show_on_flag);
        assert_eq!(diff_pair_class.as_deref(), Some("D90"));
        assert!(
            details(&report, "sch.directive_text_dropped").is_empty(),
            "{report}"
        );
    }
}
