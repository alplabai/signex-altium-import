//! #80: a board's mechanical layers past 16; #82: its copper layers past
//! the byte.

use altium_format::pcb::{self as apcb, Layer, LayerKind, PcbDoc};
use altium_format::sch::Pt;

use crate::pcb::convert;
use crate::pcb::tests::one_pad_board;
use crate::report::Report;

/// The one-pad board with a two-layer stack, `params` in its board header
/// and a free line per (legacy layer, side id) of `lines`.
fn board_with(params: &str, lines: &[(Layer, u32)]) -> PcbDoc {
    let mut doc = one_pad_board(Layer::TOP, 0.0);
    let stack = [Layer::TOP, Layer::BOTTOM];
    doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
    doc.board.params = altium_format::Params::parse(params.as_bytes());
    for (i, (layer, id)) in lines.iter().enumerate() {
        let y = 100.0 * i as f64;
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: *layer,
                layer_id: *id,
                ..Default::default()
            },
            a: Pt::new(0.0, y),
            b: Pt::new(50.0, y),
            width: 5.0,
        });
    }
    doc
}

fn graphic_layers(doc: &PcbDoc) -> (Vec<String>, Vec<String>, Report) {
    let mut report = Report::default();
    let board = convert(doc, &mut report).expect("converts");
    let graphics = board.graphics.iter().map(|g| g.layer.clone()).collect();
    let rows = (board.layers.iter())
        .map(|l| format!("{}={}", l.name, l.display_name))
        .collect();
    (graphics, rows, report)
}

fn codes(report: &Report) -> Vec<&'static str> {
    report.items().iter().map(|i| i.code).collect()
}

/// Mechanical 16 (byte 72, its own id) and Mechanical 24 (byte 72 in the
/// file; the reader holds it by side id) come out on separate layers,
/// each listed with the header's name.
#[test]
fn mechanical_16_and_24_stay_apart_with_their_names() {
    let params = "|LAYER72NAME=Sixteen|LAYER72MECHENABLED=TRUE|\
                  LAYERV7_7LAYERID=16908312|LAYERV7_7NAME=Glue|LAYERV7_7MECHENABLED=TRUE|";
    let doc = board_with(
        params,
        &[
            (Layer(72), 0x0102_0010),
            (Layer::mechanical_n(24), 0x0102_0018),
        ],
    );
    let (graphics, rows, report) = graphic_layers(&doc);
    assert_eq!(graphics, ["Mechanical16", "Mechanical24"]);
    assert!(
        rows.contains(&"Mechanical16=Sixteen".to_string()),
        "{rows:?}"
    );
    assert!(rows.contains(&"Mechanical24=Glue".to_string()), "{rows:?}");
    assert!(!codes(&report).contains(&"layer.mechanical_undefined"));
}

/// Mechanical 33 has no Signex layer: its items keep a layer of their
/// own, `UnmappedMechanical33`, and the layer is reported once.
#[test]
fn mechanical_33_is_reported_and_not_moved() {
    let m33 = Layer::mechanical_n(33);
    let doc = board_with("", &[(m33, 0x0102_0021), (m33, 0x0102_0021)]);
    let (graphics, rows, report) = graphic_layers(&doc);
    assert_eq!(graphics, ["UnmappedMechanical33", "UnmappedMechanical33"]);
    assert!(
        !rows.iter().any(|r| r.starts_with("Mechanical")),
        "{rows:?}"
    );
    let beyond = codes(&report)
        .into_iter()
        .filter(|c| *c == "layer.mechanical_beyond")
        .count();
    assert_eq!(beyond, 1);
}

/// Role before the cap: a layer past 32 that its name or the kind table
/// makes an assembly or courtyard layer is that technical layer.
#[test]
fn a_role_past_32_wins_over_the_cap() {
    let params = "|LAYERV7_23LAYERID=16908328|LAYERV7_23NAME=Top Assembly|\
                  LAYERV7_23MECHENABLED=TRUE|";
    let m40 = Layer::mechanical_n(40);
    let m41 = Layer::mechanical_n(41);
    let mut doc = board_with(params, &[(m40, 0x0102_0028), (m41, 0x0102_0029)]);
    doc.layer_kinds.insert(m41, LayerKind::CourtyardBottom);
    let (graphics, _, report) = graphic_layers(&doc);
    assert_eq!(graphics, ["TopFab", "BottomCourtyard"]);
    assert!(!codes(&report).contains(&"layer.mechanical_beyond"));
}

/// Items on a layer past 16 the header does not enable are reported; the
/// items stay on that layer.
#[test]
fn an_undefined_layer_past_16_is_reported() {
    let params = "|LAYERV7_8LAYERID=16908313|LAYERV7_8NAME=Off|LAYERV7_8MECHENABLED=FALSE|";
    let doc = board_with(
        params,
        &[
            (Layer::mechanical_n(25), 0x0102_0019),
            (Layer::mechanical_n(26), 0),
        ],
    );
    let (graphics, _, report) = graphic_layers(&doc);
    assert_eq!(graphics, ["Mechanical25", "Mechanical26"]);
    let undefined: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "layer.mechanical_undefined")
        .map(|i| i.detail["mechanical"].clone())
        .collect();
    assert_eq!(undefined, [serde_json::json!(25), serde_json::json!(26)]);
}

/// The kind table decides a layer past 16; a header kind text fills in a
/// layer the table leaves out, and one the table contradicts is reported.
#[test]
fn kinds_past_16_from_the_table_and_the_header() {
    let params = "|LAYERV7_3LAYERID=16908308|LAYERV7_3NAME=Mechanical 20|\
                  LAYERV7_3MECHENABLED=TRUE|LAYERV7_3MECHKIND=CourtyardTop|\
                  LAYERV7_4LAYERID=16908309|LAYERV7_4NAME=Mechanical 21|\
                  LAYERV7_4MECHENABLED=TRUE|LAYERV7_4MECHKIND=CourtyardBottom|";
    let mut doc = board_with(
        params,
        &[
            (Layer::mechanical_n(20), 0x0102_0014),
            (Layer::mechanical_n(21), 0x0102_0015),
        ],
    );
    doc.layer_kinds
        .insert(Layer::mechanical_n(20), LayerKind::AssemblyTop);
    let (graphics, _, report) = graphic_layers(&doc);
    assert_eq!(graphics, ["TopFab", "BottomCourtyard"]);
    assert!(codes(&report).contains(&"layer.kind_conflict"));
}

/// A side id outside the format's families is reported; the legacy byte
/// places the item.
#[test]
fn an_unknown_side_id_is_reported() {
    let doc = board_with("", &[(Layer(57), 0x0700_0001)]);
    let (graphics, _, report) = graphic_layers(&doc);
    assert_eq!(graphics, ["Mechanical1"]);
    assert!(codes(&report).contains(&"layer.id_unknown"));
}

/// #82: copper on Mid 31 or Plane 17 (held by saved id) is in no stack the
/// importer reads: it is kept on a layer of its own, never on another
/// copper layer of the board, and each layer is reported once. Plane 17
/// keeps the plane rules: a line there is a split line, dropped; a fill
/// is a void, a keepout on its own layer, never positive copper.
#[test]
fn copper_past_the_byte_lands_on_no_other_copper_layer() {
    let (mid31, plane17) = (Layer(0x0100_0020), Layer(0x0101_0011));
    let mut doc = board_with(
        "",
        &[
            (mid31, 0x0100_0020),
            (mid31, 0x0100_0020),
            (plane17, 0x0101_0011),
        ],
    );
    doc.primitives.fills.push(apcb::Fill {
        common: apcb::Common {
            layer: plane17,
            layer_id: 0x0101_0011,
            ..Default::default()
        },
        a: Pt::new(0.0, 500.0),
        b: Pt::new(100.0, 600.0),
        rotation: 0.0,
        expansion_bytes_set: false,
    });
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    let layers: Vec<&str> = (board.segments.iter())
        .filter(|s| s.layer.starts_with("Unmapped"))
        .map(|s| s.layer.as_str())
        .collect();
    assert_eq!(layers, ["UnmappedMid31", "UnmappedMid31"]);
    let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
    assert!(codes.contains(&"pcb.plane_split_line_dropped"), "{codes:?}");
    // The fill is a keepout on UnmappedPlane17, and no copper zone.
    let voids: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.plane_void_keepout")
        .map(|i| i.detail["layer"].clone())
        .collect();
    assert_eq!(voids, [serde_json::json!("UnmappedPlane17")]);
    let on_plane17: Vec<_> = (board.zones.iter())
        .filter(|z| z.layer == "UnmappedPlane17")
        .collect();
    assert_eq!(on_plane17.len(), 1);
    assert_eq!(on_plane17[0].fill_type, crate::keepouts::KEEPOUT_FILL);
    let stack: Vec<&str> = board.layers.iter().map(|l| l.name.as_str()).collect();
    assert!(
        !stack.iter().any(|l| l.starts_with("Unmapped")),
        "{stack:?}"
    );
    let unheld: Vec<_> = (report.items().iter())
        .filter(|i| i.code == "pcb.copper_layer_unheld")
        .map(|i| i.detail["layer"].clone())
        .collect();
    assert_eq!(
        unheld,
        [serde_json::json!("Mid 31"), serde_json::json!("Plane 17")]
    );
}

/// #82: a copper side id that names another layer than the byte is
/// reported; the byte places the item.
#[test]
fn a_copper_id_that_disagrees_is_reported() {
    let doc = board_with("", &[(Layer::TOP, 0x0100_0020)]);
    let mut report = Report::default();
    let board = convert(&doc, &mut report).expect("converts");
    assert!(board.segments.iter().any(|s| s.layer == "TopCopper"));
    let item = (report.items().iter())
        .find(|i| i.code == "layer.id_disagrees")
        .expect("reported");
    assert_eq!(item.detail["layer"], "Top");
    assert_eq!(item.detail["id_layer"], "Mid 31");
    assert_eq!(item.detail["layer_id"], 0x0100_0020);
}
