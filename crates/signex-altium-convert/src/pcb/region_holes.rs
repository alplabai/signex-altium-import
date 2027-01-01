//! A region's holes on the board (#34): cut from free copper and from
//! keepouts, reported where Signex does not cut one, where they did not
//! read, and where a plane void's islands are not carried. Mapping:
//! `docs/CONVERSION.md`, "Fill on copper, free copper region".

use altium_format::pcb as apcb;
use pcb_geom::{PointNm, Polygon};
use signex_types::pcb::{PcbBoard, Point, Zone};
use signex_types::zone_holes::HoleProblem;

use super::Frame;
use super::zones::zone;
use crate::report::Report;

pub(crate) const REGION_HOLES_NOT_CUT: &str = "region hole(s) Signex does not cut: one crossing or touching the outline, another hole or itself leaves copper (or the keepout) there; one wholly outside the outline cuts nothing in Signex, what the source makes of it is not known; holes that did not read leave the region solid";
pub(crate) const REGION_OUTLINE_UNREAD: &str = "region outline with a corner that is no number: the corner is left out and the region follows the corners that read";
pub(crate) const REGION_TRAILING_BYTES: &str =
    "region record(s) with bytes after the last hole, of unknown meaning, not read";
pub(crate) const PLANE_VOID_ISLANDS: &str = "plane void region(s) with holes: the islands of plane inside the holes are not carried, the void is whole";

/// `r`'s holes in the board frame.
pub(super) fn world_holes(r: &apcb::Region, frame: &Frame) -> Vec<Vec<Point>> {
    (r.holes.iter())
        .map(|h| h.iter().map(|p| frame.world(*p)).collect())
        .collect()
}

/// Solid copper of free copper region `r` (`outline`, board frame) less
/// its holes. A hole Signex does not cut, or holes that did not read, are
/// reported.
pub(super) fn region_zone(
    doc: &apcb::PcbDoc,
    r: &apcb::Region,
    frame: &Frame,
    layer: String,
    outline: Vec<Point>,
    report: &mut Report,
) -> Zone {
    let mut z = zone(doc, r.common.net, layer, outline);
    z.holes = world_holes(r, frame);
    report_holes(&z, r.holes_unread, "copper", report);
    report_outline_unread(r, &z.layer, "copper", report);
    z
}

/// Report region `r` (on `layer`, as `kind`) whose outline lost a corner
/// that is no number: it follows the corners that read.
pub(super) fn report_outline_unread(
    r: &apcb::Region,
    layer: &str,
    kind: &str,
    report: &mut Report,
) {
    if !r.outline_unread {
        return;
    }
    let detail = serde_json::json!({ "layer": layer, "kind": kind });
    report.warn_detail("pcb.region_outline_unread", REGION_OUTLINE_UNREAD, detail);
}

/// Keepout `zones` (one per layer) of region `r` less its holes: copper
/// may go inside a hole. A hole Signex does not cut keeps copper out;
/// reported once, as are holes that did not read.
pub(super) fn keepout_holes(
    mut zones: Vec<Zone>,
    r: &apcb::Region,
    frame: &Frame,
    report: &mut Report,
) -> Vec<Zone> {
    let holes = world_holes(r, frame);
    for z in &mut zones {
        z.holes = holes.clone();
    }
    if let Some(z) = zones.first() {
        report_holes(z, r.holes_unread, "keepout", report);
        report_outline_unread(r, &z.layer, "keepout", report);
    }
    zones
}

/// How many keepouts a board held before a keepout region was placed: its
/// zones, and its owning footprint's own keepouts (#148).
pub(super) struct KeepoutsBefore {
    zones: usize,
    owned: Option<(usize, usize)>,
}

impl KeepoutsBefore {
    /// The counts for keepout item `c` on `board`.
    pub(super) fn of(doc: &apcb::PcbDoc, c: &apcb::Common, board: &PcbBoard) -> Self {
        let owned = crate::board_areas::component_slot(doc, c.component)
            .filter(|slot| *slot < board.footprints.len())
            .map(|slot| (slot, board.footprints[slot].keepouts.len()));
        Self {
            zones: board.zones.len(),
            owned,
        }
    }
}

/// Cut keepout region `r`'s holes from the keepout zones placed since
/// `before`. A footprint's own keepout holds no holes: where `r` became
/// one, its holes keep copper out, reported.
pub(super) fn hole_keepouts(
    before: KeepoutsBefore,
    r: &apcb::Region,
    frame: &Frame,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let placed = board.zones.split_off(before.zones);
    board.zones.extend(keepout_holes(placed, r, frame, report));
    let owned = (before.owned).is_some_and(|(slot, n)| board.footprints[slot].keepouts.len() > n);
    if owned {
        report_owned_holes(r, report);
    }
}

/// Report the holes of keepout region `r`, a footprint's own keepout,
/// which keep copper out: the footprint keepout has none.
fn report_owned_holes(r: &apcb::Region, report: &mut Report) {
    report_outline_unread(r, "footprint", "footprint_keepout", report);
    let holes = r.holes.len();
    if holes == 0 && !r.holes_unread {
        return;
    }
    let reasons = match r.holes_unread {
        true => vec!["unread"],
        false => vec!["footprint_keepout"; holes],
    };
    let detail = serde_json::json!({
        "layer": "footprint",
        "kind": "footprint_keepout",
        "holes": holes,
        "not_cut": reasons.len(),
        "reasons": reasons,
    });
    report.warn_detail("pcb.region_holes_not_cut", REGION_HOLES_NOT_CUT, detail);
}

/// Report the holes of `z` (a region's copper or keepout, `kind`) that
/// Signex does not cut, with a reason each, or that did not read.
pub(super) fn report_holes(z: &Zone, unread: bool, kind: &str, report: &mut Report) {
    let reasons: Vec<&str> = if unread {
        vec!["unread"]
    } else {
        (z.hole_problems().into_iter())
            .map(|(i, problem)| reason(z, i, problem))
            .collect()
    };
    if reasons.is_empty() {
        return;
    }
    let detail = serde_json::json!({
        "layer": z.layer,
        "kind": kind,
        "holes": z.holes.len(),
        "not_cut": reasons.len(),
        "reasons": reasons,
    });
    report.warn_detail("pcb.region_holes_not_cut", REGION_HOLES_NOT_CUT, detail);
}

/// Why hole `i` of `z` is not cut, as the report names it.
fn reason(z: &Zone, i: usize, problem: HoleProblem) -> &'static str {
    match problem {
        HoleProblem::Malformed => "malformed",
        HoleProblem::NotFinite => "not_finite",
        HoleProblem::SelfIntersecting => "self_crosses",
        HoleProblem::OverlapsHole(_) => "overlaps",
        HoleProblem::NotInsideOutline if wholly_outside(&z.outline, &z.holes[i]) => "outside",
        HoleProblem::NotInsideOutline => "crosses_outline",
    }
}

/// Whether `hole` and `outline` share no area as far as their corners
/// tell: no corner of either lies inside the other.
fn wholly_outside(outline: &[Point], hole: &[Point]) -> bool {
    let nm = |ring: &[Point]| {
        (ring.iter())
            .map(|&p| PointNm::from_mm(p, "region hole"))
            .collect::<Result<Vec<_>, _>>()
            .ok()
    };
    let (Some(outline), Some(hole)) = (nm(outline), nm(hole)) else {
        return false;
    };
    let inside = |ring: &[PointNm], of: &[PointNm]| {
        let area = Polygon::new(of.to_vec(), Vec::new());
        ring.iter().any(|&p| area.contains_point(p))
    };
    !inside(&hole, &outline) && !inside(&outline, &hole)
}

/// Report once the region records with bytes after their holes.
pub(super) fn report_trailing_bytes(regions: &[apcb::Region], report: &mut Report) {
    let with: Vec<usize> = (regions.iter())
        .map(|r| r.trailing_bytes)
        .filter(|&n| n > 0)
        .collect();
    if with.is_empty() {
        return;
    }
    let detail = serde_json::json!({
        "regions": with.len(),
        "bytes": with.iter().sum::<usize>(),
    });
    report.warn_detail("pcb.region_trailing_bytes", REGION_TRAILING_BYTES, detail);
}

/// Report a plane void region `r` on `layer` whose holes (islands of
/// plane) are not carried.
pub(super) fn report_plane_void_islands(r: &apcb::Region, layer: &str, report: &mut Report) {
    if r.holes.is_empty() && !r.holes_unread {
        return;
    }
    let detail = serde_json::json!({
        "layer": layer,
        "islands": r.holes.len(),
        "unread": r.holes_unread,
    });
    report.warn_detail("pcb.plane_void_islands_dropped", PLANE_VOID_ISLANDS, detail);
}
