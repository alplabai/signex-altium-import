//! A pad whose solder mask is measured from its hole edge (#47): on its
//! own mask settings, the opening is a disk of the hole's diameter plus
//! twice its expansion, whatever the copper. A drilled pad with a round
//! hole and round copper is held: its one own value grows its copper to
//! the top disk, and each face is reported here from the file's values.
//! Any other pad keeps the opening grown from its copper, reported. The
//! mapping is in `docs/CONVERSION.md`, "Pad mask from the hole".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, HoleShape, PadShape as APadShape, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::Pad;
use signex_types::pcb_layer::CopperLayer;

use crate::pad_openings::{BOARD_CODES, LIBRARY_CODES, OpeningCodes, decide};
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

/// How far apart two values may be and still be one.
const SAME: f64 = 1e-9;

/// Whether copper of `shape` and `size` is a circle.
fn round(shape: APadShape, size: Pt) -> bool {
    shape == APadShape::Round && (size.x - size.y).abs() < SAME
}

/// What measuring pad `p`'s mask from its hole gives it.
pub(crate) enum FromHole {
    /// The flag is not set.
    Not,
    /// A round hole in round copper: `p` with the one own value that grows
    /// its top copper to the top disk. It keeps `mask_from_hole` set, so
    /// the opening reports leave its mask to this module.
    Held(Box<apcb::Pad>),
    /// The flag is set, but the board cannot hold the disk, for `why`. The
    /// top disk's diameter in mils, for a pad with a hole.
    Unheld {
        disk: Option<f64>,
        why: &'static str,
    },
}

/// Pad `p`'s expansion on its top and bottom face, as the file has them.
fn face_values(p: &apcb::Pad) -> [f64; 2] {
    let top = p.mask_expansion.unwrap_or(0.0);
    [top, p.mask_expansion_bottom.unwrap_or(top)]
}

/// What pad `p`'s mask measured from its hole gives it. A face's disk is
/// the hole plus twice that face's value; on a circle of diameter `d` the
/// own value `(hole + 2e - d) / 2` grows it to that disk. A pad has one
/// value: it is the top face's, and [`report_held_face`] says what the bottom
/// face then opens.
pub(crate) fn from_hole(p: &apcb::Pad) -> FromHole {
    if !p.mask_from_hole {
        return FromHole::Not;
    }
    let [top, _] = face_values(p);
    let disk = p.hole + 2.0 * top;
    let unheld = |why| FromHole::Unheld {
        disk: Some(disk),
        why,
    };
    if p.hole <= 0.0 {
        return FromHole::Unheld {
            disk: None,
            why: "it has no hole",
        };
    }
    if p.hole_shape != HoleShape::Round {
        return unheld("its hole is not round");
    }
    if !round(p.shape_top, p.size_top) || !round(p.shape_bottom, p.size_bottom) {
        return unheld("its copper is not a circle on both faces");
    }
    FromHole::Held(Box::new(apcb::Pad {
        mask_expansion: Some((disk - p.size_top.x) / 2.0),
        mask_expansion_bottom: None,
        ..p.clone()
    }))
}

/// One face of a held pad, as its report judges it.
struct HeldFace {
    /// The face named in the report; none where one report covers the pad
    /// (a library pad keeps one size and one margin).
    face: Option<&'static str>,
    bottom: bool,
    tented: bool,
    /// The source's copper diameter there, and the one the converted pad
    /// keeps there, in mils.
    source: f64,
    kept: f64,
    /// Whether the converted pad opens that face, as judged where it is
    /// kept (the board's `drilled_faces`, a footprint's on its one size).
    kept_open: bool,
    /// Whether a disk of no size there is reported as the removed mask.
    say_removed: bool,
}

/// Report one face `f` of held pad `held` from the file's face `values`,
/// under `codes` and `area` (`pcb` or `footprint`). The source is judged
/// on its own copper there, the converted pad on the copper it keeps. A
/// disk of no size, where the kept pad closes too, is the removed mask,
/// said as for any drilled pad, tented or not. Otherwise, on a face that
/// is not tented (the source opens nothing there): the one value opening
/// the face to another size (approximated), or open where the source
/// closes it or closed where it opens it (lost).
fn report_held_face(
    held: &apcb::Pad,
    f: HeldFace,
    values: [f64; 2],
    area: &str,
    codes: &OpeningCodes,
    report: &mut Report,
) {
    let name = &held.name;
    let (approximated, lost) = if area == "pcb" {
        ("pcb.pad_mask_from_hole", "pcb.pad_mask_from_hole_lost")
    } else {
        (
            "footprint.pad_mask_from_hole",
            "footprint.pad_mask_from_hole_lost",
        )
    };
    let e = values[usize::from(f.bottom)];
    let disk = held.hole + 2.0 * e;
    let source = apcb::Pad {
        mask_expansion: Some((disk - f.source) / 2.0),
        ..held.clone()
    };
    let source_open = decide(&source, Pt::new(f.source, f.source), false).mask;
    let kept_open = f.kept_open;
    let opened = f.kept + 2.0 * held.mask_expansion.unwrap_or(0.0);
    let on = (f.face.map(|x| format!(" on its {x} face"))).unwrap_or_default();
    let mut detail = serde_json::json!({ "pad": name, "disk_mm": mm(disk) });
    if let Some(face) = f.face {
        detail["face"] = face.into();
    }
    match (source_open, kept_open) {
        (false, false) if f.say_removed => {
            detail["expansion_mm"] = mm(e).into();
            detail["from_hole"] = true.into();
            report.warn_detail(
                codes.mask_removed,
                format!(
                    "pad {name} has no solder mask opening{on}: it is measured from its hole edge, and its own expansion of {} mm leaves a disk of no size",
                    mm(e)
                ),
                detail,
            );
        }
        (false, false) => {}
        _ if f.tented => {}
        (true, true) if (opened - disk).abs() < SAME => {}
        (true, true) => {
            let why = if f.bottom && (values[0] - values[1]).abs() >= SAME {
                "its separate bottom value"
            } else {
                "the copper it keeps there being of another size"
            };
            detail["opened_mm"] = mm(opened).into();
            detail["why"] = why.into();
            report.warn_detail(
                approximated,
                format!(
                    "pad {name}: its solder mask is measured from its hole edge, a disk of {} mm{on}, but a pad has one value, so with {why} it opens {} mm",
                    mm(disk),
                    mm(opened)
                ),
                detail,
            );
        }
        (source_open, _) => {
            let outcome = if source_open { "closed" } else { "opened" };
            detail["outcome"] = outcome.into();
            report.warn_detail(
                lost,
                format!(
                    "pad {name}: its solder mask is measured from its hole edge, a disk of {} mm{on}, but a pad has one value, which leaves it {outcome}",
                    mm(disk)
                ),
                detail,
            );
        }
    }
}

/// Report face `face` (`bottom` or top; `tented` there; `kept_open` as
/// `drilled_faces` judged it) of held board pad `held`, which became
/// `out`, from the file's face `values`: called with the board's mask
/// reports, so a face a custom mask shape owns (#45) is never said here.
pub(crate) fn report_board_held_face(
    held: &apcb::Pad,
    out: &Pad,
    (face, bottom, tented, kept_open): (&'static str, bool, bool, bool),
    values: [f64; 2],
    report: &mut Report,
) {
    let (layer, source) = if bottom {
        (CopperLayer::Bottom, held.size_bottom.x)
    } else {
        (CopperLayer::Top, held.size_top.x)
    };
    let f = HeldFace {
        face: Some(face),
        bottom,
        tented,
        source,
        kept: out.size_on(layer).x / MM_PER_MIL,
        kept_open,
        say_removed: true,
    };
    report_held_face(held, f, values, "pcb", &BOARD_CODES, report);
}

/// Report a pad whose mask measured from its hole is not held, for `why`,
/// under `area` (`pcb` or `footprint`).
fn report_unheld(p: &apcb::Pad, area: &str, disk: Option<f64>, why: &str, report: &mut Report) {
    let code = if area == "pcb" {
        "pcb.pad_mask_from_hole"
    } else {
        "footprint.pad_mask_from_hole"
    };
    let mut detail = serde_json::json!({ "pad": p.name, "why": why });
    let of = match disk {
        Some(d) => {
            detail["disk_mm"] = mm(d).into();
            format!(" (a disk of {} mm)", mm(d))
        }
        None => String::new(),
    };
    report.warn_detail(
        code,
        format!(
            "pad {}: its solder mask is measured from its hole edge{of}, but {why}, so its opening stays grown from its copper",
            p.name
        ),
        detail,
    );
}

/// Give each board pad whose mask is measured from its hole the value that
/// holds it, or report it and clear its flag; the pads are copied only when
/// one is flagged. The held pads by index, with the file's face values:
/// their faces are reported with the board's mask reports
/// ([`report_board_held_face`]), once the drawn faces are known.
pub(crate) fn take_hole_masks(
    doc: &mut Cow<'_, PcbDoc>,
    report: &mut Report,
) -> Vec<(usize, [f64; 2])> {
    let mut held_pads = Vec::new();
    if !doc.primitives.pads.iter().any(|p| p.mask_from_hole) {
        return held_pads;
    }
    for (i, p) in doc.to_mut().primitives.pads.iter_mut().enumerate() {
        match from_hole(p) {
            FromHole::Not => {}
            FromHole::Held(held) => {
                held_pads.push((i, face_values(p)));
                *p = *held;
            }
            FromHole::Unheld { disk, why } => {
                report_unheld(p, "pcb", disk, why, report);
                p.mask_from_hole = false;
            }
        }
    }
    held_pads
}

/// Library pad `p` with its mask measured from its hole held, or with that
/// reported and its flag cleared. A footprint pad keeps one size, the top
/// one, and one margin: a disk of no size is said once, with no face, as
/// for any drilled library pad; the bottom face is said only where it
/// differs.
pub(crate) fn library_hole_mask<'a>(p: &'a apcb::Pad, report: &mut Report) -> Cow<'a, apcb::Pad> {
    match from_hole(p) {
        FromHole::Not => Cow::Borrowed(p),
        FromHole::Held(held) => {
            let faces = [
                (None, false, p.common.tent_top, p.size_top.x),
                (Some("bottom"), true, p.common.tent_bottom, p.size_bottom.x),
            ];
            for (face, bottom, tented, source) in faces {
                let f = HeldFace {
                    face,
                    bottom,
                    tented,
                    source,
                    kept: p.size_top.x,
                    // The footprint pad's one size, judged here.
                    kept_open: decide(&held, Pt::new(p.size_top.x, p.size_top.x), false).mask,
                    say_removed: !bottom,
                };
                let values = face_values(p);
                report_held_face(&held, f, values, "footprint", &LIBRARY_CODES, report);
            }
            Cow::Owned(*held)
        }
        FromHole::Unheld { disk, why } => {
            report_unheld(p, "footprint", disk, why, report);
            Cow::Owned(apcb::Pad {
                mask_from_hole: false,
                ..p.clone()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::pcb::Layer;
    use signex_types::pcb_pad_mask::MaskValue;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    /// A drilled pad, `w` x `h` mil, hole 30 mil, `shape`, mask mode
    /// `mode` with `e` mil, its mask measured from the hole.
    fn board(shape: APadShape, w: f64, h: f64, mode: u8, e: f64) -> PcbDoc {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        let p = &mut doc.primitives.pads[0];
        (p.hole, p.plated) = (30.0, true);
        (p.shape_top, p.shape_bottom) = (shape, shape);
        (p.size_top, p.size_bottom) = (Pt::new(w, h), Pt::new(w, h));
        p.mask_mode = Some(mode);
        // As the reader gives them: both only on the pad's own settings.
        let own = mode == 2;
        p.mask_expansion = own.then_some(e);
        p.mask_from_hole = own;
        doc
    }

    fn converted(doc: &PcbDoc) -> (Pad, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board.footprints[0].pads[0].clone(), report)
    }

    fn of<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
        (report.items().iter()).filter(|i| i.code == code).collect()
    }

    /// A round 60 mil pad, hole 30 mil, +2 mil: the disk is 34 mil, so its
    /// own value is (30 + 4 - 60) / 2 = -13 mil, and nothing is reported.
    #[test]
    fn a_round_pad_holds_the_disk_exactly() {
        let (pad, report) = converted(&board(APadShape::Round, 60.0, 60.0, 2, 2.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(-13.0) }));
        assert!(of(&report, "pcb.pad_mask_from_hole").is_empty());
        assert!(of(&report, "pcb.pad_mask_removed").is_empty());
    }

    /// A rectangle keeps the opening grown from its copper, reported with
    /// the disk's diameter and why.
    #[test]
    fn a_rectangular_pad_is_reported() {
        let (pad, report) = converted(&board(APadShape::Rect, 60.0, 60.0, 2, 2.0));
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(2.0) }));
        let items = of(&report, "pcb.pad_mask_from_hole");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["disk_mm"], mm(34.0));
        let why = "its copper is not a circle on both faces";
        assert_eq!(items[0].detail["why"], why);
    }

    /// A slot or a square hole is no disk: round copper keeps its own value,
    /// reported.
    #[test]
    fn a_pad_whose_hole_is_not_round_is_reported() {
        for shape in [HoleShape::Slot, HoleShape::Square] {
            let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
            doc.primitives.pads[0].hole_shape = shape;
            let (pad, report) = converted(&doc);
            assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(2.0) }));
            let items = of(&report, "pcb.pad_mask_from_hole");
            assert_eq!(items.len(), 1, "{shape:?}");
            assert_eq!(items[0].detail["why"], "its hole is not round");
        }
    }

    /// Under the rule the flag is ignored (the reader gives it only on a
    /// pad's own settings): nothing changes, nothing is said.
    #[test]
    fn a_rule_pad_with_the_flag_is_unchanged() {
        let (pad, report) = converted(&board(APadShape::Round, 60.0, 60.0, 1, 2.0));
        assert_eq!(pad.mask.solder, None);
        assert!(of(&report, "pcb.pad_mask_from_hole").is_empty());
    }

    /// A disk of no size (hole 30 mil, -15 mil) closes the opening on each
    /// face, reported once per face with the file's value.
    #[test]
    fn a_pad_whose_disk_closes_opens_nothing() {
        let (_, report) = converted(&board(APadShape::Round, 60.0, 60.0, 2, -15.0));
        let removed = of(&report, "pcb.pad_mask_removed");
        let faces: Vec<&str> = (removed.iter())
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(faces, ["top", "bottom"]);
        let file_value = |i: &&crate::report::Item| i.detail["expansion_mm"] == mm(-15.0);
        assert!(removed.iter().all(file_value));
    }

    /// A separate bottom value (+5 mil) gives the bottom a 40 mil disk; the
    /// one value (-13 mil) opens 34 mil there: reported here, from the
    /// file's values, and not as a separate bottom value.
    #[test]
    fn a_separate_bottom_disk_is_reported_from_the_file_values() {
        let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
        doc.primitives.pads[0].mask_expansion_bottom = Some(5.0);
        let (pad, report) = converted(&doc);
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(-13.0) }));
        let items = of(&report, "pcb.pad_mask_from_hole");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["face"], "bottom");
        assert_eq!(items[0].detail["disk_mm"], mm(40.0));
        assert_eq!(items[0].detail["opened_mm"], mm(34.0));
        assert_eq!(items[0].detail["why"], "its separate bottom value");
        assert!(of(&report, "pcb.pad_mask_bottom_unheld").is_empty());
    }

    /// With no separate bottom value, 50 mil bottom copper under 60 mil top
    /// copper opens 24 mil for its 34 mil disk: said with its own reason.
    #[test]
    fn a_bottom_of_another_size_is_reported_as_such() {
        let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
        doc.primitives.pads[0].size_bottom = Pt::new(50.0, 50.0);
        // A simple pad has its top size everywhere (#161).
        doc.primitives.pads[0].stack_mode = apcb::PadStackMode::TopMiddleBottom;
        let (_, report) = converted(&doc);
        let items = of(&report, "pcb.pad_mask_from_hole");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["opened_mm"], mm(24.0));
        let why = "the copper it keeps there being of another size";
        assert_eq!(items[0].detail["why"], why);
        assert!(of(&report, "pcb.pad_mask_bottom_unheld").is_empty());
    }

    /// A bottom value whose disk closes (-16 mil on a 30 mil hole) where the
    /// one value opens 34 mil: lost, opened.
    #[test]
    fn a_closed_bottom_disk_the_board_opens_is_lost() {
        let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
        doc.primitives.pads[0].mask_expansion_bottom = Some(-16.0);
        let (_, report) = converted(&doc);
        let lost = of(&report, "pcb.pad_mask_from_hole_lost");
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].detail["outcome"], "opened");
    }

    /// A surface pad with the flag has no hole: reported, its opening grown
    /// from its copper, and no disk named.
    #[test]
    fn a_surface_pad_with_the_flag_is_reported() {
        let mut doc = board(APadShape::Round, 60.0, 60.0, 2, 2.0);
        let p = &mut doc.primitives.pads[0];
        (p.hole, p.common.layer) = (0.0, Layer::TOP);
        let (_, report) = converted(&doc);
        let items = of(&report, "pcb.pad_mask_from_hole");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["why"], "it has no hole");
        assert!(items[0].detail.get("disk_mm").is_none());
    }
}
