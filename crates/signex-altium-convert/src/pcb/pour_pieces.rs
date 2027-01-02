//! A pour's own saved pieces (#195): the regions, tracks and arcs whose
//! polygon link names a pour. A piece of a pour it imports, on that pour's
//! copper layer, is left out of the free copper: a solid pour's region
//! pieces are its stored fill (`pour_fill`, #193). Any
//! other link keeps the primitive on its old path, as free copper or a
//! drawing; a link to no imported pour, or to a pour on another layer, is
//! said.

use altium_format::pcb::{Common, Layer, PcbDoc, Polygon};

use super::geometry::outline_has_three_points;
use crate::report::Report;

/// Whether `poly` becomes a Signex pour: not on the multi-layer, with at
/// least three corners. The pour loop decides with it. Asked once per
/// linked primitive, so it flattens no more of the outline than it needs.
pub(crate) fn imports_as_pour(poly: &Polygon) -> bool {
    poly.layer != Layer::MULTI_LAYER && outline_has_three_points(&poly.vertices)
}

/// What a primitive's polygon link makes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PourLink {
    /// No link to a signal pour: a free primitive, or a piece of a plane's
    /// outline (`0xFFFE`).
    Unlinked,
    /// A piece of an imported pour, on its copper layer: left out. A track
    /// or arc on an internal plane is its split line first.
    Piece,
    /// A link past the board's polygons, or to one not imported as a pour.
    Dangling,
    /// A link to an imported pour on another layer.
    OtherLayer,
    /// A link to an imported pour on its layer, which is not copper.
    NotCopper,
}

/// What `common`'s polygon link on `doc` makes of its primitive.
pub(crate) fn pour_link(doc: &PcbDoc, common: &Common) -> PourLink {
    let Some(index) = common.pour() else {
        return PourLink::Unlinked;
    };
    match doc.polygons.get(usize::from(index)) {
        Some(poly) if imports_as_pour(poly) => {
            if poly.layer != common.layer {
                PourLink::OtherLayer
            } else if common.layer.is_copper() {
                PourLink::Piece
            } else {
                PourLink::NotCopper
            }
        }
        _ => PourLink::Dangling,
    }
}

/// Say that a `kind` primitive linked as `link` is kept where it was saved,
/// when the link is one the source warns of.
pub(crate) fn report_kept(kind: &'static str, link: PourLink, report: &mut Report) {
    let reason = match link {
        PourLink::Dangling => "no_pour",
        PourLink::OtherLayer => "other_layer",
        PourLink::Unlinked | PourLink::Piece | PourLink::NotCopper => return,
    };
    report.warn_detail(
        "pcb.pour_piece_kept",
        POUR_PIECE_KEPT,
        serde_json::json!({ "kind": kind, "reason": reason }),
    );
}

pub(crate) const POUR_PIECE_KEPT: &str = "a primitive linked to a pour is kept where it was \
     saved: its link names no imported pour, or a pour on another layer";
