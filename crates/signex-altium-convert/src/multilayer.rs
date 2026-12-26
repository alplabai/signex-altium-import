//! Board items on the multi-layer that are neither pads nor vias (#68).
//! The multi-layer's token is top copper, so a track, arc, text or pour
//! there would be written as top-side copper the source does not have.
//! Which copper layers such an item means is not known, so it is not
//! imported and is reported, as fills (#60) and plain regions (#58) there
//! are. Keepouts on it keep their own path (`keepouts`).

use altium_format::pcb::{self as apcb, Layer, PcbDoc};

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

/// As [`dropped`], for text `t`. An empty text on the multi-layer draws
/// nothing: dropped, not reported. A placed footprint's designator or
/// comment string is its reference or value whatever its layer: kept; one
/// of no placed footprint is a text like any other.
pub(crate) fn text_dropped(doc: &PcbDoc, t: &apcb::Text, report: &mut Report) -> bool {
    if t.text.is_empty() {
        return t.common.layer == Layer::MULTI_LAYER;
    }
    let owned = crate::board_areas::component_slot(doc, t.common.component).is_some();
    if owned && (t.is_designator || t.is_comment) {
        return false;
    }
    dropped(doc, t.common.layer, t.common.component, "text", report)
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

    /// A text on the multi-layer: `designator` or `comment` string, owned by
    /// `component`.
    fn special(text: &str, designator: bool, component: Option<u16>) -> apcb::Text {
        apcb::Text {
            common: apcb::Common {
                layer: apcb::Layer::MULTI_LAYER,
                component,
                ..Default::default()
            },
            text: text.into(),
            is_designator: designator,
            is_comment: !designator,
            ..Default::default()
        }
    }

    /// The designator and comment strings of a placed footprint are its
    /// reference and value whatever their layer: not reported.
    #[test]
    fn a_footprints_designator_and_comment_on_the_multi_layer_are_kept() {
        let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
        doc.primitives.texts.push(special("U1", true, Some(0)));
        doc.primitives.texts.push(special("10k", false, Some(0)));
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(dropped(&report).is_empty());
        assert_eq!(board.footprints[0].reference, "U1");
        assert_eq!(board.footprints[0].value, "10k");
    }

    /// A designator or comment string of no placed footprint (none, or a
    /// component the board does not have) is a free text: on the
    /// multi-layer it is dropped like any other, not put on top copper.
    #[test]
    fn a_free_designator_on_the_multi_layer_is_dropped() {
        for component in [None, Some(7)] {
            let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
            doc.primitives.texts.push(special("U9", true, component));
            doc.primitives.texts.push(special("1u", false, component));
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            assert!(board.texts.is_empty(), "{component:?}");
            let text = ("text".to_string(), false);
            assert_eq!(dropped(&report), [text.clone(), text], "{component:?}");
        }
    }

    /// An empty text draws nothing: dropped, free or a footprint's, with
    /// no report.
    #[test]
    fn an_empty_text_on_the_multi_layer_is_not_reported() {
        for owned in [false, true] {
            let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
            doc.primitives.texts.push(apcb::Text {
                common: on_multi(owned),
                ..Default::default()
            });
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            assert!(board.texts.is_empty(), "owned {owned}");
            assert!(board.footprints[0].graphics.is_empty(), "owned {owned}");
            assert!(dropped(&report).is_empty(), "owned {owned}");
        }
    }

    /// A keepout on the multi-layer keeps its own path, checked first: a
    /// keepout of every copper layer (#73), not a dropped item.
    #[test]
    fn a_keepout_on_the_multi_layer_is_not_reported_as_dropped_here() {
        let mut doc = one_pad_board(apcb::Layer::TOP, 0.0);
        let keepout = apcb::Common {
            keepout: true,
            ..on_multi(false)
        };
        doc.primitives.tracks.push(apcb::Track {
            common: keepout,
            a: Pt::new(500.0, 500.0),
            b: Pt::new(600.0, 500.0),
            width: 10.0,
        });
        doc.primitives.arcs.push(apcb::Arc {
            common: keepout,
            center: Pt::new(500.0, 600.0),
            radius: 20.0,
            start: 0.0,
            end: 90.0,
            width: 10.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(!codes.contains(&"pcb.keepout_non_copper"), "{codes:?}");
        assert!(dropped(&report).is_empty());
        // The track's one segment and the arc's nine chords, on both
        // copper layers of a board with no stack.
        let keepouts = board.zones.iter().filter(|z| z.fill_type == "keepout");
        let on = |layer: &str| keepouts.clone().filter(|z| z.layer == layer).count();
        assert_eq!((on("TopCopper"), on("BottomCopper")), (10, 10));
    }
}
