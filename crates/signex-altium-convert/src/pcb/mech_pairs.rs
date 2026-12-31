//! A board's mechanical layer pairs (#84) as Signex holds them (signex
//! #4331): two mechanical layers whose drawings swap when a footprint
//! changes side. Only the pairs are set: no drawing of a part already on
//! the board moves, since the source has a bottom part's drawings on the
//! right layer already.

use altium_format::pcb::MechPairs;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb_layer::{MechanicalLayer, PcbLayer};
use signex_types::pcb_mechanical_pairs::MechanicalPairs;

use super::layers::{LayerNames, report_unread_pairs};
use crate::report::Report;

/// What one side of a source pair is in Signex.
enum Side {
    /// A mechanical layer Signex holds.
    Mechanical(MechanicalLayer),
    /// A layer its role makes: courtyard, assembly, outline (#80).
    Role(PcbLayer, String),
    /// A mechanical number past what Signex holds.
    Beyond(u16),
}

fn side(names: &LayerNames, n: u16) -> Side {
    let token = names.mechanical(n);
    if token == format!("Mechanical{n}") {
        return match u8::try_from(n).ok().and_then(MechanicalLayer::new) {
            Some(layer) => Side::Mechanical(layer),
            None => Side::Beyond(n),
        };
    }
    match parse_pcb_layer(&token) {
        Some(layer) => Side::Role(layer, token),
        None => Side::Beyond(n),
    }
}

/// The board's pairs, in source order; each pair Signex cannot hold is
/// reported with why, as is each pair the reader could not read. A pair
/// whose two layers are each other's sided layer by their role (an
/// assembly or courtyard pair for the top and the bottom) needs no pair:
/// Signex swaps those layers when a part changes side.
pub(crate) fn board_pairs(
    pairs: &MechPairs,
    names: &LayerNames,
    report: &mut Report,
) -> MechanicalPairs {
    let mut held = MechanicalPairs::default();
    for &(a, b) in &pairs.pairs {
        let why = match (side(names, a), side(names, b)) {
            (Side::Mechanical(x), Side::Mechanical(y)) => match held.with_pair(x, y) {
                Ok(next) => {
                    held = next;
                    continue;
                }
                // Not reached today: the reader drops self-pairs and reused
                // layers first; kept so a refusal is never silent.
                Err(refusal) => refusal.to_string(),
            },
            (Side::Role(x, _), Side::Role(y, _)) if x != y && x.flipped() == y => continue,
            (Side::Beyond(n), _) | (_, Side::Beyond(n)) => format!(
                "Mechanical {n} is past the {} mechanical layers Signex holds",
                MechanicalLayer::MAX
            ),
            (Side::Role(_, x), Side::Role(_, y)) => {
                format!("its layers are {x} and {y}, which are not the top and bottom of one layer")
            }
            (Side::Role(_, t), Side::Mechanical(_)) | (Side::Mechanical(_), Side::Role(_, t)) => {
                format!("one of its layers is {t} and the other a mechanical layer")
            }
        };
        report.warn_detail(
            "layer.mechanical_pair_not_held",
            format!("mechanical layer pair {a}-{b} of the board not carried: {why}"),
            serde_json::json!({ "pair": [a, b], "why": why }),
        );
    }
    report_unread_pairs(pairs, "the board", report);
    held
}

#[cfg(test)]
#[path = "mech_pairs_tests.rs"]
mod tests;
