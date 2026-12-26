//! The footprints and pads of [`super`]: a placed component or a free pad
//! in board coordinates, and its pads.

use super::*;

/// Rotate `v` by `deg` degrees with the plain matrix, as the renderer does.
pub(super) fn rotate(v: Point, deg: f64) -> Point {
    let (s, c) = deg.to_radians().sin_cos();
    Point::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// World -> footprint-local, inverting Signex's placement
/// `world = origin + R(rotation) * M * local`, where `M` mirrors x on a
/// bottom-side footprint and is the identity on top.
pub(crate) fn fp_local(fp: &Footprint, world: Point) -> Point {
    let d = Point::new(world.x - fp.position.x, world.y - fp.position.y);
    let l = rotate(d, -fp.rotation);
    let l = if fp.layer == "BottomCopper" {
        Point::new(-l.x, l.y)
    } else {
        l
    };
    Point::new((l.x * 1e6).round() / 1e6, (l.y * 1e6).round() / 1e6)
}

pub(crate) fn fp_graphic_defaults() -> FpGraphic {
    FpGraphic {
        graphic_type: String::new(),
        layer: String::new(),
        width: 0.0,
        start: None,
        end: None,
        center: None,
        mid: None,
        radius: 0.0,
        points: Vec::new(),
        text: String::new(),
        font_size: 0.0,
        position: None,
        rotation: 0.0,
        fill: String::new(),
    }
}

fn property(key: &str, value: &str) -> PcbProperty {
    PcbProperty {
        key: key.into(),
        value: value.into(),
        hidden: true,
        ..Default::default()
    }
}

pub(super) fn footprint(index: u16, c: &apcb::Component, doc: &PcbDoc, frame: &Frame) -> Footprint {
    let texts: Vec<&apcb::Text> = doc
        .primitives
        .texts
        .iter()
        .filter(|t| t.common.component == Some(index))
        .collect();
    let non_empty = |s: String| (!s.is_empty()).then_some(s);
    let designator = crate::component_names::designator(doc, index);
    let comment = texts
        .iter()
        .find(|t| t.is_comment)
        .and_then(|t| non_empty(t.text.clone()))
        .or_else(|| non_empty(c.params.string("COMMENT")))
        .unwrap_or_default();
    let properties = [
        ("Description", c.description.as_str()),
        ("Source Library", c.source_library.as_str()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .map(|(k, v)| property(k, v))
    .collect();
    Footprint {
        component: Default::default(),
        library_ref: None,
        schematic_link: None,
        uuid: Uuid::new_v4(),
        reference: designator,
        value: comment,
        footprint_id: c.pattern.clone(),
        position: frame.world(c.position),
        // Altium turns counter-clockwise with Y up; on the Y-down board the
        // same visual turn is negative under the renderer's rotation matrix.
        rotation: deg(-c.rotation),
        layer: if c.layer == Layer::BOTTOM {
            "BottomCopper"
        } else {
            "TopCopper"
        }
        .into(),
        locked: c.locked,
        pads: Vec::new(),
        graphics: Vec::new(),
        cutouts: Vec::new(),
        properties,
        unknown: Default::default(),
        unknown_columns: Default::default(),
    }
}

pub(super) fn free_pad_holder(pad: &apcb::Pad, frame: &Frame) -> Footprint {
    Footprint {
        component: Default::default(),
        library_ref: None,
        schematic_link: None,
        uuid: Uuid::new_v4(),
        reference: String::new(),
        value: String::new(),
        footprint_id: FREE_PAD_FOOTPRINT.into(),
        position: frame.world(pad.position),
        rotation: 0.0,
        layer: "TopCopper".into(),
        locked: false,
        pads: Vec::new(),
        graphics: Vec::new(),
        cutouts: Vec::new(),
        properties: Vec::new(),
        unknown: Default::default(),
        unknown_columns: Default::default(),
    }
}

pub(super) fn convert_pad(
    pad: &apcb::Pad,
    fp: &Footprint,
    comp_rotation: f64,
    frame: &Frame,
    names: &LayerNames,
    net: Option<PadNet>,
    report: &mut Report,
) -> Pad {
    let drilled = pad.hole > 0.0;
    let pad_type = match (drilled, pad.plated) {
        (true, true) => PadType::Thru,
        (true, false) => PadType::NpThru,
        _ => PadType::Smd,
    };
    let bottom = pad.common.layer == Layer::BOTTOM;
    let (size, shape) = if bottom {
        (pad.size_bottom, pad.shape_bottom)
    } else {
        (pad.size_top, pad.shape_top)
    };

    // A Signex pad takes its footprint's rotation; a pad turned against
    // its footprint survives only as a quarter turn (width/height swap).
    let rel = deg(pad.rotation - comp_rotation) % 180.0;
    let swap = (rel - 90.0).abs() < 0.01;
    if !swap && rel > 0.01 && rel < 179.99 {
        report.warn(
            "pcb.pad_rotation_dropped",
            "pad rotated off a quarter turn from its footprint imported unrotated",
        );
    }
    let (sx, sy) = if swap {
        (size.y, size.x)
    } else {
        (size.x, size.y)
    };
    let copper = Point::new(mm(sx), mm(sy));
    let (shape, custom_outline) = match shape {
        APadShape::Round if (sx - sy).abs() < 1e-6 => (PadShape::Circle, Vec::new()),
        APadShape::Round => (PadShape::Oval, Vec::new()),
        APadShape::Rect => (PadShape::Rect, Vec::new()),
        APadShape::RoundedRect => (PadShape::RoundRect, Vec::new()),
        APadShape::Octagonal => board_shape(copper, &pad.name, report),
    };
    let layers: Vec<String> = match pad_type {
        // A drilled pad lists no mask layer: fabrication opens mask on both
        // faces, each grown by the pad's own value (`board_mask::pad_mask`),
        // reported per face once the pad is built (`report_drilled_mask`).
        PadType::Thru | PadType::NpThru => vec!["TopCopper".into(), "BottomCopper".into()],
        // Reported once the pad's shape is final (`report_pad_openings`).
        // A face tented (#41) opens no mask where it keeps its paste.
        _ => surface_layers(
            names.of(pad.common.layer),
            bottom,
            surface_openings(pad, decide(pad, size, true)),
        ),
    };
    let drill = drilled.then(|| DrillDef {
        diameter: mm(pad.hole),
        shape: match pad.hole_shape {
            apcb::HoleShape::Slot => "oval".into(),
            apcb::HoleShape::Square => "square".into(),
            apcb::HoleShape::Round => String::new(),
        },
        slot: None,
    });
    // Only a drilled pad has copper on more than one layer.
    let inner = names.stack.len() > 2;
    report_block_unread(pad, report);
    let layer_sizes = if drilled {
        pad_layer_sizes(pad, swap, inner, report)
    } else {
        None
    };
    Pad {
        custom_outline,
        layer_sizes,
        net_locked: false,
        rotation: 0.0,
        trapezoid_delta: Point::new(0.0, 0.0),
        uuid: Uuid::new_v4(),
        number: pad.name.clone(),
        pad_type,
        shape,
        position: fp_local(fp, frame.world(pad.position)),
        size: copper,
        drill,
        layers,
        net,
        // Altium: radius as a percentage of half the short side.
        // Signex: radius as a fraction of the short side.
        roundrect_ratio: if shape == PadShape::RoundRect {
            f64::from(pad.corner_pct(bottom).min(100)) / 200.0
        } else {
            0.0
        },
        thermal: Default::default(),
        // A value that removes an opening is carried too: a layer it
        // dropped stays dropped, and a default opening shrinks to nothing.
        mask: pad_mask(pad),
        unknown: Default::default(),
        unknown_columns: Default::default(),
    }
}
