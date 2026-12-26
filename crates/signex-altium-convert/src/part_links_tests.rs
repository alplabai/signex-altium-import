use altium_format::params::Params;
use altium_format::pcb as apcb;
use altium_format::sch::{Component, SheetSymbol, Text};

use super::*;

fn part(uid: &str, designator: &str) -> Component {
    unit(uid, designator, 1, 1)
}

/// Unit `part` of a part stored with `count` as its part count.
fn unit(uid: &str, designator: &str, part: i32, count: u32) -> Component {
    Component {
        unique_id: uid.into(),
        designator: Some(Text {
            text: designator.into(),
            ..Text::default()
        }),
        current_part_id: part,
        part_count: count,
        lib_reference: "RES".into(),
        ..Component::default()
    }
}

fn symbol(file: &str, uid: &str) -> SheetSymbol {
    SheetSymbol {
        file_name: format!("C:\\proj\\{file}"),
        unique_id: uid.into(),
        ..SheetSymbol::default()
    }
}

fn sheet(components: Vec<Component>, symbols: Vec<SheetSymbol>) -> SchDoc {
    SchDoc {
        components,
        sheet_symbols: symbols,
        ..SchDoc::default()
    }
}

fn sources<'a>(docs: &'a [(&str, SchDoc)]) -> Vec<SheetSource<'a>> {
    (docs.iter())
        .map(|(file, doc)| SheetSource {
            document: format!("Sheets/{file}"),
            file_name: (*file).into(),
            doc,
        })
        .collect()
}

/// A board of components with these saved keys (`|KEY=value|` text).
fn board(keys: &[&str]) -> PcbDoc {
    let components = (keys.iter())
        .map(|k| apcb::Component {
            params: Params::parse(k.as_bytes()),
            pattern: "RES0603".into(),
            ..apcb::Component::default()
        })
        .collect();
    PcbDoc {
        components,
        ..PcbDoc::default()
    }
}

fn ids(file: &str, doc: &SchDoc) -> (Vec<Uuid>, Vec<Uuid>) {
    let key = format!("Sheets/{file}");
    (
        crate::sch::symbol_ids(doc, &key).0,
        crate::sch::child_sheet_ids(doc, &key).0,
    )
}

fn codes(report: &Report) -> Vec<&'static str> {
    report.items().iter().map(|i| i.code).collect()
}

#[test]
fn a_flat_path_links_the_part_on_the_top_sheet() {
    let docs = [("Main.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![]))];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let got = links(
        &board(&["|SOURCEUNIQUEID=\\wcjfftbl|"]),
        &index,
        &mut report,
    );
    let (symbols, _) = ids("Main.SchDoc", &docs[0].1);
    assert_eq!(
        got,
        [Some(SymbolLink::new(InstancePath::root(), [symbols[0]]))]
    );
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

#[test]
fn a_nested_path_names_its_sheet_occurrence() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(vec![], vec![symbol("Mid.SchDoc", "KQPLMZRA")]),
        ),
        (
            "Mid.SchDoc",
            sheet(vec![], vec![symbol("Leaf.SchDoc", "TYUBNMEW")]),
        ),
        ("Leaf.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let got = links(
        &board(&["|SOURCEUNIQUEID=\\KQPLMZRA\\TYUBNMEW\\WCJFFTBL|"]),
        &index,
        &mut report,
    );
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (_, mid) = ids("Mid.SchDoc", &docs[1].1);
    let (leaf, _) = ids("Leaf.SchDoc", &docs[2].1);
    let at = InstancePath::root().child(top[0]).child(mid[0]);
    assert_eq!(got, [Some(SymbolLink::new(at, [leaf[0]]))]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// One sheet placed by two symbols: each occurrence has its own path.
#[test]
fn a_sheet_placed_twice_gives_two_parts_kept_apart() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![
                    symbol("Ch.SchDoc", "AAAAAAAA"),
                    symbol("Ch.SchDoc", "BBBBBBBB"),
                ],
            ),
        ),
        ("Ch.SchDoc", sheet(vec![part("CCCCCCCC", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\BBBBBBBB\\CCCCCCCC|",
        "|SOURCEUNIQUEID=\\AAAAAAAA\\CCCCCCCC|",
        // Stale: its own id is on both occurrences, and so is R1.
        "|SOURCEUNIQUEID=\\ZZZZZZZZ\\CCCCCCCC|SOURCEDESIGNATOR=R1|",
    ]);
    let got = links(&pcb, &index, &mut report);
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    assert_eq!(
        got[0],
        Some(SymbolLink::new(InstancePath::root().child(top[1]), [ch[0]]))
    );
    assert_eq!(
        got[1],
        Some(SymbolLink::new(InstancePath::root().child(top[0]), [ch[0]]))
    );
    assert_eq!(got[2], None);
    assert_eq!(codes(&report), ["pcb.part_link_missing"]);
    assert_eq!(report.items()[0].detail["footprints"], json!(["R1"]));
}

#[test]
fn a_multi_unit_part_links_every_unit() {
    let docs = [(
        "Main.SchDoc",
        sheet(
            vec![unit("AAAAAAAA", "U1", 1, 3), unit("BBBBBBBB", "U1", 2, 3)],
            vec![],
        ),
    )];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    // The path names the highest unit; the lowest would do too.
    let got = links(
        &board(&["|SOURCEUNIQUEID=\\BBBBBBBB|", "|SOURCEUNIQUEID=\\AAAAAAAA|"]),
        &index,
        &mut report,
    );
    let (symbols, _) = ids("Main.SchDoc", &docs[0].1);
    let both = SymbolLink::new(InstancePath::root(), symbols.clone());
    assert_eq!(got[0], Some(both));
    // The part is taken: a second footprint naming it is not bound.
    assert_eq!(got[1], None);
    assert_eq!(codes(&report), ["pcb.part_link_ambiguous"]);
}

#[test]
fn a_stale_path_falls_to_the_part_s_own_id_then_the_designator() {
    let docs = [(
        "Main.SchDoc",
        sheet(
            vec![
                part("WCJFFTBL", "R1"),
                part("QQQQQQQQ", "R2"),
                part("PPPPPPPP", "R?"),
            ],
            vec![],
        ),
    )];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\GONEGONE\\WCJFFTBL|",
        "|SOURCEUNIQUEID=$$$|SOURCEDESIGNATOR=R2|",
        "|SOURCEDESIGNATOR=R?|",
        "|SOURCEUNIQUEID=|",
    ]);
    let got = links(&pcb, &index, &mut report);
    let (symbols, _) = ids("Main.SchDoc", &docs[0].1);
    assert_eq!(
        got[0],
        Some(SymbolLink::new(InstancePath::root(), [symbols[0]]))
    );
    assert_eq!(
        got[1],
        Some(SymbolLink::new(InstancePath::root(), [symbols[1]]))
    );
    assert_eq!(got[2..], [None, None]);
    assert_eq!(
        codes(&report),
        [
            "pcb.part_link_by_leaf",
            "pcb.part_link_by_designator",
            "pcb.part_link_missing"
        ]
    );
    // An unannotated designator is never matched; no name falls back to
    // the footprint's.
    assert_eq!(
        report.items()[2].detail["footprints"],
        json!(["R?", "RES0603"])
    );
}

#[test]
fn a_repeated_channel_is_not_linked() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(vec![], vec![symbol("Ch.SchDoc", "KQPLMZRA")]),
        ),
        ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\1KQPLMZRA\\WCJFFTBL|SOURCEDESIGNATOR=R1_A|",
        "|SOURCEUNIQUEID=\\2KQPLMZRA\\WCJFFTBL|SOURCEDESIGNATOR=R1_B|",
    ]);
    assert_eq!(links(&pcb, &index, &mut report), [None, None]);
    assert_eq!(codes(&report), ["pcb.part_link_channel"]);
    assert!(
        report.items()[0].message.starts_with("2 footprint(s)"),
        "{}",
        report.items()[0].message
    );
}

#[test]
fn saved_paths_are_normalised() {
    assert_eq!(
        saved_path("\\\\Ab\\cD"),
        Some(vec!["ab".into(), "cd".into()])
    );
    assert_eq!(saved_path("  "), None);
    assert_eq!(saved_path("\\$$$"), None);
}

/// A sheet that places itself is walked once, not forever.
#[test]
fn a_sheet_loop_ends() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(vec![], vec![symbol("A.SchDoc", "AAAAAAAA")]),
        ),
        (
            "A.SchDoc",
            sheet(
                vec![part("CCCCCCCC", "R1")],
                vec![symbol("A.SchDoc", "BBBBBBBB")],
            ),
        ),
    ];
    let index = PartIndex::build(&sources(&docs));
    assert_eq!(index.parts.len(), 1);
}

/// A project with no sheets indexes nothing, so `link_parts` returns
/// before it reports anything.
#[test]
fn no_sheets_give_an_empty_index() {
    assert!(PartIndex::build(&[]).is_empty());
}
