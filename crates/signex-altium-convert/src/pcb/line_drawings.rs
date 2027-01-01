//! A track or an arc drawn on a layer that is not copper: a drawing of its
//! footprint when it has one, else a board drawing. A track on silkscreen
//! and the solder mask or paste opening a copper track's mask record gives
//! (#34) are drawn the same way, at their own widths.

use altium_format::pcb as apcb;
use altium_format::sch::Pt;
use signex_types::pcb::{BoardGraphic, FpGraphic, PcbBoard};
use uuid::Uuid;

use super::geometry::{arc_points, is_full};
use super::{Frame, fp_graphic_defaults, fp_local};

/// Where a drawing goes and how it is drawn: the footprint slot that owns
/// it (`None`: the board), its Signex layer and its width in mm.
pub(super) struct Drawing {
    pub(super) slot: Option<usize>,
    pub(super) layer: String,
    pub(super) width: f64,
}

/// A line from `a` to `b` (source frame), with round ends.
pub(super) fn line_drawing(board: &mut PcbBoard, frame: &Frame, (a, b): (Pt, Pt), d: Drawing) {
    if let Some(slot) = d.slot {
        let fp = &mut board.footprints[slot];
        let (a, b) = (fp_local(fp, frame.world(a)), fp_local(fp, frame.world(b)));
        fp.graphics.push(FpGraphic {
            graphic_type: "line".into(),
            layer: d.layer,
            width: d.width,
            start: Some(a),
            end: Some(b),
            ..fp_graphic_defaults()
        });
        return;
    }
    board.graphics.push(BoardGraphic {
        uuid: Uuid::new_v4(),
        text: String::new(),
        font_size: 0.0,
        graphic_type: "line".into(),
        layer: d.layer,
        width: d.width,
        start: Some(frame.world(a)),
        end: Some(frame.world(b)),
        center: None,
        radius: 0.0,
        points: Vec::new(),
        locked: false,
        end_cap: Default::default(),
        filled: false,
    });
}

/// Arc `a`'s curve (a circle when it is full), at the drawing's width.
pub(super) fn arc_drawing(board: &mut PcbBoard, frame: &Frame, a: &apcb::Arc, d: Drawing) {
    let full = is_full(a.start, a.end);
    let (s, m, e) = arc_points(a.center, a.radius, a.start, a.end);
    let kind = if full { "circle" } else { "arc" };
    if let Some(slot) = d.slot {
        let fp = &mut board.footprints[slot];
        let l = |p: Pt| fp_local(fp, frame.world(p));
        let g = FpGraphic {
            graphic_type: kind.into(),
            layer: d.layer,
            width: d.width,
            start: Some(l(s)),
            end: (!full).then(|| l(e)),
            center: Some(l(a.center)),
            mid: (!full).then(|| l(m)),
            radius: crate::units::mm(a.radius),
            ..fp_graphic_defaults()
        };
        fp.graphics.push(g);
        return;
    }
    // A board arc has no mid point: it runs from start to end with the
    // angle rising in the board's Y-down frame. The source sweeps
    // counter-clockwise with Y up, which the Y flip turns around, so start
    // and end swap.
    let (first, last) = if full { (s, e) } else { (e, s) };
    board.graphics.push(BoardGraphic {
        uuid: Uuid::new_v4(),
        text: String::new(),
        font_size: 0.0,
        graphic_type: kind.into(),
        layer: d.layer,
        width: d.width,
        start: Some(frame.world(first)),
        end: (!full).then(|| frame.world(last)),
        center: Some(frame.world(a.center)),
        radius: crate::units::mm(a.radius),
        points: Vec::new(),
        locked: false,
        end_cap: Default::default(),
        filled: false,
    });
}
