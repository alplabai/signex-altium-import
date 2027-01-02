use altium_format::params::Params;
use altium_format::pcb::{Layer, PcbDoc, Text, TextAnchor, TextFont};
use altium_format::sch::Pt;
use pcb_geom::{BoardTextField, footprint_text, property_index, property_text_layer};
use signex_types::format::SnxPcb;
use signex_types::pcb::PcbBoard;
use signex_types::pcb_layer::{PcbLayer, TechnicalLayer};
use signex_types::property::PcbProperty;
use signex_types::schematic::HAlign;

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;
use crate::units::mm;

/// `field`'s text of the one footprint, 50 mil high with Signex's stroke
/// width (0.15 of the height), its baseline starting at `at`.
fn fp_text(field: BoardTextField, at: Pt, layer: Layer) -> Text {
    Text {
        common: altium_format::pcb::Common {
            layer,
            component: Some(0),
            ..Default::default()
        },
        position: at,
        height: 50.0,
        stroke_width: 7.5,
        is_designator: field == BoardTextField::Designator,
        is_comment: field == BoardTextField::Comment,
        text: "T".into(),
        ..Default::default()
    }
}

/// The one-pad board (component at 1000, 2000 mil) with the component's
/// switches `switches` and texts `texts`. Signex's frame puts source
/// (1000, 2050) at (0, 0), Y down.
fn board_with(layer: Layer, switches: &[(&str, &str)], texts: Vec<Text>) -> PcbDoc {
    let mut doc = one_pad_board(layer, 0.0);
    doc.components[0].params = Params::from_pairs(switches.iter().copied());
    doc.primitives.texts = texts;
    doc
}

fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    (board, report)
}

fn details(report: &Report, code: &str) -> Vec<serde_json::Value> {
    let items = report.items().iter().filter(|i| i.code == code);
    items.map(|i| i.detail.clone()).collect()
}

/// The board point, mm, the Signex anchor of `field` lands on.
fn anchor_mm(board: &PcbBoard, field: BoardTextField) -> (f64, f64) {
    let fp = &board.footprints[0];
    let text = footprint_text(fp, field)
        .expect("the property")
        .expect("placed");
    let at = text.placement.anchor.to_mm();
    (at.x, at.y)
}

fn near(got: (f64, f64), want: (f64, f64)) -> bool {
    (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4
}

/// #160: a shown designator becomes the footprint's Reference property:
/// the footprint's designator, on its layer, its height, and its baseline
/// start (1100, 2000) moved up by half the height, so Signex's cap height
/// centred on the anchor sits where the source draws it: source (1100,
/// 2025), Signex (2.54, 0.635).
#[test]
fn a_shown_designator_is_the_footprints_reference_at_the_sources_place() {
    let designator = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    let doc = board_with(Layer::TOP, &[("NAMEON", "TRUE")], vec![designator]);
    let (board, report) = converted(&doc);
    let fp = &board.footprints[0];
    let index = property_index(fp, BoardTextField::Designator).expect("Reference");
    let property = &fp.properties[index];
    assert_eq!(property.value, fp.reference);
    assert!(!property.hidden);
    assert_eq!(property.justify, HAlign::Left);
    assert_eq!(property.font_size, Some(1.27));
    assert_eq!(
        property_text_layer(fp, property),
        PcbLayer::Technical(TechnicalLayer::SilkscreenTop)
    );
    assert!(near(
        anchor_mm(&board, BoardTextField::Designator),
        (2.54, 0.635)
    ));
    let line = details(&report, "pcb.footprint_text");
    assert_eq!(line.len(), 1);
    assert_eq!(line[0]["designators"], 1);
    assert_eq!(line[0]["hidden"], 0);
    assert!(details(&report, "pcb.footprint_text_approximated").is_empty());
}

/// The component's switches, then whether the designator and the comment
/// are hidden and how many texts had no switch.
type SwitchCase = (&'static [(&'static str, &'static str)], bool, bool, usize);

/// #160: `NAMEON` / `COMMENTON` decide shown or hidden, read
/// case-insensitively; with no switch the designator is shown and the
/// comment hidden, and the line says how many had none. A hidden text is
/// still carried, hidden.
#[test]
fn the_components_switches_show_or_hide_each_text() {
    let at = Pt::new(1100.0, 2000.0);
    let texts = || {
        vec![
            fp_text(BoardTextField::Designator, at, Layer::TOP_OVERLAY),
            fp_text(BoardTextField::Comment, at, Layer::TOP_OVERLAY),
        ]
    };
    let hidden = |board: &PcbBoard, field| {
        let fp = &board.footprints[0];
        fp.properties[property_index(fp, field).expect("carried")].hidden
    };
    let cases: [SwitchCase; 3] = [
        (
            &[("NAMEON", "false"), ("COMMENTON", "True")],
            true,
            false,
            0,
        ),
        (
            &[("NAMEON", " OFF "), ("COMMENTON", "FALSE")],
            true,
            true,
            0,
        ),
        (&[], false, true, 2),
    ];
    for (switches, designator_hidden, comment_hidden, absent) in cases {
        let (board, report) = converted(&board_with(Layer::TOP, switches, texts()));
        assert_eq!(
            hidden(&board, BoardTextField::Designator),
            designator_hidden,
            "{switches:?}"
        );
        assert_eq!(
            hidden(&board, BoardTextField::Comment),
            comment_hidden,
            "{switches:?}"
        );
        let line = &details(&report, "pcb.footprint_text")[0];
        assert_eq!(line["switch_absent"], absent, "{switches:?}");
        let want = usize::from(designator_hidden) + usize::from(comment_hidden);
        assert_eq!(line["hidden"], want, "{switches:?}");
    }
}

/// #160: with the justification marked valid, the snap point holds the
/// point the justification names on the text's box. Centre (5): the snap
/// point is the anchor and the line is centred. Centre-top (4): the anchor
/// is half the height plus half the stroke below it (25 + 3.75 mil):
/// source (1200, 2071.25), Signex (5.08, -0.53975).
#[test]
fn a_valid_justification_anchors_on_the_snap_point() {
    let mut centre = fp_text(
        BoardTextField::Designator,
        Pt::new(0.0, 0.0),
        Layer::TOP_OVERLAY,
    );
    centre.anchor = TextAnchor {
        frame: None,
        justification: 5,
        snap: Some(Pt::new(1200.0, 2100.0)),
    };
    let (board, _) = converted(&board_with(Layer::TOP, &[], vec![centre.clone()]));
    let fp = &board.footprints[0];
    let property = &fp.properties[property_index(fp, BoardTextField::Designator).unwrap()];
    assert_eq!(property.justify, HAlign::Center);
    assert!(near(
        anchor_mm(&board, BoardTextField::Designator),
        (5.08, -1.27)
    ));

    let mut top = centre;
    top.anchor.justification = 4;
    let (board, _) = converted(&board_with(Layer::TOP, &[], vec![top]));
    assert!(near(
        anchor_mm(&board, BoardTextField::Designator),
        (5.08, -0.53975)
    ));
}

/// #160 review: the box reaches half the stroke (3.75 mil) past the ink
/// along the line too, so a left column (2) starts the line that far past
/// the snap point and a right column (8) ends it that far before; a
/// mirrored text runs the other way. Snap (1200, 2100): Signex y -1.27.
#[test]
fn a_left_or_right_column_moves_along_the_line_by_the_boxs_growth() {
    let snapped = |j, layer, mirrored| {
        let mut t = fp_text(BoardTextField::Designator, Pt::new(0.0, 0.0), layer);
        t.mirrored = mirrored;
        t.anchor = TextAnchor {
            frame: None,
            justification: j,
            snap: Some(Pt::new(1200.0, 2100.0)),
        };
        t
    };
    let cases = [
        (
            2,
            Layer::TOP,
            Layer::TOP_OVERLAY,
            false,
            5.17525,
            HAlign::Left,
        ),
        (
            8,
            Layer::TOP,
            Layer::TOP_OVERLAY,
            false,
            4.98475,
            HAlign::Right,
        ),
        (
            2,
            Layer::BOTTOM,
            Layer::BOTTOM_OVERLAY,
            true,
            4.98475,
            HAlign::Left,
        ),
    ];
    for (j, side, layer, mirrored, x, justify) in cases {
        let doc = board_with(side, &[], vec![snapped(j, layer, mirrored)]);
        let (board, _) = converted(&doc);
        let fp = &board.footprints[0];
        let property = &fp.properties[property_index(fp, BoardTextField::Designator).unwrap()];
        assert_eq!(property.justify, justify, "{j}");
        let got = anchor_mm(&board, BoardTextField::Designator);
        assert!(near(got, (x, -1.27)), "{j} mirrored {mirrored}: {got:?}");
    }
}

/// `field`'s text as `fp_text` makes it, in `font`, inverted or not, with
/// a margin of `margin` mil, justified `j` from the snap point (1200,
/// 2100), Signex (5.08, -1.27).
fn margined(font: TextFont, inverted: bool, margin: f64, j: u8, layer: Layer) -> Text {
    let mut t = fp_text(BoardTextField::Designator, Pt::new(0.0, 0.0), layer);
    t.font = font;
    t.inverted = inverted;
    t.inverted_margin = Some(margin);
    t.anchor = TextAnchor {
        frame: None,
        justification: j,
        snap: Some(Pt::new(1200.0, 2100.0)),
    };
    t
}

fn designator_at(side: Layer, t: Text) -> (f64, f64) {
    let (board, _) = converted(&board_with(side, &[], vec![t]));
    anchor_mm(&board, BoardTextField::Designator)
}

/// #191: an inverted TrueType text's box grows by its margin (10 mil) as
/// well as half the stroke (3.75 mil), as a board string's does, so a
/// right column (8) ends the line 13.75 mil before the snap point: x
/// 1186.25 mil, Signex 4.73075 (it was 4.98475, the margin left out).
/// Mirrored on the bottom, it runs the other way: 1213.75 mil, 5.42925. A
/// centred text (5) does not move: its anchor is the snap point.
#[test]
fn an_inverted_truetype_text_grows_its_box_by_the_margin() {
    let cases = [
        (8, Layer::TOP, Layer::TOP_OVERLAY, false, 4.73075),
        (8, Layer::BOTTOM, Layer::BOTTOM_OVERLAY, true, 5.42925),
        (5, Layer::TOP, Layer::TOP_OVERLAY, false, 5.08),
        (5, Layer::BOTTOM, Layer::BOTTOM_OVERLAY, true, 5.08),
    ];
    for (j, side, layer, mirrored, x) in cases {
        let mut t = margined(TextFont::TrueType, true, 10.0, j, layer);
        t.mirrored = mirrored;
        let got = designator_at(side, t);
        assert!(near(got, (x, -1.27)), "{j} mirrored {mirrored}: {got:?}");
    }
}

/// #191 review: a stroke text keeps its rule, as no margin is known for
/// a stroke box: inverted, its box grows by half the stroke only, so a
/// right column ends the line 3.75 mil before the snap point: 4.98475.
#[test]
fn an_inverted_stroke_text_does_not_take_the_margin() {
    let t = margined(TextFont::Stroke, true, 10.0, 8, Layer::TOP_OVERLAY);
    let got = designator_at(Layer::TOP, t);
    assert!(near(got, (4.98475, -1.27)), "{got:?}");
}

/// #191 review: across the line too. Centre-top (4): the anchor is half
/// the height, half the stroke and the margin below the snap point (25 +
/// 3.75 + 10 mil): source y 2061.25, Signex -0.28575 (without the margin
/// -0.53975).
#[test]
fn an_inverted_truetype_text_in_the_top_row_moves_down_by_the_margin() {
    let t = margined(TextFont::TrueType, true, 10.0, 4, Layer::TOP_OVERLAY);
    let got = designator_at(Layer::TOP, t);
    assert!(near(got, (5.08, -0.28575)), "{got:?}");
}

/// #191 review: a framed inverted TrueType text is inset from its frame
/// by the margin on the justified side, as a board string is (#189). The
/// right-middle point (8) of a 200 x 100 mil frame from (1100, 2000) is
/// (1300, 2050); the line ends 13.75 mil before it: source x 1286.25,
/// Signex (7.27075, 0) (without the margin 7.52475).
#[test]
fn a_framed_inverted_truetype_text_is_inset_by_the_margin() {
    let mut t = margined(TextFont::TrueType, true, 10.0, 8, Layer::TOP_OVERLAY);
    t.position = Pt::new(1100.0, 2000.0);
    t.anchor.frame = Some((200.0, 100.0));
    t.anchor.snap = None;
    let got = designator_at(Layer::TOP, t);
    assert!(near(got, (7.27075, 0.0)), "{got:?}");
}

/// #191 review: a TrueType text's margin over the knockout's cap (5000
/// mil, past 100 mm) is none, inverted or not, as for a board string:
/// a right column ends the line half the stroke before the snap point.
#[test]
fn a_truetype_margin_over_the_cap_is_none() {
    let t = margined(TextFont::TrueType, false, 5000.0, 8, Layer::TOP_OVERLAY);
    let got = designator_at(Layer::TOP, t);
    assert!(near(got, (4.98475, -1.27)), "{got:?}");
}

/// #160: a framed text with no snap point is placed by the point its
/// justification names on the frame (here the middle of a 200 x 100 mil
/// frame from (1100, 2000): source (1200, 2050), Signex (5.08, 0)), and
/// the board says it is drawn as one line.
#[test]
fn a_framed_text_is_placed_by_its_frames_justified_point() {
    let mut framed = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    framed.anchor = TextAnchor {
        frame: Some((200.0, 100.0)),
        justification: 5,
        snap: None,
    };
    let (board, report) = converted(&board_with(Layer::TOP, &[], vec![framed]));
    assert!(near(
        anchor_mm(&board, BoardTextField::Designator),
        (5.08, 0.0)
    ));
    let line = &details(&report, "pcb.footprint_text_approximated")[0];
    assert_eq!(line["framed"], 1);
}

/// #160: a justification byte the format does not define places the text
/// by its baseline start, as an unjustified one, and is said.
#[test]
fn an_unknown_justification_falls_back_to_the_baseline_start() {
    let mut odd = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    odd.anchor = TextAnchor {
        frame: None,
        justification: 12,
        snap: Some(Pt::new(1500.0, 1500.0)),
    };
    let (board, report) = converted(&board_with(Layer::TOP, &[], vec![odd]));
    assert!(near(
        anchor_mm(&board, BoardTextField::Designator),
        (2.54, 0.635)
    ));
    let line = &details(&report, "pcb.footprint_text_approximated")[0];
    assert_eq!(line["unknown_justification"], 1);
}

/// #160: Signex mirrors a footprint text by its footprint's side. On a
/// bottom part a mirrored text draws as the source does; an unmirrored one
/// is said. A stroke width other than Signex's is said too.
#[test]
fn a_text_mirrored_other_than_its_side_is_said() {
    let at = Pt::new(1100.0, 2000.0);
    let mut mirrored = fp_text(BoardTextField::Designator, at, Layer::BOTTOM_OVERLAY);
    mirrored.mirrored = true;
    let (_, report) = converted(&board_with(Layer::BOTTOM, &[], vec![mirrored]));
    assert!(details(&report, "pcb.footprint_text_approximated").is_empty());

    let mut plain = fp_text(BoardTextField::Designator, at, Layer::BOTTOM_OVERLAY);
    plain.stroke_width = 12.0;
    let (_, report) = converted(&board_with(Layer::BOTTOM, &[], vec![plain]));
    let line = &details(&report, "pcb.footprint_text_approximated")[0];
    assert_eq!(line["mirror_differs"], 1);
    assert_eq!(line["stroke_differs"], 1);
}

/// #160: a second designator text of one component is not carried, and is
/// said; the first one stays.
#[test]
fn a_second_designator_of_one_component_is_said() {
    let at = Pt::new(1100.0, 2000.0);
    let texts = vec![
        fp_text(BoardTextField::Designator, at, Layer::TOP_OVERLAY),
        fp_text(
            BoardTextField::Designator,
            Pt::new(0.0, 0.0),
            Layer::TOP_OVERLAY,
        ),
    ];
    let (board, report) = converted(&board_with(Layer::TOP, &[], texts));
    assert!(near(
        anchor_mm(&board, BoardTextField::Designator),
        (2.54, 0.635)
    ));
    let line = &details(&report, "pcb.footprint_text_dropped")[0];
    assert_eq!(line["extra"], 1);
}

/// #160 (#126 line): a hidden designator or comment is not drawn, so it is
/// not counted among the texts drawn in the stroke font; a shown one is.
/// Barcodes: a TrueType designator or comment keeps its face since #203.
#[test]
fn only_a_shown_text_counts_as_drawn_in_the_stroke_font() {
    let at = Pt::new(1100.0, 2000.0);
    let barcode = |field| {
        let mut t = fp_text(field, at, Layer::TOP_OVERLAY);
        t.font = TextFont::Barcode;
        t
    };
    let texts = vec![
        barcode(BoardTextField::Designator),
        barcode(BoardTextField::Comment),
    ];
    let (_, report) = converted(&board_with(Layer::TOP, &[], texts));
    let line = &details(&report, "pcb.text_font_stroke")[0];
    assert_eq!(line["barcodes"], 1, "the hidden comment is not drawn");
}

/// The property `field` of the one footprint.
fn property(board: &PcbBoard, field: BoardTextField) -> PcbProperty {
    (board.footprints[0].properties.iter())
        .find(|p| p.key == field.key())
        .cloned()
        .expect("carried")
}

/// #203: a TrueType designator or comment keeps its family, bold, italic,
/// knockout and margin, by the board string rules (#145), and is not
/// counted among the texts drawn in the stroke font. The families line
/// counts it as a designator or comment text; with no face at hand it is
/// reported unmeasured as one.
#[test]
fn a_truetype_designator_keeps_its_face() {
    let mut t = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    t.font = TextFont::TrueType;
    t.font_name = Some("Arial".into());
    (t.bold, t.italic, t.inverted) = (true, true, true);
    t.inverted_margin = Some(10.0);
    let (board, report) = converted(&board_with(Layer::TOP, &[], vec![t]));
    let face = property(&board, BoardTextField::Designator).face;
    assert_eq!(face.font.as_deref(), Some("Arial"));
    assert!(face.bold && face.italic && face.inverted, "{face:?}");
    assert_eq!(face.inverted_margin, Some(mm(10.0)));
    assert!(details(&report, "pcb.text_font_stroke").is_empty());
    let families = &details(&report, "pcb.text_font_families")[0];
    assert_eq!(families["strings"], 0);
    assert_eq!(families["footprint_texts"], 1);
    let unmeasured = (report.items().iter())
        .find(|i| i.code == "pcb.text_truetype_unmeasured")
        .expect("unmeasured");
    assert!(
        (unmeasured.message).starts_with("TrueType designator or comment texts: 1 keep"),
        "{}",
        unmeasured.message
    );
}

/// #203: a stroke designator and an inverted stroke comment keep the
/// default face, as a board string does: the source draws an inverted
/// stroke text plainly.
#[test]
fn a_stroke_designator_keeps_the_default_face() {
    let designator = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    let mut comment = fp_text(
        BoardTextField::Comment,
        Pt::new(1100.0, 2100.0),
        Layer::TOP_OVERLAY,
    );
    comment.inverted = true;
    let switches = [("COMMENTON", "TRUE")];
    let (board, report) = converted(&board_with(
        Layer::TOP,
        &switches,
        vec![designator, comment],
    ));
    for field in BoardTextField::ALL {
        assert!(property(&board, field).face.is_default(), "{field:?}");
    }
    assert!(details(&report, "pcb.text_font_families").is_empty());
}

/// #203: an inverted TrueType designator whose margin is over what Signex
/// draws keeps Signex's default margin, and the knockout line names
/// designator or comment texts.
#[test]
fn a_designators_margin_over_the_cap_is_unset_and_said() {
    let mut t = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    t.font = TextFont::TrueType;
    t.font_name = Some("Arial".into());
    t.inverted = true;
    t.inverted_margin = Some(10_000.0);
    let (board, report) = converted(&board_with(Layer::TOP, &[], vec![t]));
    let face = property(&board, BoardTextField::Designator).face;
    assert!(face.inverted && face.inverted_margin.is_none(), "{face:?}");
    let line = (report.items().iter())
        .find(|i| i.code == "pcb.text_knockout_box")
        .expect("the knockout line");
    assert_eq!(line.detail["margin_capped"], 1);
    assert!(
        line.message
            .starts_with("inverted designator or comment texts:"),
        "{}",
        line.message
    );
}

/// #4585: an inverted TrueType designator framed centre-middle with the
/// saved-box byte set carries its frame as the face's saved box, mm
/// (150 x 60 mil = 3.81 x 1.524 mm), and the board writes the box token.
#[test]
fn a_designators_saved_box_is_carried() {
    let mut t = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    t.font = TextFont::TrueType;
    t.font_name = Some("Face".into());
    (t.inverted, t.inverted_box) = (true, true);
    t.anchor = TextAnchor {
        frame: Some((150.0, 60.0)),
        justification: 5,
        snap: None,
    };
    let (board, report) = converted(&board_with(Layer::TOP, &[], vec![t]));
    let face = property(&board, BoardTextField::Designator).face;
    let want = signex_types::pcb_text_face::InvertedBox {
        width: 3.81,
        height: 1.524,
    };
    assert_eq!(face.inverted_box, Some(want), "{face:?}");
    let detail = &details(&report, "pcb.text_knockout_box")[0];
    assert_eq!(detail["saved_box"], 1);
    assert_eq!(detail["box_carried"], 1);
    let text = SnxPcb::new(board).write_string().expect("writes");
    let token = text.lines().next().and_then(|l| l.split('"').nth(1));
    let want_token = signex_types::format::SNXPCB_FORMAT_INVERTED_BOX;
    assert_eq!(token, Some(want_token), "{text}");
}

/// #160: the carried properties round-trip through the board file with
/// their place, layer, height, justification and shown state.
#[test]
fn the_carried_texts_round_trip() {
    let mut designator = fp_text(
        BoardTextField::Designator,
        Pt::new(0.0, 0.0),
        Layer::TOP_OVERLAY,
    );
    designator.anchor = TextAnchor {
        frame: None,
        justification: 5,
        snap: Some(Pt::new(1200.0, 2100.0)),
    };
    let comment = fp_text(
        BoardTextField::Comment,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    let (board, _) = converted(&board_with(Layer::TOP, &[], vec![designator, comment]));
    let before = board.footprints[0].properties.clone();
    let text = SnxPcb::new(board).write_string().expect("writes");
    let back = SnxPcb::parse(&text).expect("reads").board;
    let after = &back.footprints[0].properties;
    for field in BoardTextField::ALL {
        let find = |props: &[signex_types::property::PcbProperty]| {
            props
                .iter()
                .find(|p| p.key == field.key())
                .cloned()
                .expect("carried")
        };
        let (was, now) = (find(&before), find(after));
        // Positions are saved in whole nanometres.
        let (a, b) = (was.position.expect("placed"), now.position.expect("placed"));
        assert!(
            (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6,
            "{field:?}"
        );
        assert_eq!(
            (now.value, now.layer, now.font_size, now.hidden, now.justify),
            (was.value, was.layer, was.font_size, was.hidden, was.justify),
            "{field:?}"
        );
        assert!((now.rotation - was.rotation).abs() < 1e-9, "{field:?}");
    }
}

/// #203: a designator's TrueType face is written as `snxpcb/1.32` and
/// reads back unchanged.
#[test]
fn a_designators_face_survives_a_write_and_read() {
    let mut t = fp_text(
        BoardTextField::Designator,
        Pt::new(1100.0, 2000.0),
        Layer::TOP_OVERLAY,
    );
    t.font = TextFont::TrueType;
    t.font_name = Some("Arial".into());
    (t.bold, t.italic, t.inverted) = (true, true, true);
    t.inverted_margin = Some(10.0);
    let (board, _) = converted(&board_with(Layer::TOP, &[], vec![t]));
    let was = property(&board, BoardTextField::Designator);
    assert!(!was.face.is_default());
    let text = SnxPcb::new(board).write_string().expect("writes");
    assert!(text.contains("snxpcb/1.32"), "the token");
    let back = SnxPcb::parse(&text).expect("reads").board;
    let now = property(&back, BoardTextField::Designator);
    assert_eq!(now.face, was.face);
}
