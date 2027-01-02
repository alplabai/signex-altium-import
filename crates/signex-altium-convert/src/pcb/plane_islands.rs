//! The islands of plane inside a plane void's holes (#185). A void region
//! on a plane with holes keeps plane copper in each hole; the void becomes
//! a hole in the plane's pour, and each of its holes a pour of its own on
//! the plane, like the plane's pour. Mapping: `docs/CONVERSION.md`,
//! "Fill or free region on an internal plane".

use signex_types::pcb::{Point, Zone};
use uuid::Uuid;

use super::region_holes::reason as hole_reason;
use crate::report::Report;

pub(crate) const PLANE_VOID_ISLANDS: &str = "plane void hole(s) whose island of plane is not carried: a hole crossing or touching the void's outline, another hole or itself, a void written as a keepout, or holes that did not read leave the void whole there";

/// A void on a plane: a fill or region there, by layer, with the holes of
/// a region (the islands of plane it keeps).
#[derive(Debug, Clone)]
pub(super) struct PlaneVoid {
    pub(super) layer: String,
    pub(super) outline: Vec<Point>,
    pub(super) islands: Vec<Vec<Point>>,
}

/// The plane copper inside `void`'s holes, which is a hole in `plane`:
/// each hole Signex would cut from the void becomes a pour like `plane`
/// (its net, clearance and relief) over the hole. The others are reported
/// and not drawn.
pub(super) fn island_pours(plane: &Zone, void: &PlaneVoid, report: &mut Report) -> Vec<Zone> {
    if void.islands.is_empty() {
        return Vec::new();
    }
    let probe = Zone {
        outline: void.outline.clone(),
        holes: void.islands.clone(),
        ..plane.clone()
    };
    let pours = (probe.usable_holes().into_iter())
        .map(|i| Zone {
            uuid: Uuid::new_v4(),
            outline: void.islands[i].clone(),
            holes: Vec::new(),
            ..plane.clone()
        })
        .collect();
    let reasons: Vec<&str> = (probe.hole_problems().into_iter())
        .map(|(i, problem)| hole_reason(&probe, i, problem))
        .collect();
    report_dropped(&void.layer, void.islands.len(), &reasons, report);
    pours
}

/// Report the islands of `void` when none of them is carried, each for
/// `why`: the void is no hole in a plane's pour.
pub(super) fn report_all_dropped(void: &PlaneVoid, why: &'static str, report: &mut Report) {
    let reasons = vec![why; void.islands.len()];
    report_dropped(&void.layer, void.islands.len(), &reasons, report);
}

/// Report a void on `layer` with `holes` holes, of which those with
/// `reasons` are not carried.
fn report_dropped(layer: &str, holes: usize, reasons: &[&str], report: &mut Report) {
    if reasons.is_empty() {
        return;
    }
    let detail = serde_json::json!({
        "layer": layer,
        "holes": holes,
        "not_carried": reasons.len(),
        "reasons": reasons,
    });
    report.warn_detail("pcb.plane_void_islands_dropped", PLANE_VOID_ISLANDS, detail);
}

/// Report a void on `layer` whose holes did not read: how many it has is
/// not known, so the line gives no counts, only the reason.
pub(super) fn report_holes_unread(layer: &str, report: &mut Report) {
    let detail = serde_json::json!({ "layer": layer, "reasons": ["unread"] });
    report.warn_detail("pcb.plane_void_islands_dropped", PLANE_VOID_ISLANDS, detail);
}
