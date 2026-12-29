//! A pad with no hole on a solder mask or paste layer opens that layer
//! only: it has no copper and no opening anywhere else. A Signex pad
//! always has copper (one that lists no copper layer is still given copper
//! on its footprint's side), so such a pad of a placed footprint is
//! carried as a filled drawing of that footprint on its layer, with the
//! pad's outline, and reported (`pcb.pad_opening_drawn`). A region linked
//! to the pad on that layer draws the opening in its place.

use altium_format::pcb::{self as apcb, Layer};
use signex_types::pcb::{Footprint, Point};

use super::Frame;
use super::layers::LayerNames;
use crate::area_geom::pad_outline;
use crate::board_areas::{filled_poly, is_opening_layer};
use crate::board_drawn::{DrawnFaces, Face};
use crate::pad_layer_sizes::report_block_unread;
use crate::report::Report;

/// Whether `pad` opens its solder mask or paste layer only.
pub(super) fn is_opening_pad(pad: &apcb::Pad) -> bool {
    pad.hole <= 0.0 && is_opening_layer(pad.common.layer)
}

/// The board's opening pads, named as the report names them ("U1 pad 5 on
/// BottomSolderMask").
#[derive(Default)]
pub(super) struct OpeningPads {
    /// Drawn with their own outline.
    drawn: Vec<String>,
    /// Left to the region linked to them on their layer.
    by_region: Vec<String>,
    /// Drawn with their own outline, though a custom mask shape replaces
    /// it in the source.
    shape_unheld: Vec<String>,
    /// Not drawn: their outline has no area (a zero size).
    no_area: Vec<String>,
}

impl OpeningPads {
    /// Carry opening pad `pad` of `fp`; `faces` says what draws its
    /// openings (`board_drawn`).
    pub(super) fn carry(
        &mut self,
        pad: &apcb::Pad,
        fp: &mut Footprint,
        faces: DrawnFaces,
        frame: &Frame,
        names: &LayerNames,
        report: &mut Report,
    ) {
        // Every board pad's block is checked, this one too.
        report_block_unread(pad, report);
        let layer = names.of(pad.common.layer);
        let name = label(fp, pad, &layer);
        let face = own_face(pad.common.layer, faces);
        if face.region {
            self.by_region.push(name);
            return;
        }
        let mut world: Vec<Point> = pad_outline(pad, pad.common.layer, 0.0)
            .into_iter()
            .map(|p| frame.world(p))
            .collect();
        // Round ends repeat the point where two quarters meet.
        world.dedup_by(|a, b| same_point(*a, *b));
        if world.len() > 1 && same_point(world[0], world[world.len() - 1]) {
            world.pop();
        }
        if world.len() < 3 {
            self.no_area.push(name);
            return;
        }
        // Only a drawn outline stands in for the custom shape.
        if face.slot {
            self.shape_unheld.push(name.clone());
        }
        let drawing = filled_poly(fp, layer, &world);
        fp.graphics.push(drawing);
        self.drawn.push(name);
    }

    /// One line for the board, when it has opening pads.
    pub(super) fn report(self, report: &mut Report) {
        if !self.no_area.is_empty() {
            report.warn_detail(
                "pcb.pad_opening_no_area",
                format!(
                    "{} pad(s) on a solder mask or paste layer with no copper have no area (a zero size): nothing is drawn: {}",
                    self.no_area.len(),
                    self.no_area.join(", ")
                ),
                serde_json::json!({
                    "pads": self.no_area,
                    "items": self.no_area.len(),
                }),
            );
        }
        let count = self.drawn.len() + self.by_region.len();
        if count == 0 {
            return;
        }
        let mut message = format!(
            "{count} pad(s) on a solder mask or paste layer with no copper carried as filled drawings of their footprint"
        );
        if !self.drawn.is_empty() {
            message += &format!(": {}", self.drawn.join(", "));
        }
        if !self.by_region.is_empty() {
            message += &format!(
                "; drawn by the region linked to them: {}",
                self.by_region.join(", ")
            );
        }
        report.warn_detail(
            "pcb.pad_opening_drawn",
            message,
            serde_json::json!({
                "pads": self.drawn,
                "by_region": self.by_region,
                "items": count,
            }),
        );
        if !self.shape_unheld.is_empty() {
            report.warn_detail(
                "pcb.pad_opening_shape_unheld",
                format!(
                    "{} pad(s) on a solder mask or paste layer with a custom mask shape there: the shape is not carried, the pad's own outline is drawn: {}",
                    self.shape_unheld.len(),
                    self.shape_unheld.join(", ")
                ),
                serde_json::json!({
                    "pads": self.shape_unheld,
                    "items": self.shape_unheld.len(),
                }),
            );
        }
    }
}

/// Whether two board points are one (within 1 nm).
fn same_point(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6
}

/// What draws the opening of a pad on opening layer `layer`.
fn own_face(layer: Layer, faces: DrawnFaces) -> Face {
    match layer {
        Layer::TOP_PASTE => faces.paste[0],
        Layer::BOTTOM_PASTE => faces.paste[1],
        Layer::TOP_SOLDER => faces.mask[0],
        Layer::BOTTOM_SOLDER => faces.mask[1],
        _ => Face::default(),
    }
}

/// "U1 pad 5 on BottomSolderMask", without the designator when it has none.
fn label(fp: &Footprint, pad: &apcb::Pad, layer: &str) -> String {
    let named = format!("pad {} on {layer}", pad.name);
    if fp.reference.is_empty() {
        named
    } else {
        format!("{} {named}", fp.reference)
    }
}

#[cfg(test)]
#[path = "opening_pads_tests.rs"]
mod tests;
