//! A pad whose shape code is an arc (#54), a thermal shape no Signex pad
//! has: it keeps the nearest shape it has, a circle or an oval for its
//! size, and is reported. Mapping: `docs/CONVERSION.md`, "Pad".

use altium_format::pcb::{self as apcb, Layer};

use crate::report::Report;

/// Report pad `p` when a face it has copper on is an arc, under `area`
/// (`pcb` or `footprint`): a surface pad's own face, either face of a
/// drilled one.
pub(crate) fn report_arc(p: &apcb::Pad, area: &str, report: &mut Report) {
    let own_bottom = p.common.layer == Layer::BOTTOM;
    let faces: Vec<&str> = (p.arc_faces().into_iter())
        .filter(|bottom| p.hole > 0.0 || *bottom == own_bottom)
        .map(|bottom| if bottom { "bottom" } else { "top" })
        .collect();
    if faces.is_empty() {
        return;
    }
    let size = [p.size_top, p.size_bottom][usize::from(own_bottom)];
    let kept = ["oval", "circle"][usize::from((size.x - size.y).abs() < 1e-6)];
    report.warn_detail(
        if area == "pcb" {
            "pcb.pad_shape_arc"
        } else {
            "footprint.pad_shape_arc"
        },
        format!(
            "pad {}: its {} copper is an arc, a thermal shape a Signex pad does not have; it is imported as a {kept}",
            p.name,
            faces.join(" and ")
        ),
        serde_json::json!({ "pad": p.name, "faces": faces, "kept": kept }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::sch::Pt;

    fn arc(layer: Layer, hole: f64, codes: [u8; 3]) -> apcb::Pad {
        let mut p = apcb::Pad {
            name: "1".into(),
            hole,
            shape_codes: codes,
            size_top: Pt::new(20.0, 20.0),
            size_bottom: Pt::new(20.0, 40.0),
            ..Default::default()
        };
        p.common.layer = layer;
        p
    }

    fn said(p: &apcb::Pad) -> Option<serde_json::Value> {
        let mut report = Report::default();
        report_arc(p, "pcb", &mut report);
        report.items().first().map(|i| i.detail.clone())
    }

    #[test]
    fn an_arc_on_a_face_with_copper_is_reported_with_the_shape_kept() {
        let top = said(&arc(Layer::TOP, 0.0, [5, 1, 1])).expect("said");
        assert_eq!(top["faces"], serde_json::json!(["top"]));
        assert_eq!(top["kept"], "circle");
        let bottom = said(&arc(Layer::BOTTOM, 0.0, [1, 1, 5])).expect("said");
        assert_eq!(bottom["kept"], "oval");
        let drilled = said(&arc(Layer::MULTI_LAYER, 10.0, [5, 1, 5])).expect("said");
        assert_eq!(drilled["faces"], serde_json::json!(["top", "bottom"]));
        // The other face of a surface pad has no copper: nothing to say.
        assert!(said(&arc(Layer::TOP, 0.0, [1, 1, 5])).is_none());
    }

    /// Through the board: an arc pad becomes a circle, reported; a surface
    /// pad on the bottom takes its bottom corner, not the top one.
    #[test]
    fn a_board_pad_takes_its_own_face() {
        use crate::pcb::convert;
        use crate::pcb::tests::one_pad_board;
        use signex_types::pcb::PadShape;

        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let p = &mut doc.primitives.pads[0];
        (p.shape_codes, p.size_top) = ([5, 1, 1], Pt::new(20.0, 20.0));
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].shape, PadShape::Circle);
        assert!(report.items().iter().any(|i| i.code == "pcb.pad_shape_arc"));

        let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
        let p = &mut doc.primitives.pads[0];
        p.shape_bottom = apcb::PadShape::RoundedRect;
        (p.corner_radius_pct, p.corner_radius_pct_bottom) = (0, 30);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.shape, PadShape::RoundRect);
        assert_eq!(pad.roundrect_ratio, 0.15);
    }
}
