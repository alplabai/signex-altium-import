//! A string's own mirror (#209, #214). Signex draws a board string mirrored
//! on a bottom-side layer, and a footprint's free text mirrored on a
//! bottom-side part, unless the string sets its own mirror (signex #4503,
//! #4582); the source keeps a mirror flag per string. A string whose flag
//! differs from its side carries the flag, and one that follows its side
//! stays unset, so its board keeps its older token.
//! Mapping: `docs/CONVERSION.md`, "Board text fonts" (mirror).

use altium_format::pcb::Text;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb::Footprint;
use signex_types::pcb_layer::BoardSide;

/// The mirror board string `t`, written on layer token `layer`, sets of
/// its own: its source flag when that is not the one its side gives, else
/// `None`.
pub(super) fn own_mirror(t: &Text, layer: &str) -> Option<bool> {
    differing(t, side_mirrors(layer))
}

/// The mirror free text `t` of footprint `fp` sets of its own: its source
/// flag when that is not the one its footprint's side gives, else `None`.
/// Signex mirrors such a text by its footprint's side, whatever its layer
/// (pcb-geom `footprint_free_text`).
pub(super) fn own_footprint_mirror(t: &Text, fp: &Footprint) -> Option<bool> {
    differing(t, fp.is_bottom_side())
}

/// `t`'s flag when it is not `side`, the mirror its side gives.
fn differing(t: &Text, side: bool) -> Option<bool> {
    (t.mirrored != side).then_some(t.mirrored)
}

/// Whether Signex mirrors a string on layer token `layer` by its side:
/// on a bottom-side layer, as pcb-geom reads the layer's side.
fn side_mirrors(layer: &str) -> bool {
    parse_pcb_layer(layer).and_then(|l| l.side()) == Some(BoardSide::Bottom)
}

#[cfg(test)]
#[path = "text_mirror_tests.rs"]
mod tests;
