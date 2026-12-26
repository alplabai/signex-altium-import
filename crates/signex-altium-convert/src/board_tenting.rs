//! Solder mask tenting of board pads (#41). A pad's tent bits
//! (`apcb::Common::tent_top`, `tent_bottom`) say each face is covered by
//! solder mask; a pad that follows the mask rule takes the tenting the
//! board-wide rule saved instead, face by face. A tented face opens no
//! solder mask. The mapping is in `docs/CONVERSION.md`, "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_rules::SOLDER_MASK_EXPANSION;

use crate::pad_openings::{Openings, takes_rule};
use crate::report::Report;

/// The tenting of pad `p` for its top and bottom face: its own bits on its
/// own mask settings (mode 2); otherwise the board-wide rule's `rule`
/// tenting for each face the rule saved one for, its own bits for a face
/// it saved none for. A mode byte other than 2 is read as following the
/// rule, as for the expansion (`board_mask`).
pub(crate) fn pad_tenting(p: &apcb::Pad, rule: [Option<bool>; 2]) -> [bool; 2] {
    let own = [p.common.tent_top, p.common.tent_bottom];
    if !takes_rule(p.mask_mode) {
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

/// Give each pad of `doc` the tenting `rules[i]` of the rule that covers it
/// (#50), as [`take_rule_tenting`] gives the board-wide one; the pads are
/// copied only when one changes.
pub(crate) fn take_pad_tenting(doc: &mut Cow<'_, PcbDoc>, rules: &[[Option<bool>; 2]]) {
    let none = [None, None];
    let rule = |i: usize| rules.get(i).copied().unwrap_or(none);
    let changes = (doc.primitives.pads.iter().enumerate())
        .any(|(i, p)| pad_tenting(p, rule(i)) != [p.common.tent_top, p.common.tent_bottom]);
    if !changes {
        return;
    }
    for (i, p) in doc.to_mut().primitives.pads.iter_mut().enumerate() {
        [p.common.tent_top, p.common.tent_bottom] = pad_tenting(p, rule(i));
    }
}

/// Report once that the board-wide solder mask rule's tenting is not used:
/// narrower mask rules apply (`why` is `scoped`) or the rules do not read
/// (`unread`), so the rule that covers a pad is not known. Each pad of
/// `doc` that follows the rule keeps its own tent bits, which may not be
/// its rule's; they are counted. Said wherever tenting can matter: with
/// rules that do not read, whenever a pad follows the rule (the rules cut
/// off are not seen); with narrower rules, when an enabled solder mask
/// rule of `doc` saved tenting on either face (or has a tenting field that
/// does not read, so it may have), the board-wide rule's
/// tenting `board` would change a following pad, or a following pad has a
/// tent bit set. Only the pads `only` names are counted: with narrower
/// rules, those whose rule is not known (#50).
pub(crate) fn report_rule_tenting_unused(
    doc: &PcbDoc,
    board: [Option<bool>; 2],
    why: &str,
    only: &dyn Fn(usize) -> bool,
    report: &mut Report,
) {
    let following: Vec<&apcb::Pad> = (doc.primitives.pads.iter().enumerate())
        .filter(|(i, p)| only(*i) && takes_rule(p.mask_mode))
        .map(|(_, p)| p)
        .collect();
    let saved = (doc.rules.rules.iter()).any(|r| {
        r.is_kind(SOLDER_MASK_EXPANSION)
            && r.enabled()
            && (r.tenting() != [None, None] || !r.tenting_unread().is_empty())
    });
    let differs = (following.iter())
        .any(|p| pad_tenting(p, board) != [p.common.tent_top, p.common.tent_bottom]);
    let tented = (following.iter()).any(|p| p.common.tent_top || p.common.tent_bottom);
    let count = following.len();
    let matters = why == "unread" || saved || differs || tented;
    if count == 0 || !matters {
        return;
    }
    report.warn_detail(
        "pcb.rule_tenting_unused",
        format!(
            "{count} pad(s) follow the solder mask rule, but which rule covers them is not known ({why}); each keeps its own tenting, which may not be its rule's"
        ),
        serde_json::json!({ "why": why, "count": count }),
    );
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

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    /// `doc` with the solder mask rules `rules` (field text after the
    /// kind), the rules stream `unread` or not.
    fn with_rules(mut doc: PcbDoc, rules: &[&str], unread: bool) -> PcbDoc {
        doc.rules = Rules {
            rules: (rules.iter())
                .map(|more| Rule {
                    number: 13,
                    params: Params::parse(
                        format!("|RULEKIND=SolderMaskExpansion|ENABLED=TRUE{more}").as_bytes(),
                    ),
                })
                .collect(),
            unread,
            error: None,
        };
        doc
    }

    /// A narrower rule above the board-wide one: which rule covers the pad
    /// is not known, so a following pad keeps its own bits (open here),
    /// reported once.
    #[test]
    fn on_a_scoped_board_a_rule_pad_keeps_its_bits() {
        let doc = with_rules(
            tent_board(Layer::TOP, 1, [false, false], ""),
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil|ISTENTINGTOP=TRUE",
                // No pad fact answers it (#50): the pad's rule is not known.
                "|SCOPE1EXPRESSION=InNetClass('X')|PRIORITY=1|EXPANSION=0mil|ISTENTINGTOP=FALSE",
            ],
            false,
        );
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste", "TopSolderMask"]);
        let unused: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.rule_tenting_unused")
            .collect();
        assert_eq!(unused.len(), 1, "{:?}", codes(&report));
        assert_eq!(unused[0].detail["why"], "scoped");
        assert_eq!(unused[0].detail["count"], 1);
    }

    /// A narrower rule saves "not tented", the board-wide one saves no
    /// tenting, and a following pad's bit tents it: the pad stays tented by
    /// its bit, which the narrower rule may open, so it is reported.
    #[test]
    fn a_scoped_untenting_rule_over_a_tented_bit_is_reported() {
        let doc = with_rules(
            tent_board(Layer::TOP, 1, [true, false], ""),
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil",
                "|SCOPE1EXPRESSION=InNetClass('X')|PRIORITY=1|EXPANSION=0mil|ISTENTINGTOP=FALSE",
            ],
            false,
        );
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        let unused: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.rule_tenting_unused")
            .collect();
        assert_eq!(unused.len(), 1, "{:?}", codes(&report));
        assert_eq!(unused[0].detail["why"], "scoped");
    }

    /// Rules that do not read whole: a following pad keeps its own bits
    /// (tented here), reported once.
    #[test]
    fn when_the_rules_do_not_read_a_rule_pad_keeps_its_bits() {
        let doc = with_rules(
            tent_board(Layer::TOP, 1, [true, false], ""),
            &["|SCOPE1EXPRESSION=All|PRIORITY=1|EXPANSION=0mil|ISTENTINGTOP=FALSE"],
            true,
        );
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        assert!(codes(&report).contains(&"pcb.rule_tenting_unused"));
    }

    /// Only the board-wide rule's value does not read: the rule that covers
    /// the pads is still known, so its tenting applies and nothing says it
    /// is unused.
    #[test]
    fn a_rule_whose_value_does_not_read_still_gives_its_tenting() {
        let doc = with_rules(
            tent_board(Layer::TOP, 1, [false, false], ""),
            &["|SCOPE1EXPRESSION=All|PRIORITY=1|EXPANSION=wide|ISTENTINGTOP=TRUE"],
            false,
        );
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        assert!(codes(&report).contains(&"pcb.mask_rule_unread"));
        assert!(!codes(&report).contains(&"pcb.rule_tenting_unused"));
    }

    /// A narrower rule whose tenting field does not read may tent the pads
    /// it covers, so the board-wide rule's tenting not being used is said.
    #[test]
    fn a_narrower_rule_with_an_unread_tenting_field_is_reported() {
        let doc = with_rules(
            tent_board(Layer::TOP, 1, [false, false], ""),
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil",
                "|SCOPE1EXPRESSION=InNetClass('X')|PRIORITY=1|EXPANSION=0mil|ISTENTINGTOP=maybe",
            ],
            false,
        );
        let (_, report) = converted(&doc);
        assert!(codes(&report).contains(&"pcb.rule_tenting_unused"));
    }

    /// #50: a pad whose narrower rule is known takes that rule's tenting:
    /// the IsPad rule untents the top the All rule tents, and tents it in
    /// the other case; a tenting field of the chosen rule that does not
    /// read is said, and leaves the pad its bits.
    #[test]
    fn a_pad_takes_the_tenting_of_the_rule_that_covers_it() {
        let scoped = |all: &str, pad: &str| {
            let doc = with_rules(
                tent_board(Layer::TOP, 1, [false, false], ""),
                &[
                    &format!("|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil{all}"),
                    &format!("|NAME=Pads|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=0mil{pad}"),
                ],
                false,
            );
            converted(&doc)
        };
        let (board, report) = scoped("|ISTENTINGTOP=TRUE", "|ISTENTINGTOP=FALSE");
        assert_eq!(layers(&board), ["TopCopper", "TopPaste", "TopSolderMask"]);
        assert!(!codes(&report).contains(&"pcb.rule_tenting_unused"));
        let (board, _) = scoped("", "|ISTENTINGTOP=TRUE");
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        let (board, report) = scoped("", "|ISTENTINGTOP=maybe");
        assert_eq!(layers(&board), ["TopCopper", "TopPaste", "TopSolderMask"]);
        let unread = (report.items().iter())
            .find(|i| i.code == "pcb.mask_rule_tenting_unread")
            .expect("said");
        assert_eq!(unread.detail["scoped_rule"], "Pads");
    }

    /// An empty tenting field saves none: the pad's own bits stand.
    #[test]
    fn an_empty_rule_tenting_field_leaves_the_pad_its_bits() {
        let doc = tent_board(Layer::TOP, 1, [true, false], "|ISTENTINGTOP=");
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        assert!(!codes(&report).contains(&"pcb.mask_rule_tenting_unread"));
        // A value that is not a boolean saves none either, and is named.
        let doc = tent_board(Layer::TOP, 1, [true, false], "|ISTENTINGTOP=maybe");
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        assert!(codes(&report).contains(&"pcb.mask_rule_tenting_unread"));
    }

    /// A drilled pad that follows a tenting rule takes it, and since the
    /// model cannot close a drilled face, each tented face is reported.
    #[test]
    fn a_drilled_rule_pad_taking_the_rule_tenting_is_reported() {
        let mut doc = tent_board(Layer::MULTI_LAYER, 1, [false, false], "|ISTENTINGTOP=TRUE");
        doc.primitives.pads[0].hole = 10.0;
        doc.primitives.pads[0].plated = true;
        assert_eq!(lost(&converted(&doc).1), ["top", "bottom"]);
    }

    /// The bottom bit (0x40) tents a bottom pad; a top pad with only the
    /// bottom bit stays open.
    #[test]
    fn each_bit_tents_its_own_face() {
        let doc = tent_board(Layer::BOTTOM, 2, [false, true], "");
        assert_eq!(layers(&converted(&doc).0), ["BottomCopper", "BottomPaste"]);
        let doc = tent_board(Layer::TOP, 2, [false, true], "");
        assert_eq!(
            layers(&converted(&doc).0),
            ["TopCopper", "TopPaste", "TopSolderMask"]
        );
    }

    /// A tented pad that a linked region gives its outline still opens no
    /// mask, and the region line says why.
    #[test]
    fn a_tented_pad_shaped_by_a_region_opens_no_mask() {
        use crate::pcb::tests::{l_around, linked_region, placeholder_pad};
        let mut doc = tent_board(Layer::TOP, 2, [true, false], "");
        placeholder_pad(&mut doc);
        let outline = l_around(doc.primitives.pads[0].position);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline));
        let (board, report) = converted(&doc);
        assert_eq!(layers(&board), ["TopCopper", "TopPaste"]);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&crate::board_areas::REGION_PAD_SHAPE_TENTED));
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
