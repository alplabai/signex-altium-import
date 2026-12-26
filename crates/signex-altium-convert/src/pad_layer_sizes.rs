//! A drilled board pad's copper sizes by layer (#37): the top, mid and
//! bottom sizes of its main block and the mid sizes of its per-layer block
//! (`docs/FORMAT_NOTES.md`), carried as the Signex pad's `layer_sizes`.
//! The mapping is in `docs/CONVERSION.md`, "PCB".

use altium_format::pcb as apcb;
use altium_format::sch::Pt;
use signex_types::pcb::{LayerSizes, Point};
use signex_types::pcb_stack::size_storable;

use crate::report::Report;
use crate::units::mm;

const DROPPED: &str = "pcb.pad_layer_size_dropped";

/// The copper sizes by layer of drilled pad `pad`, in the Signex pad's
/// frame (`swap` turns them a quarter, as it turns the pad's size), or
/// `None` when every copper layer of the board takes the top size. `inner`
/// says whether the board has inner copper: without it the mid sizes make
/// no copper and are not read. A size that cannot be carried is reported
/// and its layer takes the top size.
pub(crate) fn pad_layer_sizes(
    pad: &apcb::Pad,
    swap: bool,
    inner: bool,
    report: &mut Report,
) -> Option<LayerSizes<Point>> {
    let point = |s: Pt| {
        if swap {
            Point::new(mm(s.y), mm(s.x))
        } else {
            Point::new(mm(s.x), mm(s.y))
        }
    };
    let top = point(pad.size_top);
    let middle = if inner {
        let mid = point(pad.size_mid);
        report_inner_unknown(pad, mid, &point, report);
        carried(pad, "middle", mid, top, report)
    } else {
        top
    };
    let bottom = carried(pad, "bottom", point(pad.size_bottom), top, report);
    (middle != top || bottom != top).then_some(LayerSizes::TopMiddleBottom {
        top,
        middle,
        bottom,
    })
}

/// Report inner sizes the middle size does not hold: per-layer mid sizes
/// other than the mid size (which inner layer each one is for is not
/// proven, so none is placed), or a per-layer block that does not read.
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
    let Some(layers) = &pad.layers else {
        return;
    };
    let differing = layers
        .mid_sizes
        .iter()
        .filter(|s| point(**s) != mid)
        .count();
    if differing > 0 {
        report.warn_detail(
            DROPPED,
            format!(
                "pad {}: {differing} of its per-layer inner sizes differ from its mid size; which inner layer each is for is not proven, so every inner layer takes the mid size",
                pad.name
            ),
            serde_json::json!({
                "pad": pad.name,
                "layer": "inner",
                "why": "inner_sizes_differ",
                "differing": differing,
            }),
        );
    }
}

/// `size` when it is the top size or the file can store it, else `top`,
/// reported. The top size is the pad's own and is not judged here.
fn carried(pad: &apcb::Pad, layer: &str, size: Point, top: Point, report: &mut Report) -> Point {
    if size == top || (size_storable(size.x) && size_storable(size.y)) {
        return size;
    }
    report.warn_detail(
        DROPPED,
        format!(
            "pad {}: its {layer} size {} x {} mm cannot be stored; that layer takes the top size",
            pad.name, size.x, size.y
        ),
        serde_json::json!({
            "pad": pad.name,
            "layer": layer,
            "why": "not_storable",
            "size_mm": [size.x, size.y],
        }),
    );
    top
}
