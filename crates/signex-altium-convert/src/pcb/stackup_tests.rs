//! #86: the stack rows as Signex's stack, and a board whose stack goes
//! past Mid 30.

use altium_format::Params;
use altium_format::pcb::{self as apcb, Layer, read_stack};
use altium_format::sch::Pt;
use signex_types::pcb::PcbBoard;
use signex_types::pcb_stack::StackLayerKind;

use super::*;
use crate::pcb::tests::one_pad_board;
use crate::pcb::{ConvertError, convert};

const V9: &str = "|V9_MASTERSTACK_ID={M}|\
    V9_STACK_LAYER0_LAYERID=16973832|V9_STACK_LAYER0_NAME=Top Paste|\
    V9_STACK_LAYER1_LAYERID=16973834|V9_STACK_LAYER1_NAME=Top Solder|V9_STACK_LAYER1_DIELHEIGHT=0.4mil|V9_STACK_LAYER1_DIELCONST=3.5|\
    V9_STACK_LAYER2_LAYERID=16777217|V9_STACK_LAYER2_NAME=Top Layer|V9_STACK_LAYER2_COPTHICK=1.4mil|\
    V9_STACK_LAYER3_LAYERID=17039361|V9_STACK_LAYER3_NAME=Core|V9_STACK_LAYER3_DIELHEIGHT=12.6mil|V9_STACK_LAYER3_DIELCONST=4.8|V9_STACK_LAYER3_DIELMATERIAL=FR-4|\
    V9_STACK_LAYER4_LAYERID=16842751|V9_STACK_LAYER4_NAME=Bottom Layer|V9_STACK_LAYER4_COPTHICK=1.4mil|\
    V9_STACK_LAYER5_LAYERID=16973835|V9_STACK_LAYER5_NAME=Bottom Solder|V9_STACK_LAYER5_DIELHEIGHT=0.4mil|V9_STACK_LAYER5_DIELCONST=3.5|\
    V9_STACK_LAYER6_LAYERID=16973833|V9_STACK_LAYER6_NAME=Bottom Paste|";

const TWO: [Layer; 2] = [Layer::TOP, Layer::BOTTOM];

fn two_tokens() -> [String; 2] {
    ["TopCopper".to_string(), "BottomCopper".to_string()]
}

fn from(text: &str) -> Result<signex_types::pcb_stack::LayerStack, NoStack> {
    from_noted(text).map(|(s, _)| s)
}

fn from_noted(text: &str) -> Result<(signex_types::pcb_stack::LayerStack, Vec<String>), NoStack> {
    let stack = read_stack(&Params::parse(text.as_bytes()));
    stackup(&stack, &TWO, &two_tokens())
}

#[test]
fn the_rows_become_signex_s_stack() {
    let s = from(V9).expect("a stack");
    let kinds: Vec<StackLayerKind> = s.layers.iter().map(|l| l.kind).collect();
    use StackLayerKind::*;
    assert_eq!(
        kinds,
        [
            Overlay, Paste, SolderMask, Signal, Dielectric, Signal, SolderMask, Paste, Overlay
        ]
    );
    let top = &s.layers[3];
    assert_eq!(
        (top.layer.as_str(), top.name.as_str()),
        ("TopCopper", "Top Layer")
    );
    assert!((top.thickness_mm - 1.4 * 0.0254).abs() < 1e-9);
    let core = &s.layers[4];
    assert!((core.thickness_mm - 12.6 * 0.0254).abs() < 1e-9);
    assert_eq!(
        (core.dielectric_constant, core.material.as_str()),
        (4.8, "FR-4")
    );
    assert_eq!(s.layers[5].layer, "BottomCopper");
    assert!((s.layers[2].thickness_mm - 0.4 * 0.0254).abs() < 1e-9);
}

#[test]
fn rows_without_values_or_with_other_copper_give_no_stack() {
    let bare =
        "|V9_MASTERSTACK_ID={M}|V9_STACK_LAYER0_LAYERID=16777217|V9_STACK_LAYER1_LAYERID=16842751|";
    assert_eq!(from(bare).unwrap_err(), None, "nothing to say");
    // The rows' copper must be the board's layers, not only as many.
    let stack = read_stack(&Params::parse(V9.as_bytes()));
    let other = [Layer::TOP, Layer(2)];
    assert!(
        stackup(&stack, &other, &two_tokens())
            .unwrap_err()
            .is_some()
    );
    assert!(
        stackup(&stack, &TWO[..1], &two_tokens()[..1])
            .unwrap_err()
            .is_some()
    );
}

/// #86 review: a gap between two copper rows with no dielectric height
/// read gives no stack (the board keeps the default thickness), and says
/// so, on every family.
#[test]
fn a_gap_without_a_dielectric_height_gives_no_stack() {
    // V9: the dielectric row has no height.
    let v9 = V9.replace("V9_STACK_LAYER3_DIELHEIGHT=12.6mil|", "");
    let why = from(&v9).unwrap_err().expect("a reason");
    assert!(why.contains("\"Core\" has no height read"), "{why}");
    // A height in a unit not read before (um) now reads.
    assert!(from(&V9.replace("=12.6mil", "=320um")).is_ok());
    // V8: no dielectric row at all.
    let v8 = "|LAYERMASTERSTACK_V8ID={M}|\
        LAYER_V8_0LAYERID=16777217|LAYER_V8_0NAME=Top|LAYER_V8_0COPTHICK=1.4mil|\
        LAYER_V8_1LAYERID=16842751|LAYER_V8_1NAME=Bottom|LAYER_V8_1COPTHICK=1.4mil|";
    assert!(from(v8).unwrap_err().is_some());
    // Legacy: COPTHICK but no DIEL rows.
    let legacy = "|LAYER1NAME=Top|LAYER1NEXT=32|LAYER1COPTHICK=1.4mil|\
        LAYER32NAME=Bottom|LAYER32NEXT=0|LAYER32COPTHICK=1.4mil|";
    assert!(from(legacy).unwrap_err().is_some());
    let with_diel = format!("{legacy}LAYER1DIELHEIGHT=60mil|");
    assert!(from(&with_diel).is_ok());
    // V8 with no dielectric row: no dielectric between the copper.
    let why = from(v8).unwrap_err().unwrap();
    assert!(
        why.contains("no dielectric is between Top and Bottom"),
        "{why}"
    );
}

/// #86 review round 2: any dielectric row without a height refuses the
/// stack, even when another in the same gap has one (a core and a prepreg).
#[test]
fn one_unread_dielectric_in_a_gap_refuses_the_stack() {
    let prepreg = V9
        .replace("V9_STACK_LAYER4_", "V9_STACK_LAYER9_")
        .replace("V9_STACK_LAYER5_", "V9_STACK_LAYER10_")
        .replace("V9_STACK_LAYER6_", "V9_STACK_LAYER11_")
        + "V9_STACK_LAYER4_LAYERID=17039362|V9_STACK_LAYER4_NAME=Prepreg|";
    let why = from(&prepreg).unwrap_err().expect("a reason");
    assert!(why.contains("\"Prepreg\" has no height read"), "{why}");
}

/// A mask row with no height, or a side with no mask row, takes Signex's
/// default mask and says so.
#[test]
fn a_missing_or_unread_mask_takes_the_default_and_says_so() {
    // Row 5 is the bottom overlay instead of the bottom mask.
    let no_bottom = V9
        .replace(
            "V9_STACK_LAYER5_LAYERID=16973835",
            "V9_STACK_LAYER5_LAYERID=16973831",
        )
        .replace("V9_STACK_LAYER5_DIELHEIGHT=0.4mil|", "");
    let (s, notes) = from_noted(&no_bottom).expect("a stack");
    let masks = s
        .layers
        .iter()
        .filter(|l| l.kind == StackLayerKind::SolderMask)
        .count();
    assert_eq!(masks, 2, "a default bottom mask");
    assert!(
        notes.iter().any(|n| n.contains("no bottom solder mask")),
        "{notes:?}"
    );
    let unread = V9.replace("V9_STACK_LAYER1_DIELHEIGHT=0.4mil|", "");
    let (s, notes) = from_noted(&unread).expect("a stack");
    assert!(s.layers[2].thickness_mm > 0.0, "the default mask thickness");
    assert!(
        notes
            .iter()
            .any(|n| n.contains("\"Top Solder\" has no height read")),
        "{notes:?}"
    );
}

/// Copper that does not run from Top to Bottom gives no stack, a single
/// copper row included.
#[test]
fn copper_short_of_top_to_bottom_gives_no_stack() {
    let only_top = "|LAYER1NAME=Top|LAYER1NEXT=0|LAYER1COPTHICK=1.4mil|LAYER1DIELHEIGHT=60mil|";
    let stack = read_stack(&Params::parse(only_top.as_bytes()));
    assert!(stack.refused.is_some());
    assert!(stackup(&stack, &[Layer::TOP], &two_tokens()[..1]).is_err());
}

/// #86 review round 2 blocker: a stack that stops short of Bottom (a
/// legacy chain cut at Mid 1, V9 rows with no Bottom row) is refused, so a
/// Bottom track never lands on Mid 1's layer.
#[test]
fn a_stack_short_of_bottom_never_merges_bottom_copper() {
    let chain = "|LAYER1NAME=Top|LAYER1NEXT=2|LAYER1COPTHICK=1mil|\
        LAYER2NAME=Mid1|LAYER2NEXT=0|LAYER2COPTHICK=1mil|";
    let rows = "|V9_MASTERSTACK_ID={M}|V9_STACK_LAYER0_LAYERID=16777217|\
        V9_STACK_LAYER1_LAYERID=16777218|";
    for header in [chain, rows] {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.board.params = Params::parse(header.as_bytes());
        doc.board.stack = read_stack(&doc.board.params);
        doc.board.copper_stack = doc.board.stack.copper();
        let track = |layer: Layer, y: f64| apcb::Track {
            common: apcb::Common {
                layer,
                ..Default::default()
            },
            a: Pt::new(0.0, y),
            b: Pt::new(50.0, y),
            width: 5.0,
        };
        doc.primitives
            .tracks
            .extend([track(Layer(2), 0.0), track(Layer::BOTTOM, 100.0)]);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let on: Vec<&str> = board.segments.iter().map(|s| s.layer.as_str()).collect();
        let mid1 = on[on.len() - 2];
        let bottom = on[on.len() - 1];
        assert_eq!(bottom, "BottomCopper", "{header}");
        assert_ne!(mid1, bottom, "{header}: Mid 1 is not the bottom layer");
        assert_eq!(mid1, "Unmapped2", "{header}: Mid 1's copper is kept");
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(codes.contains(&"pcb.stack_refused"), "{header}: {codes:?}");
    }
}

fn refused_stack_planes_report() -> Report {
    // Top, Plane 1, then nothing: refused, so Plane 1 is not poured.
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let header = "|V9_MASTERSTACK_ID={M}|V9_STACK_LAYER0_LAYERID=16777217|\
        V9_STACK_LAYER1_LAYERID=16842753|";
    doc.board.params = Params::parse(header.as_bytes());
    doc.board.stack = read_stack(&doc.board.params);
    doc.board.copper_stack = doc.board.stack.copper();
    let mut report = Report::default();
    convert(&doc, &mut report).expect("converts");
    report
}

/// #86 7.11/7.12 review 2: a refused stack pours no internal plane; each
/// plane it held is reported as lost copper, by name.
#[test]
fn a_refused_stack_reports_each_unpoured_plane() {
    let report = refused_stack_planes_report();
    let lost: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.plane_not_poured")
        .map(|i| i.detail["layer"].clone())
        .collect();
    assert_eq!(lost, [serde_json::json!("Plane 1")]);
    let refused = (report.items().iter())
        .find(|i| i.code == "pcb.stack_refused")
        .expect("refused");
    assert!(
        refused.message.contains("internal planes are not poured"),
        "{}",
        refused.message
    );
}

/// Spec test 6 on a board whose V9 rows hold Mid 31: a track on byte 31
/// with Mid 31's id is on Mid 31's stack layer (no Unmapped layer); with
/// Mid 30's id or none, on byte 31's Mid 30, which is no stack layer
/// here; with an id the stack does not list, unmapped and reported.
#[test]
fn mid_31_in_the_rows_is_a_stack_layer() {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let header = "|V9_MASTERSTACK_ID={M}|\
        V9_STACK_LAYER0_LAYERID=16777217|V9_STACK_LAYER0_NAME=Top|\
        V9_STACK_LAYER1_LAYERID=16777248|V9_STACK_LAYER1_NAME=Mid 31|\
        V9_STACK_LAYER2_LAYERID=16842751|V9_STACK_LAYER2_NAME=Bottom|";
    doc.board.params = Params::parse(header.as_bytes());
    doc.board.stack = read_stack(&doc.board.params);
    doc.board.copper_stack = doc.board.stack.copper();
    let track = |layer: Layer, id: u32, y: f64| apcb::Track {
        common: apcb::Common {
            layer,
            layer_id: id,
            ..Default::default()
        },
        a: Pt::new(0.0, y),
        b: Pt::new(50.0, y),
        width: 5.0,
    };
    let mid31 = Layer(0x0100_0020);
    let unlisted = Layer(0x0100_0031);
    doc.primitives.tracks.extend([
        track(mid31, 0x0100_0020, 0.0),
        track(unlisted, 0x0100_0031, 100.0),
    ]);
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let layers: Vec<&str> = board.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(&layers[..3], ["TopCopper", "Inner1Copper", "BottomCopper"]);
    let on: Vec<&str> = board.segments.iter().map(|s| s.layer.as_str()).collect();
    assert!(on.contains(&"Inner1Copper"), "{on:?}");
    assert!(on.contains(&"UnmappedMid48"), "{on:?}");
    let unheld: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.copper_layer_unheld")
        .map(|i| i.detail["layer"].clone())
        .collect();
    assert_eq!(unheld, [serde_json::json!("Mid 48")]);
    let read: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.stack_read")
        .map(|i| i.detail.clone())
        .collect();
    assert_eq!(read, [serde_json::json!({ "family": "V9", "copper": 3 })]);
}

/// A one-pad board whose V9 rows are Top, Mid 1 .. Mid `mids`, Bottom,
/// with one track on Mid 20 and one on Bottom.
fn v9_board_of(mids: u32) -> apcb::PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut ids = vec![(0x0100_0001, "Top".to_string())];
    ids.extend((1..=mids).map(|n| (0x0100_0001 + n, format!("Mid {n}"))));
    ids.push((0x0100_FFFF, "Bottom".to_string()));
    let mut header = String::from("|V9_MASTERSTACK_ID={M}|");
    for (n, (id, name)) in ids.iter().enumerate() {
        header.push_str(&format!(
            "V9_STACK_LAYER{n}_LAYERID={id}|V9_STACK_LAYER{n}_NAME={name}|V9_STACK_LAYER{n}_COPTHICK=1.4mil|"
        ));
    }
    doc.board.params = Params::parse(header.as_bytes());
    doc.board.stack = read_stack(&doc.board.params);
    doc.board.copper_stack = doc.board.stack.copper();
    let track = |layer: Layer, id: u32, y: f64| apcb::Track {
        common: apcb::Common {
            layer,
            layer_id: id,
            ..Default::default()
        },
        a: Pt::new(0.0, y),
        b: Pt::new(50.0, y),
        width: 5.0,
    };
    doc.primitives.tracks.extend([
        track(Layer(21), 0x0100_0015, 0.0),
        track(Layer::BOTTOM, 0x0100_FFFF, 100.0),
    ]);
    doc
}

/// #86 "report and refuse past 32 copper layers": 40 copper rows (Top,
/// Mid 1 .. Mid 38, Bottom) are read whole and the board is refused with
/// the count and the limit, never cut down to 32 with copper moved onto
/// another layer. 32 rows still convert, each track on its own layer.
#[test]
fn forty_copper_rows_refuse_the_board() {
    let doc = v9_board_of(38);
    assert_eq!(doc.board.copper_stack.len(), 40, "every row is read");
    assert_eq!(doc.board.copper_stack[39].0, Layer::BOTTOM);
    let err = convert(&doc, &mut Report::default()).unwrap_err();
    assert!(
        matches!(
            err,
            ConvertError::TooManyCopperLayers { count: 40, max: 32 }
        ),
        "{err:?}"
    );

    let doc = v9_board_of(30);
    assert_eq!(doc.board.copper_stack.len(), 32);
    let board = convert(&doc, &mut Report::default()).expect("32 layers fit");
    let names: Vec<&str> = board.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        (names[0], names[30], names[31]),
        ("TopCopper", "Inner30Copper", "BottomCopper")
    );
    let on: Vec<&str> = board.segments.iter().map(|s| s.layer.as_str()).collect();
    assert!(on.contains(&"Inner20Copper"), "{on:?}");
    assert!(on.contains(&"BottomCopper"), "{on:?}");
    assert_eq!(on.len(), 2, "{on:?}");
}

/// A board of Top, Mid 31, Bottom (V9 rows) with drill pairs `pairs`
/// and one via from Top to the mid placeholder byte 31.
fn via_board(pairs: &str) -> (PcbBoard, Report) {
    via_board_on(&[16_777_217, 16_777_248, 16_842_751], pairs)
}

/// As [`via_board`], on V9 rows of the saved ids `ids`.
fn via_board_on(ids: &[u32], pairs: &str) -> (PcbBoard, Report) {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let mut header = String::from("|V9_MASTERSTACK_ID={M}|");
    for (n, id) in ids.iter().enumerate() {
        header.push_str(&format!("V9_STACK_LAYER{n}_LAYERID={id}|"));
    }
    header.push_str(pairs);
    doc.board.params = Params::parse(header.as_bytes());
    doc.board.stack = read_stack(&doc.board.params);
    doc.board.copper_stack = doc.board.stack.copper();
    doc.primitives.vias.push(apcb::Via {
        common: Default::default(),
        position: Pt::new(0.0, 0.0),
        diameter: 20.0,
        hole: 10.0,
        start_layer: Layer::TOP,
        end_layer: Layer(31),
        removed_rings: [false; 32],
        mask: Default::default(),
    });
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    (board, report)
}

/// Spec test 11 on a board: one fitting pair resolves the via (reported
/// as provisional); two leave it on its bytes, reported as ambiguous.
#[test]
fn a_via_on_byte_31_takes_the_one_drill_pair_that_fits() {
    let (board, report) = via_board("LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=MID31|");
    assert_eq!(board.vias[0].layers, ["TopCopper", "Inner1Copper"]);
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(codes.contains(&"pcb.via_span_provisional"), "{codes:?}");
    let (board, report) =
        via_board("LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=MID31|LAYERPAIR1LOW=TOP|LAYERPAIR1HIGH=MID35|");
    // Kept on its bytes: Mid 30, which this stack does not hold.
    assert_eq!(board.vias[0].layers, ["TopCopper", "Unmapped31"]);
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(codes.contains(&"pcb.via_span_ambiguous"), "{codes:?}");
    assert!(!codes.contains(&"pcb.via_span_provisional"), "{codes:?}");
}

/// #86 7.11 review: with Mid 30 and Mid 31 both in the stack, a 1..31 via
/// may be a real Top-Mid 30 via, so only TOP-MID31 defined does not move
/// it onto Mid 31: it stays on Mid 30, reported as ambiguous.
#[test]
fn a_via_on_byte_31_stays_on_mid_30_when_the_stack_holds_it() {
    let ids = [16_777_217, 16_777_247, 16_777_248, 16_842_751];
    let (board, report) = via_board_on(&ids, "LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=MID31|");
    let names: Vec<&str> = board.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        &names[..4],
        ["TopCopper", "Inner1Copper", "Inner2Copper", "BottomCopper"]
    );
    assert_eq!(
        board.vias[0].layers,
        ["TopCopper", "Inner1Copper"],
        "Mid 30, not Mid 31"
    );
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(codes.contains(&"pcb.via_span_ambiguous"), "{codes:?}");
}

/// #116: the embedded description naming the rows in another order loses
/// nothing (the rows are used), so it is info; the other stack notes stay
/// approximations.
#[test]
fn a_description_in_another_order_is_info() {
    let stack = altium_format::pcb::BoardStack {
        notes: vec![
            apcb::CUSTOM_DATA_ORDER_NOTE.to_string(),
            "the embedded stack description does not inflate; it is not read".to_string(),
        ],
        ..Default::default()
    };
    let mut report = Report::default();
    report_stack(&stack, &mut report);
    let of = |code: &str| report.items().iter().find(|i| i.code == code).unwrap();
    let order = of("pcb.stack_description_order");
    assert_eq!(order.message, apcb::CUSTOM_DATA_ORDER_NOTE);
    assert_eq!(order.severity, crate::report::Severity::Info);
    let other = of("pcb.stack_note");
    assert_eq!(other.severity, crate::report::Severity::Approximated);
}
