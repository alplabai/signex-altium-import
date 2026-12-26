//! Solder mask tenting of board pads (#41). A pad's tent bits
//! (`apcb::Common::tent_top`, `tent_bottom`) say each face is covered by
//! solder mask; a pad that follows the mask rule takes the tenting the
//! board-wide rule saved instead, face by face. A tented face opens no
//! solder mask. The mapping is in `docs/CONVERSION.md`, "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};

use crate::pad_openings::Openings;
use crate::report::Report;

/// The mask mode byte of a pad on its own mask settings (`Manual`).
const MODE_OWN: u8 = 2;

/// The tenting of pad `p` for its top and bottom face: its own bits on its
/// own mask settings (mode 2); otherwise the board-wide rule's `rule`
/// tenting for each face the rule saved one for, its own bits for a face
/// it saved none for. A mode byte other than 2 is read as following the
/// rule, as for the expansion (`board_mask`).
pub(crate) fn pad_tenting(p: &apcb::Pad, rule: [Option<bool>; 2]) -> [bool; 2] {
    let own = [p.common.tent_top, p.common.tent_bottom];
    if p.mask_mode == Some(MODE_OWN) {
        return own;
    }
    [rule[0].unwrap_or(own[0]), rule[1].unwrap_or(own[1])]
}

/// Give every pad the tenting it has on the board ([`pad_tenting`]) in
/// its tent bits, so the conversion reads them alone. The document is
/// copied only when a pad changes.
pub(crate) fn take_rule_tenting(doc: &mut Cow<'_, PcbDoc>, rule: [Option<bool>; 2]) {
    let changes = |p: &apcb::Pad| pad_tenting(p, rule) != [p.common.tent_top, p.common.tent_bottom];
    if !doc.primitives.pads.iter().any(changes) {
        return;
    }
    for p in &mut doc.to_mut().primitives.pads {
        [p.common.tent_top, p.common.tent_bottom] = pad_tenting(p, rule);
    }
}

/// Whether pad `p` is tented on its bottom face when `bottom`, else on its
/// top face.
pub(crate) fn tented_on(p: &apcb::Pad, bottom: bool) -> bool {
    if bottom {
        p.common.tent_bottom
    } else {
        p.common.tent_top
    }
}

/// Whether surface pad `p` is tented on the face its copper is on.
pub(crate) fn surface_tented(p: &apcb::Pad) -> bool {
    tented_on(p, p.common.layer == Layer::BOTTOM)
}

/// Report a face of pad `p` that is tented but keeps its solder mask
/// opening on the converted board, and `why`: a Signex pad says "no
/// opening" only by listing no mask layer while it lists a paste one.
pub(crate) fn report_tenting_lost(p: &apcb::Pad, face: &str, why: &str, report: &mut Report) {
    report.warn_detail(
        "pcb.pad_tenting_lost",
        format!(
            "pad {} is tented on its {face} face, but keeps its solder mask opening there: {why}",
            p.name
        ),
        serde_json::json!({ "pad": p.name, "face": face }),
    );
}

/// Why a drilled pad keeps a tented face open.
pub(crate) const DRILLED_KEEPS_OPEN: &str =
    "a drilled pad lists no mask layer, so fabrication opens both faces";

/// Why a surface pad without paste keeps its tented face open.
pub(crate) const NO_PASTE_KEEPS_OPEN: &str =
    "its paste opening is removed, and a pad listing its copper alone opens solder mask";

/// The openings of surface pad `p`, `open` as its expansions leave them:
/// a pad tented on its face loses its mask opening where it keeps its
/// paste one. Without paste it keeps the opening, reported once its shape
/// is final (`board_areas::report_pad_openings`).
pub(crate) fn surface_openings(p: &apcb::Pad, open: Openings) -> Openings {
    Openings {
        mask: open.mask && !(open.paste && surface_tented(p)),
        ..open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::Params;
    use altium_format::pcb_rules::{Rule, Rules};
    use signex_types::pcb::PcbBoard;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    const RULE: &str = "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=All\
                        |SCOPE2EXPRESSION=All|ENABLED=TRUE|PRIORITY=1|EXPANSION=0mil";

    /// A one-pad board on `layer`: the pad in mask mode `mode` with tent
    /// bits `bits`, under a board-wide mask rule with `more` fields.
    fn tent_board(layer: Layer, mode: u8, bits: [bool; 2], more: &str) -> PcbDoc {
        let mut doc = one_pad_board(layer, 0.0);
        let pad = &mut doc.primitives.pads[0];
        pad.name = "1".into();
        pad.mask_mode = Some(mode);
        pad.paste_mode = Some(1);
        [pad.common.tent_top, pad.common.tent_bottom] = bits;
        doc.rules = Rules {
            rules: vec![Rule {
                number: 13,
                params: Params::parse(format!("{RULE}{more}").as_bytes()),
            }],
            unread: false,
            error: None,
        };
        doc
    }

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    fn layers(board: &PcbBoard) -> Vec<&str> {
        let pad = &board.footprints[0].pads[0];
        pad.layers.iter().map(String::as_str).collect()
    }

    fn lost(report: &Report) -> Vec<&str> {
        (report.items().iter())
            .filter(|i| i.code == "pcb.pad_tenting_lost")
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect()
    }

    /// A pad on its own mask settings uses its own bits: tented on top, it
    /// lists no mask layer, whatever the rule saved.
    #[test]
    fn a_manual_pad_tented_on_top_opens_no_mask() {
        let doc = tent_board(Layer::TOP, 2, [true, false], "|ISTENTINGTOP=FALSE");
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        assert!(lost(&report).is_empty());
    }

    /// A pad following the rule takes the rule's tenting over its bits.
    #[test]
    fn a_rule_pad_takes_the_rule_tenting() {
        let doc = tent_board(Layer::TOP, 1, [false, false], "|ISTENTINGTOP=TRUE");
        assert_eq!(layers(&converted(&doc).0), ["TopCopper", "TopPaste"]);
        // A rule that saved "not tented" opens a pad its own bits tent.
        let doc = tent_board(Layer::TOP, 1, [true, false], "|ISTENTINGTOP=FALSE");
        assert_eq!(
            layers(&converted(&doc).0),
            ["TopCopper", "TopPaste", "TopSolderMask"]
        );
    }

    /// A rule that saved no tenting leaves a following pad its own bits.
    #[test]
    fn a_rule_without_tenting_leaves_the_pad_its_bits() {
        let doc = tent_board(Layer::TOP, 1, [true, false], "");
        assert_eq!(layers(&converted(&doc).0), ["TopCopper", "TopPaste"]);
        let doc = tent_board(Layer::TOP, 0, [false, false], "");
        assert_eq!(
            layers(&converted(&doc).0),
            ["TopCopper", "TopPaste", "TopSolderMask"]
        );
    }

    /// A bottom pad: the rule's bottom face copies its top, unless it keeps
    /// a separate bottom value.
    #[test]
    fn the_rule_bottom_copies_the_top_unless_separate() {
        let copied = "|ISTENTINGTOP=TRUE|ISTENTINGBOTTOM=FALSE";
        let doc = tent_board(Layer::BOTTOM, 1, [false, false], copied);
        assert_eq!(layers(&converted(&doc).0), ["BottomCopper", "BottomPaste"]);
        let separate = format!("{copied}|USESEPARATEEXPANSIONS=TRUE|EXPANSIONBOTTOM=0mil");
        let doc = tent_board(Layer::BOTTOM, 1, [false, false], &separate);
        assert_eq!(
            layers(&converted(&doc).0),
            ["BottomCopper", "BottomPaste", "BottomSolderMask"]
        );
    }

    /// An untented pad lists its openings as before and says nothing.
    #[test]
    fn an_untented_pad_is_unchanged() {
        let doc = tent_board(Layer::TOP, 2, [false, false], "");
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste", "TopSolderMask"]);
        assert!(lost(&report).is_empty());
        let mut plain = one_pad_board(Layer::TOP, 0.0);
        plain.primitives.pads[0].mask_mode = Some(2);
        assert_eq!(layers(&converted(&plain).0), layers(&board));
    }

    /// What the pad model cannot hold is reported face by face: a tented
    /// face of a drilled pad, and a tented surface pad without paste.
    #[test]
    fn a_tented_face_the_model_cannot_close_is_reported() {
        let mut doc = tent_board(Layer::MULTI_LAYER, 2, [true, false], "");
        doc.primitives.pads[0].hole = 10.0;
        doc.primitives.pads[0].plated = true;
        assert_eq!(lost(&converted(&doc).1), ["top"]);

        let mut doc = tent_board(Layer::TOP, 2, [true, false], "");
        // 20 x 40 mil: -10 mil removes the paste opening.
        doc.primitives.pads[0].paste_mode = Some(2);
        doc.primitives.pads[0].paste_expansion = Some(-10.0);
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopSolderMask"]);
        assert_eq!(lost(&report), ["top"]);
    }
}
