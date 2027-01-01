//! A footprint whose own pads lie inside its own keepout of a kind it keeps
//! out (#151). Signex checks a footprint's own keepout against its own
//! pads, as any keepout, so such a part is a standing design rule finding
//! after import. The design is written as the source has it; the part is
//! said once, with its pads, so the case is seen at import.
//!
//! The pads are found by the design rule check's own keepout check, run
//! on the board's footprints that own keepouts and nothing else, so the
//! import decides nothing the check would decide differently.

use std::collections::BTreeMap;

use pcb_geom::ItemRef;
use signex_drc::{DrcRules, ViolationKind};
use signex_types::pcb::PcbBoard;
use uuid::Uuid;

use crate::report::Report;

pub(crate) const FOOTPRINT_KEEPOUT_OWN_PADS: &str = "footprint pads inside the footprint's own keepout, which keeps them out: written as in the source";

/// Says each footprint of `board` with pads its own keepouts keep out.
pub(crate) fn report_own_keepout_pads(board: &PcbBoard, report: &mut Report) {
    if !board.has_footprint_keepouts() {
        return;
    }
    let owners = owners_only(board);
    // Only the keepout findings are read; the clearance plays no part.
    let found = signex_drc::run(&owners, &DrcRules::new(0));
    let mut pads: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
    for v in &found.violations {
        let (ViolationKind::Keepout, Some(keepout), [ItemRef::Pad { footprint, pad }]) =
            (v.kind, v.keepout, v.items.as_slice())
        else {
            continue;
        };
        let own = owners.keepout_owner(keepout).map(|fp| fp.uuid);
        if own == Some(*footprint) {
            pads.entry(*footprint).or_default().push(*pad);
        }
    }
    for fp in &owners.footprints {
        let Some(inside) = pads.get(&fp.uuid) else {
            continue;
        };
        let mut numbers: Vec<&str> = (fp.pads.iter())
            .filter(|pad| inside.contains(&pad.uuid))
            .map(|pad| pad.number.as_str())
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        report.warn_detail(
            "pcb.footprint_keepout_own_pads",
            FOOTPRINT_KEEPOUT_OWN_PADS,
            serde_json::json!({ "footprint": fp.reference, "pads": numbers }),
        );
    }
}

/// `board` with only its footprints that own keepouts: no other copper,
/// no other keepout. Built from those footprints and the board's small
/// settings, so a board with many parts is not copied whole.
fn owners_only(board: &PcbBoard) -> PcbBoard {
    let footprints = (board.footprints.iter())
        .filter(|fp| !fp.keepouts.is_empty())
        .cloned()
        .collect();
    PcbBoard {
        uuid: board.uuid,
        version: board.version,
        generator: board.generator.clone(),
        thickness: board.thickness,
        outline: board.outline.clone(),
        layers: board.layers.clone(),
        setup: board.setup.clone(),
        nets: board.nets.clone(),
        footprints,
        segments: Vec::new(),
        vias: Vec::new(),
        zones: Vec::new(),
        graphics: Vec::new(),
        texts: Vec::new(),
        free: Default::default(),
        sketch: None,
        options: board.options.clone(),
        stackup: board.stackup.clone(),
        rooms: board.rooms.clone(),
        unknown: Default::default(),
    }
}

#[cfg(test)]
#[path = "own_keepout_pads_tests.rs"]
mod tests;
