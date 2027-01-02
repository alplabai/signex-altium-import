//! A pour's stored fill (#193): the copper the source file last poured for
//! it, carried as the pour's `source_fill` (Signex #4540). Signex draws and
//! checks that copper as it is until the pour is poured again there. Which
//! saved pieces count: `docs/FORMAT_NOTES.md`, "Shape-based regions".

use std::collections::BTreeMap;

use altium_format::pcb::{self as apcb, PcbDoc};
use signex_types::pcb::Zone;
use signex_types::zone_source_fill::SourceFillPiece;

use super::Frame;
use super::pour_pieces::{PourLink, pour_link};
use crate::board_areas::{RegionRoute, region_route};
use crate::report::Report;

/// Said once per board when a pour carries no stored fill.
const NOT_CARRIED: &str = "pours with no stored fill the importer reads are poured again by Signex";

/// Why a pour carries no stored fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum NotCarried {
    /// No saved piece names the pour.
    NoPieces,
    /// A hatched or outline-only pour: its saved pieces are tracks and arcs.
    Hatched,
    /// A saved piece of the pour counts as shape-based, with corners that
    /// may be arcs: not read as a fill yet.
    ShapeBased,
    /// A saved piece did not read whole, or is not a copper region.
    Unread,
}

impl NotCarried {
    fn key(self) -> &'static str {
        match self {
            Self::NoPieces => "no_pieces",
            Self::Hatched => "hatched",
            Self::ShapeBased => "shape_based",
            Self::Unread => "unread",
        }
    }
}

/// Whether `poly` is hatched or outline-only (`HATCHSTYLE` other than
/// Solid); Signex pours it solid.
pub(super) fn is_hatched(poly: &apcb::Polygon) -> bool {
    let hatch = poly.params.str("HATCHSTYLE");
    !hatch.is_empty() && !hatch.eq_ignore_ascii_case("Solid")
}

/// The stored fills of a board's pours, and a count of the pours without
/// one by reason.
#[derive(Debug, Default)]
pub(super) struct StoredFills {
    missing: BTreeMap<NotCarried, usize>,
}

impl StoredFills {
    /// Give `zone`, the pour of polygon `index`, the fill the source file
    /// stored for it; with none it stays `None` and is counted.
    pub(super) fn carry(&mut self, doc: &PcbDoc, index: usize, frame: &Frame, zone: &mut Zone) {
        match stored_fill(doc, index, frame) {
            Ok(pieces) => zone.source_fill = Some(pieces),
            Err(why) => *self.missing.entry(why).or_default() += 1,
        }
    }

    /// One line for the pours that carry no stored fill, if any.
    pub(super) fn report(self, report: &mut Report) {
        let pours: usize = self.missing.values().sum();
        if pours == 0 {
            return;
        }
        let mut detail = serde_json::json!({ "pours": pours });
        for (why, count) in self.missing {
            detail[why.key()] = serde_json::json!(count);
        }
        report.warn_detail("pcb.pour_fill_not_carried", NOT_CARRIED, detail);
    }
}

/// The pieces the source file stored for polygon `index`, board mm.
fn stored_fill(
    doc: &PcbDoc,
    index: usize,
    frame: &Frame,
) -> Result<Vec<SourceFillPiece>, NotCarried> {
    let Some(poly) = doc.polygons.get(index) else {
        return Err(NotCarried::NoPieces);
    };
    if is_hatched(poly) {
        return Err(NotCarried::Hatched);
    }
    let shape_based = &doc.shape_regions;
    let counted_shape_based = shape_based.regions.iter().any(|r| {
        r.stated_shape_based() == Some(true)
            && !super::is_keepout(&r.common)
            && is_piece_of(doc, &r.common, index)
    });
    if counted_shape_based {
        return Err(NotCarried::ShapeBased);
    }
    let linked: Vec<&apcb::Region> = (doc.primitives.regions.iter())
        .filter(|r| region_route(r, doc) == RegionRoute::Pour && is_piece_of(doc, &r.common, index))
        .collect();
    if linked.is_empty() {
        return Err(NotCarried::NoPieces);
    }
    // The stream's unread tail may hold a piece that counts.
    if shape_based.unread {
        return Err(NotCarried::Unread);
    }
    // A straight-segment record saying TRUE is its shape-based twin's copy,
    // left out when the board has shape-based records; that twin is not
    // read as a fill yet, so the pour is poured again, never carried in
    // part.
    let twin_left_out = |r: &&apcb::Region| r.stated_shape_based() == Some(true);
    if !shape_based.regions.is_empty() && linked.iter().any(twin_left_out) {
        return Err(NotCarried::ShapeBased);
    }
    linked.into_iter().map(|r| piece(r, poly, frame)).collect()
}

/// Whether `common` is a piece of the imported pour of polygon `index`.
fn is_piece_of(doc: &PcbDoc, common: &apcb::Common, index: usize) -> bool {
    common.pour().map(usize::from) == Some(index) && pour_link(doc, common) == PourLink::Piece
}

/// Region `r` of pour `poly` as a fill piece, or why it cannot be one.
fn piece(
    r: &apcb::Region,
    poly: &apcb::Polygon,
    frame: &Frame,
) -> Result<SourceFillPiece, NotCarried> {
    if !is_read_copper(r, poly) {
        return Err(NotCarried::Unread);
    }
    let mut outline: Vec<_> = r.outline.iter().map(|p| frame.world(*p)).collect();
    outline.dedup();
    if outline.len() > 1 && outline.first() == outline.last() {
        outline.pop();
    }
    let holes = super::region_holes::world_holes(r, frame);
    Ok(SourceFillPiece { outline, holes })
}

/// Whether `r` read whole as copper of pour `poly`: a copper region, not a
/// board cutout, its outline and holes read, and no net of its own but the
/// pour's. A piece states no net in the files seen and takes the pour's;
/// one of another net would short the two.
fn is_read_copper(r: &apcb::Region, poly: &apcb::Polygon) -> bool {
    let copper = r.kind == 0 && !r.params.bool("ISBOARDCUTOUT");
    let read = !(r.outline_unread || r.holes_unread || r.twin_layout);
    let net = r.common.net.is_none() || r.common.net == poly.net;
    copper && read && net
}

#[cfg(test)]
#[path = "pour_fill_tests.rs"]
mod tests;
