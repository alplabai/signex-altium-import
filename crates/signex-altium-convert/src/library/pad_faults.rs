//! The pad checks of [`super`]: library pad settings a Signex footprint pad
//! cannot hold, each a reason to refuse the footprint.

use super::*;

/// Pad settings the library pad cannot hold, each a reason not to write the
/// footprint: a square hole (written round), copper offset from the hole,
/// a per-layer block that does not read, and, on a through-hole pad,
/// bottom or inner-layer copper of another size, shape or corner than the
/// top.
pub(super) fn land_faults(p: &apcb::Pad, kind: PadKind, refusals: &mut Vec<String>) {
    let mut fault = |why: &str| refusals.push(format!("pad {}: {why}", p.name));
    let drilled = matches!(kind, PadKind::Tht | PadKind::NptHole);
    if drilled && p.hole_shape == apcb::HoleShape::Square {
        fault("a square hole, which a library pad holds only as round");
    }
    if let Some(code) = p.hole_shape_unknown {
        fault(&format!(
            "hole shape code {code}, which no file read so far shows"
        ));
    }
    if p.size_and_shape_unread {
        fault("its per-layer size and shape block does not read whole");
    }
    let same = |a: Pt, b: Pt| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
    let tht = kind == PadKind::Tht;
    if tht && (!same(p.size_bottom, p.size_top) || p.shape_codes[2] != p.shape_codes[0]) {
        fault("bottom copper of another size or shape than the top");
    }
    // Each face's own corner (#54), also where no per-layer shape says so.
    if tht && p.corners_differ() {
        fault("a bottom corner other than the top one");
    }
    let Some(l) = &p.layers else {
        if tht && (!same(p.size_mid, p.size_top) || p.shape_codes[1] != p.shape_codes[0]) {
            fault("inner-layer copper of another size or shape than the top");
        }
        return;
    };
    if offset_from_hole(p, kind) {
        fault("copper offset from its hole, which a library pad does not hold");
    }
    if tht
        && (l.mid_sizes.iter().any(|s| !same(*s, p.size_top))
            || l.mid_shapes.iter().any(|s| *s != p.shape_codes[0]))
    {
        fault("inner-layer copper of another size or shape than the top");
    }
    if let Some(shapes) = &l.shapes {
        let differs = |i: usize| shapes[i] != shapes[0] || l.corner_radii[i] != l.corner_radii[0];
        if tht && (1..32).any(differs) {
            fault("a per-layer shape or corner of another kind than the top");
        }
    }
}

/// Pads whose layer or hole the library pad would turn into other copper:
/// a pad with no hole on any layer but top or bottom copper (an inner,
/// paste, mask or mechanical layer would become top copper), a drilled pad
/// on one layer only (it would get copper on both sides), and an unplated
/// hole whose copper is larger than the hole (the ring would be lost).
pub(super) fn place_faults(p: &apcb::Pad, kind: PadKind, refusals: &mut Vec<String>) {
    let layer = p.common.layer;
    let drilled = matches!(kind, PadKind::Tht | PadKind::NptHole);
    if !drilled && layer != Layer::TOP && layer != Layer::BOTTOM {
        refusals.push(format!(
            "pad {} has no hole and lies on layer {}, not on top or bottom copper",
            p.name, layer.0
        ));
    }
    if drilled && layer != Layer::MULTI_LAYER {
        refusals.push(format!(
            "pad {} is drilled but lies on layer {} alone, not on every layer",
            p.name, layer.0
        ));
    }
    let (hx, hy) = hole_extent(p);
    let wider = |(s, _): &(Pt, bool)| s.x.abs() > hx + 1e-6 || s.y.abs() > hy + 1e-6;
    if kind == PadKind::NptHole && copper_layers(p).iter().any(wider) {
        refusals.push(format!(
            "pad {} is an unplated hole with copper larger than the hole, which a library pad does not hold",
            p.name
        ));
    }
}

/// The hole's extent along the pad's own x and y: a slot is as long as its
/// length along its axis and as wide as the drill across it.
fn hole_extent(p: &apcb::Pad) -> (f64, f64) {
    let slotted = p.hole_shape == apcb::HoleShape::Slot && p.slot_length > p.hole;
    let across = near_angle(p.hole_rotation, 90.0) || near_angle(p.hole_rotation, 270.0);
    match (slotted, across) {
        (false, _) => (p.hole, p.hole),
        (true, false) => (p.slot_length, p.hole),
        (true, true) => (p.hole, p.slot_length),
    }
}

/// Each copper layer of a pad as its size and whether its shape has
/// corners (a rectangle, an octagon, or a rounded rectangle under 100 %):
/// top, the main block's mid, bottom, then the per-layer block's mids.
fn copper_layers(p: &apcb::Pad) -> Vec<(Pt, bool)> {
    let cornered_code = |code: u8, radius: Option<u8>| match code {
        2 | 3 => true,
        9 => radius.is_none_or(|r| r < 100),
        _ => false,
    };
    let cornered = |s: APadShape, radius: Option<u8>| match s {
        APadShape::Round => false,
        APadShape::Rect | APadShape::Octagonal => true,
        APadShape::RoundedRect => radius.is_none_or(|r| r < 100),
    };
    let radii = p.layers.as_ref().map(|l| l.corner_radii.as_slice());
    let radius = |i: usize| radii.and_then(|r| r.get(i).copied());
    let mut out = vec![
        (p.size_top, cornered(p.shape_top, Some(p.corner_radius_pct))),
        (p.size_mid, cornered_code(p.shape_codes[1], None)),
        (p.size_bottom, cornered(p.shape_bottom, radius(31))),
    ];
    if let Some(l) = &p.layers {
        for (i, s) in l.mid_sizes.iter().enumerate() {
            let code = l.mid_shapes.get(i).copied().unwrap_or(1);
            let alt = l.shapes.as_ref().and_then(|a| a.get(i + 1).copied());
            let corners = match alt {
                Some(9) => cornered_code(9, radius(i + 1)),
                _ => cornered_code(code, None),
            };
            out.push((*s, corners));
        }
    }
    out
}

/// Whether an unplated hole's copper has corners that reach past the hole:
/// a layer whose shape has corners and whose corner point (half its width,
/// half its height) lies outside the hole, round or a slot with round
/// ends. The pad is written as the hole alone, so those corners are lost.
/// Octagons and rounded corners are judged by the same point, which can
/// over-report them.
pub(super) fn unplated_corners_lost(p: &apcb::Pad) -> bool {
    if p.hole <= 0.0 || p.plated {
        return false;
    }
    let (hx, hy) = hole_extent(p);
    // The hole as a stadium: a radius and the half-lengths of the straight
    // part between its round ends (0 for a round hole).
    let r = hx.min(hy) / 2.0;
    let (ax, ay) = (hx / 2.0 - r, hy / 2.0 - r);
    copper_layers(p).iter().any(|(s, corners)| {
        let dx = (s.x.abs() / 2.0 - ax).max(0.0);
        let dy = (s.y.abs() / 2.0 - ay).max(0.0);
        *corners && dx.hypot(dy) > r + 1e-6
    })
}

/// How close (degrees) two stored angles must be to count as the same.
pub(super) const ANGLE_TOL: f64 = 1e-9;

/// Whether the angle `a` is `target`, modulo a full turn, within
/// [`ANGLE_TOL`].
pub(super) fn near_angle(a: f64, target: f64) -> bool {
    let d = (a - target).rem_euclid(360.0);
    d < ANGLE_TOL || 360.0 - d < ANGLE_TOL
}

/// Whether `pad`'s copper is offset from its hole on a layer it has copper
/// on (any offset at all: which half of the stored pairs is x is not
/// proven).
pub(super) fn offset_from_hole(p: &apcb::Pad, kind: PadKind) -> bool {
    let Some(l) = &p.layers else {
        return false;
    };
    let used: Vec<usize> = match kind {
        PadKind::Tht | PadKind::NptHole => (0..32).collect(),
        _ if p.common.layer == Layer::BOTTOM => vec![31],
        _ => vec![0],
    };
    used.iter().any(|&i| l.offset(i) != (0.0, 0.0))
}
