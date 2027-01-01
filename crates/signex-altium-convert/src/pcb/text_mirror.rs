//! Board strings whose mirror Signex does not keep (#187). Signex draws a
//! board string mirrored exactly when its layer is on the bottom side; the
//! source keeps a mirror flag per string. A string whose flag differs from
//! its layer's side is drawn mirrored the other way, its glyphs flipped
//! about its place: counted and reported once per board. Mapping:
//! `docs/CONVERSION.md`, "Board text fonts" (mirror).

use std::collections::BTreeSet;

use altium_format::pcb::Text;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb_layer::BoardSide;

use crate::report::Report;

pub(super) const BOARD_TEXT_MIRROR_DIFFERS: &str = "board string(s) mirrored other than their layer's side are drawn as the side mirrors (mirrored on the bottom, not on top): their glyphs come out flipped about their place";

/// The board strings of one board whose mirror Signex does not keep.
#[derive(Debug, Default, PartialEq)]
pub(super) struct MirrorTally {
    strings: usize,
    /// Their layers, each once, sorted.
    layers: BTreeSet<String>,
}

impl MirrorTally {
    /// Count string `t`, written on layer token `layer`, when its mirror
    /// flag is not the one Signex draws it with.
    pub(super) fn count(&mut self, t: &Text, layer: &str) {
        if t.mirrored == drawn_mirrored(layer) {
            return;
        }
        self.strings += 1;
        self.layers.insert(layer.to_owned());
    }

    /// One line for the board, when any string was counted.
    pub(super) fn report(&self, report: &mut Report) {
        if self.strings == 0 {
            return;
        }
        let detail = serde_json::json!({ "strings": self.strings, "layers": self.layers });
        report.warn_detail(
            "pcb.board_text_mirror_differs",
            BOARD_TEXT_MIRROR_DIFFERS,
            detail,
        );
    }
}

/// Whether Signex draws a board string on layer token `layer` mirrored:
/// on a bottom-side layer, as it reads the layer's side.
fn drawn_mirrored(layer: &str) -> bool {
    parse_pcb_layer(layer).and_then(|l| l.side()) == Some(BoardSide::Bottom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(mirrored: bool) -> Text {
        Text {
            mirrored,
            ..Default::default()
        }
    }

    #[test]
    fn only_a_mirror_other_than_the_side_is_counted() {
        let mut tally = MirrorTally::default();
        tally.count(&text(true), "BottomCopper");
        tally.count(&text(false), "TopSilkscreen");
        assert_eq!(tally, MirrorTally::default());
        tally.count(&text(false), "BottomSolderMask");
        tally.count(&text(false), "BottomCopper");
        tally.count(&text(true), "TopSilkscreen");
        assert_eq!(tally.strings, 3);
        let layers: Vec<&str> = tally.layers.iter().map(String::as_str).collect();
        assert_eq!(
            layers,
            ["BottomCopper", "BottomSolderMask", "TopSilkscreen"]
        );
    }

    #[test]
    fn nothing_counted_reports_nothing() {
        let mut report = Report::default();
        MirrorTally::default().report(&mut report);
        assert!(report.is_empty());
    }
}
