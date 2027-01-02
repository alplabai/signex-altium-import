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
    if doc.polygons.get(index).is_some_and(is_hatched) {
        return Err(NotCarried::Hatched);
    }
    let shape_based = &doc.shape_regions.regions;
    let counted_shape_based = shape_based.iter().any(|r| {
        r.stated_shape_based() == Some(true)
            && !super::is_keepout(&r.common)
            && is_piece_of(doc, &r.common, index)
    });
    if counted_shape_based {
        return Err(NotCarried::ShapeBased);
    }
    // A straight-segment record saying TRUE is its shape-based twin's
    // copy, left out when the board has shape-based records.
    let counts = |r: &apcb::Region| r.stated_shape_based() != Some(true) || shape_based.is_empty();
    let pieces: Vec<SourceFillPiece> = (doc.primitives.regions.iter())
        .filter(|r| region_route(r, doc) == RegionRoute::Pour && is_piece_of(doc, &r.common, index))
        .filter(|r| counts(r))
        .map(|r| piece(r, frame))
        .collect::<Result<_, _>>()?;
    if pieces.is_empty() {
        Err(NotCarried::NoPieces)
    } else {
        Ok(pieces)
    }
}

/// Whether `common` is a piece of the imported pour of polygon `index`.
fn is_piece_of(doc: &PcbDoc, common: &apcb::Common, index: usize) -> bool {
    common.pour().map(usize::from) == Some(index) && pour_link(doc, common) == PourLink::Piece
}

/// Region `r` as a fill piece, or why it cannot be one. A record read
/// with a lossy outline and no holes holds its shape-based twin's corners.
fn piece(r: &apcb::Region, frame: &Frame) -> Result<SourceFillPiece, NotCarried> {
    let twin_layout = r.outline_lossy && r.holes.is_empty();
    if r.kind != 0 || r.outline_unread || r.holes_unread || twin_layout {
        return Err(NotCarried::Unread);
    }
    let mut outline: Vec<_> = r.outline.iter().map(|p| frame.world(*p)).collect();
    outline.dedup();
    if outline.len() > 1 && outline.first() == outline.last() {
        outline.pop();
    }
    let holes = (r.holes.iter())
        .map(|ring| ring.iter().map(|p| frame.world(*p)).collect())
        .collect();
    Ok(SourceFillPiece { outline, holes })
}

#[cfg(test)]
#[path = "pour_fill_tests.rs"]
mod tests;
