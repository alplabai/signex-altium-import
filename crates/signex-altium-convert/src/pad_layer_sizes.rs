//! A drilled board pad's copper sizes by layer (#37): the top, mid and
//! bottom sizes of its main block and the mid sizes of its per-layer block
//! (`docs/FORMAT_NOTES.md`), carried as the Signex pad's `layer_sizes`.
//! The mapping is in `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, PadStackMode};
use altium_format::sch::Pt;
use signex_types::pcb::{LayerSize, LayerSizes, Point};
use signex_types::pcb_stack::size_storable;

use crate::report::Report;
use crate::units::mm;

const DROPPED: &str = "pcb.pad_layer_size_dropped";

/// The copper sizes by layer of drilled pad `pad`, in the pad's own frame
/// (the Signex pad keeps the source's turn, #3), or `None` when every
/// copper layer of the board takes the top size. `stack` is the board's
/// copper stack top to bottom, each layer's token and source layer: with
/// no inner copper the mid sizes and shapes make no copper and are not
/// read. By stack mode (#161): a simple pad has its top size everywhere;
/// a top-middle-bottom pad its three sizes, with no inner copper when its
/// mid size is 0 x 0 (the rings, [`no_inner_copper`]); a full-stack pad
/// a size per layer. A size that cannot be carried, and a layer shape
/// other than the top one, are reported.
pub(crate) fn pad_layer_sizes(
    pad: &apcb::Pad,
    stack: &[(&str, apcb::Layer)],
    removed_rings: &[String],
    report: &mut Report,
) -> Option<LayerSizes<Point>> {
    let inner = stack.len() > 2;
    report_shapes(pad, inner, report);
    if pad.stack_mode == PadStackMode::Full {
        crate::pad_layer_table::report_layer_table(pad, stack, report);
    }
    let point = |s: Pt| Point::new(mm(s.x), mm(s.y));
    let top = point(pad.size_top);
    let bottom = point(pad.size_bottom);
    match pad.stack_mode {
        PadStackMode::Simple => {
            report_simple_sizes(pad, inner, top, point(pad.size_mid), bottom, report);
            return None;
        }
        PadStackMode::Full if inner && !pad.size_and_shape_unread => match &pad.layers {
            Some(layers) => return full_stack_sizes(pad, layers, stack, removed_rings, report),
            None => report_no_slots(pad, report),
        },
        _ => {}
    }
    let middle = if !inner || no_inner_copper(pad) || zero_mid_unplated(pad, report) {
        // No inner copper to size: the rings are gone, there are none, or
        // an unplated pad's are kept at the top size (reported).
        top
    } else {
        let mid = point(pad.size_mid);
        report_inner_unknown(pad, mid, &point, report);
        mid
    };
    if middle == top && bottom == top {
        return None;
    }
    if pad.stack_mode == PadStackMode::TopMiddleBottom {
        report_unproven_sizes(pad, report);
    }
    // The file stores every listed size, the top one included, as a
    // positive whole nm: a top size it cannot hold leaves one size.
    if !storable(top) {
        report_unstorable(
            pad,
            "top",
            top,
            "every layer takes the pad's own size",
            report,
        );
        return None;
    }
    let middle = carried(pad, "middle", middle, top, report);
    let bottom = carried(pad, "bottom", bottom, top, report);
    (middle != top || bottom != top).then_some(LayerSizes::TopMiddleBottom {
        top,
        middle,
        bottom,
    })
}

/// Whether drilled pad `pad` has no inner copper and Signex can say so
/// (#161): a plated top-middle-bottom pad whose mid size is 0 x 0. Its
/// inner rings are removed (`pcb::removed_rings`), and its inner layers
/// take no size. An unplated one is [`zero_mid_unplated`].
pub(crate) fn no_inner_copper(pad: &apcb::Pad) -> bool {
    pad.plated && zero_mid(pad)
}

/// A drilled top-middle-bottom pad whose mid size is 0 x 0: no inner
/// copper in the source.
fn zero_mid(pad: &apcb::Pad) -> bool {
    pad.stack_mode == PadStackMode::TopMiddleBottom
        && pad.hole > 0.0
        && pad.size_mid.x == 0.0
        && pad.size_mid.y == 0.0
}

/// An unplated pad with no inner copper (a 0 x 0 mid size): Signex removes
/// rings on plated pads only, so its inner layers take the top size,
/// reported.
fn zero_mid_unplated(pad: &apcb::Pad, report: &mut Report) -> bool {
    if pad.plated || !zero_mid(pad) {
        return false;
    }
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its mid size is 0 x 0, so it has no inner copper, but an unplated pad keeps its inner rings; every inner layer takes its top size",
            pad.name
        ),
        serde_json::json!({ "pad": pad.name, "layer": "inner", "why": "no_inner_unplated" }),
    );
    true
}

/// Report a simple pad whose stored bottom size, or mid size on a board
/// with inner copper, is not its top size: a simple pad has its top size
/// on every layer (#161), so the stored ones are not used. Whether the
/// source draws them is not proven.
fn report_simple_sizes(
    pad: &apcb::Pad,
    inner: bool,
    top: Point,
    mid: Point,
    bottom: Point,
    report: &mut Report,
) {
    let mut layers = Vec::new();
    if inner && mid != top {
        layers.push("inner");
    }
    if bottom != top {
        layers.push("bottom");
    }
    if layers.is_empty() {
        return;
    }
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its stack mode is simple, so its top size is on every layer; its stored {} size differs and is not used",
            pad.name,
            layers.join(" and ")
        ),
        serde_json::json!({ "pad": pad.name, "layers": layers, "why": "simple_sizes_differ" }),
    );
}

/// Report a full-stack pad on inner copper with no per-layer block: no
/// slot gives a mid layer's size, so every inner layer takes the mid size.
fn report_no_slots(pad: &apcb::Pad, report: &mut Report) {
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its stack mode is full but it has no per-layer sizes; every inner layer takes its mid size",
            pad.name
        ),
        serde_json::json!({ "pad": pad.name, "layer": "inner", "why": "no_slots" }),
    );
}

/// Report a top-middle-bottom pad whose sizes differ by layer: carried as
/// stored, but no sample pad of this mode has differing sizes (#161).
fn report_unproven_sizes(pad: &apcb::Pad, report: &mut Report) {
    report.warn_detail(
        "pcb.pad_layer_sizes_unproven",
        format!(
            "pad {}: its top, middle and bottom sizes are carried as stored; no sample pad of its stack mode (top-middle-bottom) has differing sizes",
            pad.name
        ),
        serde_json::json!({ "pad": pad.name }),
    );
}

/// A full-stack pad's sizes (#161, `docs/FORMAT_NOTES.md`, "Pad stack
/// mode"): the top and bottom sizes from the main block, Mid 1 the main
/// block's mid size, Mid 2 to Mid 30 the per-layer block's slots 0 to 28.
/// Each inner layer goes by its own mid number, so the stack's order does
/// not matter, and only the slots of the board's own mid layers are read.
/// A zero slot, a mid layer past Mid 30 and a plane take the mid size,
/// reported. `None` when every layer takes the top size, or when the top
/// size cannot be stored (reported).
fn full_stack_sizes(
    pad: &apcb::Pad,
    layers: &apcb::PadLayers,
    stack: &[(&str, apcb::Layer)],
    removed_rings: &[String],
    report: &mut Report,
) -> Option<LayerSizes<Point>> {
    let point = |s: Pt| Point::new(mm(s.x), mm(s.y));
    let top = point(pad.size_top);
    let mid = point(pad.size_mid);
    // A layer whose ring is removed has no land (a plane of another net,
    // #181): its size is not reported.
    let lands = |token: &str| !removed_rings.iter().any(|t| t == token);
    let mut took_mid = TookMid::default();
    let last = stack.len() - 1;
    let sizes: Vec<(&str, String, Point)> = (stack.iter().enumerate())
        .map(|(i, &(token, layer))| {
            let (label, size) = match i {
                0 => ("top".to_string(), top),
                i if i == last => ("bottom".to_string(), point(pad.size_bottom)),
                _ => {
                    let landed = lands(token);
                    inner_size(layer, layers, mid, &point, landed, &mut took_mid)
                }
            };
            (token, label, size)
        })
        .collect();
    took_mid.report(pad, report);
    if sizes.iter().all(|(_, _, size)| *size == top) {
        return None;
    }
    if !storable(top) {
        report_unstorable(
            pad,
            "top",
            top,
            "every layer takes the pad's own size",
            report,
        );
        return None;
    }
    let layers = sizes
        .into_iter()
        .map(|(token, label, size)| LayerSize {
            layer: token.to_string(),
            size: carried(pad, &label, size, top, report),
        })
        .collect();
    Some(LayerSizes::Full { layers })
}

/// The size of a full-stack pad on inner copper layer `layer`, with the
/// layer's name for a report: by its mid number, or the mid size (counted
/// in `took_mid`) where no slot holds one. A plane the pad has no land on
/// (`lands` false, #181) is not counted.
fn inner_size(
    layer: apcb::Layer,
    layers: &apcb::PadLayers,
    mid: Point,
    point: &impl Fn(Pt) -> Point,
    lands: bool,
    took_mid: &mut TookMid,
) -> (String, Point) {
    if let Some(n) = layer.mid() {
        let label = format!("Mid {n}");
        if n == 1 {
            return (label, mid);
        }
        // TODO(#161): slot k = Mid k + 2 is the reference's order; no
        // sample pad with differing inner sizes proves it yet.
        let slot = layers.mid_sizes.get(usize::from(n) - 2).copied();
        return match slot {
            Some(s) if s.x != 0.0 || s.y != 0.0 => (label, point(s)),
            _ => {
                took_mid.zero_slot.push(label.clone());
                (label, mid)
            }
        };
    }
    if let Some(m) = layer.mid_past_byte() {
        let label = format!("Mid {m}");
        took_mid.past_slots.push(label.clone());
        return (label, mid);
    }
    let label = layer
        .plane_number()
        .map_or_else(|| "inner".to_string(), |n| format!("Plane {n}"));
    if lands {
        took_mid.planes.push(label.clone());
    }
    (label, mid)
}

/// Inner layers of a full-stack pad that took the mid size for want of a
/// slot, by why.
#[derive(Default)]
struct TookMid {
    /// Mid layers whose slot is 0 x 0: the meaning of a zero slot is not
    /// settled.
    zero_slot: Vec<String>,
    /// Mid 31 and up: the slots end at Mid 30.
    past_slots: Vec<String>,
    /// Planes: the slots are for mid layers only.
    planes: Vec<String>,
}

impl TookMid {
    fn report(self, pad: &apcb::Pad, report: &mut Report) {
        let cases = [
            ("zero_slot", self.zero_slot, "its slot is zero"),
            ("past_slots", self.past_slots, "the slots end at Mid 30"),
            ("plane", self.planes, "the slots are for mid layers only"),
        ];
        for (why, layers, because) in cases {
            if layers.is_empty() {
                continue;
            }
            report.warn_detail(
                DROPPED,
                format!(
                    "pad {}: its full-stack size on {} is not known ({because}); that layer takes the mid size",
                    pad.name,
                    layers.join(", ")
                ),
                serde_json::json!({ "pad": pad.name, "layers": layers, "why": why }),
            );
        }
    }
}

/// Report, on any board, a pad whose per-layer block does not read whole
/// (#39), with the kinds of data that block holds which the pad then
/// cannot carry: its per-layer shapes and corner radii (a rounded-rectangle
/// corner, a bottom shape) on every pad; on a drilled pad also the hole
/// shape, slot length and hole rotation, and the copper offsets from the
/// hole. The inner sizes and shapes it holds, on a board with inner
/// copper, are `pcb.pad_layer_size_dropped`'s (`report_inner_unknown`),
/// not said twice. Layout: `docs/FORMAT_NOTES.md`, "The pad
/// size-and-shape block". Every board pad passes here, the ones built as
/// pads (`convert_pad`) and the ones carried as drawings
/// (`pcb::opening_pads`), so a face whose shape code is an arc is reported
/// here first (`pad_arc`, #54).
pub(crate) fn report_block_unread(pad: &apcb::Pad, report: &mut Report) {
    crate::pad_arc::report_arc(pad, "pcb.pad_shape_arc", report);
    if !pad.size_and_shape_unread {
        return;
    }
    let drilled = pad.hole > 0.0;
    let mut holds = Vec::new();
    if drilled {
        holds.push("hole shape, slot length and hole rotation");
        holds.push("copper offsets from the hole");
    }
    holds.push("per-layer shapes and corner radii");
    report.warn_detail(
        "pcb.pad_layer_block_unread",
        format!(
            "pad {}: its per-layer size and shape block does not read whole, so what it holds is not carried ({}); the pad takes its main block's values",
            pad.name,
            holds.join("; ")
        ),
        serde_json::json!({ "pad": pad.name, "holds": holds }),
    );
}

/// Whether the file can store `size` as a per-layer size.
fn storable(size: Point) -> bool {
    size_storable(size.x) && size_storable(size.y)
}

/// Report a drilled pad whose bottom copper, or inner copper on a board
/// that has it, has another shape or corner than the top: a Signex pad has
/// one shape on every layer, the top one.
fn report_shapes(pad: &apcb::Pad, inner: bool, report: &mut Report) {
    let top_code = pad.shape_codes[0];
    let alt = pad.layers.as_ref().and_then(|l| {
        let shapes = l.shapes.as_ref()?;
        Some((shapes, &l.corner_radii))
    });
    let alt_differs = |i: usize| {
        alt.is_some_and(|(shapes, radii)| {
            shapes.get(i) != shapes.first() || radii.get(i) != radii.first()
        })
    };
    // Each face's own corner (#54), also where no per-layer shape says so.
    let mut layers = Vec::new();
    if pad.shape_codes[2] != top_code || alt_differs(31) || pad.corners_differ() {
        layers.push("bottom");
    }
    let mid_shapes_differ = pad
        .layers
        .as_ref()
        .is_some_and(|l| l.mid_shapes.iter().any(|s| *s != top_code));
    let mid_differs = pad.shape_codes[1] != top_code || mid_shapes_differ;
    if inner && (mid_differs || (1..31).any(alt_differs)) {
        layers.push("inner");
    }
    if layers.is_empty() {
        return;
    }
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its {} copper has another shape or corner than the top; every layer takes the top shape",
            pad.name,
            layers.join(" and ")
        ),
        serde_json::json!({ "pad": pad.name, "layers": layers, "why": "shape_differs" }),
    );
}

/// Report inner sizes the middle size may not hold: a per-layer block that
/// does not read, or, on a pad whose stack mode is not one of the three
/// known ones, per-layer mid sizes other than the mid size. A simple or
/// top-middle-bottom pad does not use the slots (#161), and a full-stack
/// pad does not come here when its block reads.
fn report_inner_unknown(
    pad: &apcb::Pad,
    mid: Point,
    point: &impl Fn(Pt) -> Point,
    report: &mut Report,
) {
    if pad.size_and_shape_unread {
        report.warn_detail(
            DROPPED,
            format!(
                "pad {}: its per-layer size block does not read whole; every inner layer takes its mid size",
                pad.name
            ),
            serde_json::json!({ "pad": pad.name, "layer": "inner", "why": "unread" }),
        );
        return;
    }
    let PadStackMode::Other(code) = pad.stack_mode else {
        return;
    };
    // All 29 stored slots are counted, slots for mid layers the board does
    // not have included.
    let differing = (pad.layers.iter())
        .flat_map(|layers| &layers.mid_sizes)
        .filter(|s| point(**s) != mid)
        .count();
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its stack mode {code} is not known, so every inner layer takes its mid size ({differing} of its per-layer inner sizes differ from it; the count may include mid layers the board does not have)",
            pad.name
        ),
        serde_json::json!({
            "pad": pad.name,
            "layer": "inner",
            "why": "stack_mode_unknown",
            "stack_mode": code,
            "differing": differing,
        }),
    );
}

/// `size` when the file can store it, else `top`, reported.
fn carried(pad: &apcb::Pad, layer: &str, size: Point, top: Point, report: &mut Report) -> Point {
    if storable(size) {
        return size;
    }
    report_unstorable(pad, layer, size, "that layer takes the top size", report);
    top
}

fn report_unstorable(pad: &apcb::Pad, layer: &str, size: Point, then: &str, report: &mut Report) {
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its {layer} size {} x {} mm cannot be stored as a per-layer size; {then}",
            pad.name, size.x, size.y
        ),
        serde_json::json!({
            "pad": pad.name,
            "layer": layer,
            "why": "not_storable",
            "size_mm": [size.x, size.y],
        }),
    );
}

#[cfg(test)]
mod tests {
    use altium_format::pcb::{self as apcb, Layer, PadStackMode, PcbDoc};
    use altium_format::sch::Pt;
    use signex_types::pcb::{LayerSizes, Point};
    use signex_types::pcb_layer::CopperLayer;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;
    use crate::report::Report;
    use crate::units::mm;

    /// [`one_pad_board`] with its pad drilled through a copper stack of
    /// `inner` mid layers, 20 x 40 mil on every layer, in the
    /// top-middle-bottom stack mode (a simple pad uses its top size only).
    fn drilled_pad_board(inner: u8) -> PcbDoc {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        let mut stack = vec![Layer::TOP];
        stack.extend((2..2 + u32::from(inner)).map(Layer));
        stack.push(Layer::BOTTOM);
        doc.board.copper_stack = stack.into_iter().map(|l| (l, String::new())).collect();
        let pad = &mut doc.primitives.pads[0];
        pad.hole = 10.0;
        pad.plated = true;
        pad.stack_mode = PadStackMode::TopMiddleBottom;
        pad.size_mid = pad.size_top;
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: vec![pad.size_top; 29],
            ..Default::default()
        });
        doc
    }

    /// The `pcb.pad_layer_size_dropped` items of `report`, as their `why`.
    fn layer_size_drops(report: &Report) -> Vec<String> {
        report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_layer_size_dropped")
            .map(|i| i.detail["why"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn mm_pt(x: f64, y: f64) -> Point {
        Point::new(mm(x), mm(y))
    }

    /// #37: a drilled pad with another bottom size keeps it, and its mask
    /// is judged on that size on the bottom face.
    #[test]
    fn a_drilled_pad_with_another_bottom_size_keeps_it() {
        let mut doc = drilled_pad_board(0);
        doc.primitives.pads[0].size_bottom = Pt::new(40.0, 60.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.size, mm_pt(20.0, 40.0));
        assert_eq!(
            pad.layer_sizes,
            Some(LayerSizes::TopMiddleBottom {
                top: mm_pt(20.0, 40.0),
                middle: mm_pt(20.0, 40.0),
                bottom: mm_pt(40.0, 60.0),
            })
        );
        assert_eq!(pad.size_on(CopperLayer::Bottom), mm_pt(40.0, 60.0));
        assert!(layer_size_drops(&report).is_empty());
    }

    /// A pad with one size on every layer gets no per-layer sizes and no
    /// report, on a board with inner copper too; a 2-layer board does not
    /// read the mid sizes, which make no copper there.
    #[test]
    fn a_pad_with_one_size_gets_no_layer_sizes_and_no_report() {
        for inner in [0, 2] {
            let mut doc = drilled_pad_board(inner);
            if inner == 0 {
                doc.primitives.pads[0].size_mid = Pt::new(70.0, 70.0);
            }
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            assert_eq!(board.footprints[0].pads[0].layer_sizes, None, "{inner}");
            assert!(layer_size_drops(&report).is_empty(), "{inner}");
        }
    }

    /// On a board with inner copper the main block's mid size is the
    /// middle size; a quarter turn against the part is the pad's own turn
    /// (#3), its sizes kept in its frame.
    #[test]
    fn a_drilled_pad_keeps_its_mid_size_turned_with_the_pad() {
        let mut doc = drilled_pad_board(2);
        let pad = &mut doc.primitives.pads[0];
        pad.size_mid = Pt::new(30.0, 50.0);
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: vec![Pt::new(30.0, 50.0); 29],
            ..Default::default()
        });
        pad.rotation = 90.0;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let out = &board.footprints[0].pads[0];
        assert_eq!(out.size, mm_pt(20.0, 40.0));
        // 90 degrees counter-clockwise, Y up: 270 on the Y-down board.
        assert_eq!(out.rotation, 270.0);
        assert_eq!(
            out.layer_sizes,
            Some(LayerSizes::TopMiddleBottom {
                top: mm_pt(20.0, 40.0),
                middle: mm_pt(30.0, 50.0),
                bottom: mm_pt(20.0, 40.0),
            })
        );
        assert!(layer_size_drops(&report).is_empty());
    }

    /// A pad through `stack` (top to bottom) in stack mode `mode`, mid size
    /// 30 x 30 mil, the per-layer slots 30 x 30 but for `slots` (index,
    /// size in mil, square).
    fn stacked_pad_board(stack: &[Layer], mode: PadStackMode, slots: &[(usize, f64)]) -> PcbDoc {
        let mut doc = drilled_pad_board(0);
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        let pad = &mut doc.primitives.pads[0];
        pad.stack_mode = mode;
        pad.size_mid = Pt::new(30.0, 30.0);
        let mut mids = vec![Pt::new(30.0, 30.0); 29];
        for &(i, size) in slots {
            mids[i] = Pt::new(size, size);
        }
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: mids,
            ..Default::default()
        });
        doc
    }

    /// The board's copper stack: Top, Mid 1 to Mid `n` in order, Bottom.
    fn mids(n: u32) -> Vec<Layer> {
        let mut stack = vec![Layer::TOP];
        stack.extend((2..2 + n).map(Layer));
        stack.push(Layer::BOTTOM);
        stack
    }

    /// The converted pad's per-layer sizes as (layer, size in mil, x),
    /// for a full list.
    fn full_sizes(doc: &PcbDoc, report: &mut Report) -> Vec<(String, f64)> {
        let board = convert(doc, report).expect("converts");
        match &board.footprints[0].pads[0].layer_sizes {
            Some(LayerSizes::Full { layers }) => (layers.iter())
                .map(|l| {
                    (
                        l.layer.clone(),
                        (l.size.x / mm(1.0) * 1000.0).round() / 1000.0,
                    )
                })
                .collect(),
            other => panic!("not a full list: {other:?}"),
        }
    }

    fn named(sizes: &[(&str, f64)]) -> Vec<(String, f64)> {
        sizes.iter().map(|(l, s)| (l.to_string(), *s)).collect()
    }

    /// #161: a full-stack pad takes a size per layer: Mid 1 the main mid
    /// size, Mid 2 and on the slots from 0, top and bottom their own.
    #[test]
    fn a_full_stack_pad_takes_a_size_per_layer() {
        let doc = stacked_pad_board(&mids(4), PadStackMode::Full, &[(0, 50.0), (1, 60.0)]);
        let mut report = Report::default();
        assert_eq!(
            full_sizes(&doc, &mut report),
            named(&[
                ("TopCopper", 20.0),
                ("Inner1Copper", 30.0),
                ("Inner2Copper", 50.0),
                ("Inner3Copper", 60.0),
                ("Inner4Copper", 30.0),
                ("BottomCopper", 20.0),
            ])
        );
        assert!(layer_size_drops(&report).is_empty());
    }

    /// #161: a mid layer's size goes by its number, not its place in the
    /// stack: in Top, Mid 2, Mid 3, Mid 4, Mid 1, Bottom the main mid size
    /// is on the deepest inner layer.
    #[test]
    fn a_full_stack_size_follows_the_mid_number_not_the_stack_place() {
        let stack = [
            Layer::TOP,
            Layer(3),
            Layer(4),
            Layer(5),
            Layer(2),
            Layer::BOTTOM,
        ];
        let slots = [(0, 50.0), (1, 60.0), (2, 70.0)];
        let doc = stacked_pad_board(&stack, PadStackMode::Full, &slots);
        let mut report = Report::default();
        assert_eq!(
            full_sizes(&doc, &mut report),
            named(&[
                ("TopCopper", 20.0),
                ("Inner1Copper", 50.0),
                ("Inner2Copper", 60.0),
                ("Inner3Copper", 70.0),
                ("Inner4Copper", 30.0),
                ("BottomCopper", 20.0),
            ])
        );
        assert!(layer_size_drops(&report).is_empty());
    }

    /// #161: a slot for a mid layer the board does not have is not read,
    /// whatever it holds; a pad whose own layers all take the top size
    /// gets no per-layer sizes and no report.
    #[test]
    fn a_slot_for_a_mid_layer_the_board_lacks_is_not_read() {
        let mut doc = stacked_pad_board(&mids(2), PadStackMode::Full, &[(1, 99.0)]);
        let pad = &mut doc.primitives.pads[0];
        pad.size_mid = pad.size_top;
        let top = pad.size_top;
        pad.layers.as_mut().unwrap().mid_sizes[0] = top;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert!(layer_size_drops(&report).is_empty());
    }

    /// [`stacked_pad_board`] through Plane 1 (on net GND) with its pad on
    /// net `net` (0 GND, 1 SIG).
    fn plane_pad_board(net: u16) -> PcbDoc {
        let mid_31 = Layer(0x0100_0000 + 32);
        let stack = [
            Layer::TOP,
            Layer(2),
            Layer(3),
            Layer(39),
            mid_31,
            Layer::BOTTOM,
        ];
        let mut doc = stacked_pad_board(&stack, PadStackMode::Full, &[(0, 0.0)]);
        doc.board.params = altium_format::Params::parse(b"|PLANE1NETNAME=GND|");
        doc.nets = vec!["GND".into(), "SIG".into()];
        doc.primitives.pads[0].common.net = Some(net);
        doc
    }

    /// #161: a zero slot on a present mid layer, a plane and a mid layer
    /// past Mid 30 have no known size: each takes the mid size, reported
    /// by why with its layers. The pad is on the plane's net, so it has a
    /// land there (#181).
    #[test]
    fn a_layer_with_no_known_size_takes_the_mid_size_and_says_so() {
        let doc = plane_pad_board(0);
        let mut report = Report::default();
        let sizes = full_sizes(&doc, &mut report);
        assert!(sizes[1..5].iter().all(|(_, s)| *s == 30.0), "{sizes:?}");
        let items: Vec<(String, serde_json::Value)> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_layer_size_dropped")
            .map(|i| {
                (
                    i.detail["why"].as_str().unwrap().to_string(),
                    i.detail["layers"].clone(),
                )
            })
            .collect();
        assert_eq!(
            items,
            [
                ("zero_slot".to_string(), serde_json::json!(["Mid 2"])),
                ("past_slots".to_string(), serde_json::json!(["Mid 31"])),
                ("plane".to_string(), serde_json::json!(["Plane 1"])),
            ]
        );
    }

    /// #181: a pad of another net has no land on the plane, so the plane's
    /// size is not said; the other layers are, as before.
    #[test]
    fn a_plane_with_no_land_is_not_said() {
        let mut report = Report::default();
        let board = convert(&plane_pad_board(1), &mut report).expect("converts");
        // Plane 1 is the third inner layer of the stack.
        assert_eq!(board.footprints[0].pads[0].removed_rings, ["Inner3Copper"]);
        assert_eq!(layer_size_drops(&report), ["zero_slot", "past_slots"]);
    }

    /// #161: a top-middle-bottom pad does not use the slots: the main
    /// block's mid size is on every inner layer, its differing sizes said
    /// as unproven; an unknown stack mode does the same, reported with the
    /// count of slots that differ.
    #[test]
    fn only_a_full_stack_pad_reads_the_slots() {
        let slots = [(0, 50.0), (1, 60.0)];
        for mode in [PadStackMode::TopMiddleBottom, PadStackMode::Other(5)] {
            let doc = stacked_pad_board(&mids(4), mode, &slots);
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            assert_eq!(
                board.footprints[0].pads[0].layer_sizes,
                Some(LayerSizes::TopMiddleBottom {
                    top: mm_pt(20.0, 40.0),
                    middle: mm_pt(30.0, 30.0),
                    bottom: mm_pt(20.0, 40.0),
                }),
                "{mode:?}"
            );
            let drops = layer_size_drops(&report);
            if mode == PadStackMode::Other(5) {
                assert_eq!(drops, ["stack_mode_unknown"]);
                let item = (report.items().iter())
                    .find(|i| i.code == "pcb.pad_layer_size_dropped")
                    .expect("reported");
                assert_eq!(item.detail["stack_mode"], 5);
                assert_eq!(item.detail["differing"], 2);
            } else {
                assert!(drops.is_empty(), "{mode:?}");
                let unproven = (report.items().iter())
                    .filter(|i| i.code == "pcb.pad_layer_sizes_unproven")
                    .count();
                assert_eq!(unproven, 1);
            }
        }
    }

    /// #161 review: a simple pad has its top size on every layer; a stored
    /// mid size (on inner copper) or bottom size that differs is not used,
    /// and said once.
    #[test]
    fn a_simple_pad_takes_its_top_size_everywhere() {
        let mut doc = stacked_pad_board(&mids(2), PadStackMode::Simple, &[(0, 50.0)]);
        doc.primitives.pads[0].size_bottom = Pt::new(40.0, 60.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert_eq!(layer_size_drops(&report), ["simple_sizes_differ"]);
        let item = (report.items().iter())
            .find(|i| i.code == "pcb.pad_layer_size_dropped")
            .expect("reported");
        assert_eq!(
            item.detail["layers"],
            serde_json::json!(["inner", "bottom"])
        );
    }

    /// #161 review: a top-middle-bottom pad whose mid size is 0 x 0 has no
    /// inner copper: its inner layers take no size, every inner ring is
    /// removed, and the board says so once; nothing is said unstorable.
    #[test]
    fn a_zero_mid_size_means_no_inner_copper() {
        let mut doc = stacked_pad_board(&mids(2), PadStackMode::TopMiddleBottom, &[]);
        doc.primitives.pads[0].size_mid = Pt::new(0.0, 0.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.layer_sizes, None);
        assert_eq!(pad.removed_rings, ["Inner1Copper", "Inner2Copper"]);
        assert!(layer_size_drops(&report).is_empty());
        let lines: Vec<_> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_no_inner_copper")
            .collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].detail["pads"], 1);
    }

    /// #161 re-review: an unplated pad with a 0 x 0 mid size has no inner
    /// copper, but Signex removes rings on plated pads only: its inner
    /// layers take the top size, no ring is removed, and it is reported.
    #[test]
    fn an_unplated_zero_mid_pad_keeps_its_rings_and_says_so() {
        let mut doc = stacked_pad_board(&mids(2), PadStackMode::TopMiddleBottom, &[]);
        let pad = &mut doc.primitives.pads[0];
        pad.size_mid = Pt::new(0.0, 0.0);
        pad.plated = false;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let out = &board.footprints[0].pads[0];
        assert_eq!(out.layer_sizes, None);
        assert!(out.removed_rings.is_empty());
        assert_eq!(layer_size_drops(&report), ["no_inner_unplated"]);
        let no_inner = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_no_inner_copper")
            .count();
        assert_eq!(no_inner, 0);
    }

    /// #161 review: a full-stack pad on inner copper with no per-layer
    /// sizes takes its mid size on every inner layer, reported.
    #[test]
    fn a_full_stack_pad_with_no_slots_says_so() {
        let mut doc = stacked_pad_board(&mids(2), PadStackMode::Full, &[]);
        doc.primitives.pads[0].layers = None;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(
            board.footprints[0].pads[0].layer_sizes,
            Some(LayerSizes::TopMiddleBottom {
                top: mm_pt(20.0, 40.0),
                middle: mm_pt(30.0, 30.0),
                bottom: mm_pt(20.0, 40.0),
            })
        );
        assert_eq!(layer_size_drops(&report), ["no_slots"]);
    }

    /// A bottom size the file cannot store takes the top size, reported.
    #[test]
    fn a_bottom_size_that_cannot_be_stored_takes_the_top_size() {
        let mut doc = drilled_pad_board(0);
        doc.primitives.pads[0].size_bottom = Pt::new(0.0, 40.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert_eq!(layer_size_drops(&report), ["not_storable"]);
    }

    /// A top size the file cannot store as a per-layer size leaves the pad
    /// one size, reported, and the board still saves.
    #[test]
    fn a_top_size_that_cannot_be_stored_leaves_one_size_and_the_board_saves() {
        let mut doc = drilled_pad_board(0);
        let pad = &mut doc.primitives.pads[0];
        pad.size_top = Pt::new(0.0, 40.0);
        pad.size_bottom = Pt::new(40.0, 60.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert_eq!(layer_size_drops(&report), ["not_storable"]);
        let item = report
            .items()
            .iter()
            .find(|i| i.code == "pcb.pad_layer_size_dropped")
            .expect("reported");
        assert_eq!(item.detail["layer"], "top");
        let written = signex_types::format::SnxPcb::new(board).write_string();
        assert!(written.is_ok(), "{:?}", written.err());
    }

    /// A per-layer block that does not read leaves the inner sizes unknown
    /// on a board with inner copper: reported, the mid size kept.
    #[test]
    fn an_unread_per_layer_block_is_reported_on_inner_copper() {
        let mut doc = drilled_pad_board(2);
        doc.primitives.pads[0].layers = None;
        doc.primitives.pads[0].size_and_shape_unread = true;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert_eq!(layer_size_drops(&report), ["unread"]);
    }

    /// #39: an unread per-layer block is reported on a 2-layer board too,
    /// with what it holds; the inner sizes are left to
    /// `pcb.pad_layer_size_dropped` on a board with inner copper, and a
    /// surface pad names its layer shapes alone.
    #[test]
    fn an_unread_per_layer_block_is_reported_on_any_board() {
        let holds = |inner: u8, drilled: bool| {
            let mut doc = drilled_pad_board(inner);
            let pad = &mut doc.primitives.pads[0];
            pad.layers = None;
            pad.size_and_shape_unread = true;
            if !drilled {
                pad.hole = 0.0;
                pad.common.layer = Layer::TOP;
            }
            let mut report = Report::default();
            convert(&doc, &mut report).expect("converts");
            let items: Vec<Vec<String>> = (report.items().iter())
                .filter(|i| i.code == "pcb.pad_layer_block_unread")
                .map(|i| {
                    (i.detail["holds"].as_array().into_iter().flatten())
                        .map(|v| v.as_str().unwrap_or_default().to_string())
                        .collect()
                })
                .collect();
            items
        };
        let hole = "hole shape, slot length and hole rotation".to_string();
        let offsets = "copper offsets from the hole".to_string();
        let shapes = "per-layer shapes and corner radii".to_string();
        let drilled = [vec![hole, offsets, shapes.clone()]];
        assert_eq!(holds(0, true), drilled);
        assert_eq!(holds(2, true), drilled);
        assert_eq!(holds(0, false), [vec![shapes]]);
    }

    /// A bottom or inner shape other than the top one is reported pad by
    /// pad; inner shapes only on a board with inner copper.
    #[test]
    fn a_drilled_pad_with_another_layer_shape_is_reported() {
        let shape_drops = |doc: &PcbDoc| {
            let mut report = Report::default();
            convert(doc, &mut report).expect("converts");
            report
                .items()
                .iter()
                .filter(|i| i.detail["why"] == "shape_differs")
                .map(|i| i.detail["layers"].clone())
                .collect::<Vec<_>>()
        };
        let mut doc = drilled_pad_board(0);
        doc.primitives.pads[0].shape_codes = [1, 1, 2];
        assert_eq!(shape_drops(&doc), [serde_json::json!(["bottom"])]);

        let mut doc = drilled_pad_board(0);
        doc.primitives.pads[0].shape_codes = [1, 2, 1];
        assert!(shape_drops(&doc).is_empty(), "no inner copper");

        let mut doc = drilled_pad_board(2);
        doc.primitives.pads[0].shape_codes = [1, 2, 1];
        assert_eq!(shape_drops(&doc), [serde_json::json!(["inner"])]);

        // A bottom corner other than the top one, from the per-layer shapes.
        let mut doc = drilled_pad_board(0);
        let layers = doc.primitives.pads[0].layers.as_mut().expect("block");
        layers.shapes = Some(vec![9; 32]);
        layers.corner_radii = vec![50; 32];
        layers.corner_radii[31] = 20;
        assert_eq!(shape_drops(&doc), [serde_json::json!(["bottom"])]);

        // #54: each face's own corner, with no per-layer shape saying so
        // (a code 4 face); equal corners say nothing.
        let corners = |top: u8, bottom: u8| {
            let mut doc = drilled_pad_board(0);
            let p = &mut doc.primitives.pads[0];
            let rounded = apcb::PadShape::RoundedRect;
            (p.shape_top, p.shape_bottom) = (rounded, rounded);
            (p.corner_radius_pct, p.corner_radius_pct_bottom) = (top, bottom);
            shape_drops(&doc)
        };
        assert_eq!(corners(50, 20), [serde_json::json!(["bottom"])]);
        assert!(corners(50, 50).is_empty());
    }
}
