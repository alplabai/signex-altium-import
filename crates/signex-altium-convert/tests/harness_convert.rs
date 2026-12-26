//! Signal harnesses to native harness objects, over small synthetic sheets.
//! Every sheet is 10000 mil square, so `y` mils land at `(10000 - y)` down.

use std::collections::HashMap;

use altium_format::harness_file::HarnessFile;
use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::harness::{definitions, port_signal_names};
use signex_altium_convert::sch::{PortScope, SchOptions, convert};
use signex_types::format::SnxSchematic;
use signex_types::schematic::{HarnessConnector, Label, LabelType, Point, SchematicSheet};

const SHEET: &str = "|RECORD=31|UseCustomSheet=T|CustomX=1000|CustomY=1000|";

fn stream(records: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for rec in ["|HEADER=test|"].iter().chain(records) {
        let mut payload = rec.as_bytes().to_vec();
        payload.push(0);
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
    }
    out
}

fn doc(main: &[&str], additional: &[&str]) -> SchDoc {
    let mut records = vec![SHEET];
    records.extend(main);
    SchDoc::from_streams(&stream(&records), Some(&stream(additional))).unwrap()
}

/// Entries A and B on the left side at (1000, 4950) and (1000, 4850), the
/// harness leaving right at (1600, 4900). Owns additional index 0.
const RIGHT: [&str; 4] = [
    "|RECORD=215|Location.X=100|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
    "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop_Frac1=500000|Name=A|",
    "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|DistanceFromTop_Frac1=500000|Name=B|",
    "|RECORD=217|OwnerIndexAdditionalList=T|Text=BUS|",
];
const WIRE: &str = "|RECORD=218|LocationCount=2|X1=160|Y1=490|X2=170|Y2=490|";
const PORT: &str = "|RECORD=18|Name=P|HarnessType=BUS|Location.X=170|Location.Y=490|Width=50|";
const SIGNAL_A: &str = "|RECORD=27|LocationCount=2|X1=80|Y1=495|X2=100|Y2=495|";
const SIGNAL_B: &str = "|RECORD=27|LocationCount=2|X1=80|Y1=485|X2=100|Y2=485|";

fn run(doc: &SchDoc, opts: &SchOptions) -> (SchematicSheet, Report) {
    let mut report = Report::default();
    let sheet = convert(doc, opts, &mut report);
    // Through the native writer and parser, as a user gets it.
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    (SnxSchematic::parse(&text).unwrap().sheet, report)
}

fn at(x: f64, y: f64) -> Point {
    Point::new(x * 0.0254, (10000.0 - y) * 0.0254)
}

#[track_caller]
fn same(got: Point, want: Point) {
    assert_eq!(got.um_key(), want.um_key(), "{got:?} != {want:?}");
}

fn codes(report: &Report) -> Vec<&str> {
    report.items().iter().map(|i| i.code).collect()
}

fn entry_at(sheet: &SchematicSheet, name: &str) -> Point {
    let on = |c: &HarnessConnector| {
        let i = c.entries.iter().position(|e| e.name == name)?;
        Some(c.entry_point(i))
    };
    sheet.harness.connectors.iter().find_map(on).unwrap()
}

#[test]
fn a_connector_leaving_right() {
    let (sheet, report) = run(&doc(&[], &[&RIGHT[..], &[WIRE]].concat()), &hierarchical());
    let c = &sheet.harness.connectors[0];
    assert_eq!(c.harness_type, "BUS");
    let names: Vec<&str> = c.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["A", "B"]);
    same(entry_at(&sheet, "A"), at(1000.0, 4950.0));
    same(entry_at(&sheet, "B"), at(1000.0, 4850.0));
    same(c.tip_point(), at(1600.0, 4900.0));
    // The tip is where the source had it, so only the drawn line is there.
    assert_eq!(sheet.harness.wires.len(), 1);
    same(sheet.harness.wires[0].start, at(1600.0, 4900.0));
    same(sheet.harness.wires[0].end, at(1700.0, 4900.0));
    assert!(report.is_empty(), "{report}");
}

#[test]
fn a_connector_leaving_left_lists_its_entries_upwards() {
    // No HarnessConnectorSide: 0, left. The entries are on the right side.
    let additional = [
        "|RECORD=215|Location.X=200|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|",
        RIGHT[1],
        RIGHT[2],
        RIGHT[3],
    ];
    let (sheet, _) = run(&doc(&[], &additional), &hierarchical());
    let c = &sheet.harness.connectors[0];
    assert_eq!(c.rotation, 180.0);
    same(entry_at(&sheet, "A"), at(2600.0, 4950.0));
    same(entry_at(&sheet, "B"), at(2600.0, 4850.0));
    same(c.tip_point(), at(2000.0, 4900.0));
    assert!(sheet.harness.wires.is_empty());
}

#[test]
fn connectors_leaving_up_and_down() {
    for (side, entries_y, tip_y) in [(2, 4400.0, 5000.0), (3, 5000.0, 4400.0)] {
        let connector = format!(
            "|RECORD=215|Location.X=200|Location.Y=500|XSize=20|YSize=60|PrimaryConnectionPosition=10|HarnessConnectorSide={side}|"
        );
        let additional = [connector.as_str(), RIGHT[1], RIGHT[2], RIGHT[3]];
        let (sheet, _) = run(&doc(&[], &additional), &hierarchical());
        same(entry_at(&sheet, "A"), at(2050.0, entries_y));
        same(entry_at(&sheet, "B"), at(2150.0, entries_y));
        same(sheet.harness.connectors[0].tip_point(), at(2100.0, tip_y));
    }
}

#[test]
fn uneven_entries_split_and_stay_on_one_harness() {
    // A third entry after a gap, and a harness that leaves off centre.
    let additional = [
        "|RECORD=215|Location.X=100|Location.Y=500|XSize=60|YSize=50|PrimaryConnectionPosition=20|HarnessConnectorSide=1|",
        RIGHT[1],
        RIGHT[2],
        RIGHT[3],
        "|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=4|Name=C|",
    ];
    let (sheet, report) = run(&doc(&[], &additional), &hierarchical());
    assert_eq!(sheet.harness.connectors.len(), 2);
    same(entry_at(&sheet, "A"), at(1000.0, 4950.0));
    same(entry_at(&sheet, "B"), at(1000.0, 4850.0));
    same(entry_at(&sheet, "C"), at(1000.0, 4600.0));
    for c in &sheet.harness.connectors {
        let tip = c.tip_point().um_key();
        let wire = sheet.harness.wires.iter().find(|w| w.start.um_key() == tip);
        same(wire.expect("a wire from the tip").end, at(1600.0, 4800.0));
    }
    assert_eq!(codes(&report), ["sch.harness_connector_split"]);
}

fn hierarchical() -> SchOptions {
    SchOptions::default()
}

fn flat() -> SchOptions {
    SchOptions {
        port_scope: PortScope::Global,
        ..Default::default()
    }
}

#[test]
fn a_harness_port_keeps_its_type() {
    let (sheet, report) = run(
        &doc(&[PORT], &[&RIGHT[..], &[WIRE]].concat()),
        &hierarchical(),
    );
    let port = sheet.labels.iter().find(|l| l.text == "P").unwrap();
    assert_eq!(port.label_type, LabelType::Hierarchical);
    // The port is on the wire that ends on the tip of a BUS connector.
    let wire = &sheet.harness.wires[0];
    same(port.position, wire.end);
    same(sheet.harness.connectors[0].tip_point(), wire.start);
    assert_eq!(sheet.harness.connectors[0].harness_type, "BUS");
    assert!(report.is_empty(), "{report}");

    // On a harness with nothing to carry the type, the loss is reported.
    let (_, report) = run(&doc(&[PORT], &[WIRE]), &hierarchical());
    assert_eq!(codes(&report), ["sch.harness_port_type_dropped"]);
}

#[test]
fn a_port_dropped_on_the_tip_gets_a_wire_to_lie_on() {
    let port = "|RECORD=18|Name=P|HarnessType=BUS|Location.X=160|Location.Y=490|Width=50|";
    let (sheet, _) = run(&doc(&[port], &RIGHT), &hierarchical());
    assert_eq!(sheet.harness.wires.len(), 1);
    same(sheet.harness.wires[0].start, at(1600.0, 4900.0));
    same(sheet.harness.wires[0].end, at(1600.0, 4900.0));
}

#[test]
fn sheet_entries_keep_or_take_the_harness_type() {
    let symbol = "|RECORD=15|UniqueID=SH1|Location.X=170|Location.Y=500|XSize=50|YSize=50|";
    for entry in [
        "|RECORD=16|OwnerIndex=1|Name=P|DistanceFromTop=1|HarnessType=BUS|",
        "|RECORD=16|OwnerIndex=1|Name=P|DistanceFromTop=1|",
    ] {
        let (sheet, _) = run(
            &doc(&[symbol, entry], &[&RIGHT[..], &[WIRE]].concat()),
            &hierarchical(),
        );
        let pin = &sheet.child_sheets[0].pins[0];
        assert_eq!(sheet.harness.entry_type(pin.uuid), Some("BUS"));
        same(pin.position, sheet.harness.wires[0].end);
    }
}

fn flat_sheet(label_a: &str) -> SchDoc {
    let label = format!("|RECORD=25|Location.X=85|Location.Y=495|Text={label_a}|");
    doc(
        &[PORT, SIGNAL_A, SIGNAL_B, &label],
        &[&RIGHT[..], &[WIRE]].concat(),
    )
}

fn globals(sheet: &SchematicSheet) -> Vec<(&str, Point)> {
    sheet
        .labels
        .iter()
        .filter(|l| l.label_type == LabelType::Global && l.text != "P")
        .map(|l| (l.text.as_str(), l.position))
        .collect()
}

#[test]
fn a_flat_design_joins_each_signal_by_a_global_label() {
    let sheet = flat_sheet("SIG_A");
    let (out, report) = run(&sheet, &flat());
    let got = globals(&out);
    assert_eq!(got.len(), 2);
    assert_eq!((got[0].0, got[1].0), ("P.A", "P.B"));
    // At the loose ends of the wires, off the connector.
    same(got[0].1, at(800.0, 4950.0));
    same(got[1].1, at(800.0, 4850.0));
    assert_eq!(codes(&report), ["sch.harness_port_labels"]);

    // With the net's own name, when every sheet agrees on it.
    let names = port_signal_names([&sheet, &flat_sheet("SIG_A")]);
    assert_eq!(names, HashMap::from([("P.A".into(), "SIG_A".into())]));
    let opts = SchOptions {
        harness_net_names: names,
        ..flat()
    };
    let (out, _) = run(&sheet, &opts);
    assert_eq!(globals(&out)[0].0, "SIG_A");

    // A hierarchical design joins through its sheet entries instead.
    let (out, _) = run(&sheet, &hierarchical());
    assert!(globals(&out).is_empty());
}

/// The connector entries of `sheet` grouped by net, each net with its global
/// names. Wires join at shared ends and junctions, labels of one name join.
fn nets(sheet: &SchematicSheet) -> Vec<Vec<String>> {
    let key = |p: Point| p.um_key();
    let on = |p: Point, a: Point, b: Point| {
        let along = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        let inside = |v: f64, a: f64, b: f64| v > a.min(b) - 1e-6 && v < a.max(b) + 1e-6;
        along.abs() < 1e-6 && inside(p.x, a.x, b.x) && inside(p.y, a.y, b.y)
    };
    // Every group holds points and names; groups sharing one are merged.
    let mut groups: Vec<std::collections::BTreeSet<String>> = Vec::new();
    for w in &sheet.wires {
        let ends = [w.start, w.end].map(|p| format!("at {:?}", key(p)));
        groups.push(ends.into_iter().collect());
    }
    // A junction joins every wire it lies on.
    for j in &sheet.junctions {
        let mut group = std::collections::BTreeSet::from([format!("at {:?}", key(j.position))]);
        for w in &sheet.wires {
            if on(j.position, w.start, w.end) {
                group.insert(format!("at {:?}", key(w.start)));
            }
        }
        groups.push(group);
    }
    for l in &sheet.labels {
        let name = match l.label_type {
            LabelType::Net | LabelType::Global => format!("name {}", l.text),
            _ => continue,
        };
        let mut group = std::collections::BTreeSet::from([name]);
        group.insert(format!("at {:?}", key(l.position)));
        for w in &sheet.wires {
            if on(l.position, w.start, w.end) {
                group.insert(format!("at {:?}", key(w.start)));
            }
        }
        if l.label_type == LabelType::Global {
            group.insert(format!("global {}", l.text));
        }
        groups.push(group);
    }
    for c in &sheet.harness.connectors {
        for (i, e) in c.entries.iter().enumerate() {
            let at = format!("at {:?}", key(c.entry_point(i)));
            groups.push([at, format!("entry {}", e.name)].into_iter().collect());
        }
    }
    let mut out: Vec<std::collections::BTreeSet<String>> = Vec::new();
    for mut group in groups {
        let (joined, apart): (Vec<_>, Vec<_>) =
            out.into_iter().partition(|g| !g.is_disjoint(&group));
        group.extend(joined.into_iter().flatten());
        out = apart;
        out.push(group);
    }
    let shown = |s: &String| s.starts_with("entry") || s.starts_with("global");
    let mut nets: Vec<Vec<String>> = out
        .into_iter()
        .map(|g| g.into_iter().filter(shown).collect())
        .collect();
    nets.retain(|n: &Vec<String>| !n.is_empty());
    nets.sort();
    nets
}

/// [`nets`] as a global label right on each entry would give them.
fn nets_with_labels_at_entries(sheet: &SchDoc, names: [(&str, &str); 2]) -> Vec<Vec<String>> {
    let (mut plain, _) = run(sheet, &hierarchical());
    for l in &mut plain.labels {
        if l.label_type == LabelType::Hierarchical {
            l.label_type = LabelType::Global;
        }
    }
    for (entry, text) in names {
        let at = entry_at(&plain, entry);
        plain.labels.push(Label::new(text, at, LabelType::Global));
    }
    nets(&plain)
}

#[test]
fn a_label_of_the_same_name_becomes_the_global_one() {
    // P.A is at the loose end of its wire, and again on another wire.
    let sheet = doc(
        &[
            PORT,
            SIGNAL_A,
            SIGNAL_B,
            "|RECORD=25|Location.X=80|Location.Y=495|Text=P.A|",
            "|RECORD=25|Location.X=300|Location.Y=300|Text=P.A|",
            "|RECORD=27|LocationCount=2|X1=300|Y1=300|X2=320|Y2=300|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    let (out, _) = run(&sheet, &flat());
    let named: Vec<_> = out.labels.iter().filter(|l| l.text == "P.A").collect();
    let types: Vec<LabelType> = named.iter().map(|l| l.label_type).collect();
    assert_eq!(types, [LabelType::Global, LabelType::Net]);
    same(named[0].position, at(800.0, 4950.0));
    // The flag points away from its wire.
    assert_eq!(named[0].rotation, 180.0);
    let want = nets_with_labels_at_entries(&sheet, [("A", "P.A"), ("B", "P.B")]);
    assert_eq!(nets(&out), want);
}

#[test]
fn a_label_stays_off_wires_and_parts_at_the_far_end() {
    // A's wire ends on a power port, B's on a port: neither end is free.
    // A wire of another net boxes both far ends in (left, above A, below
    // B), so no stub is clear (#31) and the labels fall back to the
    // entries.
    let sheet = doc(
        &[
            PORT,
            SIGNAL_A,
            SIGNAL_B,
            "|RECORD=17|UniqueID=PW1|Text=VCC|Location.X=80|Location.Y=495|",
            "|RECORD=18|Name=X|Location.X=30|Location.Y=485|Width=50|",
            "|RECORD=27|LocationCount=4|X1=85|Y1=500|X2=75|Y2=500|X3=75|Y3=480|X4=85|Y4=480|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    let (out, report) = run(&sheet, &flat());
    let on_wire = codes(&report);
    let on_wire = on_wire
        .iter()
        .filter(|c| **c == "sch.harness_label_on_wire");
    assert_eq!(on_wire.count(), 2);
    for (entry, text) in [("A", "P.A"), ("B", "P.B")] {
        let l = out.labels.iter().find(|l| l.text == text).unwrap();
        same(l.position, entry_at(&out, entry));
        // Outwards: the connector and the entry's name are to the right.
        assert_eq!(l.rotation, 180.0);
    }
    let want = nets_with_labels_at_entries(&sheet, [("A", "P.A"), ("B", "P.B")]);
    assert_eq!(nets(&out), want);
}

/// The fixture above without the boxing wire (#31). A's far end, on the
/// power port, has a clear stub, off the power symbol's body; B's far end
/// is the port's own label, so B has no stub and falls back to its entry.
#[test]
fn at_the_far_end_a_takes_a_stub_and_b_falls_back() {
    let sheet = doc(
        &[
            PORT,
            SIGNAL_A,
            SIGNAL_B,
            "|RECORD=17|UniqueID=PW1|Text=VCC|Location.X=80|Location.Y=495|",
            "|RECORD=18|Name=X|Location.X=30|Location.Y=485|Width=50|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    let (out, report) = run(&sheet, &flat());
    let codes = codes(&report);
    let count = |code: &str| codes.iter().filter(|c| **c == code).count();
    assert_eq!(count("sch.harness_label_stub"), 1);
    assert_eq!(count("sch.harness_label_on_wire"), 1);
    let a = out.labels.iter().find(|l| l.text == "P.A").unwrap();
    let key = a.position.um_key();
    assert_ne!(key, entry_at(&out, "A").um_key());
    let stub = out.wires.iter().find(|w| w.end.um_key() == key).unwrap();
    let crossed = signex_types::schematic::symbol_crossed_by(&out, stub.start, stub.end);
    assert!(crossed.is_none(), "the stub crosses {crossed:?}");
    let b = out.labels.iter().find(|l| l.text == "P.B").unwrap();
    same(b.position, entry_at(&out, "B"));
}

/// #28: A's wire ends on the middle of an upright wire, so a junction joins
/// them, and the signal's label goes to the loose end of the joined net.
#[test]
fn a_signal_joined_through_an_added_junction_takes_the_joined_nets_loose_end() {
    let sheet = doc(
        &[
            PORT,
            SIGNAL_A,
            SIGNAL_B,
            "|RECORD=27|LocationCount=2|X1=80|Y1=520|X2=80|Y2=490|",
            "|RECORD=18|Name=X|Location.X=30|Location.Y=485|Width=50|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    let (out, report) = run(&sheet, &flat());
    let codes = codes(&report);
    let added = codes.iter().filter(|c| **c == "sch.junction_added");
    assert_eq!(added.count(), 1);
    let l = out.labels.iter().find(|l| l.text == "P.A").unwrap();
    same(l.position, at(800.0, 4900.0));
    let want = nets_with_labels_at_entries(&sheet, [("A", "P.A"), ("B", "P.B")]);
    assert_eq!(nets(&out), want);
}

#[test]
fn a_net_name_that_could_short_is_not_used() {
    let a = flat_sheet("SIG");
    assert!(port_signal_names([&a, &flat_sheet("OTHER")]).is_empty());
    // SIG is also the name of B.
    let b = doc(
        &[
            PORT,
            SIGNAL_B,
            "|RECORD=25|Location.X=85|Location.Y=485|Text=SIG|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    assert!(port_signal_names([&a, &b]).is_empty());
    // On another sheet SIG names a net that is not on the harness.
    let c = doc(
        &[
            PORT,
            SIGNAL_A,
            "|RECORD=25|Location.X=900|Location.Y=900|Text=SIG|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    assert!(port_signal_names([&a, &c]).is_empty());
}

#[test]
fn a_nested_harness_is_labelled_by_path_and_defined() {
    // An UP connector whose entry X continues as the BUS harness.
    let up = [
        "|RECORD=215|Location.X=170|Location.Y=500|XSize=60|YSize=20|PrimaryConnectionPosition=10|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=5|DistanceFromTop=1|Name=X|",
        "|RECORD=217|OwnerIndexAdditionalList=T|OwnerIndex=5|Text=UP|",
    ];
    let additional = [&RIGHT[..], &[WIRE], &up[..]].concat();
    let port = "|RECORD=18|Name=Q|HarnessType=UP|Location.X=230|Location.Y=490|Width=50|";
    let sheet = doc(&[port, SIGNAL_A], &additional);
    let (out, _) = run(&sheet, &flat());
    let texts: Vec<&str> = globals(&out).iter().map(|(t, _)| *t).collect();
    assert_eq!(texts, ["Q", "Q.X.A"]);

    let defs = definitions(&[], [&sheet], &mut Report::default());
    let up = defs.iter().find(|d| d.name == "UP").unwrap();
    assert_eq!(up.entries[0].harness.as_deref(), Some("BUS"));
}

#[test]
fn definitions_come_from_the_files_then_the_connectors() {
    let files = vec![
        (
            "one.Harness".to_string(),
            HarnessFile::parse("OTHER=X,Y\r\nBUS=A\r\n"),
        ),
        (
            "two.Harness".to_string(),
            HarnessFile::parse("OTHER=Y,X\r\nBUS=A,Z\r\njunk\r\n"),
        ),
    ];
    let mut report = Report::default();
    let sheet = doc(&[], &RIGHT);
    let defs = definitions(&files, [&sheet], &mut report);
    let got: Vec<(&str, Vec<&str>)> = defs
        .iter()
        .map(|d| (d.name.as_str(), d.entry_names()))
        .collect();
    assert_eq!(
        got,
        [("OTHER", vec!["X", "Y"]), ("BUS", vec!["A", "Z", "B"])]
    );
    // Another order is the same definition; other entries are not.
    assert_eq!(
        codes(&report),
        [
            "project.harness_line_unread",
            "project.harness_definition_merged"
        ]
    );
}

#[test]
fn malformed_harnesses_convert_without_panic() {
    let additional = [
        // No type, no size, no entries.
        "|RECORD=215|HarnessConnectorSide=3|",
        "|RECORD=215|XSize=-5|YSize=x|HarnessConnectorSide=1|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=1|DistanceFromTop=-3|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=1|DistanceFromTop=-3|",
        "|RECORD=216|OwnerIndexAdditionalList=T|OwnerIndex=77|Name=lost|",
        "|RECORD=218|LocationCount=9223372036854775807|",
        "|RECORD=218|LocationCount=1|X1=1|Y1=1|",
        "|RECORD=225|",
    ];
    for opts in [hierarchical(), flat()] {
        let mut report = Report::default();
        let sheet = convert(
            &doc(&["|RECORD=18|HarnessType=T|"], &additional),
            &opts,
            &mut report,
        );
        assert!(!sheet.harness.connectors.is_empty());
        assert!(codes(&report).contains(&"sch.record_dropped"));
        assert!(codes(&report).contains(&"sch.harness_type_missing"));
    }
    let cut = SchDoc::from_streams(&stream(&[SHEET]), Some(&[9, 0, 0, 0, 1])).unwrap();
    let mut report = Report::default();
    convert(&cut, &flat(), &mut report);
    assert_eq!(codes(&report), ["sch.additional_unreadable"]);
}
