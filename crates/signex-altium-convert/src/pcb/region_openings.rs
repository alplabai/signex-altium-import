//! Solder mask and paste openings over copper regions, fills (#132),
//! tracks and arcs (#34). A region, fill, track or arc opens the mask or
//! paste over its copper only where the board's per-primitive mask records
//! (`ExtendedPrimitiveInformation`) say so; with no record it opens
//! nothing. A region's or fill's opening is a filled drawing on the mask or
//! paste layer, a track's or arc's a line or arc drawing at the opening's
//! width: of its footprint when it has one, else of the board. Mapping:
//! `docs/CONVERSION.md`, "Openings over copper regions and fills".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_primitive_masks::{MaskMode, MaskPrimitive, PrimitiveMask};
use altium_format::sch::Pt;
use pcb_geom::{PointNm, Polygon, hole_free_pieces, mm_to_nm, offset, twice_signed_area};
use signex_types::pcb::{PcbBoard, Point};
use signex_types::pcb_pad_mask::MaskValue;

use super::layers::LayerNames;
use super::line_drawings::{Drawing, arc_drawing, line_drawing};
use super::pour_pieces::{PourLink, pour_link};
use super::region_holes::world_holes;
use super::{Frame, is_keepout, rect_corners};
use crate::board_areas::{board_outline, component_slot, filled_poly};
use crate::board_mask::{BoardRules, KindRule};
use crate::board_paste::PasteSizing;
use crate::report::Report;
use crate::units::{MM_PER_MIL, mm};

/// The solder mask expansion where the board has no solder mask rule.
const SOLDER_DEFAULT_MILS: f64 = 4.0;

/// The most holes times corners one opening is cut over, and all of a
/// board's openings together; past them an opening opens solid over its
/// holes, counted (`holes_filled`).
const MAX_SPLIT_WORK: usize = 1 << 22;
const MAX_BOARD_SPLIT_WORK: usize = 1 << 26;

/// One side of an opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Solder,
    Paste,
}

/// The copper a record opens over: its outline in the source frame, and
/// what it is.
enum Copper<'a> {
    Region(&'a apcb::Region),
    Fill(&'a apcb::Fill),
    Track(&'a apcb::Track),
    Arc(&'a apcb::Arc),
}

impl Copper<'_> {
    fn common(&self) -> &apcb::Common {
        match self {
            Copper::Region(r) => &r.common,
            Copper::Fill(f) => &f.common,
            Copper::Track(t) => &t.common,
            Copper::Arc(a) => &a.common,
        }
    }

    /// Whether it is copper that can take paste: a polygon cutout or a
    /// board cutout never does.
    fn takes_paste(&self) -> bool {
        match self {
            Copper::Region(r) => r.kind == 0 && !r.is_board_cutout(),
            Copper::Fill(_) | Copper::Track(_) | Copper::Arc(_) => true,
        }
    }
}

/// What the board's records did, for the report.
#[derive(Default)]
struct Tally {
    region_openings: usize,
    fill_openings: usize,
    track_openings: usize,
    arc_openings: usize,
    solder: usize,
    paste: usize,
    /// Approximations.
    scoped_rule: usize,
    unread_rule: usize,
    paste_percent: usize,
    manual_unread: usize,
    holes_filled: usize,
    holes_unread: usize,
    manual_unconfirmed: usize,
    /// Holes times corners spent cutting openings into pieces (`grown`).
    split_work: usize,
    /// Not carried.
    no_primitive: usize,
    pad_link_unread: usize,
    outline_not_whole: usize,
    pour_pieces: usize,
    keepouts: usize,
    other_kinds: usize,
    geometry: usize,
    repeated: usize,
}

/// Draw every opening the board's mask records give its top and bottom
/// copper regions, fills, tracks and arcs, and report what is not carried.
pub(super) fn place_region_openings(
    doc: &PcbDoc,
    frame: &Frame,
    rules: &BoardRules,
    names: &LayerNames,
    board: &mut PcbBoard,
    report: &mut Report,
) {
    let mut tally = Tally::default();
    // A primitive opens once: a second record naming it is counted, so a
    // file repeating one record cannot multiply the geometry work. A record
    // whose index does not read names no primitive (counted below).
    let mut seen = std::collections::HashSet::new();
    for rec in &doc.primitive_masks.records {
        if !(rec.solder.opens() || rec.paste.opens()) {
            continue;
        }
        if matches!(
            rec.primitive,
            MaskPrimitive::Region | MaskPrimitive::Fill | MaskPrimitive::Track | MaskPrimitive::Arc
        ) && rec.index.is_some()
            && !seen.insert((rec.primitive.clone(), rec.index))
        {
            tally.repeated += 1;
            continue;
        }
        let Some(copper) = copper_of(doc, rec, &mut tally) else {
            continue;
        };
        let common = copper.common();
        let bottom = match common.layer {
            Layer::TOP => false,
            Layer::BOTTOM => true,
            // Inner layers and layers that are not copper never open.
            _ => continue,
        };
        if is_keepout(common) {
            tally.keepouts += 1;
            continue;
        }
        // A pour's own regions, tracks and arcs: Signex fills it again.
        if !matches!(copper, Copper::Fill(_)) && pour_link(doc, common) == PourLink::Piece {
            tally.pour_pieces += 1;
            continue;
        }
        let slot = component_slot(doc, common.component);
        // A region whose record did not read whole, or a footprint's region
        // with holes: its copper is not carried either (OUTLINE_NOT_WHOLE).
        // A free region's holes are carried, and without them when they did
        // not read (#34); not over an outline that lost a corner.
        let holed = |r: &apcb::Region| (!r.holes.is_empty() || r.holes_unread) && !r.outline_unread;
        let whole = |r: &apcb::Region| !r.outline_lossy || (slot.is_none() && holed(r));
        if matches!(copper, Copper::Region(r) if !whole(r)) {
            tally.outline_not_whole += 1;
            continue;
        }
        for (side, mode) in [(Side::Solder, rec.solder), (Side::Paste, rec.paste)] {
            if side == Side::Paste && !copper.takes_paste() {
                continue;
            }
            let Some(e) = expansion(side, mode, bottom, rules, &mut tally) else {
                continue;
            };
            let layer = match (side, bottom) {
                (Side::Solder, false) => Layer::TOP_SOLDER,
                (Side::Solder, true) => Layer::BOTTOM_SOLDER,
                (Side::Paste, false) => Layer::TOP_PASTE,
                (Side::Paste, true) => Layer::BOTTOM_PASTE,
            };
            let token = names.of(layer);
            let drawn = match copper {
                // A line or arc drawing at the opening's width, round ends
                // as the copper's.
                Copper::Track(t) => stroke_width(t.width, e).is_some_and(|width| {
                    let d = Drawing {
                        slot,
                        layer: token,
                        width,
                    };
                    line_drawing(board, frame, (t.a, t.b), d);
                    true
                }),
                Copper::Arc(a) => stroke_width(a.width, e).is_some_and(|width| {
                    let d = Drawing {
                        slot,
                        layer: token,
                        width,
                    };
                    arc_drawing(board, frame, a, d);
                    true
                }),
                Copper::Region(_) | Copper::Fill(_) => {
                    let Some(pieces) = opening(&copper, e, frame, &mut tally) else {
                        tally.geometry += 1;
                        continue;
                    };
                    let drawn = !pieces.is_empty();
                    for piece in pieces {
                        let token = token.clone();
                        match slot {
                            Some(slot) => {
                                let fp = &mut board.footprints[slot];
                                let g = filled_poly(fp, token, &piece);
                                fp.graphics.push(g);
                            }
                            None => board_outline(token, piece, board, report),
                        }
                    }
                    drawn
                }
            };
            if drawn {
                match side {
                    Side::Solder => tally.solder += 1,
                    Side::Paste => tally.paste += 1,
                }
                match copper {
                    Copper::Region(_) => tally.region_openings += 1,
                    Copper::Fill(_) => tally.fill_openings += 1,
                    Copper::Track(_) => tally.track_openings += 1,
                    Copper::Arc(_) => tally.arc_openings += 1,
                }
                // A track's or arc's own length: the same model as a rule
                // one, not checked against the source's output.
                let stroke = matches!(copper, Copper::Track(_) | Copper::Arc(_));
                if stroke && matches!(mode, MaskMode::Manual(_)) {
                    tally.manual_unconfirmed += 1;
                }
            }
        }
    }
    report_tally(&tally, doc.primitive_masks.cut_short, report);
    report_fill_bytes(doc, report);
}

/// The region, fill, track or arc record `rec` names, or `None` (counted) when it
/// names another kind or no primitive. A region that is a pad's custom
/// shape is opened by its pad and draws nothing here.
fn copper_of<'a>(doc: &'a PcbDoc, rec: &PrimitiveMask, tally: &mut Tally) -> Option<Copper<'a>> {
    let p = &doc.primitives;
    match rec.primitive {
        MaskPrimitive::Region => {
            let Some(r) = rec.index.and_then(|i| p.regions.get(i)) else {
                tally.no_primitive += 1;
                return None;
            };
            match r.pad_record() {
                Ok(None) => Some(Copper::Region(r)),
                Ok(Some(_)) => None,
                // Its copper is dropped too: no opening without it.
                Err(_) => {
                    tally.pad_link_unread += 1;
                    None
                }
            }
        }
        MaskPrimitive::Fill => {
            let Some(f) = rec.index.and_then(|i| p.fills.get(i)) else {
                tally.no_primitive += 1;
                return None;
            };
            Some(Copper::Fill(f))
        }
        MaskPrimitive::Track => {
            let Some(t) = rec.index.and_then(|i| p.tracks.get(i)) else {
                tally.no_primitive += 1;
                return None;
            };
            Some(Copper::Track(t))
        }
        MaskPrimitive::Arc => {
            let Some(a) = rec.index.and_then(|i| p.arcs.get(i)) else {
                tally.no_primitive += 1;
                return None;
            };
            Some(Copper::Arc(a))
        }
        // A polygon's record draws no opening.
        MaskPrimitive::Polygon => None,
        MaskPrimitive::Other(_) => {
            tally.other_kinds += 1;
            None
        }
    }
}

/// The expansion in mils a side opens by, or `None` when it opens nothing.
fn expansion(
    side: Side,
    mode: MaskMode,
    bottom: bool,
    rules: &BoardRules,
    tally: &mut Tally,
) -> Option<f64> {
    match mode {
        MaskMode::None => None,
        MaskMode::Manual(Some(mils)) => Some(mils),
        MaskMode::Manual(None) => {
            tally.manual_unread += 1;
            Some(0.0)
        }
        MaskMode::Rule => {
            let rule = match side {
                Side::Solder => &rules.solder,
                Side::Paste => &rules.paste,
            };
            note_rule(rule, tally);
            match side {
                Side::Solder => {
                    // The bottom takes the rule's separate bottom value
                    // when it keeps one; it copies the top otherwise.
                    let value = match rule.bottom {
                        Some(b) if bottom => b,
                        _ => rule.value,
                    };
                    Some(if rule.ruled {
                        rule_mils(value)
                    } else {
                        SOLDER_DEFAULT_MILS
                    })
                }
                Side::Paste => match rule.sizing {
                    PasteSizing::NoPaste => None,
                    PasteSizing::Percent(_) => {
                        tally.paste_percent += 1;
                        Some(0.0)
                    }
                    PasteSizing::Expansion => Some(if rule.ruled {
                        rule_mils(rule.value)
                    } else {
                        0.0
                    }),
                },
            }
        }
    }
}

/// Count a rule whose board value may not be the one that covers this
/// copper (narrower rules) or that did not read.
fn note_rule(rule: &KindRule, tally: &mut Tally) {
    if rule.scoped {
        tally.scoped_rule += 1;
    }
    if rule.unread {
        tally.unread_rule += 1;
    }
}

/// A rule's value in mils; a percent (no solder rule has one) is 0.
fn rule_mils(value: MaskValue) -> f64 {
    match value {
        MaskValue::Length { mm } => mm / MM_PER_MIL,
        MaskValue::Percent { .. } => 0.0,
    }
}

/// The opening of `copper` grown by `e` mils, as rings in the board frame
/// (without a closing corner); empty when it has no area or shrinks to
/// nothing, `None` when the geometry cannot hold it.
fn opening(
    copper: &Copper<'_>,
    e: f64,
    frame: &Frame,
    tally: &mut Tally,
) -> Option<Vec<Vec<Point>>> {
    match copper {
        Copper::Region(r) => {
            let mut ring: Vec<Point> = r.outline.iter().map(|p| frame.world(*p)).collect();
            if ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            if ring.len() < 3 {
                return Some(Vec::new());
            }
            if r.holes_unread {
                // Its copper is the outline alone (reported there).
                tally.holes_unread += 1;
            }
            let holes = world_holes(r, frame);
            if e == 0.0 && holes.is_empty() {
                return Some(vec![ring]);
            }
            grown(&ring, &holes, e * MM_PER_MIL, tally)
        }
        Copper::Fill(f) => Some(fill_opening(f, e, frame).into_iter().collect()),
        // Drawn as lines and arcs at their width (`stroke_width`).
        Copper::Track(_) | Copper::Arc(_) => Some(Vec::new()),
    }
}

/// A track's or arc's opening width in mm: its width `w` plus twice the
/// expansion `e` (both mils), the same round ends; `None` when that leaves
/// nothing to open.
fn stroke_width(w: f64, e: f64) -> Option<f64> {
    let width = w + 2.0 * e;
    (width.is_finite() && width > 0.0).then(|| mm(width))
}

/// A fill's opening: its rectangle grown by `e` mils on every side, the
/// corners sharp, turned as the fill is. None (no opening, not a loss)
/// when it has no area, or the fill itself has none.
fn fill_opening(f: &apcb::Fill, e: f64, frame: &Frame) -> Option<Vec<Point>> {
    let (w, h) = ((f.b.x - f.a.x).abs(), (f.b.y - f.a.y).abs());
    if w <= 0.0 || h <= 0.0 || w + 2.0 * e <= 0.0 || h + 2.0 * e <= 0.0 {
        return None;
    }
    let lo = Pt::new(f.a.x.min(f.b.x) - e, f.a.y.min(f.b.y) - e);
    let hi = Pt::new(f.a.x.max(f.b.x) + e, f.a.y.max(f.b.y) + e);
    Some(
        rect_corners(lo, hi, f.rotation)
            .into_iter()
            .map(|p| frame.world(p))
            .collect(),
    )
}

/// `ring` less its `holes` (board frame, mm) grown by `by_mm` on every
/// side of each ring with round corners, or shrunk for a negative value.
/// A growth narrows each hole and closes one narrower than twice it. A
/// drawing holds no hole, so a piece left with holes (the region's, or a
/// self-touching outline's) is cut into pieces without one that meet
/// along the cuts and cover it exactly; only where that cannot be done
/// does it open solid over them, counted.
fn grown(
    ring: &[Point],
    holes: &[Vec<Point>],
    by_mm: f64,
    tally: &mut Tally,
) -> Option<Vec<Vec<Point>>> {
    let by = mm_to_nm(by_mm, "opening expansion").ok()?;
    let nm = |ring: &[Point]| {
        (ring.iter())
            .map(|&p| PointNm::from_mm(p, "opening outline"))
            .collect::<Result<Vec<_>, _>>()
            .ok()
    };
    let holes = holes.iter().map(|h| nm(h)).collect::<Option<Vec<_>>>()?;
    let areas = pcb_geom::normalised(vec![Polygon::new(nm(ring)?, holes)]);
    let pieces = if by == 0 { areas } else { offset(&areas, by) };
    // Each cut works over every corner: the holes times the corners bound
    // it, per opening and per board, past which the opening is solid.
    let holes: usize = pieces.iter().map(|p| p.holes.len()).sum();
    let corners: usize = (pieces.iter())
        .map(|p| p.outer.len() + p.holes.iter().map(Vec::len).sum::<usize>())
        .sum();
    let work = holes.saturating_mul(corners);
    let before = covered(&pieces);
    let whole = if holes == 0 {
        pieces
    } else if work <= MAX_SPLIT_WORK && tally.split_work + work <= MAX_BOARD_SPLIT_WORK {
        tally.split_work += work;
        hole_free_pieces(&pieces)
    } else {
        let solid = pieces
            .iter()
            .map(|p| Polygon::new(p.outer.clone(), Vec::new()));
        solid.collect()
    };
    if covered(&whole) > before + before / 1_000_000 + 1_000_000 {
        tally.holes_filled += 1;
    }
    Some(
        (whole.into_iter())
            .map(|piece| piece.outer.into_iter().map(PointNm::to_mm).collect())
            .filter(|ring: &Vec<Point>| ring.len() >= 3)
            .collect(),
    )
}

/// Twice the area `pieces` cover, in square nm: each outer ring less its
/// holes.
fn covered(pieces: &[Polygon]) -> i128 {
    (pieces.iter())
        .map(|p| {
            let holes: i128 = p.holes.iter().map(|h| twice_signed_area(h).abs()).sum();
            twice_signed_area(&p.outer).abs() - holes
        })
        .sum()
}

fn report_tally(t: &Tally, cut_short: bool, report: &mut Report) {
    let drawn = t.region_openings + t.fill_openings + t.track_openings + t.arc_openings;
    if drawn > 0 {
        report.warn_detail(
            "pcb.copper_openings",
            format!(
                "{drawn} solder mask or paste opening(s) over copper regions, fills, tracks and arcs drawn as drawings on those layers"
            ),
            serde_json::json!({
                "region_openings": t.region_openings,
                "fill_openings": t.fill_openings,
                "track_openings": t.track_openings,
                "arc_openings": t.arc_openings,
                "solder": t.solder,
                "paste": t.paste,
                "items": drawn,
            }),
        );
    }
    let approx = [
        (
            "scoped_rule",
            t.scoped_rule,
            "the board's rule value is used where narrower rules may cover the copper",
        ),
        (
            "unread_rule",
            t.unread_rule,
            "the rules did not read, so 0 or the 4 mil default is used",
        ),
        (
            "paste_percent",
            t.paste_percent,
            "a percent paste rule opens with no expansion",
        ),
        (
            "manual_unread",
            t.manual_unread,
            "a manual expansion that does not read opens with no expansion",
        ),
        (
            "holes_filled",
            t.holes_filled,
            "an opening left with holes that could not be cut into pieces opens solid over them",
        ),
        (
            "holes_unread",
            t.holes_unread,
            "a free region whose holes did not read opens over its outline alone, as its copper",
        ),
        (
            "manual_unconfirmed",
            t.manual_unconfirmed,
            "a track or arc opens by its own manual expansion, not checked against the source",
        ),
    ];
    report_counts(
        "pcb.copper_opening_approximated",
        "opening(s) over copper approximated",
        &approx,
        report,
    );
    let mut lost = vec![
        (
            "pad_link_unread",
            t.pad_link_unread,
            "regions whose pad link does not read, whose copper is dropped too",
        ),
        (
            "outline_not_whole",
            t.outline_not_whole,
            "regions not read whole, or footprint regions with holes, whose copper is dropped too",
        ),
        (
            "no_primitive",
            t.no_primitive,
            "records naming no region, fill, track or arc of the board",
        ),
        (
            "pour_pieces",
            t.pour_pieces,
            "pour pieces (regions, tracks, arcs), which Signex fills again",
        ),
        ("keepouts", t.keepouts, "keepouts"),
        (
            "other_kinds",
            t.other_kinds,
            "records naming another kind of primitive",
        ),
        (
            "geometry",
            t.geometry,
            "outlines the board geometry cannot grow",
        ),
        (
            "repeated",
            t.repeated,
            "records repeating a primitive already opened",
        ),
    ];
    if cut_short {
        lost.push(("cut_short", 1, "the record stream does not read to its end"));
    }
    report_counts(
        "pcb.copper_opening_not_carried",
        "solder mask or paste opening record(s) over copper not carried",
        &lost,
        report,
    );
}

/// One line for the nonzero counts of `counts`, by `code`.
fn report_counts(
    code: &'static str,
    what: &str,
    counts: &[(&'static str, usize, &str)],
    report: &mut Report,
) {
    let live: Vec<_> = counts.iter().filter(|(_, n, _)| *n > 0).collect();
    if live.is_empty() {
        return;
    }
    let total: usize = live.iter().map(|(_, n, _)| n).sum();
    let reasons: Vec<String> = live
        .iter()
        .map(|(_, n, why)| format!("{n}: {why}"))
        .collect();
    let mut detail = serde_json::Map::new();
    for (key, n, _) in &live {
        detail.insert((*key).into(), serde_json::json!(n));
    }
    detail.insert("items".into(), serde_json::json!(total));
    report.warn_detail(
        code,
        format!("{total} {what} ({})", reasons.join("; ")),
        serde_json::Value::Object(detail),
    );
}

/// One line for the fills whose bytes 37..42 are set: values that may be
/// expansions, whose meaning is not settled and which are not used.
fn report_fill_bytes(doc: &PcbDoc, report: &mut Report) {
    let n = (doc.primitives.fills.iter())
        .filter(|f| f.expansion_bytes_set)
        .count();
    if n == 0 {
        return;
    }
    report.warn_detail(
        "pcb.fill_expansion_bytes_unused",
        format!(
            "{n} fill(s) carry values that may be solder mask or paste expansions; their meaning is not settled, so they are not used (the fill's openings follow its mask record)"
        ),
        serde_json::json!({ "items": n }),
    );
}

#[cfg(test)]
#[path = "region_openings_tests.rs"]
mod tests;
