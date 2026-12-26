//! Signex #3133: a converted board lists its mechanical layers in its layer
//! table, after the copper, so Signex counts them as the board's.

use altium_format::pcb::{self as apcb, Layer, LayerKind, PcbDoc};
use altium_format::sch::Pt;

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

/// The one-pad board with a two-layer stack, `params` in its board header
/// and a free line on each source layer of `lines`.
fn board_with(params: &str, lines: &[Layer]) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let stack = [Layer::TOP, Layer::BOTTOM];
    doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
    doc.board.params = altium_format::Params::parse(params.as_bytes());
    for (i, layer) in lines.iter().enumerate() {
        let y = 100.0 * i as f64;
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: *layer,
                ..Default::default()
            },
            a: Pt::new(0.0, y),
            b: Pt::new(50.0, y),
            width: 5.0,
        });
    }
    doc
}

fn rows(doc: &PcbDoc) -> Vec<(u8, String, String, String)> {
    let board = convert(doc, &mut Report::default()).expect("converts");
    (board.layers.iter())
        .map(|l| {
            (
                l.id,
                l.name.clone(),
                l.layer_type.clone(),
                l.display_name.clone(),
            )
        })
        .collect()
}

fn row(id: u8, name: &str, kind: &str, shown: &str) -> (u8, String, String, String) {
    (id, name.into(), kind.into(), shown.into())
}

/// A used mechanical layer is a row after the copper, which keeps its ids
/// and order; its source name of its own is the display name, and a layer
/// the source names only by default has none. An unused layer named by
/// default is not listed.
#[test]
fn used_mechanical_layers_follow_the_copper() {
    let params = "|LAYER61NAME=Dimensions|LAYER57NAME=Mechanical 1|LAYER58NAME=Mechanical 2|";
    let doc = board_with(params, &[Layer(61), Layer(57)]);
    assert_eq!(
        rows(&doc),
        [
            row(0, "TopCopper", "signal", ""),
            row(1, "BottomCopper", "signal", ""),
            row(2, "Mechanical1", "", ""),
            row(3, "Mechanical5", "", "Dimensions"),
        ]
    );
}

/// A mechanical layer the source names in its own words is listed though
/// no item uses it; one named as a courtyard, assembly or outline is a
/// technical layer here, which every board has, and is not.
#[test]
fn a_layer_named_by_its_user_is_listed_unused() {
    let params = "|LAYER66NAME=Glue Notes|LAYER67NAME=Top Courtyard|LAYER68NAME=Board Outline|";
    let doc = board_with(params, &[]);
    let names: Vec<String> = rows(&doc).into_iter().map(|r| r.1).collect();
    assert_eq!(names, ["TopCopper", "BottomCopper", "Mechanical10"]);
}

/// A layer named in its user's words is not listed when the layer-kind
/// table makes it a courtyard or assembly layer: it is a technical layer
/// here, as a layer named so is.
#[test]
fn the_kind_table_keeps_a_custom_named_layer_out() {
    let params = "|LAYER66NAME=Glue Notes|LAYER67NAME=Paper Notes|LAYER68NAME=Kept Notes|";
    let mut doc = board_with(params, &[]);
    doc.layer_kinds.insert(Layer(66), LayerKind::CourtyardTop);
    doc.layer_kinds.insert(Layer(67), LayerKind::AssemblyBottom);
    let names: Vec<String> = rows(&doc).into_iter().map(|r| r.1).collect();
    assert_eq!(names, ["TopCopper", "BottomCopper", "Mechanical12"]);
}

/// A layer named as an assembly layer is the board's fab layer, not a row.
#[test]
fn an_assembly_named_layer_is_not_listed() {
    let params = "|LAYER59NAME=Top Assembly|LAYER61NAME=Bottom Assembly|";
    let doc = board_with(params, &[]);
    let names: Vec<String> = rows(&doc).into_iter().map(|r| r.1).collect();
    assert_eq!(names, ["TopCopper", "BottomCopper"]);
}

/// A footprint graphic on a mechanical layer lists the layer too, so Signex
/// names no mechanical layer as missing from the board.
#[test]
fn a_footprint_drawing_on_a_mechanical_layer_needs_no_notice() {
    let mut doc = board_with("", &[]);
    doc.primitives.tracks.push(apcb::Track {
        common: apcb::Common {
            layer: Layer(70),
            component: Some(0),
            ..Default::default()
        },
        a: Pt::new(1000.0, 2000.0),
        b: Pt::new(1050.0, 2000.0),
        width: 5.0,
    });
    let board = convert(&doc, &mut Report::default()).expect("converts");
    assert!(board.layers.iter().any(|l| l.name == "Mechanical14"));
    let fp = &board.footprints[0];
    assert!(fp.graphics.iter().any(|g| g.layer == "Mechanical14"));
    assert!(signex_library::unlisted_mechanical_layers(fp, &board.layers).is_empty());
}
