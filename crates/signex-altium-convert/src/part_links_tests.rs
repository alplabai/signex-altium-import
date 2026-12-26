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

/// The footprints a report line of `code` names, line by line.
fn named(report: &Report, code: &str) -> Vec<serde_json::Value> {
    (report.items().iter())
        .filter(|i| i.code == code)
        .map(|i| i.detail["footprints"].clone())
        .collect()
}

fn link(sheet: InstancePath, units: &[Uuid]) -> Option<SymbolLink> {
    Some(SymbolLink::new(sheet, units.iter().copied()))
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
    assert_eq!(got, [link(InstancePath::root(), &symbols[..1])]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// The path wins over a renamed reference: R1 on the sheet, R9 saved.
#[test]
fn a_renamed_reference_still_links_by_path() {
    let docs = [(
        "Main.SchDoc",
        sheet(vec![part("WCJFFTBL", "R1"), part("NINENINE", "R9")], vec![]),
    )];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let got = links(
        &board(&["|SOURCEUNIQUEID=\\WCJFFTBL|SOURCEDESIGNATOR=R9|"]),
        &index,
        &mut report,
    );
    let (symbols, _) = ids("Main.SchDoc", &docs[0].1);
    assert_eq!(got, [link(InstancePath::root(), &symbols[..1])]);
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
    let pcb = board(&["|SOURCEUNIQUEID=\\KQPLMZRA\\TYUBNMEW\\WCJFFTBL|"]);
    let got = links(&pcb, &index, &mut report);
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (_, mid) = ids("Mid.SchDoc", &docs[1].1);
    let (leaf, _) = ids("Leaf.SchDoc", &docs[2].1);
    let at = InstancePath::root().child(top[0]).child(mid[0]);
    assert_eq!(got, [link(at, &leaf)]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// One sheet placed by two symbols: each occurrence has its own path; a
/// stale path's own id names both, so it binds neither.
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
        "|SOURCEUNIQUEID=\\ZZZZZZZZ\\CCCCCCCC|SOURCEDESIGNATOR=R1|",
    ]);
    let got = links(&pcb, &index, &mut report);
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    assert_eq!(got[0], link(InstancePath::root().child(top[1]), &ch));
    assert_eq!(got[1], link(InstancePath::root().child(top[0]), &ch));
    assert_eq!(got[2], None);
    assert_eq!(
        codes(&report),
        ["pcb.part_link_path_broken", "pcb.part_link_ambiguous"]
    );
    assert_eq!(named(&report, "pcb.part_link_ambiguous"), [json!(["R1"])]);
}

/// A sheet placed twice, once by a symbol with no id: that occurrence has
/// no whole path, but its part still makes the own id ambiguous.
#[test]
fn an_occurrence_with_no_path_still_counts() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![symbol("Ch.SchDoc", "AAAAAAAA"), symbol("Ch.SchDoc", "")],
            ),
        ),
        ("Ch.SchDoc", sheet(vec![part("CCCCCCCC", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\AAAAAAAA\\CCCCCCCC|",
        "|SOURCEUNIQUEID=\\GONEGONE\\CCCCCCCC|",
        "|SOURCEDESIGNATOR=R1|",
    ]);
    let got = links(&pcb, &index, &mut report);
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    assert_eq!(got[0], link(InstancePath::root().child(top[0]), &ch));
    assert_eq!(got[1..], [None, None]);
    assert_eq!(
        codes(&report),
        ["pcb.part_link_path_broken", "pcb.part_link_ambiguous"]
    );
    assert_eq!(
        named(&report, "pcb.part_link_ambiguous"),
        [json!(["RES0603", "R1"])]
    );
}

/// Two footprints with one path: neither binds, both are named.
#[test]
fn two_claimants_of_one_part_bind_neither() {
    let docs = [("Main.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![]))];
    let index = PartIndex::build(&sources(&docs));
    for keys in [
        [
            "|SOURCEUNIQUEID=\\WCJFFTBL|SOURCEDESIGNATOR=A|",
            "|SOURCEUNIQUEID=\\wcjfftbl|SOURCEDESIGNATOR=B|",
        ],
        [
            "|SOURCEUNIQUEID=\\X\\WCJFFTBL|SOURCEDESIGNATOR=A|",
            "|SOURCEUNIQUEID=\\Y\\WCJFFTBL|SOURCEDESIGNATOR=B|",
        ],
        ["|SOURCEDESIGNATOR=R1|", "|SOURCEDESIGNATOR=r1|"],
    ] {
        let mut report = Report::default();
        let got = links(&board(&keys), &index, &mut report);
        assert_eq!(got, [None, None], "{keys:?}");
        let ambiguous = named(&report, "pcb.part_link_ambiguous");
        assert_eq!(ambiguous.len(), 1, "{keys:?}");
        assert_eq!(ambiguous[0].as_array().unwrap().len(), 2, "{keys:?}");
    }
    // A part contested by whole path stays refused: a third footprint by
    // a stale path's own id and a fourth by designator alone bind neither.
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\WCJFFTBL|SOURCEDESIGNATOR=A|",
        "|SOURCEUNIQUEID=\\WCJFFTBL|SOURCEDESIGNATOR=B|",
        "|SOURCEUNIQUEID=\\X\\WCJFFTBL|SOURCEDESIGNATOR=C|",
        "|SOURCEDESIGNATOR=R1|",
    ]);
    let mut report = Report::default();
    assert_eq!(links(&pcb, &index, &mut report), [None, None, None, None]);
    assert_eq!(
        named(&report, "pcb.part_link_ambiguous"),
        [json!(["A", "B", "C", "R1"])]
    );
}

/// Past the parts cap the index is incomplete: whole paths still bind,
/// own ids and designators do not.
#[test]
fn the_parts_cap_makes_the_index_incomplete() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![part("TOPPART1", "R1")],
                vec![symbol("Ch.SchDoc", "AAAAAAAA")],
            ),
        ),
        (
            "Ch.SchDoc",
            sheet(vec![part("CHILDPRT", "R2"), part("CHILD2", "R3")], vec![]),
        ),
    ];
    let limits = Limits {
        occurrences: MAX_OCCURRENCES,
        parts: 2,
    };
    let index = PartIndex::build_within(&sources(&docs), limits);
    assert!(index.incomplete);
    assert_eq!(index.parts.len(), 1, "the child sheet would pass the cap");
    let mut report = Report::default();
    let pcb = board(&["|SOURCEUNIQUEID=\\TOPPART1|", "|SOURCEDESIGNATOR=R1|"]);
    let got = links(&pcb, &index, &mut report);
    assert!(got[0].is_some());
    assert_eq!(got[1], None);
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
    // The path names the highest unit; the second footprint names the
    // lowest by its own id, a later pass: the part is taken.
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\BBBBBBBB|",
        "|SOURCEUNIQUEID=\\X\\AAAAAAAA|",
    ]);
    let got = links(&pcb, &index, &mut report);
    let (symbols, _) = ids("Main.SchDoc", &docs[0].1);
    assert_eq!(got[0], link(InstancePath::root(), &symbols));
    assert_eq!(got[1], None);
    assert_eq!(
        codes(&report),
        ["pcb.part_link_path_broken", "pcb.part_link_ambiguous"]
    );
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
    assert_eq!(got[0], link(InstancePath::root(), &symbols[..1]));
    assert_eq!(got[1], link(InstancePath::root(), &symbols[1..2]));
    assert_eq!(got[2..], [None, None]);
    assert_eq!(
        codes(&report),
        [
            "pcb.part_link_by_leaf",
            "pcb.part_link_by_designator",
            "pcb.part_link_path_broken",
            "pcb.part_link_missing",
            "pcb.part_link_missing",
        ]
    );
    // An unannotated designator is never matched; a component with no key
    // was never synced.
    let missing = named(&report, "pcb.part_link_missing");
    assert_eq!(missing, [json!(["RES0603"]), json!(["R?"])]);
    assert!(report.items()[3].message.contains("never synced"));
}

/// An empty saved designator and no path: never synced.
#[test]
fn a_component_with_no_key_was_never_synced() {
    let docs = [("Main.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![]))];
    let index = PartIndex::build(&sources(&docs));
    let mut pcb = board(&["||"]);
    pcb.components[0].params = Params::parse(b"|SOURCEDESIGNATOR=|");
    let mut report = Report::default();
    assert_eq!(links(&pcb, &index, &mut report), [None]);
    assert!(report.items()[0].message.contains("never synced"));
}

#[test]
fn a_repeated_channel_is_not_linked() {
    let mut repeat = symbol("Ch.SchDoc", "KQPLMZRA");
    repeat.name = "Repeat(CH,1,2)".into();
    let docs = [
        ("Top.SchDoc", sheet(vec![], vec![repeat])),
        ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\1KQPLMZRA\\WCJFFTBL|SOURCEDESIGNATOR=R1_A|",
        "|SOURCEUNIQUEID=\\2KQPLMZRA\\WCJFFTBL|SOURCEDESIGNATOR=R1_B|",
        // A part inside a repeat never binds by own id or designator.
        "|SOURCEDESIGNATOR=R1|",
        "|SOURCEUNIQUEID=\\X\\WCJFFTBL|",
    ]);
    assert_eq!(links(&pcb, &index, &mut report), [None, None, None, None]);
    assert_eq!(
        codes(&report),
        [
            "pcb.part_link_path_broken",
            "pcb.part_link_ambiguous",
            "pcb.part_link_channel"
        ]
    );
    let channel = &report.items()[2].message;
    assert!(channel.starts_with("2 footprint(s)"), "{channel}");
}

#[test]
fn saved_paths_are_normalised_and_never_panic() {
    assert_eq!(
        saved_path("\\\\Ab\\cD"),
        Some(vec!["ab".into(), "cd".into()])
    );
    assert_eq!(
        saved_path("ABC\\DEF"),
        Some(vec!["abc".into(), "def".into()])
    );
    assert_eq!(
        saved_path("\\A\\\\ \\B"),
        Some(vec!["a".into(), "b".into()])
    );
    assert_eq!(saved_path("\\\\\\\\"), None);
    assert_eq!(saved_path("  "), None);
    assert_eq!(saved_path("\\$$$"), None);
    assert_eq!(saved_path("\\\u{c4}BC"), Some(vec!["\u{c4}bc".into()]));
    let long = "\\SEGMENTS".repeat(20_000);
    assert_eq!(saved_path(&long).map(|s| s.len()), Some(20_000));
    let docs = [("Main.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![]))];
    let index = PartIndex::build(&sources(&docs));
    let keys = format!("|SOURCEUNIQUEID={long}|");
    let mut report = Report::default();
    assert_eq!(
        links(
            &board(&[&keys, "|SOURCEUNIQUEID=\\\\\\\\|"]),
            &index,
            &mut report
        ),
        [None, None]
    );
}

/// A sheet that places itself is walked once, not forever, and makes the
/// index incomplete.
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
    assert!(index.incomplete);
}

/// 18 levels that each place the next sheet twice: the walk stops at the
/// cap, whole paths still bind, and nothing binds by own id.
#[test]
fn a_fan_out_past_the_cap_is_cut_and_said() {
    let docs: Vec<(String, SchDoc)> = (0..18)
        .map(|k| {
            let next = format!("L{}.SchDoc", k + 1);
            let symbols = if k < 17 {
                vec![
                    symbol(&next, &format!("S{k}A")),
                    symbol(&next, &format!("S{k}B")),
                ]
            } else {
                vec![]
            };
            let parts = if k == 0 {
                vec![part("TOPPART1", "R1")]
            } else {
                vec![part(&format!("P{k}"), "")]
            };
            (format!("L{k}.SchDoc"), sheet(parts, symbols))
        })
        .collect();
    let named_docs: Vec<(&str, SchDoc)> = (docs.iter())
        .map(|(n, d)| (n.as_str(), d.clone()))
        .collect();
    let index = PartIndex::build(&sources(&named_docs));
    assert!(index.incomplete);
    assert_eq!(index.occurrences, MAX_OCCURRENCES);
    let mut report = Report::default();
    let got = links(
        &board(&[
            "|SOURCEUNIQUEID=\\TOPPART1|",
            "|SOURCEUNIQUEID=\\X\\TOPPART1|",
        ]),
        &index,
        &mut report,
    );
    assert!(got[0].is_some());
    assert_eq!(got[1], None);
    let missing = report
        .items()
        .iter()
        .find(|i| i.code == "pcb.part_link_missing")
        .unwrap();
    assert!(missing.message.contains("too many"), "{}", missing.message);
}

/// A same-named sheet that lost the file-name collision is no root.
#[test]
fn a_shadowed_sheet_is_no_root() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(vec![], vec![symbol("Ch.SchDoc", "AAAAAAAA")]),
        ),
        ("Ch.SchDoc", sheet(vec![part("LOSTLOST", "R1")], vec![])),
        ("ch.schdoc", sheet(vec![part("WONWONWO", "R2")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs));
    let mut report = Report::default();
    let got = links(
        &board(&["|SOURCEUNIQUEID=\\LOSTLOST|"]),
        &index,
        &mut report,
    );
    assert_eq!(got, [None]);
    assert_eq!(index.parts.len(), 1);
}

#[test]
fn no_sheets_give_an_empty_index() {
    assert!(PartIndex::build(&[]).is_empty());
}
