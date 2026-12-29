//! Which openings a pad keeps. A pad's own paste or solder mask expansion
//! can shrink its opening to nothing (`docs/FORMAT_NOTES.md`, "Pad mask and
//! paste expansion"); library footprints and board pads decide it here and
//! report it the same way.

use altium_format::pcb as apcb;
use altium_format::sch::Pt;
use signex_types::format::parse_pcb_layer;
use signex_types::pcb::{Footprint, Pad, PcbBoard};
use signex_types::pcb_layer::{BoardSide, CopperLayer, TechnicalLayer};
use signex_types::pcb_pad_mask::MaskKind;

use crate::report::Report;
use crate::units::mm;

/// Said for a pad that has no paste opening in the source but that Signex
/// still opens paste on (#152); the reason goes in the detail
/// (`PASTE_OPENED_WHY`).
pub(crate) const PASTE_OPENED: &str =
    "has no paste opening in the source, but Signex opens paste on it";

/// Why Signex opens it: the detail `why` of `PASTE_OPENED`.
pub(crate) const PASTE_OPENED_WHY: &str = "the pad lists no paste layer of its own, \
     so it takes its type's openings, and its paste value leaves an opening there";

/// The report codes one caller writes: library footprints or boards.
pub(crate) struct OpeningCodes {
    pub(crate) paste_removed: &'static str,
    pub(crate) mask_removed: &'static str,
}

pub(crate) const LIBRARY_CODES: OpeningCodes = OpeningCodes {
    paste_removed: "footprint.pad_paste_removed",
    mask_removed: "footprint.pad_mask_removed",
};

pub(crate) const BOARD_CODES: OpeningCodes = OpeningCodes {
    paste_removed: "pcb.pad_paste_removed",
    mask_removed: "pcb.pad_mask_removed",
};

/// The mode byte of a pad on its own mask or paste settings (Manual).
pub(crate) const MODE_OWN: u8 = 2;

/// Whether a pad whose mask or paste mode byte is `mode` takes the board's
/// rule for it: any byte but 2, a missing one too (a mode above 2 is read
/// as following the rule, `board_mask::report_modes`).
pub(crate) fn takes_rule(mode: Option<u8>) -> bool {
    mode != Some(MODE_OWN)
}

/// The openings a pad keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Openings {
    pub(crate) paste: bool,
    pub(crate) mask: bool,
}

/// The openings of pad `p` with copper `size` (mils). Only a `surface`
/// pad (no hole) has paste. An opening the pad's own expansion takes away
/// is reported for each pad, then merged into one line per footprint
/// (`crate::pad_lines`): the reading of the mode bytes is only partly
/// proven.
pub(crate) fn openings(
    p: &apcb::Pad,
    size: Pt,
    surface: bool,
    codes: &OpeningCodes,
    report: &mut Report,
) -> Openings {
    let open = decide(p, size, surface);
    report_removed(p, open, surface, None, Saved::default(), codes, report);
    open
}

/// Which of a board pad's expansions are the value it saved from the
/// board's rules (`board_mask::with_rule_cache`) rather than its own.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Saved {
    pub(crate) paste: bool,
    pub(crate) mask: bool,
    /// The file's top and bottom solder mask values of a pad whose mask is
    /// measured from its hole and held (#47): its own value is the disk's,
    /// and its faces are reported from these (`board_hole_mask`).
    pub(crate) from_hole: Option<[f64; 2]>,
}

/// As [`openings`], without the report: for a board pad whose copper may
/// still change (a region can give it its shape), reported once it is
/// final.
pub(crate) fn decide(p: &apcb::Pad, size: Pt, surface: bool) -> Openings {
    Openings {
        paste: surface && !p.paste_removed(size),
        mask: !p.mask_removed(size),
    }
}

/// Report each opening of `open` that pad `p`'s expansion took away: its
/// own, or the one it saved from the rules where `saved` says so; on
/// `face` alone when one is named (a drilled pad's faces are judged
/// apart).
pub(crate) fn report_removed(
    p: &apcb::Pad,
    open: Openings,
    surface: bool,
    face: Option<&str>,
    saved: Saved,
    codes: &OpeningCodes,
    report: &mut Report,
) {
    let Openings { paste, mask } = open;
    for (gone, value, from_rules, what, code) in [
        (
            surface && !paste,
            p.paste_expansion,
            saved.paste,
            "paste",
            codes.paste_removed,
        ),
        (
            // A held mask measured from the hole is said from the file's
            // values (`board_hole_mask`, #47).
            !mask && !p.mask_from_hole,
            p.mask_expansion,
            saved.mask,
            "solder mask",
            codes.mask_removed,
        ),
    ] {
        if gone && let Some(e) = value {
            let on = face
                .map(|f| format!(" on its {f} face"))
                .unwrap_or_default();
            let mut detail = serde_json::json!({ "pad": p.name, "expansion_mm": mm(e) });
            if let Some(f) = face {
                detail["face"] = f.into();
            }
            let source = if from_rules {
                detail["from_rules"] = true.into();
                format!("the {what} expansion it saved from the board's rules")
            } else {
                format!("its own {what} expansion")
            };
            report.warn_detail(
                code,
                format!(
                    "pad {} has no {what} opening{on}: {source} is {} mm",
                    p.name,
                    mm(e)
                ),
                detail,
            );
        }
    }
}

/// Whether Signex opens paste on board pad `pad` of `fp`: on a face
/// `Pad::opening_layers` names (the layers it lists, or its type's
/// default when it lists none) where `pcb_geom::pad_openings_on` leaves a
/// piece, the two steps the fabrication images read
/// (`signex_drc::grown_openings`).
pub(crate) fn signex_opens_paste(board: &PcbBoard, fp: &Footprint, pad: &Pad) -> bool {
    let side = match parse_pcb_layer(&fp.layer).and_then(|l| l.side()) {
        Some(BoardSide::Bottom) => BoardSide::Bottom,
        _ => BoardSide::Top,
    };
    let faces = pad.opening_layers(side);
    [
        (TechnicalLayer::PasteTop, CopperLayer::Top),
        (TechnicalLayer::PasteBottom, CopperLayer::Bottom),
    ]
    .into_iter()
    .any(|(layer, copper)| {
        faces.contains(&layer)
            && !pcb_geom::pad_openings_on(board, pad, MaskKind::Paste, copper).is_empty()
    })
}

/// The start of the line a library footprint writes for a pad left with
/// neither opening. A board needs none: the pad's own values keep both
/// closed (`board_mask`).
pub(crate) fn neither_opening(p: &apcb::Pad) -> String {
    format!(
        "pad {} has no solder mask opening (its own expansion removes it) and no paste",
        p.name
    )
}
