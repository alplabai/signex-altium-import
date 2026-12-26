//! #86: the layer stack from the header's row families.

use super::*;

const TOP: u32 = 0x0100_0001;
const BOTTOM: u32 = 0x0100_FFFF;

fn mid(n: u32) -> u32 {
    0x0100_0001 + n
}

fn plane(n: u32) -> u32 {
    0x0101_0000 + n
}

/// V9 rows, one per (id, name) in order, with `extra` text appended.
fn v9(rows: &[(u32, &str)]) -> String {
    let mut t = String::from("|V9_MASTERSTACK_ID={M}|");
    for (n, (id, name)) in rows.iter().enumerate() {
        t.push_str(&format!(
            "V9_STACK_LAYER{n}_LAYERID={id}|V9_STACK_LAYER{n}_NAME={name}|V9_STACK_LAYER{n}_COPTHICK=1.4mil|"
        ));
    }
    t
}

/// V8 rows, the same way (no underscore between N and the field).
fn v8(rows: &[(u32, &str)]) -> String {
    let mut t = String::from("|LAYERMASTERSTACK_V8ID={M8}|");
    for (n, (id, name)) in rows.iter().enumerate() {
        t.push_str(&format!(
            "LAYER_V8_{n}LAYERID={id}|LAYER_V8_{n}NAME={name}|"
        ));
    }
    t
}

/// A legacy chain through `bytes`, each with a COPTHICK row.
fn legacy(bytes: &[u32]) -> String {
    let mut t = String::new();
    for (i, b) in bytes.iter().enumerate() {
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        t.push_str(&format!(
            "|LAYER{b}NAME=L{b}|LAYER{b}NEXT={next}|LAYER{b}COPTHICK=1.4mil"
        ));
    }
    t.push('|');
    t
}

fn read(text: &str) -> BoardStack {
    read_stack(&Params::parse(text.as_bytes()))
}

fn copper(stack: &BoardStack) -> Vec<Layer> {
    stack.copper().into_iter().map(|(l, _)| l).collect()
}

/// Test 1: V9, then V8, then legacy; mixed-case keys.
#[test]
fn the_newest_family_present_decides() {
    let v9_rows = v9(&[(TOP, "Top"), (mid(2), "M2"), (BOTTOM, "Bottom")]);
    let v8_rows = v8(&[(TOP, "Top"), (mid(3), "M3"), (BOTTOM, "Bottom")]);
    let old = legacy(&[1, 2, 32]);
    let all = format!("{v9_rows}{v8_rows}{old}").replace("V9_STACK_LAYER", "v9_Stack_Layer");
    let s = read(&all);
    assert_eq!(s.family, Some(StackFamily::V9));
    assert_eq!(copper(&s), [Layer::TOP, Layer(3), Layer::BOTTOM]);
    // The others disagree, and are named.
    assert!(s.notes.iter().any(|n| n.contains("V8")), "{:?}", s.notes);
    assert!(
        s.notes.iter().any(|n| n.contains("legacy")),
        "{:?}",
        s.notes
    );
    let no_v9 = all.replace("V9_MASTERSTACK_ID", "X");
    let s = read(&no_v9);
    assert_eq!(s.family, Some(StackFamily::V8));
    assert_eq!(copper(&s), [Layer::TOP, Layer(4), Layer::BOTTOM]);
    let only_legacy = no_v9.replace("LAYERMASTERSTACK_V8ID", "Y");
    let s = read(&only_legacy);
    assert_eq!(s.family, Some(StackFamily::Legacy));
    assert_eq!(copper(&s), [Layer::TOP, Layer(2), Layer::BOTTOM]);
}

/// Test 2: the row index gives depth, the id gives identity.
#[test]
fn order_comes_from_the_row_not_the_mid_number() {
    let s = read(&v9(&[
        (TOP, "Top"),
        (mid(2), "a"),
        (mid(3), "b"),
        (mid(4), "c"),
        (mid(1), "d"),
        (BOTTOM, "Bottom"),
    ]));
    let want = [
        Layer::TOP,
        Layer(3),
        Layer(4),
        Layer(5),
        Layer(2),
        Layer::BOTTOM,
    ];
    assert_eq!(copper(&s), want);
    assert_eq!(s.copper()[1].1, "a");
    let s = read(&v9(&[
        (TOP, "Top"),
        (mid(1), "m"),
        (plane(2), "p"),
        (BOTTOM, "Bottom"),
    ]));
    assert_eq!(copper(&s), [Layer::TOP, Layer(2), Layer(40), Layer::BOTTOM]);
    assert_eq!(s.rows[2].kind, StackRowKind::Plane);
}

/// Test 3: dielectric ids are identity only; rows come in index order.
#[test]
fn dielectrics_follow_the_rows_not_their_ids() {
    let mut t = String::from("|V9_MASTERSTACK_ID={M}|");
    let rows = [
        (TOP, ""),
        (
            0x0104_0002,
            "|V9_STACK_LAYER1_DIELHEIGHT=10mil|V9_STACK_LAYER1_DIELCONST=4.2",
        ),
        (mid(1), ""),
        (
            0x0104_0001,
            "|V9_STACK_LAYER3_DIELHEIGHT=20mil|V9_STACK_LAYER3_DIELCONST=3.9",
        ),
        (mid(2), ""),
        (
            0x0104_0003,
            "|V9_STACK_LAYER5_DIELHEIGHT=30mil|V9_STACK_LAYER5_DIELCONST=4.5",
        ),
        (BOTTOM, ""),
    ];
    for (n, (id, extra)) in rows.iter().enumerate() {
        t.push_str(&format!("V9_STACK_LAYER{n}_LAYERID={id}{extra}|"));
    }
    let s = read(&t);
    let heights: Vec<(StackRowKind, f64, f64)> = (s.rows.iter())
        .filter_map(|r| {
            r.dielectric
                .as_ref()
                .map(|d| (r.kind, d.height_mils, d.constant))
        })
        .collect();
    assert_eq!(
        heights,
        [
            (StackRowKind::Dielectric, 10.0, 4.2),
            (StackRowKind::Dielectric, 20.0, 3.9),
            (StackRowKind::Dielectric, 30.0, 4.5)
        ]
    );
    let kinds: Vec<StackRowKind> = s.rows.iter().map(|r| r.kind).collect();
    use StackRowKind::{Dielectric as D, Signal as S};
    assert_eq!(kinds, [S, D, S, D, S, D, S]);
}

/// Test 4: 40 signal rows, Mid 31 and up by saved id.
#[test]
fn forty_signal_rows_past_mid_30() {
    let mut rows = vec![(TOP, "Top".to_string())];
    rows.extend((1..=38).map(|n| (mid(n), format!("Mid{n}"))));
    rows.push((BOTTOM, "Bottom".into()));
    let refs: Vec<(u32, &str)> = rows.iter().map(|(i, n)| (*i, n.as_str())).collect();
    let s = read(&v9(&refs));
    let c = copper(&s);
    assert_eq!(c.len(), 40);
    assert_eq!(c[31], Layer(16_777_248), "Mid 31");
    assert_eq!(c[31].mid_past_byte(), Some(31));
    assert_ne!(c[31], Layer::BOTTOM);
    assert_eq!(c[39], Layer::BOTTOM);
    // No layer gets a byte above 31 but Bottom's own.
    assert!(c[..39].iter().all(|l| l.0 <= 31 || l.0 > 0xFF));
}

/// Test 5: Mid 31's id beside Bottom's: two layers, Mid 31 not byte 32.
#[test]
fn mid_31_is_not_bottom() {
    let s = read(&v9(&[
        (TOP, "Top"),
        (16_777_248, "Mid31"),
        (16_842_751, "Bottom"),
    ]));
    assert_eq!(copper(&s), [Layer::TOP, Layer(0x0100_0020), Layer::BOTTOM]);
}

/// Test 7: with V9 rows past the byte, the legacy chain is not used or
/// compared.
#[test]
fn the_legacy_chain_is_ignored_beside_v9() {
    let text = format!(
        "{}{}",
        v9(&[(TOP, "Top"), (mid(31), "Mid31"), (BOTTOM, "Bottom")]),
        legacy(&[1, 2, 32])
    );
    let s = read(&text);
    assert_eq!(copper(&s), [Layer::TOP, Layer(mid(31)), Layer::BOTTOM]);
    assert!(s.notes.is_empty(), "{:?}", s.notes);
    assert!(s.refused.is_none());
}

/// Test 8: a legacy-only board walks its chain; the dielectric below a
/// layer is its `DIEL*` rows.
#[test]
fn a_legacy_chain_gives_its_order_and_dielectrics() {
    let text = format!(
        "{}LAYER1DIELHEIGHT=12mil|LAYER1DIELCONST=4.8|LAYER1DIELMATERIAL=FR-4|",
        legacy(&[1, 3, 2, 32])
    );
    let s = read(&text);
    assert_eq!(s.family, Some(StackFamily::Legacy));
    assert_eq!(copper(&s), [Layer::TOP, Layer(3), Layer(2), Layer::BOTTOM]);
    assert_eq!(s.rows[1].kind, StackRowKind::Dielectric);
    let d = s.rows[1].dielectric.as_ref().unwrap();
    assert_eq!(
        (d.height_mils, d.constant, d.material.as_str()),
        (12.0, 4.8, "FR-4")
    );
}

/// Test 9: a loop refuses the legacy stack; a chain cut at a byte that is
/// no copper keeps what it reached.
#[test]
fn a_legacy_loop_is_refused_and_a_cut_chain_kept() {
    let looped = "|LAYER1NAME=T|LAYER1NEXT=2|LAYER1COPTHICK=1mil|LAYER2NEXT=1|LAYER2COPTHICK=1mil|";
    let s = read(looped);
    assert!(s.refused.is_some());
    assert!(s.rows.is_empty());
    // A chain cut at a byte that is no copper stops at Top; a stack of
    // Top alone does not run to Bottom, so it is refused (#86 review 2).
    let cut = "|LAYER1NAME=T|LAYER1NEXT=57|LAYER1COPTHICK=1mil|LAYER57COPTHICK=1mil|";
    let s = read(cut);
    assert!(copper(&s).is_empty());
    assert!(
        s.refused
            .as_deref()
            .unwrap_or("")
            .contains("from Top to Top"),
        "{:?}",
        s.refused
    );
}

/// Test 10: V8 lists the stack, then rows that are not in it.
#[test]
fn the_v8_stack_is_cut_at_its_physical_rows() {
    let s = read(&v8(&[
        (0x0103_0008, "Top Paste"),
        (0x0103_000A, "Top Solder"),
        (TOP, "Top"),
        (0x0104_0001, "Dielectric 1"),
        (BOTTOM, "Bottom"),
        (0x0103_000B, "Bottom Solder"),
        (0x0103_0009, "Bottom Paste"),
        (0x0103_000C, "Drill Guide"),
        (0x0102_0001, "Mechanical 1"),
        (0x0103_000F, "Multi-Layer"),
    ]));
    let names: Vec<&str> = s.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Top Paste",
            "Top Solder",
            "Top",
            "Dielectric 1",
            "Bottom",
            "Bottom Solder",
            "Bottom Paste"
        ]
    );
}

/// A missing row index is warned about; the rows keep index order.
#[test]
fn a_gap_in_the_rows_is_noted() {
    let t =
        "|V9_MASTERSTACK_ID={M}|V9_STACK_LAYER0_LAYERID=16777217|V9_STACK_LAYER2_LAYERID=16842751|";
    let s = read(t);
    assert_eq!(copper(&s), [Layer::TOP, Layer::BOTTOM]);
    assert!(
        s.notes.iter().any(|n| n.contains("no row 1")),
        "{:?}",
        s.notes
    );
}

/// No family: no stack.
#[test]
fn no_family_is_no_stack() {
    let s = read("|ORIGINX=0mil|");
    assert_eq!(s.family, None);
    assert!(s.rows.is_empty());
}

// ---- #86 review round 1 ------------------------------------------------

/// A V9 key whose rows hold no copper falls back, with a note, to the
/// first family that has copper rows.
#[test]
fn a_v9_key_without_copper_rows_falls_back() {
    let text = format!(
        "|V9_MASTERSTACK_ID={{M}}|{}",
        v8(&[(TOP, "Top"), (mid(3), "M3"), (BOTTOM, "Bottom")])
    );
    let s = read(&text);
    assert_eq!(s.family, Some(StackFamily::V8));
    assert_eq!(copper(&s), [Layer::TOP, Layer(4), Layer::BOTTOM]);
    assert!(
        s.notes.iter().any(|n| n.contains("no copper")),
        "{:?}",
        s.notes
    );
}

/// A blank V9 key with V9 rows present: V9 is the first family with
/// rows, so it is read, though the V8 key is set.
#[test]
fn a_blank_v9_key_still_reads_v9_rows_first() {
    let rows = v9(&[(TOP, "Top"), (mid(2), "M2"), (BOTTOM, "Bottom")])
        .replace("V9_MASTERSTACK_ID={M}", "V9_MASTERSTACK_ID=");
    let text = format!("{rows}{}", v8(&[(TOP, "Top"), (BOTTOM, "Bottom")]));
    let s = read(&text);
    assert_eq!(s.family, Some(StackFamily::V9));
    assert_eq!(copper(&s), [Layer::TOP, Layer(3), Layer::BOTTOM]);
    assert!(s.notes.iter().any(|n| n.contains("blank")), "{:?}", s.notes);
}

/// A layer id listed twice: the first row is kept, the repeat noted.
#[test]
fn a_repeated_layer_id_keeps_its_first_row() {
    let s = read(&v9(&[
        (TOP, "Top"),
        (mid(1), "first"),
        (mid(1), "again"),
        (BOTTOM, "Bottom"),
    ]));
    assert_eq!(copper(&s), [Layer::TOP, Layer(2), Layer::BOTTOM]);
    assert_eq!(s.copper()[1].1, "first");
    assert!(
        s.notes.iter().any(|n| n.contains("repeats")),
        "{:?}",
        s.notes
    );
}

/// The V8 rows below the last copper stop at any system row that is no
/// overlay, paste or mask.
#[test]
fn the_v8_cut_stops_at_a_system_row() {
    let s = read(&v8(&[
        (0x0103_0008, "Top Paste"),
        (0x0103_000A, "Top Solder"),
        (TOP, "Top"),
        (0x0104_0001, "Core"),
        (BOTTOM, "Bottom"),
        (0x0103_000B, "Bottom Solder"),
        (0x0103_000C, "Drill Guide"),
    ]));
    let names: Vec<&str> = s.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Top Paste",
            "Top Solder",
            "Top",
            "Core",
            "Bottom",
            "Bottom Solder"
        ]
    );
}

/// A legacy chain that ends before Bottom is refused (#86 review 2: its
/// last layer would take the Bottom token and the real Bottom copper
/// would merge into it); an empty name reads "Layer <n>".
#[test]
fn a_legacy_chain_short_of_bottom_is_refused() {
    let s = read(
        "|LAYER1NAME=|LAYER1NEXT=2|LAYER1COPTHICK=1mil|LAYER2NAME=M1|LAYER2NEXT=0|LAYER2COPTHICK=1mil|",
    );
    assert!(copper(&s).is_empty());
    let why = s.refused.as_deref().unwrap_or("");
    assert!(
        why.contains("from Top to Mid 1, not from Top to Bottom"),
        "{why}"
    );
    let full = read(&legacy(&[1, 2, 32]));
    assert!(full.notes.is_empty(), "{:?}", full.notes);
    assert!(full.refused.is_none());
    let unnamed =
        read("|LAYER1NAME=|LAYER1NEXT=32|LAYER1COPTHICK=1mil|LAYER32NEXT=0|LAYER32COPTHICK=1mil|");
    assert_eq!(unnamed.rows[0].name, "Layer 1");
}

/// V9 rows with no Bottom row are refused the same way.
#[test]
fn rows_with_no_bottom_are_refused() {
    let s = read(&v9(&[(TOP, "Top"), (mid(1), "M1")]));
    assert!(copper(&s).is_empty());
    assert!(s.refused.is_some());
}

/// A plane row keeps its pullback.
#[test]
fn a_plane_row_keeps_its_pullback() {
    let text = v9(&[(TOP, "Top"), (plane(17), "P17"), (BOTTOM, "Bottom")])
        + "V9_STACK_LAYER1_PULLBACKDISTANCE=20mil|";
    let s = read(&text);
    assert_eq!(s.rows[1].layer, Some(Layer(0x0101_0011)));
    assert_eq!(s.rows[1].pullback_mils, Some(20.0));
}
