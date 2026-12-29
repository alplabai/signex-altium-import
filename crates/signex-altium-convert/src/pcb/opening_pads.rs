//! A pad with no hole on a solder mask or paste layer opens that layer
//! only: it has no copper and no opening anywhere else. A Signex pad
//! always has copper (one that lists no copper layer is still given copper
//! on its footprint's side), so such a pad of a placed footprint is
//! carried as a filled drawing of that footprint on its layer, with the
//! pad's outline, and reported (`pcb.pad_opening_drawn`).

use altium_format::pcb::{self as apcb, PadShape as APadShape};
use altium_format::sch::Pt;
use signex_types::pcb::{Footprint, FpGraphic, Point};

use super::Frame;
use super::layers::LayerNames;
use crate::board_areas::{filled_poly, is_opening_layer};
use crate::octagon::octagon_corners;
use crate::report::Report;

/// Points on each quarter of a rounded corner or an end.
const QUARTER_STEPS: usize = 32;

/// Whether `pad` opens its solder mask or paste layer only.
pub(super) fn is_opening_pad(pad: &apcb::Pad) -> bool {
    pad.hole <= 0.0 && is_opening_layer(pad.common.layer)
}

/// The filled drawing of `fp` that carries opening pad `pad`.
pub(super) fn opening_drawing(
    pad: &apcb::Pad,
    fp: &Footprint,
    frame: &Frame,
    names: &LayerNames,
) -> FpGraphic {
    let (sin, cos) = pad.rotation.to_radians().sin_cos();
    let world: Vec<Point> = outline(pad)
        .into_iter()
        .map(|(x, y)| {
            frame.world(Pt {
                x: pad.position.x + x * cos - y * sin,
                y: pad.position.y + x * sin + y * cos,
            })
        })
        .collect();
    filled_poly(fp, names.of(pad.common.layer), &world)
}

/// The outline of `pad` in its own frame (mils, Y up, counter-clockwise).
fn outline(pad: &apcb::Pad) -> Vec<(f64, f64)> {
    let (hw, hh) = (pad.size_top.x / 2.0, pad.size_top.y / 2.0);
    match pad.shape_top {
        APadShape::Rect => vec![(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)],
        APadShape::Octagonal => octagon_corners(hw, hh).to_vec(),
        APadShape::Round => rounded_box(hw, hh, hw.min(hh)),
        APadShape::RoundedRect => {
            let r = f64::from(pad.corner_pct(false).min(100)) / 100.0 * hw.min(hh);
            rounded_box(hw, hh, r)
        }
    }
}

/// A box of half sides `hw`, `hh` with corners of radius `r`; a radius of
/// the shorter half side makes a circle or a slot.
fn rounded_box(hw: f64, hh: f64, r: f64) -> Vec<(f64, f64)> {
    if r <= 0.0 {
        return vec![(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
    }
    let (cx, cy) = (hw - r, hh - r);
    let mut points = Vec::with_capacity(4 * (QUARTER_STEPS + 1));
    for (k, (sx, sy)) in [(1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        let start = -std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::FRAC_PI_2;
        for step in 0..=QUARTER_STEPS {
            let a = start + step as f64 / QUARTER_STEPS as f64 * std::f64::consts::FRAC_PI_2;
            points.push((sx * cx + r * a.cos(), sy * cy + r * a.sin()));
        }
    }
    let same =
        |a: &(f64, f64), b: &(f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    points.dedup_by(|a, b| same(a, b));
    if points.len() > 1 && same(&points[0], &points[points.len() - 1]) {
        points.pop();
    }
    points
}

/// How the report names opening pad `pad` of `fp`, drawn as `drawing`:
/// "U1 pad 5 on BottomSolderMask", without the designator when it has none.
pub(super) fn label(fp: &Footprint, pad: &apcb::Pad, drawing: &FpGraphic) -> String {
    let named = format!("pad {} on {}", pad.name, drawing.layer);
    if fp.reference.is_empty() {
        named
    } else {
        format!("{} {named}", fp.reference)
    }
}

/// One line for the board's opening pads, by `pads` ("U1 pad 5 on
/// BottomSolderMask").
pub(super) fn report_opening_pads(pads: &[String], report: &mut Report) {
    if pads.is_empty() {
        return;
    }
    report.warn_detail(
        "pcb.pad_opening_drawn",
        format!(
            "{} pad(s) on a solder mask or paste layer with no copper carried as filled drawings of their footprint: {}",
            pads.len(),
            pads.join(", ")
        ),
        serde_json::json!({ "pads": pads, "items": pads.len() }),
    );
}

#[cfg(test)]
#[path = "opening_pads_tests.rs"]
mod tests;
