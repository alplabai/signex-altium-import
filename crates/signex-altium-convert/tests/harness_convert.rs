//! Signal harnesses to native harness objects, over small synthetic sheets.
//! Every sheet is 10000 mil square, so `y` mils land at `(10000 - y)` down.

use std::collections::HashMap;

use altium_format::harness_file::HarnessFile;
use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::harness::definitions;
use signex_altium_convert::sch::{PortScope, SchOptions, convert};
use signex_types::format::SnxSchematic;
use signex_types::schematic::{HarnessConnector, LabelType, Point, SchematicSheet};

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

/// #119: Signex joins a flat design's harness ports by name itself (signex
/// #4374), so the port stays a global label and nothing is added for its
/// signals: no label, no stub wire, no junction, and the net label keeps its
/// kind. The sheet is the hierarchical conversion with only the port's kind
/// changed.
#[test]
fn a_flat_design_adds_nothing_for_its_harness_port() {
    let sheet = flat_sheet("SIG_A");
    let (out, report) = run(&sheet, &flat());
    assert!(globals(&out).is_empty(), "{:?}", globals(&out));
    let port = out.labels.iter().find(|l| l.text == "P").unwrap();
    assert_eq!(port.label_type, LabelType::Global);
    let own = out.labels.iter().find(|l| l.text == "SIG_A").unwrap();
    assert_eq!(own.label_type, LabelType::Net);
    assert_eq!(out.labels.len(), 2);
    assert_eq!(out.wires.len(), 2);
    assert!(out.junctions.is_empty());
    assert!(report.is_empty(), "{report}");

    let (plain, _) = run(&sheet, &hierarchical());
    assert_eq!(plain.wires.len(), out.wires.len());
    assert_eq!(plain.labels.len(), out.labels.len());
}

/// A part `reference` with one pin `1` whose end is at `at`, on `sheet`.
fn one_pin_part(sheet: &mut SchematicSheet, reference: &str, at: Point) {
    use signex_types::schematic::{LibPin, LibSymbol, Pin, PinDirection, PinShapeStyle, Symbol};
    let lib_id = format!("test:{reference}");
    let pin = Pin {
        direction: PinDirection::Passive,
        shape_style: PinShapeStyle::Plain,
        inside_mark: None,
        position: Point::new(0.0, 0.0),
        rotation: 0.0,
        length: 0.0,
        name: String::new(),
        number: "1".into(),
        visible: true,
        name_visible: true,
        number_visible: true,
    };
    let symbol = LibSymbol {
        id: lib_id.clone(),
        reference: String::new(),
        value: String::new(),
        footprint: String::new(),
        datasheet: String::new(),
        description: String::new(),
        keywords: String::new(),
        fp_filters: String::new(),
        in_bom: true,
        on_board: true,
        in_pos_files: true,
        duplicate_pin_numbers_are_jumpers: false,
        graphics: Vec::new(),
        pins: vec![LibPin {
            unit: 0,
            body_style: 1,
            pin,
        }],
        show_pin_numbers: true,
        show_pin_names: true,
        pin_name_offset: 0.0,
    };
    sheet.lib_symbols.insert(lib_id.clone(), symbol);
    sheet.symbols.push(Symbol {
        uuid: uuid::Uuid::new_v4(),
        lib_id,
        reference: reference.into(),
        position: at,
        ..Default::default()
    });
}

/// A flat project of `sheets` (each a root page) as Signex nets it.
fn project_netlist(sheets: Vec<(&str, SchematicSheet)>) -> signex_net::ProjectNetlist {
    use signex_net::{ProjectGraph, ProjectRoot, SheetKey, build_project_netlist};
    let roots: Vec<ProjectRoot> = sheets
        .iter()
        .map(|(key, _)| ProjectRoot {
            key: SheetKey::new(*key),
        })
        .collect();
    let sheets: HashMap<SheetKey, SchematicSheet> = sheets
        .into_iter()
        .map(|(key, sheet)| (SheetKey::new(key), sheet))
        .collect();
    let resolved: HashMap<SheetKey, HashMap<String, SheetKey>> =
        sheets.keys().map(|k| (k.clone(), HashMap::new())).collect();
    build_project_netlist(&ProjectGraph {
        sheets: &sheets,
        resolved: &resolved,
        roots: &roots,
    })
}

fn on_one_net(p: &signex_net::ProjectNetlist, a: &str, b: &str) -> bool {
    let has = |net: &signex_types::net::Net, reference: &str| {
        net.terminals
            .iter()
            .any(|t| t.reference == reference && t.pin == "1")
    };
    p.netlist.nets.iter().any(|net| has(net, a) && has(net, b))
}

/// #119: two flat sheets with the harness port P: with the ports global,
/// Signex's own project netlist joins signal A of one sheet with signal A of
/// the other and B with B, and never A with B; with hierarchical ports the
/// sheets join nothing.
#[test]
fn a_flat_two_sheet_harness_joins_per_leaf_in_signexs_netlist() {
    let sheets = |opts: &SchOptions| {
        let mut out = Vec::new();
        for (key, refs) in [("a.snxsch", ["U1", "U2"]), ("b.snxsch", ["U3", "U4"])] {
            let (mut sheet, _) = run(
                &doc(&[PORT, SIGNAL_A, SIGNAL_B], &[&RIGHT[..], &[WIRE]].concat()),
                opts,
            );
            one_pin_part(&mut sheet, refs[0], at(800.0, 4950.0));
            one_pin_part(&mut sheet, refs[1], at(800.0, 4850.0));
            out.push((key, sheet));
        }
        out
    };
    let flat_nets = project_netlist(sheets(&flat()));
    assert!(on_one_net(&flat_nets, "U1", "U3"), "A with A");
    assert!(on_one_net(&flat_nets, "U2", "U4"), "B with B");
    assert!(!on_one_net(&flat_nets, "U1", "U4"));
    assert!(!on_one_net(&flat_nets, "U1", "U2"));

    let apart = project_netlist(sheets(&hierarchical()));
    assert!(!on_one_net(&apart, "U1", "U3"));
    assert!(!on_one_net(&apart, "U2", "U4"));
}

/// #119: a net label whose text a harness signal would have taken stays a
/// net label; it used to become the signal's global label.
#[test]
fn a_net_label_on_a_harness_signal_keeps_its_kind() {
    let sheet = doc(
        &[
            PORT,
            SIGNAL_A,
            SIGNAL_B,
            "|RECORD=25|Location.X=80|Location.Y=495|Text=P.A|",
        ],
        &[&RIGHT[..], &[WIRE]].concat(),
    );
    let (out, _) = run(&sheet, &flat());
    let named: Vec<_> = out.labels.iter().filter(|l| l.text == "P.A").collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].label_type, LabelType::Net);
}

/// #28: A's wire ends on the middle of an upright wire, so a junction joins
/// them; on a flat design that junction is the only thing added.
#[test]
fn a_flat_signal_joined_through_an_added_junction_gets_only_the_junction() {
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
    assert_eq!(codes(&report), ["sch.junction_added"]);
    assert_eq!(out.junctions.len(), 1);
    assert_eq!(out.wires.len(), 3);
    assert!(
        globals(&out).iter().all(|(t, _)| *t == "X"),
        "{:?}",
        globals(&out)
    );
}

#[test]
fn a_nested_harness_is_defined_and_adds_no_label() {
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
    assert_eq!(texts, ["Q"]);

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
