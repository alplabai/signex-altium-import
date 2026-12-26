//! Board items on the multi-layer that are neither pads nor vias (#68).
//! The multi-layer's token is top copper, so a track, arc, text or pour
//! there would be written as top-side copper the source does not have.
//! Which copper layers such an item means is not known, so it is not
//! imported and is reported, as fills (#60) and plain regions (#58) there
//! are. Keepouts on it keep their own path (`keepouts`).

use altium_format::pcb::{Layer, PcbDoc};

use crate::report::Report;

const MULTILAYER_ITEM: &str =
    "item on the multi-layer not imported: which copper layers it means is not known";

/// Whether an item of `kind` (`track`, `arc`, `text`, `pour`) on `layer`,
/// owned by component `component` or none, is on the multi-layer; if so it
/// is reported, and the caller drops it.
pub(crate) fn dropped(
    doc: &PcbDoc,
    layer: Layer,
    component: Option<u16>,
    kind: &str,
    report: &mut Report,
) -> bool {
    if layer != Layer::MULTI_LAYER {
        return false;
    }
    let in_footprint = crate::board_areas::component_slot(doc, component).is_some();
    let detail = serde_json::json!({ "kind": kind, "in_footprint": in_footprint });
    report.warn_detail("pcb.multilayer_item_dropped", MULTILAYER_ITEM, detail);
    true
}

#[cfg(test)]
mod tests {
    use altium_format::pcb as apcb;
    use altium_format::sch::Pt;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;
    use crate::report::Report;

    fn on_multi(owned: bool) -> apcb::Common {
        apcb::Common {
            layer: apcb::Layer::MULTI_LAYER,
            component: owned.then_some(0),
            ..Default::default()
        }
    }

    /// The kinds reported as dropped, and whether in a footprint.
    fn dropped(report: &Report) -> Vec<(String, bool)> {
        let items = report.items().iter();
        let items = items.filter(|i| i.code == "pcb.multilayer_item_dropped");
        let kind = |i: &crate::report::Item| {
            let k = i.detail["kind"].as_str().unwrap_or_default().to_string();
            (k, i.detail["in_footprint"].as_bool().unwrap_or_default())
        };
        items.map(kind).collect()
    }

    /// #68: a track, an arc and a text on the multi-layer, free and of a
    /// footprint, put nothing on top copper and are each reported.
    #[test]
    fn tracks_arcs_and_texts_on_the_multi_layer_are_dropped() {
        for owned in [false, true] {
            let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
            let p = &mut doc.primitives;
            p.tracks.push(apcb::Track {
                common: on_multi(owned),
                a: Pt::new(500.0, 500.0),
                b: Pt::new(600.0, 500.0),
                width: 10.0,
            });
            p.arcs.push(apcb::Arc {
                common: on_multi(owned),
                center: Pt::new(500.0, 600.0),
                radius: 20.0,
                start: 0.0,
                end: 90.0,
                width: 10.0,
            });
            p.texts.push(apcb::Text {
                common: on_multi(owned),
                text: "MARK".into(),
                position: Pt::new(500.0, 700.0),
                height: 40.0,
                ..Default::default()
            });
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            let what = format!("owned {owned}");
            assert!(board.segments.is_empty(), "{what}");
            assert!(board.graphics.is_empty(), "{what}");
            assert!(board.texts.is_empty(), "{what}");
            assert!(board.footprints[0].graphics.is_empty(), "{what}");
            let kinds = ["track", "arc", "text"].map(|k| (k.to_string(), owned));
            assert_eq!(dropped(&report), kinds, "{what}");
        }
    }

    /// #68: a polygon pour on the multi-layer is not a top copper pour.
    #[test]
    fn a_pour_on_the_multi_layer_is_dropped() {
        let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        doc.polygons.push(apcb::Polygon {
            layer: apcb::Layer::MULTI_LAYER,
            vertices: corners
                .iter()
                .map(|&(x, y)| apcb::Vertex {
                    at: Pt::new(x, y),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.zones.is_empty());
        assert_eq!(dropped(&report), [("pour".to_string(), false)]);
    }

    /// The designator and comment strings of a footprint are its reference
    /// and value whatever their layer: not reported.
    #[test]
    fn a_designator_on_the_multi_layer_is_not_reported() {
        let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
        doc.primitives.texts.push(apcb::Text {
            common: on_multi(true),
            text: "U1".into(),
            is_designator: true,
            ..Default::default()
        });
        let mut report = Report::default();
        convert(&doc, &mut report).expect("converts");
        assert!(dropped(&report).is_empty());
    }
}
