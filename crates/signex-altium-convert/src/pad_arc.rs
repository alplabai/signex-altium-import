//! A pad whose shape code is an arc (#54), a thermal shape no Signex pad
//! has: the pad keeps the shape of the face it keeps (a circle or an oval
//! for its size where that face is the arc), and is reported. Mapping:
//! `docs/CONVERSION.md`, "Pad".

use altium_format::pcb::{self as apcb, Layer};

use crate::report::Report;

/// Report pad `p` under report code `code` when a face it has copper on is
/// an arc: a surface pad's own face, either face of a drilled one.
pub(crate) fn report_arc(p: &apcb::Pad, code: &'static str, report: &mut Report) {
    let own_bottom = p.common.layer == Layer::BOTTOM;
    let faces: Vec<&str> = p
        .arc_faces()
        .into_iter()
        .filter(|bottom| p.hole > 0.0 || *bottom == own_bottom)
        .map(|bottom| if bottom { "bottom" } else { "top" })
        .collect();
    if faces.is_empty() {
        return;
    }
    let kept = kept_shape(p, own_bottom);
    let article = if kept.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    report.warn_detail(
        code,
        format!(
            "pad {}: its {} copper is an arc, a thermal shape a Signex pad does not have; it is imported as {article} {kept}",
            p.name,
            faces.join(" and ")
        ),
        serde_json::json!({ "pad": p.name, "faces": faces, "kept": kept }),
    );
}

/// The shape the conversion gives pad `p`: that of its bottom face when
/// `bottom` (a surface pad on the bottom), else its top face's, as the
/// board and library converters both take it.
fn kept_shape(p: &apcb::Pad, bottom: bool) -> &'static str {
    let size = if bottom { p.size_bottom } else { p.size_top };
    match p.face_shape(bottom) {
        apcb::PadShape::Round if (size.x - size.y).abs() < 1e-6 => "circle",
        apcb::PadShape::Round => "oval",
        apcb::PadShape::Rect => "rectangle",
        apcb::PadShape::RoundedRect => "rounded rectangle",
        apcb::PadShape::Octagonal => "octagon",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;
    use altium_format::sch::Pt;
    use signex_types::pcb::PadShape;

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
        report_arc(p, "pcb.pad_shape_arc", &mut report);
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

    /// A drilled pad keeps its top face: with a rectangle on top and an
    /// arc on the bottom, the rectangle is what it is imported as.
    #[test]
    fn a_drilled_pad_arc_on_the_bottom_names_the_top_shape_it_keeps() {
        let mut p = arc(Layer::MULTI_LAYER, 10.0, [2, 1, 5]);
        p.shape_top = apcb::PadShape::Rect;
        let drilled = said(&p).expect("said");
        assert_eq!(drilled["faces"], serde_json::json!(["bottom"]));
        assert_eq!(drilled["kept"], "rectangle");
    }

    /// Through the board: an arc pad becomes a circle, reported; a surface
    /// pad on the bottom takes its bottom corner, not the top one.
    #[test]
    fn a_board_pad_takes_its_own_face() {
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

    /// A board pad record as the file stores it (`docs/FORMAT_NOTES.md`):
    /// surface pad `1` on the top at (1100, 2050) mil, 30 x 30 mil, in
    /// component 0, with main shape codes `codes`, a per-layer block with
    /// no per-layer shapes and top corner `pct`.
    fn read_pad(codes: [u8; 3], pct: u8) -> apcb::Pad {
        // The file's layer is one byte (Top is 1).
        let mut main = vec![u8::try_from(Layer::TOP.0).unwrap(), 0, 0];
        // Net and polygon none, component 0, then 4 reserved bytes.
        main.extend([u16::MAX, u16::MAX, 0].iter().flat_map(|v| v.to_le_bytes()));
        main.extend([0; 4]);
        // Position, top, mid and bottom sizes, hole: 1/10000 mil.
        let mils = [1100.0, 2050.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 0.0];
        main.extend(
            mils.iter()
                .flat_map(|v| ((v * 10_000.0) as i32).to_le_bytes()),
        );
        main.extend(codes);
        main.extend(0.0f64.to_le_bytes()); // rotation
        main.push(0); // not plated
        // Per-layer block: "shapes present" (531) 0, corners from 564.
        let mut shapes = vec![0u8; 596];
        shapes[564] = pct;
        let mut record = vec![2u8];
        let blocks: [&[u8]; 6] = [&[1, b'1'], &[], &[], &[], &main, &shapes];
        for block in blocks {
            record.extend((block.len() as u32).to_le_bytes());
            record.extend(block);
        }
        let mut out = apcb::Primitives::default();
        apcb::parse_primitives(&record, "Pads6", &HashMap::new(), &mut out).expect("reads");
        out.pads.pop().expect("a pad")
    }

    /// #54: a pad read with main shape code 4 on every face converts as a
    /// rounded rectangle with its top corner, and as round without one.
    #[test]
    fn a_read_code_4_board_pad_is_rounded_with_a_corner_else_round() {
        let converted = |pct: u8| {
            let mut doc = one_pad_board(Layer::TOP, 0.0);
            doc.primitives.pads[0] = read_pad([4, 4, 4], pct);
            let board = convert(&doc, &mut Report::default()).expect("converts");
            let pad = &board.footprints[0].pads[0];
            (pad.shape, pad.roundrect_ratio)
        };
        assert_eq!(converted(40), (PadShape::RoundRect, 0.2));
        assert_eq!(converted(0), (PadShape::Circle, 0.0));
    }
}
