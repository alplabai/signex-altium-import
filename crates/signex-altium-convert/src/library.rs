//! `SchLib` -> `.snxsym`, `PcbLib` -> `.snxfpt`.
//!
//! Frames: Altium library items are local to their origin. Symbols stay
//! Y up (as Signex symbol libraries are); footprints flip to Y down, the
//! footprint editor's frame, so rotations negate. See `docs/CONVERSION.md`.

use altium_format::pcb::{self as apcb, Layer, PadShape as APadShape, PcbLib};
use altium_format::sch::{Component, Electrical, Pin as APin, PinSymbols, Pt, SchLib, Shape};
use signex_library::param::{ParamMap, ParamValue};
use signex_library::primitive::Footprint;
use signex_library::primitive::footprint::{
    Drill, FootprintFile, FpGraphic, FpGraphicKind, FpLayerGraphic, LayerId, Pad, PadKind,
    PadShape, Polygon,
};
use signex_library::primitive::symbol::{
    PinDirection, PinOrientation, PinSymbolKind, Symbol, SymbolFile, SymbolGraphic,
    SymbolGraphicKind, SymbolPin,
};
use signex_types::format::parse_pcb_layer;
use signex_types::pcb_layer::{PcbLayer, TechnicalLayer};

use crate::board_bottom_mask::{Kept, bottom_outcome, report_bottom, with_bottom_value};
use crate::board_hole_mask::library_hole_mask;
use crate::footprint_areas::{self, ProveJoin};
use crate::octagon::octagon_corners;
use crate::pad_joins::PadJoins;
use crate::pad_openings::{LIBRARY_CODES, Openings, decide, neither_opening, openings};
use crate::pcb::{
    LayerNames, UNHELD_PREFIX, arc_polyline, is_full, report_layer_ids, report_pairs,
};
use crate::refs::{comment_unset_in_library, resolve_in_library, resolve_shape};
use crate::report::Report;
use crate::units::{MM_PER_PT, deg, mm};

mod pad_faults;
mod symbols;

use pad_faults::{
    ANGLE_TOL, land_faults, near_angle, offset_from_hole, place_faults, unplated_corners_lost,
};
pub use symbols::{symbol_file, symbols_scoped};

fn sanitize_footprint(fp: &mut Footprint, report: &mut Report) {
    let mut changed = false;
    for p in &mut fp.pads {
        let (c, ch) = crate::text::cell_safe(&p.number);
        p.number = c;
        changed |= ch;
    }
    if changed {
        report.warn(
            "footprint.text_sanitized",
            "control characters or a triple apostrophe in a pad number replaced",
        );
    }
}

/// Every footprint of a PCB library, in one file.
/// `None` when the library holds footprints and every one was refused:
/// no file then, rather than a blank footprint. A library that holds none
/// gives a file with one empty footprint, as before.
pub fn footprint_file(lib: &PcbLib, name: &str, report: &mut Report) -> Option<FootprintFile> {
    let names = LayerNames::from_params(&lib.params, &lib.layer_kinds);
    // A footprint library has no rows: copper joining pads stays unproven.
    // A refused footprint is left out (and reported).
    let mut fps = lib
        .footprints
        .iter()
        .filter_map(|f| footprint(f, &names, &|_| None, report))
        .collect::<Vec<_>>()
        .into_iter();
    names.report_mechanical(true, report);
    report_pairs(&lib.mechanical_pairs, "the library", report);
    let first = match fps.next() {
        Some(fp) => fp,
        None if lib.footprints.is_empty() => Footprint::empty(name.to_string()),
        None => return None,
    };
    let mut file = FootprintFile::from_footprint(first);
    file.footprints.extend(fps);
    file.display_name = name.to_string();
    Some(file)
}

/// Every footprint of a PCB library with the ids the caller chose (one per
/// footprint). Report items name `<library>:<footprint>` and carry the id.
/// `joins` holds the database rows that use each footprint, which can prove
/// that copper joining pads of different numbers joins one net. `None` for
/// a footprint that is refused: not written, and reported
/// (`footprint.not_written`).
pub fn footprints_scoped(
    lib: &PcbLib,
    library: &str,
    ids: &[uuid::Uuid],
    joins: &PadJoins,
    report: &mut Report,
) -> Vec<Option<Footprint>> {
    let names = LayerNames::from_params(&lib.params, &lib.layer_kinds);
    let out = lib
        .footprints
        .iter()
        .zip(ids)
        .map(|(f, id)| {
            report.set_scope_with_id(format!("{library}:{}", f.name), id);
            let prove = |pads: &[String]| joins.prove(library, &f.name, pads);
            let mut fp = footprint(f, &names, &prove, report)?;
            fp.uuid = *id;
            Some(fp)
        })
        .collect();
    report.set_scope("");
    names.report_mechanical(true, report);
    // Named, as a library set holds many; none when nothing of the
    // library is kept (a database selection that takes none of it).
    if !lib.footprints.is_empty() {
        report.set_scope(library);
        report_pairs(&lib.mechanical_pairs, &format!("library {library}"), report);
        report.set_scope("");
    }
    out
}

/// Footprint-local Altium (mils, Y up) -> editor mm, Y down.
pub(crate) fn fxy(p: Pt) -> [f64; 2] {
    [mm(p.x), mm(-p.y)]
}

/// Where a footprint graphic lands, by the layer's role.
enum Slot {
    SilkTop,
    SilkBottom,
    FabTop,
    FabBottom,
    Courtyard,
}

fn slot(layer: Layer, names: &LayerNames) -> Option<Slot> {
    match layer {
        Layer::TOP_OVERLAY => Some(Slot::SilkTop),
        Layer::BOTTOM_OVERLAY => Some(Slot::SilkBottom),
        _ => match names.of(layer).as_str() {
            "TopFab" => Some(Slot::FabTop),
            "BottomFab" => Some(Slot::FabBottom),
            "TopCourtyard" | "BottomCourtyard" => Some(Slot::Courtyard),
            _ => None,
        },
    }
}

/// The board layer a graphic on `layer` keeps in the footprint's own list
/// of other layers (#3133): a mechanical layer, the drill drawing, notes,
/// solder mask or paste, any layer Signex knows but copper, the board
/// outline and its margin (a footprint does not draw the board's edge) and
/// the keep-outs (rules, not drawings).
/// `Err` says why a graphic there is dropped.
fn other_layer(layer: Layer, names: &LayerNames) -> Result<PcbLayer, &'static str> {
    use TechnicalLayer as T;
    let token = names.of(layer);
    // Past Signex's mechanical layers, with no technical role: refused,
    // never moved (#80).
    if token.starts_with(UNHELD_PREFIX) {
        return Err("Signex holds mechanical layers 1 to 32 only");
    }
    let board = parse_pcb_layer(&token).ok_or("no such layer")?;
    match board {
        PcbLayer::Technical(T::EdgeCuts | T::Margin) => {
            Err("a footprint does not draw the board's edge")
        }
        PcbLayer::Technical(T::KeepoutTop | T::KeepoutBottom) => {
            Err("a keep-out is a rule, not a drawing")
        }
        _ if board.is_copper() => Err("copper is a pad's, not a drawing's"),
        _ => Ok(board),
    }
}

fn footprint(
    f: &apcb::Footprint,
    names: &LayerNames,
    prove: &ProveJoin<'_>,
    report: &mut Report,
) -> Option<Footprint> {
    // Items reported for a footprint that is then refused are taken back:
    // only the refusal, with every reason, is reported for it.
    let mark = report.items().len();
    let mut refusals: Vec<String> = Vec::new();
    // The checks below compare outlines pairwise and search the courtyard
    // for loops; a footprint whose total would pass the budget is refused
    // before any of them runs.
    let work = check_work(f);
    if work > MAX_WORK {
        report.not_written(
            "footprint.not_written",
            format!(
                "footprint {} is not written: it is too large to check (about {work} steps, the budget is {MAX_WORK})",
                f.name
            ),
            too_large_detail(&f.name, work),
        );
        return None;
    }
    let mut fp = Footprint::empty(f.name.clone());
    let p = &f.primitives;
    report_layer_ids(p, report);
    fp.pads = p
        .pads
        .iter()
        .map(|x| pad(x, report, &mut refusals))
        .collect();
    unread_primitives(&f.primitives, &mut refusals);
    let cornered: Vec<&str> = p
        .pads
        .iter()
        .filter(|x| unplated_corners_lost(x))
        .map(|x| x.name.as_str())
        .collect();
    if !cornered.is_empty() {
        report.warn_detail(
            "footprint.unplated_corners_dropped",
            format!(
                "footprint {}: copper corners around the unplated hole of pad(s) {} are not written",
                f.name,
                cornered.join(", ")
            ),
            serde_json::json!({ "footprint": f.name, "pads": cornered }),
        );
    }

    let mut courtyard: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut copper_lines = 0usize;
    let push = |fp: &mut Footprint, layer: Layer, g: FpGraphic, report: &mut Report| {
        match slot(layer, names) {
            Some(Slot::SilkTop) => fp.silk_f.push(g),
            Some(Slot::SilkBottom) => fp.silk_b.push(g),
            Some(Slot::FabTop) => fp.fab_f.push(g),
            Some(Slot::FabBottom) => fp.fab_b.push(g),
            // Lines and arcs on a courtyard layer build the outline;
            // anything else there (text) has no place in it.
            Some(Slot::Courtyard) => report.warn(
                "footprint.courtyard_text_dropped",
                "text on a courtyard layer not imported",
            ),
            // Mechanical, assembly and the other layers (#3133).
            None => match other_layer(layer, names) {
                Ok(board) => fp.layer_graphics.push(FpLayerGraphic::new(board, g)),
                Err(why) => report.warn_detail(
                    "footprint.graphic_layer_unmapped",
                    format!("graphic on {} dropped: {why}", names.of(layer)),
                    serde_json::json!({ "layer": names.of(layer).to_string() }),
                ),
            },
        }
    };
    // A keepout track, arc or text off copper (flagged, or on the keep-out
    // layer) is a rule, not a drawing: never drawn, on any layer (as on a
    // board, where it becomes a keepout zone).
    let keepout = |c: &apcb::Common, kind: &str, report: &mut Report| {
        let found = crate::pcb::is_keepout(c);
        if found {
            report.warn_detail(
                "footprint.keepout_line_dropped",
                format!("keepout {kind} in a library footprint not imported: a keepout is a rule, not a drawing"),
                serde_json::json!({ "kind": kind, "layer": names.of(c.layer).to_string() }),
            );
        }
        found
    };

    // A courtyard layer is no copper, so the copper check may come first;
    // a keepout line joins no courtyard outline.
    for t in &p.tracks {
        // Copper drawn as a line has no place in a library footprint: the
        // land it adds would be lost.
        if t.common.layer.is_copper() || t.common.layer == Layer::MULTI_LAYER {
            copper_lines += 1;
            continue;
        }
        if keepout(&t.common, "track", report) {
            continue;
        }
        if matches!(slot(t.common.layer, names), Some(Slot::Courtyard)) {
            courtyard.push((fxy(t.a), fxy(t.b)));
            continue;
        }
        let g = FpGraphic {
            sketch_entity: None,
            kind: FpGraphicKind::Line {
                from: fxy(t.a),
                to: fxy(t.b),
            },
            stroke_width: mm(t.width),
            filled: false,
        };
        push(&mut fp, t.common.layer, g, report);
    }
    for a in &p.arcs {
        if a.common.layer.is_copper() || a.common.layer == Layer::MULTI_LAYER {
            copper_lines += 1;
            continue;
        }
        if keepout(&a.common, "arc", report) {
            continue;
        }
        if matches!(slot(a.common.layer, names), Some(Slot::Courtyard)) {
            let pts = arc_polyline(a.center, a.radius, a.start, a.end);
            courtyard.extend(pts.windows(2).map(|w| (fxy(w[0]), fxy(w[1]))));
            continue;
        }
        let kind = if is_full(a.start, a.end) {
            FpGraphicKind::Circle {
                center: fxy(a.center),
                radius: mm(a.radius),
            }
        } else {
            // The Y flip mirrors the sweep: CCW a..b becomes CCW -b..-a.
            FpGraphicKind::Arc {
                center: fxy(a.center),
                radius: mm(a.radius),
                start_deg: deg(-a.end),
                end_deg: deg(-a.start),
            }
        };
        let g = FpGraphic {
            sketch_entity: None,
            kind,
            stroke_width: mm(a.width),
            filled: false,
        };
        push(&mut fp, a.common.layer, g, report);
    }
    for t in &p.texts {
        if t.is_designator || t.is_comment || t.text.is_empty() {
            continue;
        }
        if t.common.layer.is_copper() || t.common.layer == Layer::MULTI_LAYER {
            copper_lines += 1;
            continue;
        }
        if keepout(&t.common, "text", report) {
            continue;
        }
        let g = FpGraphic {
            sketch_entity: None,
            kind: FpGraphicKind::Text {
                position: fxy(t.position),
                content: t.text.clone(),
                size: mm(t.height),
                frame: None,
            },
            stroke_width: mm(t.stroke_width),
            filled: false,
        };
        push(&mut fp, t.common.layer, g, report);
    }
    if copper_lines > 0 {
        refusals.push(format!(
            "{copper_lines} copper track(s), arc(s) or text(s): copper drawn as lines or text has no place in a library footprint"
        ));
    }
    let (graphics, pad_copper) =
        footprint_areas::add_areas(f, names, prove, &mut fp, &mut refusals, report);
    footprint_areas::check_vias(f, &pad_copper, &mut refusals, report);
    for (layer, g) in graphics {
        // A filled area on a courtyard layer is a closed outline.
        if matches!(slot(layer, names), Some(Slot::Courtyard))
            && let FpGraphicKind::Polygon { vertices } = &g.kind
        {
            let n = vertices.len();
            courtyard.extend((0..n).map(|i| (vertices[i], vertices[(i + 1) % n])));
            continue;
        }
        push(&mut fp, layer, g, report);
    }
    if !courtyard.is_empty() {
        // The search for loops tries every start: past a cap it is not run.
        let found = (courtyard.len() <= MAX_COURTYARD_SEGMENTS)
            .then(|| chain(&courtyard))
            .flatten();
        match found {
            Some(points) => {
                // A loop of n corners uses n segments; the rest (a centre
                // cross, a second loop) are not in the outline.
                let left = courtyard.len().saturating_sub(points.len());
                if left > 0 {
                    report.warn_detail(
                        "footprint.courtyard_segments_dropped",
                        format!(
                            "{left} courtyard line(s) outside the largest closed outline not imported"
                        ),
                        serde_json::json!({ "segments": left }),
                    );
                }
                fp.courtyard = Polygon::new(points);
            }
            None => {
                let lines = courtyard.len();
                let message = if lines > MAX_COURTYARD_SEGMENTS {
                    format!(
                        "courtyard of {lines} lines, more than the {MAX_COURTYARD_SEGMENTS} that are searched for an outline, replaced by its bounding box"
                    )
                } else {
                    format!("open courtyard outline of {lines} lines replaced by its bounding box")
                };
                report.warn_detail(
                    "footprint.courtyard_open_bbox",
                    message,
                    serde_json::json!({ "lines": lines, "limit": MAX_COURTYARD_SEGMENTS }),
                );
                fp.courtyard = Polygon::new(bounding_box(&courtyard));
            }
        }
    }
    sanitize_footprint(&mut fp, report);
    if fp
        .pads
        .iter()
        .any(|p| p.drill.as_ref().is_some_and(|d| d.slot_length.is_some()))
    {
        report.warn_detail(
            "footprint.slotted_drill",
            format!(
                "footprint {} has a slotted drill, written exactly: its length and its axis turned with the pad, which a board places and drills as written",
                fp.name
            ),
            serde_json::json!({ "footprint": fp.name }),
        );
    }
    if refusals.is_empty() {
        // One line per footprint for its pads' repeated lines (#91).
        crate::pad_lines::merge_pad_lines(report, mark, Some(&fp.name));
        return Some(fp);
    }
    report.truncate(mark);
    report.not_written(
        "footprint.not_written",
        format!(
            "footprint {} is not written: {}",
            fp.name,
            refusals.join("; ")
        ),
        serde_json::json!({ "footprint": fp.name, "reasons": refusals }),
    );
    None
}

/// The most work (rough steps) the checks of one footprint may take.
const MAX_WORK: u128 = 200_000_000;

/// A rough count of the steps the checks of `f` take: the pairwise tests
/// of region and fill outlines with each other and with the pads, the
/// outline checks, and the via tests. Counted before any of them runs. The
/// courtyard is not in it: its loop search (cubic in its lines, courtyard
/// regions' and fills' edges included) is bounded by
/// [`MAX_COURTYARD_SEGMENTS`], past which its bounding box is used.
fn check_work(f: &apcb::Footprint) -> u128 {
    let p = &f.primitives;
    let corners: u128 = p
        .regions
        .iter()
        .map(|r| r.outline.len() as u128)
        .sum::<u128>()
        + 4 * p.fills.len() as u128;
    // A pad outline holds at most 36 corners.
    let pad_corners = 36 * p.pads.len() as u128;
    let vias = p.vias.len() as u128;
    corners * corners + corners * pad_corners + vias * 32 * (corners + pad_corners)
}

/// The detail of a footprint refused as too large to check. JSON numbers
/// hold at most a u64: a larger count is written as `u64::MAX`.
fn too_large_detail(name: &str, work: u128) -> serde_json::Value {
    serde_json::json!({
        "footprint": name,
        "reasons": ["too large to check"],
        "steps": u64::try_from(work).unwrap_or(u64::MAX),
    })
}

/// Courtyard lines (tracks, arc chords, and the edges of courtyard regions
/// and fills) past which the loop search is not run and the courtyard is
/// their bounding box, reported: the search grows with the cube of the
/// lines, so this keeps it near 1e8 steps.
const MAX_COURTYARD_SEGMENTS: usize = 500;

/// Records the footprint stream holds that are not read refuse it: data
/// after the stream's end marker, and any record type not read (it may be
/// copper). Bodies are read as 3D models elsewhere; vias are judged by
/// `footprint_areas::check_vias`.
fn unread_primitives(p: &apcb::Primitives, refusals: &mut Vec<String>) {
    let mut types: Vec<(u8, usize)> = p.skipped.iter().map(|(t, n)| (*t, *n)).collect();
    types.sort_unstable();
    for (ty, n) in types {
        match ty {
            12 => {}
            0 => refusals.push("data after the end of its primitive list is not read".into()),
            _ => refusals.push(format!("{n} record(s) of type {ty}, which is not read")),
        }
    }
}

/// The largest closed loop the segments form, ignoring strays such as a
/// centre cross drawn on the courtyard layer.
fn chain(segs: &[([f64; 2], [f64; 2])]) -> Option<Vec<[f64; 2]>> {
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
    let mut best: Option<(f64, Vec<[f64; 2]>)> = None;
    for first in 0..segs.len() {
        let mut used = vec![false; segs.len()];
        used[first] = true;
        let (start, mut at) = segs[first];
        let mut points = vec![start];
        let closed = loop {
            if near(at, start) {
                break true;
            }
            let Some(i) =
                (0..segs.len()).find(|&i| !used[i] && (near(segs[i].0, at) || near(segs[i].1, at)))
            else {
                break false;
            };
            used[i] = true;
            points.push(at);
            at = if near(segs[i].0, at) {
                segs[i].1
            } else {
                segs[i].0
            };
        };
        if closed && points.len() >= 3 {
            let area = shoelace(&points).abs();
            if best.as_ref().is_none_or(|(a, _)| area > *a) {
                best = Some((area, points));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn shoelace(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
        .sum::<f64>()
        / 2.0
}

fn bounding_box(segs: &[([f64; 2], [f64; 2])]) -> Vec<[f64; 2]> {
    let pts = segs.iter().flat_map(|(a, b)| [*a, *b]);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for [x, y] in pts {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn pad(p: &apcb::Pad, report: &mut Report, refusals: &mut Vec<String>) -> Pad {
    // A mask measured from the hole edge, held as an own value (#47).
    let held = library_hole_mask(p, report);
    // A surface pad on the bottom takes its separate bottom value (#44).
    let own = with_bottom_value(&held);
    let p: &apcb::Pad = &own;
    let drilled = p.hole > 0.0;
    let bottom = p.common.layer == Layer::BOTTOM;
    crate::pad_arc::report_arc(p, "footprint.pad_shape_arc", report);
    let kind = match (drilled, p.plated) {
        (true, true) => PadKind::Tht,
        (true, false) => PadKind::NptHole,
        _ => PadKind::Smd,
    };
    let (size, shape) = if bottom {
        (p.size_bottom, p.shape_bottom)
    } else {
        (p.size_top, p.shape_top)
    };
    let shape = match shape {
        APadShape::Round if (size.x - size.y).abs() < 1e-6 => PadShape::Round,
        APadShape::Round => PadShape::Oval,
        APadShape::Rect => PadShape::Rect,
        APadShape::RoundedRect => PadShape::RoundRect {
            radius_ratio: f64::from(p.corner_pct(bottom).min(100)) / 200.0,
        },
        // An octagon as a custom outline (the board refuses chamfered
        // pads), cut as every octagon is (`octagon`). The cut is not read
        // from the file (no sample records it), so the shape is reported as
        // approximated.
        APadShape::Octagonal => {
            report.warn(
                "footprint.pad_octagon_custom",
                "octagonal pad written as a custom outline with each corner cut by a quarter of its shorter side",
            );
            let (hw, hh) = (mm(size.x) / 2.0, mm(size.y) / 2.0);
            let r = |v: f64| (v * 1e5).round() / 1e5;
            PadShape::Custom(Polygon::new(
                octagon_corners(hw, hh).map(|(x, y)| [r(x), r(y)]).to_vec(),
            ))
        }
    };
    // The named layer tokens of `LIBRARY_FORMAT.md` section 4.2, the sets
    // the footprint editor writes; any other spelling is unplaceable. A
    // surface pad whose own paste expansion removes its paste lists no
    // paste layer: the layers, not the paste flags, say where paste goes.
    let Openings { paste, mask } = openings(p, size, kind == PadKind::Smd, &LIBRARY_CODES, report);
    let mut layers = match kind {
        PadKind::Tht => vec!["Top Layer", "Bottom Layer"],
        PadKind::NptHole => vec![],
        _ if bottom => vec!["Bottom Layer"],
        _ => vec!["Top Layer"],
    };
    if mask {
        match kind {
            PadKind::Tht | PadKind::NptHole => layers.extend(["Top Solder", "Bottom Solder"]),
            _ => layers.push(if bottom {
                "Bottom Solder"
            } else {
                "Top Solder"
            }),
        }
    }
    if paste {
        layers.push(if bottom { "Bottom Paste" } else { "Top Paste" });
    }
    // A pad that lists neither mask nor paste gets both when a board is
    // fabricated: a pad with neither cannot be written.
    if !mask && !paste {
        refusals.push(format!(
            "{}, which a library pad cannot say",
            neither_opening(p)
        ));
    }
    for (mode, what) in [(p.paste_mode, "paste"), (p.mask_mode, "mask")] {
        if let Some(m) = mode.filter(|m| *m > 2) {
            refusals.push(format!(
                "pad {} has {what} mode byte {m}, which no file read so far shows",
                p.name
            ));
        }
    }
    land_faults(p, kind, refusals);
    place_faults(p, kind, refusals);
    let mut margin = |e: Option<f64>, what: &str, code: &'static str| {
        e.filter(|e| *e != 0.0).map(|e| {
            report.warn_detail(
                code,
                format!(
                    "pad {} has its own {what} expansion; it is kept in the library, but a board uses its own {what} rule",
                    p.name
                ),
                serde_json::json!({ "pad": p.name, "margin_mm": mm(e) }),
            );
            mm(e)
        })
    };
    let paste_margin = margin(
        p.paste_expansion.filter(|_| paste),
        "paste",
        "footprint.pad_paste_margin_board_rule",
    );
    let solder_mask_margin = margin(
        p.mask_expansion.filter(|_| mask),
        "solder mask",
        "footprint.pad_mask_margin_board_rule",
    );
    // A drilled footprint pad has one solder mask margin, its top value: a
    // separate bottom value is classified as on a board (#44).
    // The source's bottom on its bottom copper; the footprint pad's on the
    // one size it keeps.
    let kept_open = decide(p, size, false).mask;
    if drilled && let Some(outcome) = bottom_outcome(p, p.size_bottom, kept_open) {
        let said = outcome.said(Kept::Footprint);
        report_bottom(p, Kept::Footprint, outcome, said, report);
    }
    let slotted = drilled && p.hole_shape == apcb::HoleShape::Slot && p.slot_length > p.hole;
    let drill = drilled.then(|| Drill {
        diameter: mm(p.hole),
        slot_length: slotted.then(|| mm(p.slot_length)),
    });
    // The slot's axis turns from the pad's own x axis; the Y flip negates
    // the turn, as it does the pad's. Only quarter turns are taken: no file
    // read so far shows which way another angle runs.
    let turn = p.hole_rotation;
    if slotted && !(turn.is_finite() && (turn / 90.0 - (turn / 90.0).round()).abs() < ANGLE_TOL) {
        refusals.push(format!(
            "pad {} has a slot turned {turn} degrees; only quarter turns are proven",
            p.name
        ));
    }
    // Whether the slot turns with a turned pad is not proven either. A half
    // turn is the exception: a slot centred on its pad lies the same after
    // one, whichever way it turns (a slot off the pad's centre is refused
    // by `land_faults`, before this).
    let half_turn = near_angle(p.rotation, 180.0) && !offset_from_hole(p, kind);
    if slotted && !near_angle(p.rotation, 0.0) && !half_turn {
        refusals.push(format!(
            "pad {} has a slot and is turned {} degrees; whether the slot turns with the pad is not proven",
            p.name, p.rotation
        ));
    }
    let hole_rotation_deg = (slotted && turn.is_finite() && deg(-turn) != 0.0).then(|| deg(-turn));
    Pad {
        number: p.name.clone(),
        kind,
        shape,
        size: [mm(size.x), mm(size.y)],
        position: fxy(p.position),
        rotation: deg(-p.rotation),
        layers: layers.into_iter().map(LayerId::new).collect(),
        drill,
        hole_rotation_deg,
        corner_radius_pct: (p.face_shape(bottom) == APadShape::RoundedRect)
            .then(|| f64::from(p.corner_pct(bottom))),
        paste_margin,
        solder_mask_margin,
        // The paste flags keep their default (on): the layers above say
        // where paste goes, and a board refuses a pad with a flag off.
        thermal_relief: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_closes_a_rectangle_in_any_segment_order() {
        let segs = [
            ([0.0, 0.0], [1.0, 0.0]),
            ([1.0, 1.0], [0.0, 1.0]),
            ([1.0, 0.0], [1.0, 1.0]),
            ([0.0, 0.0], [0.0, 1.0]),
        ];
        let pts = chain(&segs).unwrap();
        assert_eq!(pts.len(), 4);
    }

    #[test]
    fn chain_ignores_a_centre_cross() {
        let segs = [
            ([0.0, 0.0], [2.0, 0.0]),
            ([0.9, 1.0], [1.1, 1.0]),
            ([2.0, 0.0], [2.0, 2.0]),
            ([1.0, 0.9], [1.0, 1.1]),
            ([2.0, 2.0], [0.0, 2.0]),
            ([0.0, 2.0], [0.0, 0.0]),
        ];
        assert_eq!(chain(&segs).unwrap().len(), 4);
    }

    #[test]
    fn a_step_count_past_u64_is_written_as_the_largest_u64() {
        let d = too_large_detail("X", u128::MAX);
        assert_eq!(d["steps"], u64::MAX);
        assert!(d.to_string().contains("18446744073709551615"));
        let d = too_large_detail("X", 300_000_000);
        assert_eq!(d["steps"], 300_000_000u64);
    }

    #[test]
    fn chain_rejects_an_open_outline() {
        assert!(chain(&[([0.0, 0.0], [1.0, 0.0]), ([1.0, 0.0], [1.0, 1.0])]).is_none());
    }
}
