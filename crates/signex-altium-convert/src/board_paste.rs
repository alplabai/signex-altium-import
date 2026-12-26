//! The board-wide paste rule's other sizings (#43): no paste (`USEPASTE`
//! false, or an expansion at or below the no-paste sentinel) and percent
//! sizing (`PERCENT`). A pad that follows the rule takes them as its own:
//! no paste as the sentinel, which removes its paste layer; a percent as
//! a length worked out from its copper ([`crate::paste_percent`]). Only
//! the board-wide rule the conversion picks applies, and only where it is
//! the one that covers the pads. The mapping is in `docs/CONVERSION.md`,
//! "PCB".

use altium_format::pcb::{self as apcb, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule};
use signex_types::pcb::{Pad, PadShape, PcbBoard, Point};
use signex_types::pcb_pad_mask::MaskValue;

use crate::board_areas::PlacedPads;
use crate::octagon::is_board_octagon;
use crate::paste_percent::{Land, axis_growth, disk_diameter};
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

/// A paste expansion at or below this many mils gives no paste: the
/// value pads under paste regions carry (`docs/FORMAT_NOTES.md`).
pub(crate) const NO_PASTE_MILS: f64 = -99999.0;

/// The mode byte of a pad on its own paste settings.
const MODE_OWN: u8 = 2;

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
        let sentinel = rule.expansion_mils().is_some_and(|e| e <= NO_PASTE_MILS);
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
    p.hole <= 0.0 && p.paste_mode != Some(MODE_OWN)
}

/// The pads of `pads` that the no-paste rule `sizing` closes: each gets
/// the sentinel as its own paste value, so it lists no paste layer.
/// Returns, for each pad, whether it was closed so.
pub(crate) fn take_no_paste(pads: &mut [apcb::Pad], sizing: PasteSizing) -> Vec<bool> {
    let closes = sizing == PasteSizing::NoPaste;
    pads.iter_mut()
        .map(|p| {
            let close = closes && follows(p);
            if close {
                p.paste_expansion = Some(NO_PASTE_MILS);
            }
            close
        })
        .collect()
}

/// Whether the no-paste rule `sizing` closes any pad of `pads`.
pub(crate) fn closes_any(pads: &[apcb::Pad], sizing: PasteSizing) -> bool {
    sizing == PasteSizing::NoPaste && pads.iter().any(follows)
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
/// rule of `doc` sizes otherwise than by its expansion.
pub(crate) fn report_paste_rule_unused(doc: &PcbDoc, why: &str, report: &mut Report) {
    let count = doc.primitives.pads.iter().filter(|p| follows(p)).count();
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
            "{count} pad(s) follow the paste rule, but which rule covers them is not known ({why}); a no-paste or percent rule is not applied to them"
        ),
        serde_json::json!({ "why": why, "count": count }),
    );
}

/// The copper of board pad `pad` as the percent sizing reads it, with its
/// sides in mm; `None` for a shape it cannot read (a trapezoid). A pad of
/// its own outline, other than an octagon, is read as a disk of equal
/// area (`disk` true).
fn land(pad: &Pad) -> Option<(Land, f64, f64, bool)> {
    let (w, h) = (pad.size.x, pad.size.y);
    match pad.shape {
        PadShape::Rect => Some((Land::Rect, w, h, false)),
        PadShape::Oval | PadShape::Circle => Some((Land::Round, w, h, false)),
        // A Signex ratio is of the short side; the fraction of the
        // shorter half side is twice it.
        PadShape::RoundRect => {
            let f = (2.0 * pad.roundrect_ratio).clamp(0.0, 1.0);
            Some((Land::Rounded(f), w, h, false))
        }
        PadShape::Custom if is_board_octagon(pad) => Some((Land::Octagon, w, h, false)),
        PadShape::Custom => {
            let d = disk_diameter(outline_area(&pad.custom_outline));
            Some((Land::Round, d, d, true))
        }
        PadShape::Trapezoid => None,
    }
}

/// The area of `outline` (shoelace).
fn outline_area(outline: &[Point]) -> f64 {
    let n = outline.len();
    let twice: f64 = (0..n)
        .map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    (twice / 2.0).abs()
}

/// The paste expansion, mm, that gives `pad` an opening of `1 + p / 100`
/// times its area, per side, rounded to the file's unit (ties to even);
/// with whether it was read as a disk. `None` for a shape not read.
pub(crate) fn percent_expansion(pad: &Pad, p: f64) -> Option<(f64, bool)> {
    let (land, w, h, disk) = land(pad)?;
    let units = |v: f64| v / MM_PER_MIL * UNITS_PER_MIL;
    let x = axis_growth(land, units(w), units(h), p)?;
    let side = (x / 2.0).round_ties_even();
    Some((mm(side / UNITS_PER_MIL), disk))
}

/// Give each pad of `board` that follows the percent paste rule `sizing`
/// and keeps a paste opening its percent as its own paste value, once
/// regions have given pads their shapes. A pad sized as a disk, or of a
/// shape not read, is reported pad by pad.
pub(crate) fn apply_paste_percent(
    placed: &PlacedPads<'_>,
    board: &mut PcbBoard,
    sizing: PasteSizing,
    report: &mut Report,
) {
    let PasteSizing::Percent(p) = sizing else {
        return;
    };
    let pads = &placed.doc.primitives.pads;
    for (src, at) in pads.iter().zip(&placed.at) {
        let Some((slot, k)) = *at else { continue };
        let pad = &mut board.footprints[slot].pads[k];
        if !follows(src) || !pad.layers.iter().any(|l| l.ends_with("Paste")) {
            continue;
        }
        let Some((value, disk)) = percent_expansion(pad, p) else {
            report.warn_detail(
                "pcb.paste_percent_unsized",
                format!(
                    "pad {}: its shape is not one the percent paste rule is read for; it keeps the board's value",
                    src.name
                ),
                serde_json::json!({ "pad": src.name, "percent": p }),
            );
            continue;
        };
        let length = MaskValue::Length { mm: value };
        if length.is_valid() {
            pad.mask.paste = Some(length);
        }
        if disk {
            report.warn_detail(
                "pcb.paste_percent_disk",
                format!(
                    "pad {}: the percent paste rule is worked out for a disk of its outline's area",
                    src.name
                ),
                serde_json::json!({ "pad": src.name, "percent": p, "expansion_mm": value }),
            );
        }
    }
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

    /// A pad a region shapes is sized as a disk of its outline's area,
    /// reported.
    #[test]
    fn a_region_shaped_pad_is_sized_as_a_disk() {
        let mut doc = board(APadShape::Round, 1.0, 1.0, &[&wide("|PERCENT=25")], false);
        let outline = l_around(doc.primitives.pads[0].position);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline));
        let (pad, report) = converted(&doc);
        assert_eq!(pad.shape, PadShape::Custom);
        assert!(paste_mm(&pad) > 0.0);
        assert!(codes(&report).contains(&"pcb.paste_percent_disk"));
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
                "|SCOPE1EXPRESSION=IsPad|PRIORITY=1|EXPANSION=0mil",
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
