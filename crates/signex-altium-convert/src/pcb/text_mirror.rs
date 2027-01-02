//! A free board string's own mirror (#209). Signex draws a board string
//! mirrored on a bottom-side layer unless the string sets its own mirror
//! (signex #4503); the source keeps a mirror flag per string. A string
//! whose flag differs from its layer's side carries the flag, and one that
//! follows its side stays unset, so its board keeps its older token.
//! A footprint's other texts set no mirror of their own, so one mirrored
//! other than its footprint's side is counted ([`FootprintTextMirrors`]).
//! Mapping: `docs/CONVERSION.md`, "Board text fonts" (mirror).

use altium_format::pcb::Text;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb::Footprint;
use signex_types::pcb_layer::BoardSide;

use crate::report::Report;

const FOOTPRINT_TEXT_MIRROR_DIFFERS: &str = "footprint text(s) other than designators and comments mirrored other than their footprint's side are drawn as the side mirrors (mirrored on a bottom part, not on a top one)";

/// A footprint's texts, other than its designator and comment, whose
/// source mirror differs from their footprint's side, which Signex draws
/// them by.
#[derive(Debug, Default, PartialEq)]
pub(super) struct FootprintTextMirrors {
    texts: usize,
}

impl FootprintTextMirrors {
    /// Count text `t` of footprint `fp` when it draws something and its
    /// flag is not its side's.
    pub(super) fn count(&mut self, fp: &Footprint, t: &Text) {
        if !t.text.is_empty() && t.mirrored != (fp.layer == "BottomCopper") {
            self.texts += 1;
        }
    }

    /// One line for the board, when any text was counted.
    pub(super) fn report(&self, report: &mut Report) {
        if self.texts == 0 {
            return;
        }
        report.warn_detail(
            "pcb.footprint_text_mirror_differs",
            FOOTPRINT_TEXT_MIRROR_DIFFERS,
            serde_json::json!({ "texts": self.texts }),
        );
    }
}

/// The mirror string `t`, written on layer token `layer`, sets of its own:
/// its source flag when that is not the one its side gives, else `None`.
pub(super) fn own_mirror(t: &Text, layer: &str) -> Option<bool> {
    (t.mirrored != side_mirrors(layer)).then_some(t.mirrored)
}

/// Whether Signex mirrors a string on layer token `layer` by its side:
/// on a bottom-side layer, as pcb-geom reads the layer's side.
fn side_mirrors(layer: &str) -> bool {
    parse_pcb_layer(layer).and_then(|l| l.side()) == Some(BoardSide::Bottom)
}

#[cfg(test)]
#[path = "text_mirror_tests.rs"]
mod tests;
