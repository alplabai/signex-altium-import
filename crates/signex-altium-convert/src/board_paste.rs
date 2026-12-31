//! The board-wide paste rule's other sizings (#43): no paste (`USEPASTE`
//! false, or an expansion at or below the no-paste sentinel) and percent
//! sizing (`PERCENT`). A pad that follows the rule takes them as its own:
//! no paste as the sentinel, which removes its paste layer; a percent as
//! a length worked out from its copper ([`crate::paste_percent`]). Only
//! the board-wide rule the conversion picks applies, and only where it is
//! the one that covers the pads. The mapping is in `docs/CONVERSION.md`,
//! "PCB".

use altium_format::pcb::{self as apcb, Layer, PadShape as APadShape, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule};
use signex_types::pcb::{Pad, PadShape, PcbBoard};
use signex_types::pcb_pad_mask::MaskValue;

use crate::board_areas::PlacedPads;
use crate::octagon::is_board_octagon;
use crate::pad_openings::takes_rule;
use crate::paste_percent::{Land, axis_growth};
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

/// The paste value a pad closed by the rule takes as its own, mils: the
/// value pads under paste regions carry (`docs/FORMAT_NOTES.md`).
pub(crate) const NO_PASTE_MILS: f64 = -99999.0;

/// [`NO_PASTE_MILS`] as a pad's own value, so an opening the pad no longer
/// lists stays closed.
pub(crate) fn no_paste_value() -> MaskValue {
    MaskValue::Length {
        mm: mm(NO_PASTE_MILS),
    }
}

/// A rule expansion at or below this many mils (-1000 mm) gives no paste:
/// both forms of the no-paste value read so far (-99999 mil and -1000 mm)
/// are at or below it, and no real expansion is that negative.
const NO_PASTE_AT_MILS: f64 = -1000.0 / MM_PER_MIL;

/// How far above [`NO_PASTE_AT_MILS`] a value still counts, for -1000 mm
/// read back through mils.
/// A value set in mm is saved in whole 1/10000 mil, so -1000 mm reads back
/// as -39370.0787 mil, about 4e-5 mil above the threshold; -999 mm is
/// 39 mil away.
const NO_PASTE_TOLERANCE_MILS: f64 = 1e-3;

/// Whether a rule expansion of `mils` gives no paste.
pub(crate) fn is_no_paste(mils: f64) -> bool {
    mils <= NO_PASTE_AT_MILS + NO_PASTE_TOLERANCE_MILS
}

/// Units of the file's coordinates per mil.
const UNITS_PER_MIL: f64 = 10_000.0;

/// How the board-wide paste rule sizes the openings of the pads it
/// covers.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum PasteSizing {
    /// By its expansion, the board's value.
    #[default]
    Expansion,
    /// No paste at all.
    NoPaste,
    /// Area times `1 + p / 100`.
    Percent(f64),
}

impl PasteSizing {
    /// How `rule`, a paste rule, sizes: no paste when `USEPASTE` is false
    /// or its expansion is at or below the sentinel, else by its percent
    /// when it has one that reads, else by its expansion.
    pub(crate) fn of(rule: &Rule) -> Self {
        let sentinel = rule.expansion_mils().is_some_and(is_no_paste);
        match (rule.uses_paste(), rule.percent()) {
            (Some(false), _) => PasteSizing::NoPaste,
            _ if sentinel => PasteSizing::NoPaste,
            (_, Some(p)) if p <= -100.0 => PasteSizing::NoPaste,
            (_, Some(p)) => PasteSizing::Percent(p),
            _ => PasteSizing::Expansion,
        }
    }
}

/// Whether pad `p` follows the paste rule and can take paste: a surface
/// pad not on its own paste settings.
fn follows(p: &apcb::Pad) -> bool {
    p.hole <= 0.0 && takes_rule(p.paste_mode)
}

/// The pads of `pads` that the no-paste rule `sizing` closes: each gets
/// the sentinel as its own paste value, so it lists no paste layer.
/// Returns, for each pad, whether it was closed so.
pub(crate) fn take_no_paste(pads: &mut [apcb::Pad], sizing: PasteSizing) -> Vec<bool> {
    pads.iter_mut()
        .map(|p| {
            let close = closes(p, sizing);
            if close {
                p.paste_expansion = Some(NO_PASTE_MILS);
            }
            close
        })
        .collect()
}

/// Whether the rule `sizing` closes pad `p`'s paste: a pad that follows a
/// no-paste rule, or a percent rule whose shrink closes its copper once
/// rounded (judged on its source shape, before the conversion's reports
/// see it).
pub(crate) fn closes(p: &apcb::Pad, sizing: PasteSizing) -> bool {
    if !follows(p) {
        return false;
    }
    match sizing {
        PasteSizing::NoPaste => true,
        PasteSizing::Percent(pct) => {
            let (land, w, h) = source_land(p);
            percent_side_mils(land, w, h, pct).is_none()
        }
        PasteSizing::Expansion => false,
    }
}

/// Whether the rule `sizing` closes any pad of `pads`.
pub(crate) fn closes_any(pads: &[apcb::Pad], sizing: PasteSizing) -> bool {
    pads.iter().any(|p| closes(p, sizing))
}

/// Report a pad the board's paste rule gives no paste (#43).
pub(crate) fn report_no_paste_by_rule(p: &apcb::Pad, report: &mut Report) {
    report.warn_detail(
        "pcb.pad_paste_removed",
        format!(
            "pad {} has no paste opening: the board's paste rule gives the pads it covers none",
            p.name
        ),
        serde_json::json!({ "pad": p.name, "from_paste_rule": true }),
    );
}

/// Report once that the board-wide paste rule's no-paste or percent
/// sizing is not used: narrower paste rules apply (`why` is `scoped`) or
/// the rules do not read (`unread`), so which rule covers a pad is not
/// known; each following pad keeps its saved or the board's value (as
/// for the expansion, `board_mask::with_rule_cache`). Said wherever it
/// can matter: with a rules stream that does not read whole, whenever a
/// pad follows the rule (the rules cut off are not seen); otherwise (a
/// narrower rule, or a value that does not read) when an enabled paste
/// rule of `doc` sizes otherwise than by its expansion. Only the pads
/// `only` names are counted: with narrower rules, those whose rule is not
/// known (#50).
pub(crate) fn report_paste_rule_unused(
    doc: &PcbDoc,
    why: &str,
    only: &dyn Fn(usize) -> bool,
    report: &mut Report,
) {
    let pads = doc.primitives.pads.iter().enumerate();
    let count = pads.filter(|(i, p)| only(*i) && follows(p)).count();
    let sized = (doc.rules.rules.iter()).any(|r| {
        r.is_kind(PASTE_MASK_EXPANSION)
            && r.enabled()
            && PasteSizing::of(r) != PasteSizing::Expansion
    });
    if count == 0 || !(doc.rules.unread || sized) {
        return;
    }
    report.warn_detail(
        "pcb.paste_rule_unused",
        format!(
            "{count} pad(s) follow the paste rule, but which rule covers them is not known ({why}); a no-paste or percent rule is not applied to them: each keeps the paste value it saved from the rules, or else the board's (no expansion for a no-paste or percent rule)"
        ),
        serde_json::json!({ "why": why, "count": count }),
    );
}

/// The copper of board pad `pad` as the percent sizing reads it, with its
/// sides in mils; `None` for a shape it cannot read (a trapezoid) or one
/// whose opening Signex keeps as its outline (a custom pad other than an
/// octagon).
fn board_land(pad: &Pad) -> Option<(Land, f64, f64)> {
    let (w, h) = (pad.size.x / MM_PER_MIL, pad.size.y / MM_PER_MIL);
    match pad.shape {
        PadShape::Rect => Some((Land::Rect, w, h)),
        PadShape::Oval | PadShape::Circle => Some((Land::Round, w, h)),
        // A Signex ratio is of the short side; the fraction of the
        // shorter half side is twice it.
        PadShape::RoundRect => {
            let f = (2.0 * pad.roundrect_ratio).clamp(0.0, 1.0);
            Some((Land::Rounded(f), w, h))
        }
        PadShape::Custom if is_board_octagon(pad) => Some((Land::Octagon, w, h)),
        PadShape::Custom | PadShape::Trapezoid => None,
    }
}

/// The copper of source pad `p` on its face as the percent sizing reads
/// it, sides in mils.
fn source_land(p: &apcb::Pad) -> (Land, f64, f64) {
    let (size, shape) = if p.common.layer == Layer::BOTTOM {
        (p.size_bottom, p.shape_bottom)
    } else {
        (p.size_top, p.shape_top)
    };
    let land = match shape {
        APadShape::Rect => Land::Rect,
        APadShape::Round => Land::Round,
        APadShape::Octagonal => Land::Octagon,
        APadShape::RoundedRect => {
            let pct = p.corner_pct(p.common.layer == Layer::BOTTOM);
            Land::Rounded(f64::from(pct.min(100)) / 100.0)
        }
    };
    (land, size.x.abs(), size.y.abs())
}

/// The percent sizing of copper `land`, `w` x `h` mils, at percent `p`:
/// the growth per side in mils, rounded to the file's unit (ties to even),
/// or `None` when the opening closes (`p <= -100`, or a shrink that takes
/// half the shorter side once rounded).
fn percent_side_mils(land: Land, w: f64, h: f64, p: f64) -> Option<f64> {
    let units = |v: f64| v * UNITS_PER_MIL;
    let x = axis_growth(land, units(w), units(h), p)?;
    let side = (x / 2.0).round_ties_even() / UNITS_PER_MIL;
    // Judged on the value written: the shorter side, in mm, grown by it.
    (mm(w.min(h)) + 2.0 * mm(side) > 0.0).then_some(side)
}

/// Give each pad of `board` that follows the percent paste rule `sizing`
/// and keeps a paste opening its percent as its own paste value, once
/// regions have given pads their shapes. A pad whose opening Signex keeps
/// as its custom outline (other than an octagon, which `octagon` reports)
/// cannot take it, and a trapezoid is not read: each is reported. A shrink
/// that closes the opening once rounded takes the paste layer away, said
/// as the rule's. Where narrower paste rules apply, each pad is sized by
/// the rule that covers it (#50).
pub(crate) fn apply_paste_percent(
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    sizing: PasteSizing,
    report: &mut Report,
) {
    let pads = &placed.doc.primitives.pads;
    for (i, (src, at)) in pads.iter().zip(&placed.at).enumerate() {
        // Each pad's own rule where narrower rules apply (#50).
        let PasteSizing::Percent(p) = placed.cache.paste_sizing(i, sizing) else {
            continue;
        };
        let Some((slot, k)) = *at else { continue };
        let pad = &mut board.footprints[slot].pads[k];
        if !follows(src) || !pad.layers.iter().any(|l| l.ends_with("Paste")) {
            continue;
        }
        let Some((land, w, h)) = board_land(pad) else {
            let (code, why) = if pad.shape == PadShape::Custom {
                (
                    "pcb.paste_percent_not_carried",
                    "the paste opening stays the copper outline",
                )
            } else {
                (
                    "pcb.paste_percent_unsized",
                    "its shape is not one the percent paste rule is read for; it keeps the board's value",
                )
            };
            report.warn_detail(
                code,
                format!(
                    "pad {}: the percent paste rule is not applied: {why}",
                    src.name
                ),
                serde_json::json!({ "pad": src.name, "percent": p }),
            );
            continue;
        };
        match percent_side_mils(land, w, h, p) {
            Some(side) => {
                let length = MaskValue::Length { mm: mm(side) };
                if length.is_valid() {
                    pad.mask.paste = Some(length);
                }
            }
            // The source shape kept it open (`closes`), the final one does
            // not: closed as the rule's, with the no-paste value as its own
            // so a pad that lists no other opening does not open paste.
            None => {
                pad.layers.retain(|l| !l.ends_with("Paste"));
                pad.mask.paste = Some(no_paste_value());
                report_no_paste_by_rule(src, report);
            }
        }
    }
}

/// Report once the pads that follow a percent or no-paste rule `sizing`
/// whose saved paste value (mode 1, the value the rules gave them at the
/// last save) is not what the conversion gives them: the closed opening,
/// or the percent growth, beyond one rounding step of `mm` (10 nm).
pub(crate) fn report_paste_cache_differs(
    pads: &[apcb::Pad],
    sizing: PasteSizing,
    report: &mut Report,
) {
    let differs = |p: &apcb::Pad| {
        let Some(saved) = p.paste_rule_cache.filter(|_| p.paste_mode == Some(1)) else {
            return false;
        };
        if !follows(p) {
            return false;
        }
        let (land, w, h) = source_land(p);
        let closed_by = |v: f64| w + 2.0 * v <= 0.0 || h + 2.0 * v <= 0.0;
        match sizing {
            PasteSizing::Expansion => false,
            PasteSizing::NoPaste => !closed_by(saved),
            PasteSizing::Percent(pct) => match percent_side_mils(land, w, h, pct) {
                None => !closed_by(saved),
                // In file units: one unit of difference is rounding.
                Some(side) => (saved - side).abs() * UNITS_PER_MIL > 1.0 + 1e-9,
            },
        }
    };
    let names: Vec<&str> = pads
        .iter()
        .filter(|p| differs(p))
        .map(|p| p.name.as_str())
        .collect();
    let Some(first) = names.first() else {
        return;
    };
    report.warn_detail(
        "pcb.paste_rule_cache_differs",
        format!(
            "{} pad(s) saved a paste value from the rules other than the one the board's paste rule gives them now (first: pad {first}); the rule's is used",
            names.len()
        ),
        serde_json::json!({ "count": names.len(), "first": first }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::Params;
    use altium_format::pcb::{Layer, PadShape as APadShape};
    use altium_format::pcb_rules::Rules;
    use altium_format::sch::Pt;

    use crate::paste_percent::Land;
    use crate::pcb::convert;
    use crate::pcb::tests::{l_around, linked_region, one_pad_board};

    const PASTE: &str = "|RULEKIND=PasteMaskExpansion|ENABLED=TRUE";

    /// A one-pad board, the pad `w` x `h` mil and `shape`, under the paste
    /// rules `rules` (fields after the kind), the stream `unread` or not.
    fn board(shape: APadShape, w: f64, h: f64, rules: &[&str], unread: bool) -> PcbDoc {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let pad = &mut doc.primitives.pads[0];
        (pad.shape_top, pad.shape_bottom) = (shape, shape);
        (pad.size_top, pad.size_bottom) = (Pt::new(w, h), Pt::new(w, h));
        pad.paste_mode = Some(1);
        doc.rules = Rules {
            rules: (rules.iter())
                .map(|more| Rule {
                    number: 14,
                    params: Params::parse(format!("{PASTE}{more}").as_bytes()),
                })
                .collect(),
            unread,
            error: None,
        };
        doc
    }

    /// A board-wide rule with `more` fields.
    fn wide(more: &str) -> String {
        format!("|SCOPE1EXPRESSION=All|PRIORITY=1{more}")
    }

    /// A 20 x 40 mil rectangular pad under one board-wide paste rule with
    /// `more` fields.
    fn rect_board(more: &str) -> PcbDoc {
        board(APadShape::Rect, 20.0, 40.0, &[&wide(more)], false)
    }

    fn converted(doc: &PcbDoc) -> (Pad, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board.footprints[0].pads[0].clone(), report)
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    fn has_paste(pad: &Pad) -> bool {
        pad.layers.iter().any(|l| l.ends_with("Paste"))
    }

    /// The pad's own paste length, mm.
    fn paste_mm(pad: &Pad) -> f64 {
        match pad.mask.paste {
            Some(MaskValue::Length { mm }) => mm,
            other => panic!("{other:?}"),
        }
    }

    /// `USEPASTE=FALSE` gives a following pad no paste, said as the
    /// rule's; a pad on its own paste settings keeps its paste.
    #[test]
    fn a_rule_without_paste_closes_following_pads() {
        let doc = rect_board("|EXPANSION=0mil|USEPASTE=FALSE");
        let (pad, report) = converted(&doc);
        assert!(!has_paste(&pad));
        let removed: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_paste_removed")
            .collect();
        assert_eq!(removed.len(), 1, "{:?}", codes(&report));
        assert_eq!(removed[0].detail["from_paste_rule"], true);
        // Signex opens no paste on it either: said as info (#152).
        assert_eq!(removed[0].severity, crate::report::Severity::Info);
        assert!(!codes(&report).contains(&"pcb.pad_paste_opened"));
        let mut own = doc.clone();
        own.primitives.pads[0].paste_mode = Some(2);
        assert!(has_paste(&converted(&own).0));
    }

    /// An expansion at the no-paste sentinel gives no paste.
    #[test]
    fn the_sentinel_expansion_closes_following_pads() {
        let doc = rect_board("|EXPANSION=-99999mil");
        assert!(!has_paste(&converted(&doc).0));
    }

    /// Each shape's percent opening, grown by the pad's new value on each
    /// side, has `k` times its copper's area, within the rounding.
    #[test]
    fn a_percent_rule_sizes_each_shape_by_area() {
        let cases = [
            (APadShape::Rect, 20.0, 40.0, Land::Rect),
            (APadShape::Round, 20.0, 40.0, Land::Round),
            (APadShape::Round, 30.0, 30.0, Land::Round),
            (APadShape::Octagonal, 20.0, 40.0, Land::Octagon),
        ];
        for (shape, w, h, land) in cases {
            for p in [25.0, -30.0] {
                let rule = wide(&format!("|EXPANSION=0mil|PERCENT={p}"));
                let (pad, _) = converted(&board(shape, w, h, &[&rule], false));
                let e = paste_mm(&pad);
                let (s, l) = (mm(w.min(h)), mm(w.max(h)));
                let got = land.area(s + 2.0 * e, l + 2.0 * e);
                let want = land.area(s, l) * (1.0 + p / 100.0);
                let off = (got - want).abs();
                assert!(off < 5e-4 * want, "{shape:?} {p}: {got} against {want}");
                assert_eq!(e > 0.0, p > 0.0, "{shape:?} {p}: {e}");
            }
        }
        // Rounded corners at 50 % of the shorter half side.
        let rule = wide("|PERCENT=25");
        let mut doc = board(APadShape::RoundedRect, 20.0, 40.0, &[&rule], false);
        doc.primitives.pads[0].corner_radius_pct = 50;
        let e = paste_mm(&converted(&doc).0);
        let land = Land::Rounded(0.5);
        let got = land.area(mm(20.0) + 2.0 * e, mm(40.0) + 2.0 * e);
        let want = land.area(mm(20.0), mm(40.0)) * 1.25;
        assert!((got - want).abs() < 5e-4 * want, "{got} against {want}");
    }

    /// 25 % on a 20 x 40 mil rectangle: x² + 60x - 200 = 0 gives 3.166 mil
    /// on each axis, 1.583 mil (0.0402 mm) on each side.
    #[test]
    fn a_percent_value_is_the_root_per_side() {
        let doc = board(APadShape::Rect, 20.0, 40.0, &[&wide("|PERCENT=25")], false);
        let e = paste_mm(&converted(&doc).0);
        assert!((e - 0.0402).abs() < 1e-4, "{e}");
    }

    /// -100 % or below closes the opening.
    #[test]
    fn a_percent_of_minus_100_closes_the_opening() {
        for p in ["-100", "-140"] {
            let rule = wide(&format!("|PERCENT={p}"));
            let (pad, _) = converted(&board(APadShape::Rect, 20.0, 40.0, &[&rule], false));
            assert!(!has_paste(&pad), "{p}");
        }
    }

    /// A pad a region shapes keeps its outline as its paste opening, so
    /// the percent cannot be carried: no value is set, and that is
    /// reported pad by pad.
    #[test]
    fn a_region_shaped_pad_does_not_carry_the_percent() {
        let mut doc = board(APadShape::Round, 1.0, 1.0, &[&wide("|PERCENT=25")], false);
        let outline = l_around(doc.primitives.pads[0].position);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline));
        let (pad, report) = converted(&doc);
        assert_eq!(pad.shape, PadShape::Custom);
        assert_eq!(pad.mask.paste, None);
        let lost: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.paste_percent_not_carried")
            .collect();
        assert_eq!(lost.len(), 1, "{:?}", codes(&report));
        assert_eq!(lost[0].detail["percent"], 25.0);
    }

    /// A PERCENT that does not read is named, and the rule sizes by its
    /// expansion.
    #[test]
    fn an_unreadable_percent_is_reported_and_ignored() {
        let doc = rect_board("|EXPANSION=0mil|PERCENT=lots");
        let (pad, report) = converted(&doc);
        assert!(has_paste(&pad));
        assert_eq!(pad.mask.paste, None);
        assert!(codes(&report).contains(&"pcb.paste_rule_field_unread"));
    }

    /// Narrower rules, or a stream that does not read: the board-wide
    /// rule's sizing is not applied, and that is reported once.
    #[test]
    fn scoped_and_unread_boards_keep_the_expansion_and_say_so() {
        let scoped = board(
            APadShape::Rect,
            20.0,
            40.0,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|PERCENT=25",
                // No pad fact answers it (#50): the pad's rule is not known.
                "|SCOPE1EXPRESSION=IsTestpoint|PRIORITY=1|EXPANSION=0mil",
            ],
            false,
        );
        let mut unread = rect_board("|USEPASTE=FALSE");
        unread.rules.unread = true;
        for doc in [scoped, unread] {
            let (pad, report) = converted(&doc);
            assert!(has_paste(&pad));
            assert_eq!(pad.mask.paste, None);
            let unused: Vec<&str> = (report.items().iter())
                .filter(|i| i.code == "pcb.paste_rule_unused")
                .map(|i| i.detail["why"].as_str().unwrap_or_default())
                .collect();
            assert_eq!(unused.len(), 1, "{:?}", codes(&report));
        }
    }

    fn converted_board(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    /// Both no-paste forms close the pads, and neither becomes the
    /// board's paste value, which stays no expansion.
    #[test]
    fn both_sentinels_close_the_pads_and_leave_the_board_value_zero() {
        // -1000 mm as a file saves it, in whole 1/10000 mil, too.
        for expansion in ["-99999mil", "-1000mm", "-39370.0787mil"] {
            let doc = rect_board(&format!("|EXPANSION={expansion}"));
            let (board, _) = converted_board(&doc);
            assert!(!has_paste(&board.footprints[0].pads[0]), "{expansion}");
            let value = board.options.mask_expansion.paste;
            assert_eq!(value, MaskValue::ZERO, "{expansion}");
        }
        // Just above -1000 mm is an expansion, not the sentinel.
        let (board, _) = converted_board(&rect_board("|EXPANSION=-999mm"));
        assert_ne!(board.options.mask_expansion.paste, MaskValue::ZERO);
    }

    /// Under narrower rules a no-paste rule is not applied, as the report
    /// says: the pads keep their paste, on the board's value 0.
    #[test]
    fn a_scoped_no_paste_rule_leaves_the_pads_open() {
        let doc = board(
            APadShape::Rect,
            20.0,
            40.0,
            &[
                "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=-99999mil",
                "|SCOPE1EXPRESSION=IsTestpoint|PRIORITY=1|EXPANSION=0mil",
            ],
            false,
        );
        let (board, report) = converted_board(&doc);
        assert!(has_paste(&board.footprints[0].pads[0]));
        assert_eq!(board.options.mask_expansion.paste, MaskValue::ZERO);
        assert!(codes(&report).contains(&"pcb.paste_rule_unused"));
    }

    /// The paste-only fields of a rule are read for the paste rule alone:
    /// a solder mask rule with the same fields and no expansion is still
    /// a value that does not read.
    #[test]
    fn a_solder_rule_ignores_the_paste_fields() {
        let mut doc = rect_board("|EXPANSION=0mil");
        doc.rules.rules.push(Rule {
            number: 13,
            params: Params::parse(
                b"|RULEKIND=SolderMaskExpansion|ENABLED=TRUE|SCOPE1EXPRESSION=All\
                  |PRIORITY=1|USEPASTE=maybe|PERCENT=25",
            ),
        });
        let mut report = Report::default();
        let rules = crate::board_mask::mask_rule(&doc, &mut report);
        assert!(rules.solder.unread);
        assert_eq!(rules.solder.sizing, PasteSizing::Expansion);
        assert_eq!(codes(&report), ["pcb.mask_rule_unread"]);
    }

    /// A pad's saved paste value (mode 1) is checked against what the
    /// percent or no-paste rule gives it: one step of rounding is the
    /// same, more is reported once with the first pad.
    #[test]
    fn a_saved_paste_value_is_checked_against_the_rule() {
        // 25 % on 20 x 40 mil: 1.5831 mil on each side once rounded.
        let saved = |value: f64, more: &str| {
            let mut doc = rect_board(more);
            doc.primitives.pads[0].paste_rule_cache = Some(value);
            converted_board(&doc).1
        };
        let differs = |report: &Report| {
            (report.items().iter())
                .filter(|i| i.code == "pcb.paste_rule_cache_differs")
                .map(|i| (i.detail["count"].clone(), i.detail["first"].clone()))
                .collect::<Vec<_>>()
        };
        assert!(differs(&saved(1.5831, "|PERCENT=25")).is_empty());
        let got = differs(&saved(4.0, "|PERCENT=25"));
        assert_eq!(got, [(1.into(), "1".into())]);
        assert!(differs(&saved(-99999.0, "|USEPASTE=FALSE")).is_empty());
        assert_eq!(differs(&saved(0.0, "|USEPASTE=FALSE")).len(), 1);
    }

    /// A percent just above -100 whose shrink, once rounded, takes half the
    /// shorter side closes the opening, said as the rule's.
    #[test]
    fn a_shrink_that_rounds_closed_closes_the_opening() {
        let (board, report) = converted_board(&rect_board("|PERCENT=-99.9999999"));
        let pad = &board.footprints[0].pads[0];
        assert!(!has_paste(pad));
        // The no-paste value as its own, as a no-paste rule gives it.
        let closed = MaskValue::Length {
            mm: mm(NO_PASTE_MILS),
        };
        assert_eq!(pad.mask.paste, Some(closed));
        let removed: Vec<&crate::report::Item> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_paste_removed")
            .collect();
        assert_eq!(removed.len(), 1, "{:?}", codes(&report));
        assert_eq!(removed[0].detail["from_paste_rule"], true);
    }

    /// The close is decided before the openings are reported, so a tented
    /// pad left without paste keeps its mask opening and says so (#41).
    #[test]
    fn a_tented_pad_closed_by_a_percent_reports_its_kept_mask() {
        let mut doc = rect_board("|PERCENT=-99.9999999");
        doc.primitives.pads[0].common.tent_top = true;
        doc.primitives.pads[0].mask_mode = Some(2);
        let (board, report) = converted_board(&doc);
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.layers, ["TopCopper", "TopSolderMask"]);
        assert!(codes(&report).contains(&"pcb.pad_tenting_lost"));
        assert!(codes(&report).contains(&"pcb.pad_paste_removed"));
    }

    /// A rule that sizes by its expansion converts as before.
    #[test]
    fn an_expansion_rule_is_unchanged() {
        let doc = rect_board("|EXPANSION=0mil");
        let (pad, report) = converted(&doc);
        assert!(has_paste(&pad));
        assert_eq!(pad.mask.paste, None);
        assert!(!codes(&report).iter().any(|c| c.starts_with("pcb.paste_")));
    }
}
