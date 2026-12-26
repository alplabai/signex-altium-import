//! Internal planes, each a pour over the board outline on its net.

use std::collections::BTreeSet;

use altium_format::pcb::PcbDoc;
use signex_sketch::geom::{CornerStyle, Point2, offset_polygon, signed_area};
use signex_types::pcb::{Point, Zone};

use super::LayerNames;
use super::zones::{POUR_FILL, zone};
use crate::report::Report;
use crate::units::mm;

pub(super) const SPLIT_PLANE_NETS_LOST: &str = "split plane written as one pour on its plane net: \
     the plane areas of its other nets are lost";

pub(super) const PULLBACK_NOT_APPLIED: &str =
    "plane pullback could not be applied to the board outline; the plane pours to the board edge";

/// Each internal plane as a pour over the board outline, pulled back from
/// the edge by `PLANEnPULLBACK`, on the plane's net (`PLANEnNETNAME`), so
/// Signex fills it; a plane with no net is written without one and
/// reported. A split plane keeps only its plane net (reported).
pub(super) fn plane_pours(
    doc: &PcbDoc,
    names: &LayerNames,
    outline: &[Point],
    split_planes: &BTreeSet<u8>,
    report: &mut Report,
) -> Vec<Zone> {
    let mut pours = Vec::new();
    for (n, token) in &names.planes {
        if outline.len() < 3 {
            report.warn(
                "pcb.plane_no_outline",
                "plane not written: the board has no outline to pour it over",
            );
            continue;
        }
        if split_planes.contains(n) {
            report.warn("pcb.split_plane_nets_lost", SPLIT_PLANE_NETS_LOST);
        }
        let pullback = doc
            .board
            .params
            .pcb_mils(&format!("PLANE{n}PULLBACK"))
            .map_or(0.0, mm);
        let net_name = doc.board.params.string(&format!("PLANE{n}NETNAME"));
        let net = doc
            .nets
            .iter()
            .position(|name| *name == net_name)
            .and_then(|i| u16::try_from(i).ok());
        if net.is_none() {
            report.warn(
                "pcb.plane_no_net",
                "plane with no net written as a pour without a net",
            );
        }
        let area = pulled_back(outline, pullback, report);
        let mut z = zone(doc, net, token.clone(), area);
        z.fill_type = POUR_FILL.into();
        z.clearance = 0.0;
        pours.push(z);
    }
    pours
}

/// `outline` shrunk by `pullback` mm. An offset that collapses or turns
/// the outline inside out is not applied, and reported.
fn pulled_back(outline: &[Point], pullback: f64, report: &mut Report) -> Vec<Point> {
    if pullback <= 0.0 {
        return outline.to_vec();
    }
    let mut ring: Vec<Point2> = outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
    // The offset needs every edge to have a length: drop a closing repeat.
    if let (Some(first), Some(last)) = (ring.first(), ring.last())
        && ring.len() > 1
        && first.distance(*last) < 1e-9
    {
        ring.pop();
    }
    let inner = offset_polygon(&ring, -pullback, CornerStyle::Miter { miter_limit: 4.0 });
    let (before, after) = (signed_area(&ring), signed_area(&inner));
    if inner.len() < 3 || before * after <= 0.0 || after.abs() >= before.abs() {
        report.warn("pcb.pullback_not_applied", PULLBACK_NOT_APPLIED);
        return outline.to_vec();
    }
    inner.into_iter().map(|p| Point::new(p.x, p.y)).collect()
}
