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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build_within(&sources(&docs), false, limits);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
    let mut pcb = board(&["||"]);
    pcb.components[0].params = Params::parse(b"|SOURCEDESIGNATOR=|");
    let mut report = Report::default();
    assert_eq!(links(&pcb, &index, &mut report), [None]);
    assert!(report.items()[0].message.contains("never synced"));
}

fn repeat(file: &str, uid: &str, name: &str) -> SheetSymbol {
    SheetSymbol {
        name: name.into(),
        ..symbol(file, uid)
    }
}

/// The links of a board of saved paths (`SOURCEUNIQUEID` only).
fn links_of(index: &PartIndex, paths: &[&str], report: &mut Report) -> Vec<Option<SymbolLink>> {
    let keys: Vec<String> = (paths.iter())
        .map(|p| format!("|SOURCEUNIQUEID={p}|"))
        .collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    links(&board(&keys), index, report)
}

/// Two channels: each saved path names its channel, linked to Signex's
/// channel occurrence (the channel uuid in place of the sheet symbol's
/// step). A part inside the repeat never binds by own id or designator:
/// both name one part per channel.
#[test]
fn two_channels_link_by_path() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![repeat("Ch.SchDoc", "KQPLMZRA", "Repeat(CH,1,2)")],
            ),
        ),
        ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs), false);
    let mut report = Report::default();
    let pcb = board(&[
        "|SOURCEUNIQUEID=\\1KQPLMZRA\\WCJFFTBL|SOURCEDESIGNATOR=R1_A|",
        "|SOURCEUNIQUEID=\\2KQPLMZRA\\WCJFFTBL|SOURCEDESIGNATOR=R1_B|",
        "|SOURCEDESIGNATOR=R1|",
        "|SOURCEUNIQUEID=\\X\\WCJFFTBL|",
    ]);
    let got = links(&pcb, &index, &mut report);
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    let at = |n| InstancePath::root().child(channel_uuid(top[0], n));
    assert_eq!(got[0], link(at(1), &ch));
    assert_eq!(got[1], link(at(2), &ch));
    assert_eq!(got[2..], [None, None]);
    assert_eq!(
        codes(&report),
        ["pcb.part_link_path_broken", "pcb.part_link_ambiguous"]
    );
    assert_eq!(
        named(&report, "pcb.part_link_ambiguous"),
        [json!(["RES0603", "R1"])]
    );
}

/// The vectors of Signex's own `channel_uuid` (signex-net).
#[test]
fn channel_uuids_are_signex_s() {
    let a: Uuid = "6ba7b810-9dad-11d1-80b4-00c04fd430c8".parse().unwrap();
    for (symbol, number, want) in [
        (Uuid::nil(), 1, "5308e1a8-e323-82be-b0ee-a223e88c3bd7"),
        (Uuid::nil(), 2, "9dd904c5-b8f5-8599-b618-4e9278a28250"),
        (a, 1, "e306c621-e599-8ccf-8ed4-c3cb50107d5e"),
        (a, 3, "09d7555e-8bc3-8b51-bea8-784f73355970"),
    ] {
        assert_eq!(channel_uuid(symbol, number).to_string(), want);
    }
}

/// `Repeat(CH,3,4)`: old indexing saves the position 1..2, new indexing
/// the repeat number 3..4; either way the link names channel 3 or 4. The
/// other setting's paths name nothing.
#[test]
fn the_indexing_setting_picks_the_saved_channel_value() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![repeat("Ch.SchDoc", "KQPLMZRA", "Repeat(CH,3,4)")],
            ),
        ),
        ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    let at = |n| link(InstancePath::root().child(channel_uuid(top[0], n)), &ch);
    let paths = [
        "\\1KQPLMZRA\\WCJFFTBL",
        "\\2KQPLMZRA\\WCJFFTBL",
        "\\3KQPLMZRA\\WCJFFTBL",
        "\\4KQPLMZRA\\WCJFFTBL",
    ];
    for (new_indexing, want) in [
        (false, [at(3), at(4), None, None]),
        (true, [None, None, at(3), at(4)]),
    ] {
        let index = PartIndex::build(&sources(&docs), new_indexing);
        let mut report = Report::default();
        assert_eq!(
            links_of(&index, &paths, &mut report),
            want,
            "{new_indexing}"
        );
        let broken = named(&report, "pcb.part_link_path_broken");
        assert_eq!(broken.len(), 1, "{new_indexing}");
        assert_eq!(broken[0].as_array().unwrap().len(), 2, "{new_indexing}");
        assert!(named(&report, "pcb.part_link_channel").is_empty());
    }
}

/// A multi-digit channel value: `\10KQPLMZRA` is channel 10.
#[test]
fn a_multi_digit_channel_value_links() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![repeat("Ch.SchDoc", "KQPLMZRA", "Repeat(CH,9,10)")],
            ),
        ),
        ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    let at = |n| link(InstancePath::root().child(channel_uuid(top[0], n)), &ch);
    let index = PartIndex::build(&sources(&docs), true);
    let mut report = Report::default();
    let got = links_of(
        &index,
        &["\\10KQPLMZRA\\WCJFFTBL", "\\9KQPLMZRA\\WCJFFTBL"],
        &mut report,
    );
    assert_eq!(got, [at(10), at(9)]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// A repeat inside a repeat: one channel step per level, outermost first.
#[test]
fn a_nested_repeat_gives_two_channel_steps() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![repeat("Mid.SchDoc", "OUTEROUT", "Repeat(A,1,2)")],
            ),
        ),
        (
            "Mid.SchDoc",
            sheet(
                vec![],
                vec![
                    repeat("Leaf.SchDoc", "INNERINN", "Repeat(B, 1, 2)"),
                    symbol("Leaf.SchDoc", "PLAINPLA"),
                ],
            ),
        ),
        ("Leaf.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs), false);
    let mut report = Report::default();
    let got = links_of(
        &index,
        &[
            "\\2OUTEROUT\\1INNERINN\\WCJFFTBL",
            "\\1OUTEROUT\\2INNERINN\\WCJFFTBL",
            "\\2OUTEROUT\\PLAINPLA\\WCJFFTBL",
        ],
        &mut report,
    );
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (_, mid) = ids("Mid.SchDoc", &docs[1].1);
    let (leaf, _) = ids("Leaf.SchDoc", &docs[2].1);
    let outer = |n| InstancePath::root().child(channel_uuid(top[0], n));
    assert_eq!(got[0], link(outer(2).child(channel_uuid(mid[0], 1)), &leaf));
    assert_eq!(got[1], link(outer(1).child(channel_uuid(mid[0], 2)), &leaf));
    assert_eq!(got[2], link(outer(2).child(mid[1]), &leaf));
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// Two repeats of different names placing one sheet keep their own
/// counters: each links on its own.
#[test]
fn repeats_of_different_names_on_one_sheet_link() {
    let docs = [
        (
            "Top.SchDoc",
            sheet(
                vec![],
                vec![
                    repeat("Ch.SchDoc", "AAAAAAAA", "Repeat(A,1,2)"),
                    repeat("Ch.SchDoc", "BBBBBBBB", "Repeat(B,1,2)"),
                ],
            ),
        ),
        ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
    ];
    let index = PartIndex::build(&sources(&docs), false);
    let mut report = Report::default();
    let got = links_of(
        &index,
        &["\\2AAAAAAAA\\WCJFFTBL", "\\2BBBBBBBB\\WCJFFTBL"],
        &mut report,
    );
    let (_, top) = ids("Top.SchDoc", &docs[0].1);
    let (ch, _) = ids("Ch.SchDoc", &docs[1].1);
    let at = |s, n| link(InstancePath::root().child(channel_uuid(s, n)), &ch);
    assert_eq!(got, [at(top[0], 2), at(top[1], 2)]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
}

/// Repeats whose channels Signex cannot tell apart stay unlinked and are
/// said as channel, not broken: a repeat form only the source reads
/// (lower-case keyword, text after the `)`), one only Signex reads (a
/// number past 32 bits: the source saves the plain id), and two repeats of
/// one name, case ignored, placing one sheet (a shared counter).
#[test]
fn channels_signex_cannot_tell_apart_are_not_linked() {
    let cases: [(Vec<SheetSymbol>, Vec<&str>); 4] = [
        (
            vec![repeat("Ch.SchDoc", "KQPLMZRA", "repeat(CH,1,2)")],
            vec!["\\1KQPLMZRA\\WCJFFTBL", "\\2kqplmzra\\WCJFFTBL"],
        ),
        (
            vec![repeat("Ch.SchDoc", "KQPLMZRA", "Repeat(CH,1,2) spare")],
            vec!["\\1KQPLMZRA\\WCJFFTBL"],
        ),
        (
            vec![repeat(
                "Ch.SchDoc",
                "KQPLMZRA",
                "Repeat(CH,3000000000,3000000001)",
            )],
            vec!["\\KQPLMZRA\\WCJFFTBL"],
        ),
        (
            vec![
                repeat("Ch.SchDoc", "AAAAAAAA", "Repeat(ch,1,2)"),
                repeat("Ch.SchDoc", "BBBBBBBB", "Repeat(CH,3,4)"),
            ],
            vec!["\\3AAAAAAAA\\WCJFFTBL", "\\1BBBBBBBB\\WCJFFTBL"],
        ),
    ];
    for (symbols, paths) in cases {
        let docs = [
            ("Top.SchDoc", sheet(vec![], symbols)),
            ("Ch.SchDoc", sheet(vec![part("WCJFFTBL", "R1")], vec![])),
        ];
        let index = PartIndex::build(&sources(&docs), false);
        let mut report = Report::default();
        let mut keys = paths.clone();
        // A path through no channel still says broken.
        keys.push("\\X\\WCJFFTBL");
        let got = links_of(&index, &keys, &mut report);
        assert!(got.iter().all(Option::is_none), "{paths:?}");
        let channel = named(&report, "pcb.part_link_channel");
        assert_eq!(channel.len(), 1, "{paths:?}");
        assert_eq!(channel[0].as_array().unwrap().len(), paths.len());
        assert_eq!(named(&report, "pcb.part_link_path_broken").len(), 1);
    }
}

#[test]
fn the_source_repeat_rule() {
    for name in [
        "Repeat(CH,1,2)",
        " repeat ( ch , 0 , 0 ) tail",
        "REPEAT(1x,+3,4)",
        "Repeat(,1,2)",
    ] {
        assert!(source_repeat(name).is_some(), "{name}");
    }
    for name in [
        "Repeat(CH,2,1)",
        "Repeat(CH,-1,2)",
        "Repeat(CH,1)",
        "Repeat(CH,1,2,3)",
        "Repeat(CH,1,2",
        "Repeat(CH,1,3000000000)",
        "Repeated(CH,1,2)",
        "CH",
        "",
    ] {
        assert!(source_repeat(name).is_none(), "{name}");
    }
    assert_eq!(source_repeat("Repeat( ch ,1,2)").unwrap().name, "CH");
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    let index = PartIndex::build(&sources(&named_docs), false);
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
    let index = PartIndex::build(&sources(&docs), false);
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
    assert!(PartIndex::build(&[], false).is_empty());
}
