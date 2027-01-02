//! `PcbDoc` -> `PcbBoard`.
//!
//! Frames: Altium boards are mils, Y up, absolute. Signex boards are mm,
//! Y down; the outline's top-left lands on (0, 0). Footprint pads and
//! graphics are footprint-local, rotated by the footprint's rotation; on a
//! bottom-side footprint Signex also mirrors local x, so the local
//! coordinates written here undo that mirror.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use altium_format::pcb::{self as apcb, Layer, LayerKind, PadShape as APadShape, PcbDoc};
use altium_format::sch::Pt;
use signex_types::pcb::{
    BoardText, DrillDef, Footprint, FpGraphic, LayerDef, NetDef, Pad, PadNet, PadShape, PadType,
    PcbBoard, PcbSetup, Point, Segment, Via, ViaType,
};
use signex_types::pcb_text_face::FreeTextStyle;
use signex_types::property::PcbProperty;
use uuid::Uuid;

use crate::board_areas::{
    PlacedPads, RegionRoute, place_fill, place_linked, region_route, report_multilayer_fills,
    report_pad_openings, surface_layers,
};
use crate::board_drawn::{apply_drawn, drawn_openings};
use crate::board_fonts::FontAsset;
use crate::board_mask::{
    mask_rule, pad_mask, report_drilled_mask_drawn, report_modes, with_rule_cache,
};
use crate::board_paste::apply_paste_percent;
use crate::board_regions::{place_copper, place_free};
use crate::board_tenting::surface_openings;
use crate::keepouts::{
    BoardLayers, keepout_arc, keepout_area, keepout_line, report_odd_flag, report_unread_mask,
};
use crate::multilayer;
use crate::octagon::{board_shape, report_board_octagons};
use crate::pad_layer_sizes::{pad_layer_sizes, report_block_unread};
use crate::pad_openings::decide;
use crate::report::Report;
use crate::units::{deg, mm};

pub(crate) mod check_rules;
mod clearance_rules;
mod copper_arcs;
mod dimensions;
mod footprint_texts;
mod footprints;
mod geometry;
mod layers;
mod line_drawings;
mod mech_pairs;
mod opening_pads;
pub(crate) mod pair_rules;
mod plane_islands;
pub(crate) mod plane_rules;
mod planes;
mod pour_fill;
pub(crate) mod pour_pieces;
pub(crate) mod pour_rules;
mod region_holes;
mod region_openings;
mod removed_rings;
pub(crate) mod routing_rules;
mod rule_text;
pub(crate) mod spacing_rules;
mod stackup;
mod text_faces;
mod text_fonts;
mod text_mirror;
mod text_sizes;
mod via_mask;
mod vias;
mod zones;

pub use check_rules::project_drc_severity;
pub use clearance_rules::{
    clearance_rule_lines, project_net_classes, project_rule_text,
    report_clearance_rules_without_project,
};
use copper_arcs::add_copper_arc;
#[cfg(test)]
use footprints::rotate;
use footprints::{PadLink, convert_pad, footprint, free_pad_holder, lift_free_pads};
pub(crate) use footprints::{fp_graphic_defaults, fp_local};
use geometry::outline;
pub(crate) use geometry::{ARC_STEP_DEG, arc_polyline, is_full, rect_corners};
pub(crate) use layers::{LayerNames, UNHELD_PREFIX, report_layer_ids, report_pairs};
use line_drawings::{Drawing, arc_drawing, line_drawing};
pub use pair_rules::project_diff_pair_classes;
use plane_islands::PlaneVoid;
use planes::{cut_planes, plane_pours};
use pour_fill::{StoredFills, is_hatched};
use pour_pieces::{PourLink, imports_as_pour, pour_link, report_kept};
use pour_rules::PourRules;
use pour_rules::pad_connect::give_pad_thermals;
pub use pour_rules::{
    follow_project_edge_rule, outline_rule_text, report_outline_rule_without_project,
};
use region_holes::region_zone;
pub(crate) use zones::zone;
use zones::{pour, report_dead_copper_touch};

/// The footprint id of the holder a free pad (one in no component) gets.
pub(crate) const FREE_PAD_FOOTPRINT: &str = "import:free-pad";

/// The most copper layers a Signex board holds: top, bottom and 30 inner.
pub const MAX_COPPER_LAYERS: usize = 32;

/// Why a board cannot be converted.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("the board has {count} copper layers; Signex boards hold at most {max}")]
    TooManyCopperLayers { count: usize, max: usize },
}

/// [`convert_document`] for a board with no document key: its ids are
/// derived from its source ids alone.
pub fn convert(doc: &PcbDoc, report: &mut Report) -> Result<PcbBoard, ConvertError> {
    convert_document(doc, "", report)
}

/// The board of `doc`, whose document key (its path in the project, or
/// its file name) is `document`: footprint ids derive from it and each
/// component's source id (`crate::source_ids`).
pub fn convert_document(
    doc: &PcbDoc,
    document: &str,
    report: &mut Report,
) -> Result<PcbBoard, ConvertError> {
    convert_document_carrying(doc, document, &BTreeSet::new(), &[], report)
}

/// [`convert_document`] in a project that carries the font families
/// `carried` (trimmed, lower case; #168): the board's families line names
/// only the others. `font_files` are the project's font files: a TrueType
/// board string is sized and placed with its face's metrics from them
/// (#180).
pub fn convert_document_carrying(
    doc: &PcbDoc,
    document: &str,
    carried: &BTreeSet<String>,
    font_files: &[FontAsset],
    report: &mut Report,
) -> Result<PcbBoard, ConvertError> {
    let mark = report.items().len();
    let board = convert_board(doc, document, carried, font_files, report)?;
    // One line per placed footprint for its pads' repeated lines (#91).
    crate::pad_lines::merge_pad_lines(report, mark, None);
    Ok(board)
}

fn convert_board(
    doc: &PcbDoc,
    document: &str,
    carried: &BTreeSet<String>,
    font_files: &[FontAsset],
    report: &mut Report,
) -> Result<PcbBoard, ConvertError> {
    let frame = Frame::for_doc(doc);
    let names = LayerNames::for_doc(doc)?;
    let copper = names.copper_tokens();
    let keepout_layers = BoardLayers {
        names: &names,
        copper: &copper,
    };
    crate::overline::report_board(doc, report);
    // The source's physical stack, where its rows give thickness (#86).
    let board_copper: Vec<Layer> = doc.board.copper_stack.iter().map(|(l, _)| *l).collect();
    let stackup = match stackup::stackup(&doc.board.stack, &board_copper, &copper) {
        Ok((s, notes)) => {
            for note in notes {
                report.warn("pcb.stack_note", note);
            }
            Some(s)
        }
        Err(why) => {
            if let Some(why) = why {
                report.warn("pcb.stack_note", why);
            }
            None
        }
    };
    let thickness = (stackup.as_ref().map(|s| s.total_thickness_mm()))
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(signex_types::pcb::PCB_DEFAULT_THICKNESS_MM);
    let mut board = PcbBoard {
        free: Default::default(),
        options: Default::default(),
        rooms: Vec::new(),
        sketch: None,
        stackup,
        uuid: Uuid::new_v4(),
        version: 1,
        generator: crate::GENERATOR.into(),
        thickness,
        outline: outline(&doc.board.outline)
            .into_iter()
            .map(|p| frame.world(p))
            .collect(),
        layers: names
            .stack
            .iter()
            .enumerate()
            .map(|(i, (token, plane))| LayerDef {
                display_name: String::new(),
                id: i as u8,
                name: token.clone(),
                layer_type: if *plane { "plane" } else { "signal" }.into(),
            })
            .collect(),
        setup: Some(PcbSetup {
            grid_size: signex_types::pcb::PCB_GRID_MM,
            trace_width: signex_types::pcb::PCB_DEFAULT_TRACE_WIDTH_MM,
            via_diameter: signex_types::pcb::PCB_DEFAULT_VIA_DIAMETER_MM,
            via_drill: signex_types::pcb::PCB_DEFAULT_VIA_DRILL_MM,
            clearance: signex_types::pcb::PCB_DEFAULT_CLEARANCE_MM,
            track_min_width: signex_types::pcb::PCB_TRACK_MIN_MM,
            via_min_diameter: signex_types::pcb::PCB_VIA_MIN_DIAMETER_MM,
            via_min_drill: signex_types::pcb::PCB_VIA_MIN_DRILL_MM,
            pour_clearance: None,
        }),
        nets: doc
            .nets
            .iter()
            .enumerate()
            .map(|(i, n)| NetDef {
                number: i as u32 + 1,
                name: crate::overline::name(n),
            })
            .collect(),
        footprints: Vec::new(),
        segments: Vec::new(),
        vias: Vec::new(),
        zones: Vec::new(),
        graphics: Vec::new(),
        texts: Vec::new(),
        unknown: Default::default(),
    };
    let rules = mask_rule(doc, report);
    board.options.mask_expansion = rules.value();
    // Matched-length rules as length groups; other rule kinds said (#107).
    board.options.length_groups = crate::board_length_groups::length_groups(doc, report);
    // The board-wide clearance rule sets the board's clearance (#155).
    clearance_rules::apply(doc, &mut board, report);
    // Width, via and hole size rules: the setup, and the rule text.
    routing_rules::apply(doc, &mut board, report);
    // Spacing, height, check and pair rules: the project's (#155, #157).
    rule_text::report_notes(spacing_rules::plan(doc).notes, report);
    rule_text::report_notes(check_rules::plan(doc).notes, report);
    rule_text::report_notes(pair_rules::plan(doc).notes, report);
    report_modes(doc, report);
    // From here the pads carry the rule cache where narrower rules apply
    // or the rules do not read.
    let cached = with_rule_cache(doc, &rules, report);
    // Dimensions index the primitive lists as read (#97).
    let as_read = doc;
    let doc: &PcbDoc = &cached.doc;

    // Footprints first, so owned primitives can find their parent. Slot i
    // of `board.footprints` is Altium component i.
    // Each footprint's id derives from its component's source id, so a
    // re-import keeps it.
    let mut ids = crate::source_ids::SourceIds::new(document, "footprint");
    for (i, c) in doc.components.iter().enumerate() {
        let mut fp = footprint(i as u16, c, doc, &frame);
        fp.uuid = ids.id(&c.unique_id, "", i);
        board.footprints.push(fp);
    }
    ids.report("pcb.source_id_fallback", "footprint", report);
    let free_ids = crate::source_ids::SourceIds::new(document, "free pad");
    let owner = |c: Option<u16>| c.map(usize::from).filter(|&i| i < doc.components.len());
    let comp_rotation = |slot: usize| doc.components[slot].rotation;

    let p = &doc.primitives;
    // Removed pad and via rings (#125), said once for the board.
    let mut rings = removed_rings::Rings::of(doc, &names);
    let mut placed = PlacedPads {
        doc,
        at: vec![None; p.pads.len()],
        cache: &cached,
        // Openings regions and custom mask shapes draw (#45).
        drawn: drawn_openings(doc, report),
    };
    let mut opening = opening_pads::OpeningPads::default();
    for (i, pad) in p.pads.iter().enumerate() {
        let net = pad_net(doc, pad.common.net);
        match owner(pad.common.component) {
            // A mask or paste opening with no copper (`opening_pads`): a
            // drawing of its footprint, not a pad.
            Some(slot) if opening_pads::is_opening_pad(pad) => {
                let faces = placed.drawn.get(i).copied().unwrap_or_default();
                let fp = &mut board.footprints[slot];
                opening.carry(pad, fp, faces, &frame, &names, report);
            }
            Some(slot) => {
                let fp = &board.footprints[slot];
                let removed_rings = rings.pad(pad, &names);
                let link = PadLink { net, removed_rings };
                let pad = convert_pad(pad, fp, comp_rotation(slot), &frame, &names, link, report);
                placed.at[i] = Some((slot, board.footprints[slot].pads.len()));
                board.footprints[slot].pads.push(pad);
            }
            None => {
                // The holder only serves the passes below, which address a
                // pad by slot; `lift_free_pads` removes it at the end.
                let mut fp = free_pad_holder(pad, &frame);
                // By its pad's place in the file, so a re-import keeps it.
                fp.uuid = free_ids.indexed(i);
                let removed_rings = rings.pad(pad, &names);
                let link = PadLink { net, removed_rings };
                let pad = convert_pad(pad, &fp, 0.0, &frame, &names, link, report);
                placed.at[i] = Some((board.footprints.len(), 0));
                fp.pads.push(pad);
                board.footprints.push(fp);
            }
        }
        // A drilled pad's mask is judged per face once the pad is built.
        if let Some((slot, k)) = placed.at[i].filter(|_| pad.hole > 0.0) {
            let out = &board.footprints[slot].pads[k];
            let drawn = placed.drawn.get(i).copied().unwrap_or_default();
            report_drilled_mask_drawn(pad, out, cached.saved(i), drawn, report);
        }
    }
    opening.report(report);

    // Planes with split lines, whose other nets' areas are lost.
    let mut split_planes: BTreeSet<u16> = BTreeSet::new();
    for t in &p.tracks {
        report_odd_flag(ODD_FLAG, "track", &t.common, report);
        if is_keepout(&t.common) {
            let line = [frame.world(t.a), frame.world(t.b)];
            let line = (line.as_slice(), mm(t.width));
            keepout_line(doc, &t.common, line, keepout_layers, &mut board, report);
            continue;
        }
        if t.common.layer.is_plane() {
            report.warn("pcb.plane_split_line_dropped", SPLIT_LINE_DROPPED);
            split_planes.extend(t.common.layer.plane_number());
            continue;
        }
        // A pour's own track (a hatched pour's grid): Signex fills it again.
        let link = pour_link(doc, &t.common);
        if link == PourLink::Piece {
            continue;
        }
        report_kept("track", link, report);
        if multilayer::dropped(doc, t.common.layer, t.common.component, "track", report) {
            continue;
        }
        let layer = names.of(t.common.layer);
        if t.common.layer.is_copper() {
            board
                .segments
                .push(segment(&frame, t.a, t.b, t.width, layer, t.common.net));
        } else {
            let slot = owner(t.common.component);
            let width = mm(t.width);
            line_drawing(
                &mut board,
                &frame,
                (t.a, t.b),
                Drawing { slot, layer, width },
            );
        }
    }

    for a in &p.arcs {
        report_odd_flag(ODD_FLAG, "arc", &a.common, report);
        if is_keepout(&a.common) {
            let to_board = |p: Pt| frame.world(p);
            keepout_arc(doc, a, &to_board, keepout_layers, &mut board, report);
            continue;
        }
        if a.common.layer.is_plane() {
            report.warn("pcb.plane_split_line_dropped", SPLIT_LINE_DROPPED);
            split_planes.extend(a.common.layer.plane_number());
            continue;
        }
        // A pour's own arc: Signex fills it again.
        let link = pour_link(doc, &a.common);
        if link == PourLink::Piece {
            continue;
        }
        report_kept("arc", link, report);
        if multilayer::dropped(doc, a.common.layer, a.common.component, "arc", report) {
            continue;
        }
        let layer = names.of(a.common.layer);
        if a.common.layer.is_copper() {
            add_copper_arc(&mut board, &frame, a, layer, report);
            continue;
        }
        let slot = owner(a.common.component);
        let width = mm(a.width);
        arc_drawing(&mut board, &frame, a, Drawing { slot, layer, width });
    }

    let mut via_spans = vias::ViaSpans::default();
    let via_masks = via_mask::ViaMasks::new(doc, rules.solder.value);
    for (i, v) in p.vias.iter().enumerate() {
        // A via stores bytes only: an end on a placeholder (31, 54) is
        // resolved against the drill pairs (#86).
        let (start, end) = via_spans.resolve(v, &doc.board.stack.drill_pairs, &board_copper);
        let through = start == Layer::TOP && end == Layer::BOTTOM;
        board.vias.push(Via {
            attributes: via_masks.attributes(doc, i, v, (start, end), report),
            layer_sizes: None,
            removed_rings: rings.via(v, start, end, &names),
            locked: false,
            uuid: Uuid::new_v4(),
            position: frame.world(v.position),
            diameter: mm(v.diameter),
            drill: mm(v.hole),
            layers: vec![names.of(start), names.of(end)],
            net: net_number(v.common.net),
            via_type: if through {
                ViaType::Through
            } else {
                ViaType::Blind
            },
            unknown_columns: Default::default(),
        });
    }
    via_spans.report(report);
    via_masks.report(report);
    rings.report(report);

    // Barcodes drawn in the stroke font (#126): only the texts that are
    // imported, with something to draw. A board string (#145), a designator
    // or comment (#203) and a footprint's free text (#214) keep their
    // TrueType face.
    let mut fonts = text_fonts::FontTally::default();
    let mut faces = text_faces::FaceTally::default();
    let mut sizes = text_sizes::TrueTypeSizes::of(font_files);
    let mut fp_sizes = sizes.for_kind(text_faces::TextKind::DesignatorOrComment);
    let mut free_sizes = sizes.for_kind(text_faces::TextKind::FreeText);
    let mut fp_texts = footprint_texts::FootprintTexts::default();
    for t in &p.texts {
        if multilayer::text_dropped(doc, t, report) {
            continue;
        }
        let slot = owner(t.common.component);
        let fp_field = slot.and(footprint_texts::field_of(t));
        let keeps_face = text_faces::carried(t);
        // A hidden designator or comment is not drawn, by Signex or the
        // source (#160).
        let drawn = match (slot, fp_field) {
            (Some(slot), Some(field)) => footprint_texts::shown(&doc.components[slot], field).0,
            _ => true,
        };
        if !t.text.is_empty() && !keeps_face && drawn {
            fonts.add(t);
        }
        // A board string and a footprint's free text (#214): a TrueType one
        // is sized by its cap height and centred on its anchor, as Signex
        // draws both (#180). Only a designator or comment has a field.
        let string = fp_field.is_none() && !t.text.is_empty();
        let measuring = match slot {
            Some(_) => &mut free_sizes,
            None => &mut sizes,
        };
        let sized = (string && keeps_face).then(|| measuring.place(t));
        let sized = sized.flatten();
        let (at, height) = sized.unwrap_or((t.position, t.height));
        match (slot, fp_field) {
            // The designator and comment become the footprint's Reference
            // and Value properties (#160).
            (Some(slot), Some(field)) => fp_texts.place(
                &mut board.footprints[slot],
                &doc.components[slot],
                t,
                field,
                (&frame, &names),
                footprint_texts::TextFaces {
                    tally: &mut faces,
                    sizes: &mut fp_sizes,
                },
            ),
            // A footprint's free text keeps its face and its own mirror by
            // the board string rules (#214).
            (Some(slot), None) => {
                let fp = &mut board.footprints[slot];
                let text_style = if string {
                    FreeTextStyle {
                        face: faces.free_text_face(t),
                        mirrored: text_mirror::own_footprint_mirror(t, fp),
                        drawn_glyphs: None,
                    }
                } else {
                    FreeTextStyle::default()
                };
                let pos = fp_local(fp, frame.world(at));
                let rotation = text_own_turn(fp, comp_rotation(slot), t.rotation);
                fp.graphics.push(FpGraphic {
                    graphic_type: "text".into(),
                    layer: names.of(t.common.layer),
                    width: mm(t.stroke_width),
                    text: t.text.clone(),
                    font_size: mm(height),
                    position: Some(pos),
                    rotation,
                    text_style,
                    ..fp_graphic_defaults()
                });
            }
            // Altium turns counter-clockwise with Y up; on the Y-down board
            // the same visual turn is negative, as for footprints.
            (None, _) if string => {
                let layer = names.of(t.common.layer);
                let mirrored = text_mirror::own_mirror(t, &layer);
                board.texts.push(BoardText {
                    uuid: Uuid::new_v4(),
                    text: t.text.clone(),
                    position: frame.world(at),
                    layer,
                    font_size: mm(height),
                    rotation: deg(-t.rotation),
                    locked: false,
                    face: faces.face(t),
                    mirrored,
                    drawn_glyphs: None,
                });
            }
            (None, _) => {}
        }
    }
    fonts.report(report);
    faces.report(carried, report);
    sizes.report(report);
    sizes.report_bold(report);
    fp_sizes.report(report);
    fp_sizes.report_bold(report);
    free_sizes.report(report);
    free_sizes.report_bold(report);
    fp_texts.report(report);

    // Footprint copper, decided once regions have shaped their pads (#61);
    // plane voids, once every cutout is known (#3).
    let (mut pending, mut voids) = (Vec::new(), Vec::new());
    for f in &p.fills {
        report_odd_flag(ODD_FLAG, "fill", &f.common, report);
        let pts: Vec<Point> = rect_corners(f.a, f.b, f.rotation)
            .into_iter()
            .map(|p| frame.world(p))
            .collect();
        if is_keepout(&f.common) {
            keepout_area(doc, &f.common, &pts, keepout_layers, &mut board, report);
        } else if f.common.layer.is_plane() {
            voids.push(PlaneVoid {
                layer: names.of(f.common.layer),
                outline: pts,
                islands: Vec::new(),
            });
        } else {
            place_fill(f, pts, &placed, &mut board, &names, &mut pending, report);
        }
    }
    report_multilayer_fills(&p.fills, &placed, &names, report);

    let last_pour = doc
        .polygons
        .iter()
        .filter_map(|poly| poly.params.i64("POURINDEX"))
        .max()
        .unwrap_or(0)
        .max(0);
    let mut pour_rules = PourRules::read(doc);
    let mut stored_fills = StoredFills::default();
    for (index, poly) in doc.polygons.iter().enumerate() {
        let pts: Vec<Point> = outline(&poly.vertices)
            .into_iter()
            .map(|p| frame.world(p))
            .collect();
        if pts.len() < 3 || multilayer::dropped(doc, poly.layer, None, "pour", report) {
            continue;
        }
        // The pour pieces are decided on the same test.
        debug_assert!(imports_as_pour(poly));
        if is_hatched(poly) {
            report.warn(
                "pcb.pour_hatch_solid",
                "hatched polygon pour imported as a solid pour",
            );
        }
        let mut zone = pour(doc, poly, last_pour, names.of(poly.layer), pts, report);
        pour_rules.apply(&mut zone);
        stored_fills.carry(doc, index, &frame, &mut zone);
        board.zones.push(zone);
    }
    stored_fills.report(report);
    let pad_thermals = pour_rules.take_pad_thermals();
    pour_rules.report(report);
    report_dead_copper_touch(&board.zones, report);
    let planes = plane_pours(doc, &names, &board.outline, &split_planes, report);
    // A connect rule for some parts' pads gives them their own, where the
    // planes agree (#200).
    let at = &placed.at;
    give_pad_thermals(pad_thermals, doc, at, &planes, &mut board, report);
    // The plane pours themselves, for their voids: a polygon pour on a
    // plane layer comes first in the zones but is not the plane.
    let plane_ids: Vec<Uuid> = planes.iter().map(|z| z.uuid).collect();
    board.zones.extend(planes);

    for r in &p.regions {
        report_odd_flag(ODD_FLAG, "region", &r.common, report);
        report_unread_mask("pcb.keepout_mask_unread", r, report);
        // The route is shared with `board_drawn` (`draws_opening`).
        let route = region_route(r, doc);
        // Poured copper belongs to its polygon, imported above.
        if route == RegionRoute::Pour {
            continue;
        }
        if route != RegionRoute::Keepout {
            report_kept("region", pour_link(doc, &r.common), report);
        }
        let pts: Vec<Point> = r.outline.iter().map(|p| frame.world(*p)).collect();
        if route == RegionRoute::TooFewPoints {
            report.warn(
                "pcb.region_too_few_points",
                "region with fewer than 3 points not imported",
            );
            continue;
        }
        // A keepout region is a rule, also inside a footprint; its holes
        // let copper in (#34).
        if route == RegionRoute::Keepout {
            let before = region_holes::KeepoutsBefore::of(doc, &r.common, &board);
            keepout_area(doc, &r.common, &pts, keepout_layers, &mut board, report);
            region_holes::hole_keepouts(before, r, &frame, &mut board, report);
            continue;
        }
        // A footprint's region, or a free one that shapes its pad (#48).
        if let Some(owed) = place_linked(route, r, &pts, &placed, &mut board, &names, report) {
            pending.extend(owed);
            continue;
        }
        let solid = r.kind == 0 && !r.params.bool("ISBOARDCUTOUT");
        if solid && r.common.layer.is_plane() {
            let layer = names.of(r.common.layer);
            if r.holes_unread {
                plane_islands::report_holes_unread(&layer, report);
            }
            region_holes::report_outline_unread(r, &layer, "plane_void", report);
            let islands = region_holes::world_holes(r, &frame);
            voids.push(PlaneVoid {
                layer,
                outline: pts,
                islands,
            });
        } else if solid && r.common.layer.is_copper() {
            let layer = names.of(r.common.layer);
            let z = region_zone(doc, r, &frame, layer, pts, report);
            board.zones.push(z);
        } else {
            place_free(r, pts, doc, &mut board, &names, report);
        }
    }
    region_holes::report_trailing_bytes(&p.regions, report);
    for owed in pending {
        place_copper(owed, &placed, &mut board, report);
    }
    cut_planes(doc, &names, voids, &plane_ids, &mut board, report);
    // Openings regions and custom mask shapes draw replace the computed
    // ones (#45), before any opening is reported.
    apply_drawn(&placed, &mut board, report);
    // Once regions have given pads their shapes: the openings each pad's
    // own expansion took away.
    report_pad_openings(&placed, &board, report);
    // A percent paste rule sizes each pad on its final shape (#43), by the
    // rule that covers it (#50); not where the rules do not read.
    if !rules.paste.unread {
        apply_paste_percent(&placed, &mut board, rules.paste.sizing, report);
    }
    report_board_octagons(&placed, &board, report);
    // Openings the board's mask records give copper regions and fills
    // (#132).
    region_openings::place_region_openings(doc, &frame, &rules, &names, &mut board, report);
    // Once every pad has its final shape: a part whose own keepout keeps
    // out its own pads (#151).
    crate::own_keepout_pads::report_own_keepout_pads(&board, report);

    for (ty, n) in &p.skipped {
        let (code, what) = match ty {
            12 => ("pcb.body_dropped", "3D component body".to_string()),
            t => ("pcb.primitive_dropped", format!("PCB primitive type {t}")),
        };
        for _ in 0..*n {
            report.warn_detail(
                code,
                format!("{what} not imported"),
                serde_json::json!({ "primitive": ty }),
            );
        }
    }
    // Dimensions, before the layer reports so theirs are counted (#97).
    dimensions::add_dimensions(as_read, &frame, &names, &mut board.free.dimensions, report);
    stackup::report_stack(&doc.board.stack, report);
    names.report_unmapped(report);
    report_layer_ids(&doc.primitives, report);
    // Its mechanical layer pairs (#84); no drawing moves.
    board.options.mechanical_pairs =
        mech_pairs::board_pairs(&doc.board.mechanical_pairs, &names, report);
    // Its mechanical layers, after the copper (signex #3133).
    let mechanical = names.mechanical_rows(&board);
    board.layers.extend(mechanical);
    // Last: every pass above addresses a pad by its slot.
    lift_free_pads(&mut board, report);
    Ok(board)
}

const SPLIT_LINE_DROPPED: &str = "plane split line not imported: a plane is one pour on its net, or none for a plane outside the stack";

/// The board's code for a keepout flag byte that is not the keepout value.
const ODD_FLAG: &str = "pcb.keepout_flag_unexpected";

const PLANE_VOID: &str =
    "fill or region on an internal plane imported as a void (keepout) in the plane's pour";

/// A footprint text's or pad's own turn: Altium's turns are counter-clockwise with
/// Y up, Signex's run the other way on its Y-down board, and on a
/// bottom-side footprint (mirrored) the own turn counts the other way again.
fn text_own_turn(fp: &Footprint, comp_rotation: f64, text_rotation: f64) -> f64 {
    if fp.is_bottom_side() {
        deg(text_rotation - comp_rotation)
    } else {
        deg(comp_rotation - text_rotation)
    }
}

/// Whether an item is a keepout: flagged as one, or on the keep-out layer.
pub(crate) fn is_keepout(c: &apcb::Common) -> bool {
    c.keepout || c.layer == Layer::KEEP_OUT
}

/// Signex numbers nets from 1; 0 is "no net".
fn net_number(n: Option<u16>) -> u32 {
    n.map_or(0, |n| u32::from(n) + 1)
}

pub(crate) fn pad_net(doc: &PcbDoc, n: Option<u16>) -> Option<PadNet> {
    let i = n?;
    let name = doc.nets.get(usize::from(i))?;
    Some(PadNet {
        number: u32::from(i) + 1,
        name: crate::overline::name(name),
    })
}

fn segment(frame: &Frame, a: Pt, b: Pt, width: f64, layer: String, net: Option<u16>) -> Segment {
    Segment {
        attributes: Default::default(),
        locked: false,
        uuid: Uuid::new_v4(),
        start: frame.world(a),
        end: frame.world(b),
        width: mm(width),
        layer,
        net: net_number(net),
        unknown_columns: Default::default(),
    }
}

/// Board space -> Signex: shift so the outline's top-left is (0, 0), flip Y.
struct Frame {
    min_x: f64,
    max_y: f64,
}

impl Frame {
    fn for_doc(doc: &PcbDoc) -> Self {
        let mut pts: Vec<Pt> = outline(&doc.board.outline);
        if pts.is_empty() {
            let p = &doc.primitives;
            pts.extend(p.tracks.iter().flat_map(|t| [t.a, t.b]));
            pts.extend(p.pads.iter().map(|x| x.position));
            pts.extend(p.vias.iter().map(|x| x.position));
            pts.extend(doc.components.iter().map(|c| c.position));
        }
        if pts.is_empty() {
            pts.push(doc.board.origin);
        }
        Self {
            min_x: pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            max_y: pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        }
    }

    fn world(&self, p: Pt) -> Point {
        Point::new(mm(p.x - self.min_x), mm(self.max_y - p.y))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::geometry::on_arc;
    use super::planes::{PULLBACK_NOT_APPLIED, SPLIT_PLANE_NETS_LOST};
    use super::zones::POUR_FILL;
    use super::*;
    use crate::board_areas;
    use crate::keepouts::KEEPOUT_FILL;
    use altium_format::pcb::Vertex;
    use signex_types::pcb::Zone;
    use signex_types::pcb_pad_mask::{MaskKind, MaskValue, PadMask};

    #[test]
    fn fp_local_inverts_the_renderer_rotation() {
        let mut fp = free_pad_holder(
            &apcb::Pad::default(),
            &Frame {
                min_x: 0.0,
                max_y: 0.0,
            },
        );
        fp.position = Point::new(10.0, 20.0);
        fp.rotation = 90.0;
        let local = Point::new(1.0, 0.0);
        let r = rotate(local, fp.rotation);
        let world = Point::new(fp.position.x + r.x, fp.position.y + r.y);
        let back = fp_local(&fp, world);
        assert!((back.x - 1.0).abs() < 1e-9 && back.y.abs() < 1e-9);
    }

    /// A one-component board: the component on `layer` at (1000, 2000) mil
    /// turned by `rotation`, with one surface pad at (1100, 2050) mil.
    pub(crate) fn one_pad_board(layer: Layer, rotation: f64) -> PcbDoc {
        let component = apcb::Component {
            layer,
            position: Pt::new(1000.0, 2000.0),
            rotation,
            pattern: "SOT23".into(),
            unique_id: "ABCDEFGH".into(),
            ..Default::default()
        };
        let mut pad = apcb::Pad {
            name: "1".into(),
            position: Pt::new(1100.0, 2050.0),
            size_top: Pt::new(20.0, 40.0),
            size_bottom: Pt::new(20.0, 40.0),
            rotation,
            ..Default::default()
        };
        pad.common.component = Some(0);
        pad.common.layer = layer;
        PcbDoc {
            components: vec![component],
            primitives: apcb::Primitives {
                pads: vec![pad],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Placed the way Signex places it, every pad lands 100 mil right of
    /// and 50 mil above its component (Y down: +2.54 mm, -1.27 mm), on
    /// either side and at every quarter turn.
    #[test]
    fn pads_land_where_the_source_puts_them_on_both_sides() {
        for layer in [Layer::TOP, Layer::BOTTOM] {
            for rotation in [0.0, 90.0, 180.0, 270.0] {
                let board = convert(&one_pad_board(layer, rotation), &mut Report::default())
                    .expect("converts");
                let fp = &board.footprints[0];
                let world = crate::check::signex_world(fp, fp.pads[0].position);
                let (dx, dy) = (world.x - fp.position.x, world.y - fp.position.y);
                assert!(
                    (dx - 2.54).abs() < 1e-6 && (dy + 1.27).abs() < 1e-6,
                    "{} at {rotation}: pad off by ({dx}, {dy})",
                    fp.layer
                );
            }
        }
    }

    #[test]
    fn a_bottom_pad_track_end_counts_on_its_own_pad() {
        let mut doc = one_pad_board(Layer::BOTTOM, 90.0);
        doc.nets = vec!["N1".into()];
        doc.primitives.pads[0].common.net = Some(0);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer::BOTTOM,
                net: Some(0),
                ..Default::default()
            },
            a: Pt::new(1100.0, 2050.0),
            b: Pt::new(1300.0, 2050.0),
            width: 10.0,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let check = crate::check::track_ends(&board);
        assert_eq!(check.ends, 2);
        assert_eq!(check.on_own_net_pad, 1);
        assert_eq!(check.on_other_net_pad, 0);
    }

    #[test]
    fn output_names_no_source_tool() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        // A free pad, and a track on a layer Signex has no name for.
        let mut free = doc.primitives.pads[0].clone();
        free.common.component = None;
        doc.primitives.pads.push(free);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer(80),
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 10.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.generator, crate::GENERATOR);
        assert_eq!(board.free.pads.len(), 1);
        assert!(board.graphics.iter().any(|g| g.layer == "Unmapped80"));
        assert!(
            board.footprints[0]
                .properties
                .iter()
                .all(|p| !p.key.to_ascii_lowercase().contains("unique"))
        );
        // Taken before the board moves into the writer.
        let footprint_id = board.footprints[0].uuid;
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        assert!(!text.to_ascii_lowercase().contains("altium"), "{text}");
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(
            messages.contains(&"source layer 80 has no Signex layer; its items are on Unmapped80")
        );
        // The component's unique id is no longer dropped: the footprint's
        // id derives from it.
        assert!(!messages.iter().any(|m| m.contains("unique id dropped")));
        let want = crate::source_ids::SourceIds::new("", "footprint").id("ABCDEFGH", "", 0);
        assert_eq!(footprint_id, want);
    }

    /// A board of one free pad `F` on net 1 at (1100, 2050) mil, turned 90
    /// degrees, with a track from (1000, 2150) mil ending on it.
    fn free_pad_doc() -> PcbDoc {
        let mut pad = apcb::Pad {
            name: "F".into(),
            position: Pt::new(1100.0, 2050.0),
            size_top: Pt::new(20.0, 40.0),
            size_bottom: Pt::new(20.0, 40.0),
            rotation: 90.0,
            ..Default::default()
        };
        pad.common.layer = Layer::TOP;
        pad.common.net = Some(0);
        let track = apcb::Track {
            common: apcb::Common {
                layer: Layer::TOP,
                net: Some(0),
                ..Default::default()
            },
            a: Pt::new(1000.0, 2150.0),
            b: Pt::new(1100.0, 2050.0),
            width: 10.0,
        };
        PcbDoc {
            nets: vec!["N1".into()],
            primitives: apcb::Primitives {
                pads: vec![pad],
                tracks: vec![track],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A free pad is a free primitive of the board at its board position
    /// and turn, on its net, with no holder footprint and no report of one.
    #[test]
    fn a_free_pad_lands_in_the_boards_free_pads() {
        let doc = free_pad_doc();
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.footprints.is_empty());
        assert_eq!(board.free.pads.len(), 1);
        let pad = &board.free.pads[0];
        let want = world_of(&doc, doc.primitives.pads[0].position);
        assert!((pad.position.x - want.x).abs() < 1e-9, "{:?}", pad.position);
        assert!((pad.position.y - want.y).abs() < 1e-9, "{:?}", pad.position);
        assert!(want.x > 1.0 && want.y > 1.0, "{want:?}");
        // The source turn counter-clockwise, as a board turn.
        assert!((pad.rotation - deg(-90.0)).abs() < 1e-9, "{}", pad.rotation);
        assert_eq!(pad.number, "F");
        assert_eq!(pad.net.as_ref().map(|n| n.number), Some(1));
        assert!(
            report
                .items()
                .iter()
                .all(|i| i.code != "pcb.free_pad_holder")
        );
    }

    /// The board with a free pad saves, and its free pad reads back with
    /// its position, turn, layers, net and rule-following mask.
    #[test]
    fn a_board_with_a_free_pad_saves_and_reads_back() {
        let board = convert(&free_pad_doc(), &mut Report::default()).expect("converts");
        let want = board.free.pads[0].clone();
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        let back = signex_types::format::SnxPcb::parse(&text)
            .expect("reads back")
            .board;
        assert!(back.footprints.is_empty());
        assert_eq!(back.free.pads.len(), 1);
        let got = &back.free.pads[0];
        assert!((got.position.x - want.position.x).abs() < 1e-6);
        assert!((got.position.y - want.position.y).abs() < 1e-6);
        assert!((got.rotation - want.rotation).abs() < 1e-9);
        assert_eq!(got.layers, want.layers);
        assert_eq!(got.net.as_ref().map(|n| n.number), Some(1));
        assert_eq!(got.number, "F");
        assert_eq!(got.shape, want.shape);
        assert!(got.mask.is_rule());
        assert_eq!(got.uuid, want.uuid);
    }

    /// A free pad kept in its holder (its own paste value) saves too.
    #[test]
    fn a_board_with_a_free_pad_kept_in_its_holder_saves() {
        let mut doc = free_pad_doc();
        doc.primitives.pads[0].paste_expansion = Some(-10.0);
        let board = convert(&doc, &mut Report::default()).expect("converts");
        assert!(board.free.pads.is_empty());
        assert_eq!(board.footprints.len(), 1);
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        let back = signex_types::format::SnxPcb::parse(&text)
            .expect("reads back")
            .board;
        assert_eq!(back.footprints.len(), 1);
        assert_eq!(back.footprints[0].pads[0].number, "F");
    }

    /// A component's pad stays in its footprint beside a free pad.
    #[test]
    fn a_component_pad_and_a_free_pad_give_one_footprint_and_one_free_pad() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let mut free = doc.primitives.pads[0].clone();
        free.common.component = None;
        free.name = "F".into();
        doc.primitives.pads.push(free);
        let board = convert(&doc, &mut Report::default()).expect("converts");
        assert_eq!(board.footprints.len(), 1);
        assert_eq!(board.footprints[0].footprint_id, "SOT23");
        assert_eq!(board.footprints[0].pads.len(), 1);
        assert_eq!(board.footprints[0].pads[0].number, "1");
        assert_eq!(board.free.pads.len(), 1);
        assert_eq!(board.free.pads[0].number, "F");
        let want = world_of(&doc, doc.primitives.pads[1].position);
        assert!((board.free.pads[0].position.x - want.x).abs() < 1e-9);
        assert!((board.free.pads[0].position.y - want.y).abs() < 1e-9);
    }

    /// A track ending on a free pad counts as an end on its pad, placed
    /// where the pad holds its board position.
    #[test]
    fn a_track_end_counts_on_a_free_pad() {
        let board = convert(&free_pad_doc(), &mut Report::default()).expect("converts");
        let check = crate::check::track_ends(&board);
        assert_eq!(check.ends, 2);
        assert_eq!(check.on_own_net_pad, 1);
        assert_eq!(check.on_other_net_pad, 0);
    }

    #[test]
    fn the_drill_layers_map_to_signex_layers() {
        let names = LayerNames::from_params(&Default::default(), &HashMap::new());
        assert_eq!(names.of(Layer::DRILL_DRAWING), "DrillDrawing");
        assert_eq!(names.of(Layer::DRILL_GUIDE), "Notes");
        let mut report = Report::default();
        names.report_unmapped(&mut report);
        assert!(report.is_empty());
    }

    /// A doc whose copper stack is `stack`, top to bottom.
    fn stacked(stack: &[Layer]) -> PcbDoc {
        let mut doc = PcbDoc::default();
        doc.board.copper_stack = stack.iter().map(|l| (*l, String::new())).collect();
        doc
    }

    #[test]
    fn planes_take_their_stack_place_among_the_inner_layers() {
        let (mid1, plane1, plane2) = (Layer(2), Layer(39), Layer(40));
        let mut doc = stacked(&[Layer::TOP, plane1, mid1, plane2, Layer::BOTTOM]);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: mid1,
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 10.0,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let layers: Vec<(&str, &str)> = board
            .layers
            .iter()
            .map(|l| (l.name.as_str(), l.layer_type.as_str()))
            .collect();
        assert_eq!(
            layers,
            [
                ("TopCopper", "signal"),
                ("Inner1Copper", "plane"),
                ("Inner2Copper", "signal"),
                ("Inner3Copper", "plane"),
                ("BottomCopper", "signal"),
            ]
        );
        assert_eq!(board.segments[0].layer, "Inner2Copper");
    }

    #[test]
    fn a_stack_past_the_signex_limit_is_refused() {
        let mut stack = vec![Layer::TOP];
        stack.extend((2..=31u32).map(Layer));
        stack.extend((39..=41u32).map(Layer));
        stack.push(Layer::BOTTOM);
        assert_eq!(stack.len(), 35);
        let err = convert(&stacked(&stack), &mut Report::default()).unwrap_err();
        assert!(matches!(
            err,
            ConvertError::TooManyCopperLayers { count: 35, max: 32 }
        ));
        let mut fits = vec![Layer::TOP];
        fits.extend((2..=31u32).map(Layer));
        fits.push(Layer::BOTTOM);
        let board = convert(&stacked(&fits), &mut Report::default()).expect("32 layers fit");
        assert_eq!(board.layers[30].name, "Inner30Copper");
    }

    #[test]
    fn keepouts_become_keepout_zones_on_the_copper_they_keep_clear() {
        let mut doc = stacked(&[Layer::TOP, Layer(39), Layer::BOTTOM]);
        let square = vec![
            Pt::new(0.0, 0.0),
            Pt::new(100.0, 0.0),
            Pt::new(100.0, 100.0),
            Pt::new(0.0, 100.0),
        ];
        // A keepout region on the keep-out layer: every copper layer.
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::KEEP_OUT,
                ..Default::default()
            },
            outline: square.clone(),
            ..Default::default()
        });
        // A fill flagged keepout on the bottom: that layer only.
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer::BOTTOM,
                keepout: true,
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(50.0, 50.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        // A keepout line on the keep-out layer: a thin keepout on every
        // copper layer.
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer::KEEP_OUT,
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 10.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let keepouts: Vec<&str> = board
            .zones
            .iter()
            .filter(|z| z.fill_type == KEEPOUT_FILL)
            .map(|z| z.layer.as_str())
            .collect();
        // Tracks convert first, then fills, then regions.
        assert_eq!(
            keepouts,
            [
                "TopCopper",
                "Inner1Copper",
                "BottomCopper",
                "BottomCopper",
                "TopCopper",
                "Inner1Copper",
                "BottomCopper"
            ]
        );
        assert!(board.graphics.is_empty());
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        assert!(!text.contains("KeepOut"), "{text}");
    }

    #[test]
    fn polygon_pours_are_refilled_pours_and_fills_stay_solid() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.nets = vec!["GND".into()];
        let corner = |x: f64, y: f64| Vertex {
            at: Pt::new(x, y),
            arc: None,
        };
        doc.polygons.push(apcb::Polygon {
            layer: Layer::BOTTOM,
            net: Some(0),
            vertices: vec![
                corner(0.0, 0.0),
                corner(1000.0, 0.0),
                corner(1000.0, 1000.0),
                corner(0.0, 1000.0),
            ],
            params: altium_format::Params::parse(b"|POURINDEX=3|"),
        });
        // Poured first in the source, so it wins: the higher priority.
        doc.polygons.push(apcb::Polygon {
            layer: Layer::BOTTOM,
            net: None,
            vertices: vec![
                corner(100.0, 100.0),
                corner(200.0, 100.0),
                corner(200.0, 200.0),
            ],
            params: altium_format::Params::parse(b"|POURINDEX=1|"),
        });
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer::TOP,
                net: Some(0),
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 100.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let pours: Vec<&Zone> = board
            .zones
            .iter()
            .filter(|z| z.layer == "BottomCopper")
            .collect();
        assert_eq!(pours.len(), 2);
        let (later, first) = (pours[0], pours[1]);
        assert_eq!(later.fill_type, POUR_FILL);
        assert_eq!((later.net, later.net_name.as_str()), (1, "GND"));
        assert_eq!((later.priority, first.priority), (0, 2));
        assert_eq!(later.clearance, 0.0, "a pour defers to the board clearance");
        let fill = board
            .zones
            .iter()
            .find(|z| z.layer == "TopCopper")
            .expect("the fill");
        assert_eq!(fill.fill_type, "solid");
    }

    fn square(size: f64) -> Vec<Vertex> {
        [(0.0, 0.0), (size, 0.0), (size, size), (0.0, size)]
            .iter()
            .map(|&(x, y)| Vertex {
                at: Pt::new(x, y),
                arc: None,
            })
            .collect()
    }

    #[test]
    fn a_plane_is_a_pour_over_the_board_and_its_split_lines_are_reported() {
        let plane = Layer(39);
        let mut doc = stacked(&[Layer::TOP, plane, Layer::BOTTOM]);
        doc.board.outline = square(1000.0);
        doc.board.params = altium_format::Params::parse(b"|PLANE1NETNAME=GND|");
        doc.nets = vec!["VCC".into(), "GND".into()];
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: plane,
                ..Default::default()
            },
            a: Pt::new(500.0, 0.0),
            b: Pt::new(500.0, 1000.0),
            width: 20.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.segments.is_empty(), "a split line is not copper");
        let pour = board
            .zones
            .iter()
            .find(|z| z.layer == "Inner1Copper")
            .expect("the plane pour");
        assert_eq!(pour.fill_type, POUR_FILL);
        assert_eq!((pour.net, pour.net_name.as_str()), (2, "GND"));
        assert_eq!(pour.outline.len(), 4);
        assert!(
            report
                .entries()
                .any(|(m, n)| m == SPLIT_LINE_DROPPED && n == 1)
        );
        assert!(
            report
                .entries()
                .any(|(m, n)| m == SPLIT_PLANE_NETS_LOST && n == 1)
        );
    }

    /// A board with a pour on `layer` over its whole 1000 mil square, the
    /// board's polygon 0, and net GND.
    fn poured_board(stack: &[Layer], layer: Layer) -> PcbDoc {
        let mut doc = stacked(stack);
        doc.board.outline = square(1000.0);
        doc.nets = vec!["GND".into()];
        doc.polygons.push(apcb::Polygon {
            layer,
            net: Some(0),
            vertices: square(1000.0),
            params: altium_format::Params::parse(b"|POURINDEX=1|"),
        });
        doc
    }

    /// A 10 mil track of net GND across the board at `y` on `layer`, with
    /// polygon link `polygon`.
    fn linked_track(layer: Layer, y: f64, polygon: Option<u16>) -> apcb::Track {
        apcb::Track {
            common: apcb::Common {
                layer,
                net: Some(0),
                polygon,
                ..Default::default()
            },
            a: Pt::new(100.0, y),
            b: Pt::new(900.0, y),
            width: 10.0,
        }
    }

    /// The reasons of the board's `pcb.pour_piece_kept` lines, sorted.
    fn kept_reasons(report: &Report) -> Vec<String> {
        let mut reasons: Vec<String> = (report.items().iter())
            .filter(|i| i.code == "pcb.pour_piece_kept")
            .map(|i| i.detail["reason"].as_str().unwrap_or("").to_owned())
            .collect();
        reasons.sort();
        reasons
    }

    /// #195: a pour's own tracks and arcs (linked to it on its own signal
    /// layer, as a hatched pour's grid is) are not imported, as Signex
    /// fills the pour again. Kept as before: a free track and arc (link
    /// 0xFFFF), a piece of a plane's outline (0xFFFE), and a keepout, which
    /// stays a keepout though it is linked. Kept as before with a warning:
    /// a link past the board's polygons, and one to a pour on another
    /// layer.
    #[test]
    fn a_pours_own_tracks_and_arcs_are_not_imported() {
        let mut doc = poured_board(&[Layer::TOP, Layer::BOTTOM], Layer::TOP);
        let mut keepout = linked_track(Layer::TOP, 600.0, Some(0));
        keepout.common.keepout = true;
        doc.primitives.tracks = vec![
            linked_track(Layer::TOP, 100.0, Some(0)),
            linked_track(Layer::TOP, 200.0, None),
            linked_track(Layer::TOP, 300.0, Some(apcb::PLANE_OUTLINE_PIECE)),
            linked_track(Layer::TOP, 400.0, Some(5)),
            linked_track(Layer::BOTTOM, 500.0, Some(0)),
            keepout,
        ];
        let arc = |polygon: Option<u16>, radius: f64| apcb::Arc {
            common: linked_track(Layer::TOP, 0.0, polygon).common,
            center: Pt::new(500.0, 500.0),
            radius,
            start: 0.0,
            end: 90.0,
            width: 10.0,
        };
        doc.primitives.arcs = vec![arc(Some(0), 100.0), arc(None, 200.0)];
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let mut ys: Vec<f64> = board.segments.iter().map(|s| s.start.y).collect();
        ys.sort_by(f64::total_cmp);
        assert_eq!(
            ys,
            vec![mm(500.0), mm(600.0), mm(700.0), mm(800.0)],
            "the other-layer, dangling, 0xFFFE and free tracks"
        );
        assert_eq!(board.free.arcs.len(), 1, "the free arc, not the pour's");
        assert_eq!(board.zones.len(), 2, "the pour and the keepout");
        assert_eq!(kept_reasons(&report), ["no_pour", "other_layer"]);
    }

    /// #195 review: a linked track on an internal plane is a split line,
    /// as before: dropped, said, and the plane counted as split.
    #[test]
    fn a_linked_track_on_a_plane_is_a_split_line() {
        let plane = Layer(39);
        let mut doc = poured_board(&[Layer::TOP, plane, Layer::BOTTOM], plane);
        doc.board.params = altium_format::Params::parse(b"|PLANE1NETNAME=GND|");
        doc.primitives.tracks = vec![linked_track(plane, 500.0, Some(0))];
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.segments.is_empty());
        assert!(
            report
                .entries()
                .any(|(m, n)| m == SPLIT_LINE_DROPPED && n == 1)
        );
        assert!(kept_reasons(&report).is_empty());
    }

    /// #195 review: a link to a polygon the import leaves out (fewer than
    /// three corners) names no pour: the track is free copper, said.
    #[test]
    fn a_link_to_a_pour_not_imported_keeps_the_track() {
        let mut doc = poured_board(&[Layer::TOP, Layer::BOTTOM], Layer::TOP);
        doc.polygons[0].vertices.truncate(2);
        doc.primitives.tracks = vec![linked_track(Layer::TOP, 500.0, Some(0))];
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.segments.len(), 1);
        assert_eq!(kept_reasons(&report), ["no_pour"]);
    }

    /// #195 review: a region linked past the board's polygons is free
    /// copper, said; one linked to its pour on the pour's layer is not.
    #[test]
    fn a_dangling_region_link_keeps_the_region() {
        let mut doc = poured_board(&[Layer::TOP, Layer::BOTTOM], Layer::TOP);
        let region = |polygon: Option<u16>| apcb::Region {
            common: linked_track(Layer::TOP, 0.0, polygon).common,
            outline: [(100.0, 100.0), (200.0, 100.0), (200.0, 200.0)]
                .map(|(x, y)| Pt::new(x, y))
                .to_vec(),
            params: altium_format::Params::parse(b"|KIND=0|"),
            ..Default::default()
        };
        doc.primitives.regions = vec![region(Some(0)), region(Some(7))];
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.zones.len(), 2, "the pour and the dangling region");
        assert_eq!(kept_reasons(&report), ["no_pour"]);
    }

    #[test]
    fn a_plane_pour_is_pulled_back_from_the_board_edge() {
        let mut doc = stacked(&[Layer::TOP, Layer(39), Layer::BOTTOM]);
        doc.board.outline = square(1000.0);
        doc.board.params =
            altium_format::Params::parse(b"|PLANE1NETNAME=GND|PLANE1PULLBACK=20mil|");
        doc.nets = vec!["GND".into()];
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pour = board
            .zones
            .iter()
            .find(|z| z.layer == "Inner1Copper")
            .expect("the plane pour");
        assert_eq!(pour.outline.len(), 4);
        // 20 mil = 0.508 mm in from each side of the 25.4 mm board.
        for p in &pour.outline {
            for v in [p.x, p.y] {
                let edge = v.min(25.4 - v);
                assert!((edge - 0.508).abs() < 1e-6, "{p:?}");
            }
        }
        assert!(report.entries().all(|(m, _)| m != PULLBACK_NOT_APPLIED));
    }

    #[test]
    fn fills_and_free_regions_on_a_plane_are_voids_in_its_pour() {
        let plane = Layer(39);
        let mut doc = stacked(&[Layer::TOP, plane, Layer::BOTTOM]);
        doc.board.outline = square(1000.0);
        doc.board.params = altium_format::Params::parse(b"|PLANE1NETNAME=GND|");
        doc.nets = vec!["GND".into()];
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: plane,
                net: Some(0),
                ..Default::default()
            },
            a: Pt::new(100.0, 100.0),
            b: Pt::new(200.0, 200.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: plane,
                ..Default::default()
            },
            outline: vec![
                Pt::new(300.0, 300.0),
                Pt::new(400.0, 300.0),
                Pt::new(400.0, 400.0),
            ],
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let on_plane: Vec<&str> = board
            .zones
            .iter()
            .filter(|z| z.layer == "Inner1Copper")
            .map(|z| z.fill_type.as_str())
            .collect();
        // Both lie strictly inside the plane: holes in its pour (#3).
        assert_eq!(on_plane, [POUR_FILL]);
        let pour = board.zones.iter().find(|z| z.layer == "Inner1Copper");
        assert_eq!(pour.map(|z| z.holes.len()), Some(2));
        // The fill's corners, then the region's, on the board (Y down from
        // the 1000 mil top).
        let at = |x: f64, y: f64| Point::new(x * 0.0254, (1000.0 - y) * 0.0254);
        let fill = [
            (100.0, 100.0),
            (200.0, 100.0),
            (200.0, 200.0),
            (100.0, 200.0),
        ];
        let region = [(300.0, 300.0), (400.0, 300.0), (400.0, 400.0)];
        let holes = &pour.expect("the pour").holes;
        for (hole, want) in holes.iter().zip([&fill[..], &region[..]]) {
            assert_eq!(hole.len(), want.len());
            for (p, &(x, y)) in hole.iter().zip(want) {
                let q = at(x, y);
                assert!(
                    (p.x - q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9,
                    "{p:?}"
                );
            }
        }
        assert!(board.zones.iter().all(|z| z.fill_type != "solid"));
        assert!(report.entries().all(|(m, _)| m != PLANE_VOID));
    }

    #[test]
    fn a_board_mid_layer_outside_the_stack_is_unmapped() {
        // Mid 2 is the board's only inner layer, so it is Inner1Copper;
        // mid 1 is not in the stack and must not borrow that name.
        let mut doc = stacked(&[Layer::TOP, Layer(3), Layer::BOTTOM]);
        doc.primitives.tracks.push(apcb::Track {
            common: apcb::Common {
                layer: Layer(2),
                ..Default::default()
            },
            a: Pt::new(0.0, 0.0),
            b: Pt::new(100.0, 0.0),
            width: 10.0,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.segments[0].layer, "Unmapped2");
        assert!(
            report
                .entries()
                .any(|(m, _)| m == "source layer 2 has no Signex layer; its items are on Unmapped2")
        );
        // A library has no stack: the mid number names the layer.
        let names = LayerNames::from_params(&Default::default(), &HashMap::new());
        assert_eq!(names.of(Layer(2)), "Inner1Copper");
    }

    #[test]
    fn short_regions_and_footprint_regions_are_reported() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                ..Default::default()
            },
            outline: vec![Pt::new(0.0, 0.0), Pt::new(100.0, 0.0)],
            ..Default::default()
        });
        // Copper whose outline crosses itself, a figure eight, is its two
        // lobes (#63): with no net and no pad under them, two copper
        // drawings. Silkscreen inside a footprint is its filled drawing
        // (#58), whatever its outline.
        for layer in [Layer::TOP, Layer::TOP_OVERLAY] {
            doc.primitives.regions.push(apcb::Region {
                common: apcb::Common {
                    layer,
                    component: Some(0),
                    ..Default::default()
                },
                outline: vec![
                    Pt::new(950.0, 1950.0),
                    Pt::new(1050.0, 2050.0),
                    Pt::new(1050.0, 1950.0),
                    Pt::new(950.0, 2050.0),
                ],
                params: altium_format::Params::parse(b"|KIND=0|"),
                ..Default::default()
            });
        }
        // Simple copper that states no kind is not confirmed.
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                component: Some(0),
                ..Default::default()
            },
            outline: vec![
                Pt::new(950.0, 1950.0),
                Pt::new(1050.0, 1950.0),
                Pt::new(1050.0, 2050.0),
            ],
            ..Default::default()
        });
        // Silkscreen whose outline was not read whole is still dropped.
        let mut lossy = doc.primitives.regions[3].clone();
        lossy.common.layer = Layer::TOP_OVERLAY;
        lossy.params = altium_format::Params::parse(b"|KIND=0|");
        lossy.outline_lossy = true;
        doc.primitives.regions.push(lossy);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.zones.is_empty());
        let layers: Vec<&str> = (board.footprints[0].graphics.iter())
            .map(|g| g.layer.as_str())
            .collect();
        assert_eq!(layers, ["TopSilkscreen", "TopCopper", "TopCopper"]);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&"region with fewer than 3 points not imported"));
        assert!(messages.contains(&"region inside a placed footprint not imported"));
        assert!(
            report
                .entries()
                .any(|(m, n)| m == board_areas::FOOTPRINT_REGION_DROPPED && n == 2)
        );
        let split = report.items().iter();
        let split: Vec<_> = split
            .filter(|i| i.code == "pcb.footprint_region_split")
            .collect();
        assert_eq!(split.len(), 1);
        assert_eq!(split[0].detail["pieces"], 2);
        let reasons: Vec<&str> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.footprint_region_dropped")
            .map(|i| i.detail["reason"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            reasons,
            [
                "it does not state kind 0 (copper or an opening)",
                "its outline was not read whole (a corner that is no number, holes, or holes that did not read)",
            ]
        );
    }

    /// A free pad's openings are reported once. Its own paste value has no
    /// place on a free pad, so it stays in its own footprint, reported.
    #[test]
    fn a_free_pad_with_its_paste_removed_is_reported_once() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let mut free = doc.primitives.pads[0].clone();
        free.common.component = None;
        free.name = "F".into();
        // 20 x 40 mil: -10 mil takes the paste opening away.
        free.paste_expansion = Some(-10.0);
        doc.primitives.pads.push(free);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.free.pads.is_empty());
        let holder = board
            .footprints
            .iter()
            .find(|f| f.footprint_id == FREE_PAD_FOOTPRINT)
            .expect("the free pad stays in its holder");
        assert_eq!(holder.pads[0].layers, ["TopCopper", "TopSolderMask"]);
        let kept: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.free_pad_kept_in_holder")
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].detail["pad"], "F");
        assert_eq!(
            kept[0].detail["reasons"],
            serde_json::json!(["its own mask or paste value has no place on a free pad"])
        );
        assert_eq!(
            kept[0].message,
            "free pad kept in its own footprint: its own mask or paste value has no place on a free pad"
        );
        let removed: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_paste_removed")
            .collect();
        assert_eq!(removed.len(), 1);
        // The board's one line for its pads (#91) names the pad.
        assert_eq!(removed[0].detail["pads"], serde_json::json!(["F"]));
        // Its holder's importer id is not shown, nor the board slot.
        assert!(
            removed[0].message.starts_with("pad F has no paste opening"),
            "{}",
            removed[0].message
        );
        assert!(removed[0].detail.get("footprint").is_none());
        assert!(removed[0].detail.get("footprint_slot").is_none());
    }

    /// A region outline (mils) around `centre`: an L whose upright holds
    /// the centre, clear of its corners.
    pub(crate) fn l_around(centre: Pt) -> Vec<Pt> {
        [
            (-10.0, -10.0),
            (20.0, -10.0),
            (20.0, 0.0),
            (5.0, 0.0),
            (5.0, 20.0),
            (-10.0, 20.0),
        ]
        .iter()
        .map(|&(x, y)| Pt::new(centre.x + x, centre.y + y))
        .collect()
    }

    pub(crate) fn linked_region(layer: Layer, outline: Vec<Pt>) -> apcb::Region {
        apcb::Region {
            common: apcb::Common {
                layer,
                component: Some(0),
                ..Default::default()
            },
            outline,
            params: altium_format::Params::parse(b"|KIND=0|PADINDEX=1|"),
            ..Default::default()
        }
    }

    /// Make the board's pad a 1 mil round pad, the placeholder size a pad
    /// whose shape is a region carries.
    pub(crate) fn placeholder_pad(doc: &mut PcbDoc) {
        let pad = &mut doc.primitives.pads[0];
        pad.size_top = Pt::new(1.0, 1.0);
        pad.size_bottom = Pt::new(1.0, 1.0);
        pad.shape_top = APadShape::Round;
        pad.shape_bottom = APadShape::Round;
    }

    /// Where source point `p` of `doc` lands on the board.
    pub(crate) fn world_of(doc: &PcbDoc, p: Pt) -> Point {
        Frame::for_doc(doc).world(p)
    }

    /// Assert that each of `points` (board frame) lands on the corner of
    /// `outline` (source frame of `doc`); `what` names the case.
    pub(crate) fn assert_lands_on(doc: &PcbDoc, points: &[Point], outline: &[Pt], what: &str) {
        assert_eq!(points.len(), outline.len(), "{what}");
        for (drawn, source) in points.iter().zip(outline) {
            let want = world_of(doc, *source);
            assert!(
                (drawn.x - want.x).abs() < 1e-4 && (drawn.y - want.y).abs() < 1e-4,
                "{what}: corner at {drawn:?}, region at {want:?}"
            );
        }
    }

    /// Assert that each corner of `pad`'s custom outline, placed the way
    /// Signex places a pad of `fp`, lands on the corner of the region
    /// `outline` (source frame of `doc`); `what` names the case.
    pub(crate) fn assert_on_region(
        doc: &PcbDoc,
        fp: &signex_types::pcb::Footprint,
        pad: &signex_types::pcb::Pad,
        outline: &[Pt],
        what: &str,
    ) {
        let frame = Frame::for_doc(doc);
        assert_eq!(pad.custom_outline.len(), outline.len(), "{what}");
        for (corner, source) in pad.custom_outline.iter().zip(outline) {
            let local = Point::new(pad.position.x + corner.x, pad.position.y + corner.y);
            let drawn = crate::check::signex_world(fp, local);
            let want = frame.world(*source);
            assert!(
                (drawn.x - want.x).abs() < 1e-4 && (drawn.y - want.y).abs() < 1e-4,
                "{what}: corner at {drawn:?}, region at {want:?}"
            );
        }
    }

    /// Placed the way Signex places a pad, each corner of the custom
    /// outline lands on the region's corner, on both sides and at every
    /// quarter turn.
    #[test]
    fn a_linked_region_becomes_the_custom_outline_of_its_pad() {
        // Each corner lands on the region's corner: `assert_on_region`.
        for layer in [Layer::TOP, Layer::BOTTOM] {
            for rotation in [0.0, 90.0, 180.0, 270.0] {
                let mut doc = one_pad_board(layer, rotation);
                placeholder_pad(&mut doc);
                let outline = l_around(doc.primitives.pads[0].position);
                doc.primitives
                    .regions
                    .push(linked_region(layer, outline.clone()));
                let mut report = Report::default();
                let board = convert(&doc, &mut report).expect("converts");
                let fp = &board.footprints[0];
                let pad = &fp.pads[0];
                assert_eq!(pad.shape, PadShape::Custom, "{} at {rotation}", fp.layer);
                assert_eq!(pad.custom_outline.len(), 6);
                assert!(signex_types::pcb_pad_shape::pad_shape_fault(pad).is_none());
                let what = format!("{} at {rotation}", fp.layer);
                assert_on_region(&doc, fp, pad, &outline, &what);
                let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
                assert!(messages.contains(&board_areas::REGION_PAD_SHAPE));
                assert!(!messages.contains(&board_areas::FOOTPRINT_REGION_DROPPED));
                assert!(board.zones.is_empty());
            }
        }
    }

    /// A pad link that names no pad by record (these pads have none) leaves
    /// the search by place, so a region over two pads of its
    /// component is not given to either: it is reported.
    #[test]
    fn a_linked_region_over_two_pads_is_reported_not_guessed() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        placeholder_pad(&mut doc);
        let mut second = doc.primitives.pads[0].clone();
        second.name = "2".into();
        second.position = Pt::new(1100.0, 2060.0);
        doc.primitives.pads.push(second);
        let outline = l_around(doc.primitives.pads[0].position);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline));
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(
            board.footprints[0]
                .pads
                .iter()
                .all(|p| p.shape != PadShape::Custom)
        );
        assert!(
            report
                .entries()
                .any(|(m, n)| m == board_areas::REGION_PAD_NO_MATCH && n == 1)
        );
    }

    /// Copper inside a footprint with no pad link, a simple outline, is
    /// solid board copper on the region's net.
    #[test]
    fn a_footprint_copper_region_is_board_copper() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.nets = vec!["GND".into()];
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                component: Some(0),
                net: Some(0),
                ..Default::default()
            },
            outline: vec![
                Pt::new(950.0, 1950.0),
                Pt::new(1050.0, 1950.0),
                Pt::new(1050.0, 2050.0),
            ],
            params: altium_format::Params::parse(b"|KIND=0|"),
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.zones.len(), 1);
        let z = &board.zones[0];
        assert_eq!(
            (z.layer.as_str(), z.fill_type.as_str()),
            ("TopCopper", "solid")
        );
        assert_eq!((z.net, z.net_name.as_str()), (1, "GND"));
        assert_eq!(z.outline.len(), 3);
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&board_areas::FOOTPRINT_COPPER_ZONE));
        assert!(!messages.contains(&board_areas::FOOTPRINT_REGION_DROPPED));
    }

    #[test]
    fn a_pad_with_its_paste_removed_lists_no_paste_and_keeps_its_mask() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        // 20 x 40 mil: -10 mil takes a paste opening of the short side away.
        doc.primitives.pads[0].paste_expansion = Some(-10.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(
            board.footprints[0].pads[0].layers,
            ["TopCopper", "TopSolderMask"]
        );
        assert!(
            report
                .items()
                .iter()
                .any(|i| i.code == "pcb.pad_paste_removed")
        );
        // Its mask opening is the 20 x 40 mil copper, grown by no value.
        let pad = &board.footprints[0].pads[0];
        let top = signex_types::pcb_layer::CopperLayer::Top;
        let opening = board.pad_box_opening_on(pad, MaskKind::Solder, top);
        assert_eq!(
            opening.expect("a solder mask opening").size,
            Point::new(mm(20.0), mm(40.0))
        );

        // A bottom pad that keeps both still lists both.
        let board =
            convert(&one_pad_board(Layer::BOTTOM, 0.0), &mut Report::default()).expect("converts");
        assert_eq!(
            board.footprints[0].pads[0].layers,
            ["BottomCopper", "BottomPaste", "BottomSolderMask"]
        );
    }

    /// #152: a board pad whose own paste expansion takes its paste away (a
    /// value past half its 20 mil short side, or the no-paste value) opens
    /// no paste in Signex either, by the rule the fabrication images read:
    /// said as info, and nothing is said opened. The same pad with its
    /// paste opens it by that rule.
    #[test]
    fn a_removed_paste_opening_is_none_in_signex_too() {
        use crate::pad_openings::signex_opens;
        use crate::report::Severity;
        use signex_types::pcb_layer::BoardSide;
        let faces = [
            (Layer::TOP, BoardSide::Top),
            (Layer::BOTTOM, BoardSide::Bottom),
        ];
        for (layer, side) in faces {
            for expansion in [-15.0, -99_999.0] {
                let mut doc = one_pad_board(layer, 0.0);
                doc.primitives.pads[0].paste_expansion = Some(expansion);
                let mut report = Report::default();
                let board = convert(&doc, &mut report).expect("converts");
                let fp = &board.footprints[0];
                let pad = &fp.pads[0];
                let opens = signex_opens(&board, fp, pad, MaskKind::Paste, Some(side));
                assert!(!opens, "{side:?} {expansion}");
                let either = signex_opens(&board, fp, pad, MaskKind::Paste, None);
                assert!(!either, "{side:?} {expansion}");
                let removed: Vec<_> = (report.items().iter())
                    .filter(|i| i.code == "pcb.pad_paste_removed")
                    .collect();
                assert_eq!(removed.len(), 1, "{expansion}: {report}");
                assert_eq!(removed[0].severity, Severity::Info);
                assert!(
                    report
                        .items()
                        .iter()
                        .all(|i| i.code != "pcb.pad_paste_opened"),
                    "{expansion}: {report}"
                );
            }
        }
        let board =
            convert(&one_pad_board(Layer::TOP, 0.0), &mut Report::default()).expect("converts");
        let fp = &board.footprints[0];
        assert!(signex_opens(&board, fp, &fp.pads[0], MaskKind::Paste, None));
    }

    /// #152: the one case Signex draws differently: a surface pad that
    /// lists no opening takes its type's mask and paste, so paste the
    /// source does not have opens unless the pad's value closes it.
    #[test]
    fn a_pad_listing_no_opening_takes_paste_in_signex() {
        use crate::pad_openings::signex_opens;
        let paste = |board: &PcbBoard| {
            let fp = &board.footprints[0];
            signex_opens(board, fp, &fp.pads[0], MaskKind::Paste, None)
        };
        let mut board =
            convert(&one_pad_board(Layer::TOP, 0.0), &mut Report::default()).expect("converts");
        board.footprints[0].pads[0].layers = vec!["TopCopper".into()];
        assert!(paste(&board));
        board.footprints[0].pads[0].layers = vec!["TopCopper".into(), "TopSolderMask".into()];
        assert!(!paste(&board));
    }

    #[test]
    fn a_pad_with_both_openings_removed_opens_neither() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].paste_expansion = Some(-10.0);
        doc.primitives.pads[0].mask_expansion = Some(-12.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.layers, ["TopCopper"]);
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(codes.contains(&"pcb.pad_paste_removed"), "{codes:?}");
        assert!(codes.contains(&"pcb.pad_mask_removed"), "{codes:?}");
        // It takes its type's paste, but its own value closes it (#152).
        assert!(!codes.contains(&"pcb.pad_paste_opened"), "{codes:?}");
        // Listing no opening, the pad gets both by default; its own values
        // shrink each to nothing, so it opens neither, as in the source.
        // No opening on the pad's face is `None` (signex #4298).
        let top = signex_types::pcb_layer::CopperLayer::Top;
        for kind in [MaskKind::Solder, MaskKind::Paste] {
            let opening = board.pad_box_opening_on(pad, kind, top);
            assert!(opening.is_none(), "{kind:?}: {opening:?}");
        }
        // A free pad on the bottom left with neither opens neither either,
        // on either face.
        let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
        let mut free = doc.primitives.pads[0].clone();
        free.common.component = None;
        free.name = "F".into();
        free.paste_expansion = Some(-10.0);
        free.mask_expansion = Some(-12.0);
        doc.primitives.pads.push(free);
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let (fp, free) = (board.footprints.iter())
            .find_map(|f| Some((f, f.pads.iter().find(|p| p.number == "F")?)))
            .expect("the free pad");
        for kind in [MaskKind::Solder, MaskKind::Paste] {
            let opens = crate::pad_openings::signex_opens(&board, fp, free, kind, None);
            assert!(!opens, "{kind:?}");
        }
    }

    /// #153: the netlist reads the openings the mask image draws (signex
    /// #4313), so the line that said it marked them open is retired.
    #[test]
    fn the_netlist_mask_line_is_retired() {
        let retired = "pcb.pad_netlist_mask_open";
        assert!(crate::codes::CODES.iter().all(|(c, _)| *c != retired));
    }

    /// Gap 3 of #34: a pad's own values are carried as lengths and survive
    /// a save and a load; the board's rule stays none.
    #[test]
    fn a_pad_own_mask_and_paste_values_are_carried_and_saved() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].mask_expansion = Some(2.0);
        doc.primitives.pads[0].paste_expansion = Some(-1.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let want = PadMask {
            solder: Some(MaskValue::Length { mm: 0.0508 }),
            paste: Some(MaskValue::Length { mm: -0.0254 }),
        };
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.mask, want);
        // Neither value removes an opening of a 20 x 40 mil pad.
        assert_eq!(pad.layers, ["TopCopper", "TopPaste", "TopSolderMask"]);
        assert!(board.options.mask_expansion.is_default());
        assert_eq!(
            board.pad_mask_value(pad, MaskKind::Solder),
            MaskValue::Length { mm: 0.0508 }
        );

        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        assert!(text.contains("mask_expansion"), "{text}");
        let back = signex_types::format::SnxPcb::parse(&text)
            .expect("reads")
            .board;
        assert_eq!(back.footprints[0].pads[0].mask, want);

        // A pad that follows the rule sets none.
        let board =
            convert(&one_pad_board(Layer::TOP, 0.0), &mut Report::default()).expect("converts");
        assert!(board.footprints[0].pads[0].mask.is_rule());
    }

    /// A drilled pad lists no mask layer; its own value that removes the
    /// opening is carried, so neither face opens, and each face is
    /// reported; the netlist reads the same openings (signex #4313), so no
    /// netlist line (#153).
    #[test]
    fn a_drilled_pad_with_its_mask_removed_carries_the_value() {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        doc.primitives.pads[0].hole = 10.0;
        doc.primitives.pads[0].plated = true;
        doc.primitives.pads[0].mask_expansion = Some(-12.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.layers, ["TopCopper", "BottomCopper"]);
        assert_eq!(pad.mask.solder, Some(MaskValue::Length { mm: mm(-12.0) }));
        use signex_types::pcb_layer::CopperLayer;
        for face in [CopperLayer::Top, CopperLayer::Bottom] {
            let opening = board.pad_box_opening_on(pad, MaskKind::Solder, face);
            assert!(opening.is_none(), "{face:?}: {opening:?}");
        }
        let faces = |code: &str| -> Vec<String> {
            report
                .items()
                .iter()
                .filter(|i| i.code == code)
                .map(|i| i.detail["face"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(faces("pcb.pad_mask_removed"), ["top", "bottom"]);
    }

    /// Each face of a drilled pad is judged on its own copper: a value that
    /// closes the smaller face's opening leaves the larger face's open.
    #[test]
    fn a_drilled_pad_mask_is_judged_per_face() {
        let src = apcb::Pad {
            name: "7".into(),
            hole: 10.0,
            plated: true,
            mask_expansion: Some(-12.0),
            ..Default::default()
        };
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        doc.primitives.pads[0].hole = 10.0;
        doc.primitives.pads[0].plated = true;
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let mut out = board.footprints[0].pads[0].clone();
        // 20 x 40 mil on top, 40 x 60 mil on the bottom.
        out.layer_sizes = Some(signex_types::pcb::LayerSizes::TopMiddleBottom {
            top: Point::new(mm(20.0), mm(40.0)),
            middle: Point::new(mm(20.0), mm(40.0)),
            bottom: Point::new(mm(40.0), mm(60.0)),
        });
        let mut report = Report::default();
        crate::board_mask::report_drilled_mask(&src, &out, Default::default(), &mut report);
        let got: Vec<(&str, &str)> = report
            .items()
            .iter()
            .map(|i| (i.code, i.detail["face"].as_str().unwrap_or_default()))
            .collect();
        assert_eq!(got, [("pcb.pad_mask_removed", "top")]);
    }

    /// Gap 2 of #34: the board's whole-board mask and paste rules become
    /// its value rule; a pad that sets its own value keeps it.
    #[test]
    fn the_board_rules_become_its_mask_expansion() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.rules.rules = [
            "|RULEKIND=SolderMaskExpansion|EXPANSION=4mil",
            "|RULEKIND=PasteMaskExpansion|EXPANSION=-1mil",
        ]
        .iter()
        .map(|kind| altium_format::pcb_rules::Rule {
            number: 0,
            params: altium_format::Params::parse(
                format!("{kind}|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|ENABLED=TRUE|PRIORITY=1")
                    .as_bytes(),
            ),
        })
        .collect();
        doc.primitives.pads[0].paste_expansion = Some(0.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let rule = board.options.mask_expansion;
        assert_eq!(rule.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(rule.paste, MaskValue::Length { mm: -0.0254 });
        let pad = &board.footprints[0].pads[0];
        assert_eq!(
            board.pad_mask_value(pad, MaskKind::Solder),
            MaskValue::Length { mm: 0.1016 }
        );
        assert_eq!(board.pad_mask_value(pad, MaskKind::Paste), MaskValue::ZERO);
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(
            codes
                .iter()
                .all(|c| !c.starts_with("pcb.mask_rule") && *c != "pcb.rules_unread"),
            "{codes:?}"
        );

        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        let back = signex_types::format::SnxPcb::parse(&text)
            .expect("reads")
            .board;
        assert_eq!(back.options.mask_expansion, rule);
    }

    /// Under a narrower paste rule, a pad that saved the rules' value takes
    /// it through the whole conversion: a saved value that closes the
    /// paste opening leaves the pad with no paste layer. A pad in mode 0
    /// follows the board's rule and, with no saved value to take, is
    /// counted (`pcb.rule_cache_missing`).
    #[test]
    fn a_scoped_board_converts_pads_with_their_saved_values() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.rules.rules = [
            "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=0mil",
            // No pad fact answers it (#50): the pads' rule is not known.
            "|SCOPE1EXPRESSION=IsTestpoint|PRIORITY=1|EXPANSION=-20mil",
        ]
        .iter()
        .map(|r| altium_format::pcb_rules::Rule {
            number: 0,
            params: altium_format::Params::parse(
                format!("|RULEKIND=PasteMaskExpansion|SCOPE2EXPRESSION=All|ENABLED=TRUE{r}")
                    .as_bytes(),
            ),
        })
        .collect();
        doc.primitives.pads[0].paste_mode = Some(1);
        doc.primitives.pads[0].paste_rule_cache = Some(-20.0);
        let mut other = doc.primitives.pads[0].clone();
        other.name = "2".into();
        other.paste_mode = Some(0);
        other.paste_rule_cache = None;
        doc.primitives.pads.push(other);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pads = &board.footprints[0].pads;
        assert_eq!(
            pads[0].mask.paste,
            Some(MaskValue::Length { mm: mm(-20.0) })
        );
        assert_eq!(pads[0].layers, ["TopCopper", "TopSolderMask"]);
        assert!(pads[1].mask.is_rule());
        assert_eq!(pads[1].layers, ["TopCopper", "TopPaste", "TopSolderMask"]);
        let items: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| {
                [
                    "pcb.rule_cache",
                    "pcb.pad_mode",
                    "pcb.pad_paste_removed",
                    "pcb.pad_mask_removed",
                ]
                .iter()
                .any(|c| i.code.starts_with(c))
            })
            .collect();
        let codes: Vec<&str> = items.iter().map(|i| i.code).collect();
        assert_eq!(
            codes,
            [
                "pcb.rule_cache_used",
                "pcb.rule_cache_missing",
                "pcb.pad_paste_removed"
            ]
        );
        assert_eq!(items[0].detail["pads"], 1);
        // Pad "2", in mode 0, took the board's value with no saved one.
        let missing = items[1];
        assert_eq!(missing.detail["rule"], "paste");
        assert_eq!(missing.detail["pads"], 1);
        assert_eq!(missing.detail["why"], "scoped");
        // The value that closed the opening is the saved one, not the pad's.
        let removed = items[2];
        assert_eq!(
            removed.message,
            "pad 1 has no paste opening: the paste expansion it saved from the board's rules is -0.508 mm"
        );
        assert_eq!(removed.detail["from_rules"], true);
    }

    /// Under a narrower mask rule, a saved mask value that closes the mask
    /// is reported as the saved value's: on a surface pad whose paste
    /// follows the board's rule (mode 0, open), and on each face of a
    /// drilled pad.
    #[test]
    fn a_saved_mask_value_that_closes_the_mask_says_so_on_surface_and_drilled_pads() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.rules.rules = [
            "|SCOPE1EXPRESSION=All|PRIORITY=2|EXPANSION=4mil",
            // No pad fact answers it (#50): the saved values are taken.
            "|SCOPE1EXPRESSION=IsTestpoint|PRIORITY=1|EXPANSION=-20mil",
        ]
        .iter()
        .map(|r| altium_format::pcb_rules::Rule {
            number: 0,
            params: altium_format::Params::parse(
                format!("|RULEKIND=SolderMaskExpansion|SCOPE2EXPRESSION=All|ENABLED=TRUE{r}")
                    .as_bytes(),
            ),
        })
        .collect();
        // 20 x 40 mil: a saved -20 mil closes the mask on either face.
        let surface = &mut doc.primitives.pads[0];
        surface.mask_mode = Some(1);
        surface.mask_rule_cache = Some(-20.0);
        surface.paste_mode = Some(0);
        let mut drilled = doc.primitives.pads[0].clone();
        drilled.name = "2".into();
        drilled.common.layer = Layer::MULTI_LAYER;
        drilled.hole = 10.0;
        drilled.plated = true;
        doc.primitives.pads.push(drilled);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pads = &board.footprints[0].pads;
        assert_eq!(pads[0].layers, ["TopCopper", "TopPaste"]);
        let removed: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_mask_removed" || i.code == "pcb.pad_paste_removed")
            .collect();
        let got: Vec<(&str, &str, String)> = removed
            .iter()
            .map(|i| {
                (
                    i.code,
                    i.detail["face"].as_str().unwrap_or_default(),
                    i.message.clone(),
                )
            })
            .collect();
        let saved = "the solder mask expansion it saved from the board's rules is -0.508 mm";
        let want = [
            (
                "pcb.pad_mask_removed",
                "top",
                format!("pad 2 has no solder mask opening on its top face: {saved}"),
            ),
            (
                "pcb.pad_mask_removed",
                "bottom",
                format!("pad 2 has no solder mask opening on its bottom face: {saved}"),
            ),
            (
                "pcb.pad_mask_removed",
                "",
                format!("pad 1 has no solder mask opening: {saved}"),
            ),
        ];
        assert_eq!(got, want);
        assert!(removed.iter().all(|i| i.detail["from_rules"] == true));
    }

    /// A container fault on the rules stream, read as the reader reads it,
    /// still converts the board, with no rule, and reports it with the
    /// fault's text.
    #[test]
    fn a_rules_stream_that_does_not_read_still_converts_the_board() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.rules = altium_format::pcb_rules::rules_read(Err(altium_format::Error::Malformed(
            "bad sector chain".into(),
        )));
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.options.mask_expansion.is_default());
        let unread: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.rules_unread")
            .collect();
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].detail["error"], "bad sector chain");
    }

    #[test]
    fn a_paste_region_in_a_footprint_is_a_filled_footprint_poly() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP_PASTE,
                component: Some(0),
                ..Default::default()
            },
            outline: vec![
                Pt::new(950.0, 1950.0),
                Pt::new(1050.0, 1950.0),
                Pt::new(1050.0, 2050.0),
            ],
            params: altium_format::Params::parse(b"|KIND=0|"),
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let fp = &board.footprints[0];
        let g = fp
            .graphics
            .iter()
            .find(|g| g.layer == "TopPaste")
            .expect("the paste region");
        assert_eq!(
            (g.graphic_type.as_str(), g.fill.as_str()),
            ("poly", "solid")
        );
        assert_eq!(g.points.len(), 3);
        // (950, 1950) mil is 50 mil left of and 50 mil below the part.
        let first = crate::check::signex_world(fp, g.points[0]);
        assert!((first.x - fp.position.x + 1.27).abs() < 1e-6);
        assert!((first.y - fp.position.y - 1.27).abs() < 1e-6);
        assert!(board.zones.is_empty() && board.graphics.is_empty());
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(!messages.contains(&board_areas::FOOTPRINT_REGION_DROPPED));
    }

    #[test]
    fn a_paste_fill_is_filled_in_its_footprint_and_on_the_board() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        for component in [Some(0), None] {
            doc.primitives.fills.push(apcb::Fill {
                common: apcb::Common {
                    layer: Layer::TOP_PASTE,
                    component,
                    ..Default::default()
                },
                a: Pt::new(1080.0, 2040.0),
                b: Pt::new(1120.0, 2060.0),
                rotation: 0.0,
                expansion_bytes_set: false,
            });
        }
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let fp = &board.footprints[0];
        assert_eq!(fp.graphics.len(), 1);
        let g = &fp.graphics[0];
        assert_eq!(
            (g.graphic_type.as_str(), g.layer.as_str(), g.fill.as_str()),
            ("poly", "TopPaste", "solid")
        );
        assert_eq!(g.points.len(), 4);
        // Outside its footprint it is a filled board drawing (#113): a
        // paste opening, and no outline report.
        assert_eq!(board.graphics.len(), 1);
        let free = &board.graphics[0];
        assert_eq!(free.layer, "TopPaste");
        assert!(free.filled && free.drawn_filled(), "{free:?}");
        assert_eq!(free.points.len(), 4);
        assert!(
            !report
                .items()
                .iter()
                .any(|i| i.code == "pcb.board_fill_outline")
        );
        assert!(board.zones.is_empty());
        // The fill survives a save and a read.
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        let back = signex_types::format::SnxPcb::parse(&text)
            .expect("reads")
            .board;
        assert_eq!(back.graphics.len(), 1);
        assert!(back.graphics[0].filled, "{:?}", back.graphics[0]);
        assert_eq!(back.graphics[0].layer, "TopPaste");
        assert_eq!(back.graphics[0].points.len(), 4);
    }

    /// Copper a placed footprint's fill draws on a net none of its pads
    /// has is board copper, which does not move with the footprint: said
    /// so (#58: a footprint copper drawing would take its pads' net).
    #[test]
    fn a_footprint_copper_fill_is_board_copper_and_reported() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.nets = vec!["GND".into()];
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer::TOP,
                component: Some(0),
                net: Some(0),
                ..Default::default()
            },
            a: Pt::new(1080.0, 2040.0),
            b: Pt::new(1120.0, 2060.0),
            rotation: 0.0,
            expansion_bytes_set: false,
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.zones.len(), 1);
        assert_eq!(board.zones[0].fill_type, "solid");
        assert!(
            report
                .entries()
                .any(|(m, n)| m == board_areas::FOOTPRINT_FILL_ZONE && n == 1)
        );
        assert!(
            report
                .items()
                .iter()
                .any(|i| i.code == "pcb.footprint_fill_zone")
        );
        let why = (report.items().iter())
            .find(|i| i.code == "pcb.footprint_fill_zone")
            .map(|i| i.detail["reason"].clone());
        assert_eq!(why, Some("it touches no pad of its footprint".into()));
    }

    /// An outline not read whole (a corner that is no number, or holes) is not
    /// taken as a solid opening: reported, as the library refuses it.
    #[test]
    fn a_paste_region_with_holes_is_reported_not_filled() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP_PASTE,
                component: Some(0),
                ..Default::default()
            },
            outline: vec![
                Pt::new(950.0, 1950.0),
                Pt::new(1050.0, 1950.0),
                Pt::new(1050.0, 2050.0),
            ],
            params: altium_format::Params::parse(b"|KIND=0|"),
            outline_lossy: true,
            ..Default::default()
        });
        // A linked region not read whole does not shape its pad either.
        placeholder_pad(&mut doc);
        let mut linked = linked_region(Layer::TOP, l_around(doc.primitives.pads[0].position));
        linked.outline_lossy = true;
        doc.primitives.regions.push(linked);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let fp = &board.footprints[0];
        assert!(fp.graphics.is_empty());
        assert_ne!(fp.pads[0].shape, PadShape::Custom);
        let dropped: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.footprint_region_dropped")
            .collect();
        assert_eq!(dropped.len(), 2);
        assert!(dropped.iter().all(|i| {
            i.detail["reason"]
                .as_str()
                .is_some_and(|r| r.contains("not read whole"))
        }));
    }

    /// The 1 mil placeholder size of a pad whose shape is a region does not
    /// decide its openings: a -1 mil mask expansion would take the
    /// placeholder's opening away, not the outline's.
    #[test]
    fn a_shaped_pad_decides_its_openings_on_its_outline() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        placeholder_pad(&mut doc);
        doc.primitives.pads[0].mask_expansion = Some(-1.0);
        let outline = l_around(doc.primitives.pads[0].position);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline.clone()));
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.shape, PadShape::Custom);
        assert_eq!(pad.layers, ["TopCopper", "TopPaste", "TopSolderMask"]);
        assert!(
            report
                .items()
                .iter()
                .all(|i| i.code != "pcb.pad_mask_removed")
        );
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&board_areas::REGION_PAD_SHAPE));

        // An expansion that removes the paste of the whole outline still
        // removes it, and the report says what the pad lists.
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        placeholder_pad(&mut doc);
        doc.primitives.pads[0].paste_expansion = Some(-3937.0);
        doc.primitives
            .regions
            .push(linked_region(Layer::TOP, outline));
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(
            board.footprints[0].pads[0].layers,
            ["TopCopper", "TopSolderMask"]
        );
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&board_areas::REGION_PAD_SHAPE_NO_PASTE));
        assert!(
            report
                .items()
                .iter()
                .any(|i| i.code == "pcb.pad_paste_removed")
        );
    }

    /// A board arc read from start to end with the angle rising, in the
    /// Y-down board frame, passes through the source arc's middle.
    #[test]
    fn a_board_arc_keeps_its_direction_through_the_y_flip() {
        let mut doc = stacked(&[Layer::TOP, Layer::BOTTOM]);
        doc.primitives.arcs.push(apcb::Arc {
            common: apcb::Common {
                layer: Layer::TOP_OVERLAY,
                ..Default::default()
            },
            center: Pt::new(500.0, 500.0),
            radius: 100.0,
            start: 0.0,
            end: 90.0,
            width: 10.0,
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let g = &board.graphics[0];
        let (c, s, e) = (
            g.center.expect("center"),
            g.start.expect("start"),
            g.end.expect("end"),
        );
        let a_s = (s.y - c.y).atan2(s.x - c.x);
        let a_e = (e.y - c.y).atan2(e.x - c.x);
        let mid = a_s + (a_e - a_s).rem_euclid(std::f64::consts::TAU) / 2.0;
        let drawn = Point::new(c.x + g.radius * mid.cos(), c.y + g.radius * mid.sin());
        let source_mid = on_arc(Pt::new(500.0, 500.0), 100.0, 45.0);
        let frame = Frame::for_doc(&doc);
        let want = frame.world(source_mid);
        assert!(
            (drawn.x - want.x).abs() < 1e-4 && (drawn.y - want.y).abs() < 1e-4,
            "drawn {drawn:?}, source middle {want:?}"
        );
    }

    #[test]
    fn a_footprint_keepout_region_is_kept() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.regions.push(apcb::Region {
            common: apcb::Common {
                layer: Layer::TOP,
                keepout: true,
                component: Some(0),
                ..Default::default()
            },
            outline: vec![
                Pt::new(950.0, 1950.0),
                Pt::new(1050.0, 1950.0),
                Pt::new(1050.0, 2050.0),
            ],
            ..Default::default()
        });
        let board = convert(&doc, &mut Report::default()).expect("converts");
        // #148: the part's own keepout, not a board keepout zone.
        assert_eq!(board.footprints[0].keepouts.len(), 1);
        assert!(board.zones.iter().all(|z| z.fill_type != KEEPOUT_FILL));
    }

    /// #187, #209: free board strings mirrored other than their layer's
    /// side carry their source flag, strings mirrored as their side stay
    /// unset, and nothing is said; a footprint's text is no board string.
    #[test]
    fn board_strings_mirrored_against_their_side_carry_their_flag() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let string = |layer, mirrored, component| apcb::Text {
            common: apcb::Common {
                layer,
                component,
                ..Default::default()
            },
            position: Pt::new(500.0, 500.0),
            height: 60.0,
            mirrored,
            text: "logo".into(),
            ..Default::default()
        };
        doc.primitives.texts.extend([
            string(Layer::BOTTOM_SOLDER, false, None),
            string(Layer::BOTTOM, false, None),
            string(Layer::BOTTOM_OVERLAY, true, None),
            string(Layer::TOP_OVERLAY, false, None),
            string(Layer::BOTTOM_OVERLAY, false, Some(0)),
        ]);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let own: Vec<_> = (board.texts.iter())
            .map(|t| (t.layer.as_str(), t.mirrored))
            .collect();
        assert_eq!(
            own,
            [
                ("BottomSolderMask", Some(false)),
                ("BottomCopper", Some(false)),
                ("BottomSilkscreen", None),
                ("TopSilkscreen", None),
            ]
        );
        let said: Vec<_> = (report.items().iter())
            .filter(|i| i.code.contains("mirror"))
            .collect();
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn texts_turn_the_signex_way_on_both_sides() {
        for layer in [Layer::TOP, Layer::BOTTOM] {
            let mut doc = one_pad_board(layer, 30.0);
            doc.primitives.texts.push(apcb::Text {
                common: apcb::Common {
                    layer: Layer::TOP_OVERLAY,
                    component: Some(0),
                    ..Default::default()
                },
                position: Pt::new(1000.0, 2000.0),
                rotation: 75.0,
                text: "note".into(),
                ..Default::default()
            });
            doc.primitives.texts.push(apcb::Text {
                common: apcb::Common {
                    layer: Layer::TOP_OVERLAY,
                    ..Default::default()
                },
                position: Pt::new(0.0, 0.0),
                rotation: 75.0,
                text: "board".into(),
                ..Default::default()
            });
            let board = convert(&doc, &mut Report::default()).expect("converts");
            let fp = &board.footprints[0];
            let own = fp.graphics.iter().find(|g| g.text == "note").expect("text");
            // Signex draws it at the footprint's turn plus its own on top,
            // minus its own on the bottom: the source's 75 degrees, negated.
            let drawn = if fp.layer == "BottomCopper" {
                fp.rotation - own.rotation
            } else {
                fp.rotation + own.rotation
            };
            assert!(
                (deg(drawn) - deg(-75.0)).abs() < 1e-9,
                "{}: {drawn}",
                fp.layer
            );
            assert_eq!(board.texts[0].rotation, deg(-75.0));
        }
    }

    /// #3: a pad turned 30 degrees against its part keeps the turn, not
    /// flattened: a corner of its copper lands where the source has it.
    #[test]
    fn a_pad_turned_off_a_quarter_turn_keeps_its_turn() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].rotation = 30.0;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let fp = &board.footprints[0];
        let pad = &fp.pads[0];
        assert_eq!(pad.rotation, 330.0);
        assert!((pad.size.x - 0.508).abs() < 1e-9 && (pad.size.y - 1.016).abs() < 1e-9);
        // The source's corner (+10, +20) mil (Y up) is (+hx, -hy) in the
        // Y-down pad frame; turned by the pad, placed by the part.
        let (s, c) = pad.rotation.to_radians().sin_cos();
        let (hx, hy) = (pad.size.x / 2.0, -pad.size.y / 2.0);
        let local = Point::new(
            pad.position.x + hx * c - hy * s,
            pad.position.y + hx * s + hy * c,
        );
        let got = crate::check::signex_world(fp, local);
        // In the source: 30 degrees counter-clockwise, Y up, about the pad
        // at (1100, 2050) mil; the board frame starts at x 1000, y 2050.
        let (ss, sc) = 30.0_f64.to_radians().sin_cos();
        let (x, y) = (
            1100.0 + 10.0 * sc - 20.0 * ss,
            2050.0 + 10.0 * ss + 20.0 * sc,
        );
        let want = Point::new((x - 1000.0) * 0.0254, (2050.0 - y) * 0.0254);
        assert!(
            (got.x - want.x).abs() < 1e-9 && (got.y - want.y).abs() < 1e-9,
            "{got:?}"
        );
        let codes: Vec<&str> = report.items().iter().map(|i| i.code).collect();
        assert!(!codes.iter().any(|c| c.contains("rotation")), "{codes:?}");
    }

    /// An asymmetric pad turned a quarter turn against its bottom-side part
    /// keeps its board position and the direction of its long side.
    #[test]
    fn a_turned_asymmetric_pad_on_a_bottom_part_keeps_its_long_side() {
        let mut doc = one_pad_board(Layer::BOTTOM, 30.0);
        doc.primitives.pads[0].rotation = 120.0;
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let fp = &board.footprints[0];
        let pad = &fp.pads[0];
        // 20 x 40 mil turned a quarter turn against the part: its own turn
        // (#3), on a bottom part counted the source's way, sizes as they are.
        assert!((pad.size.x - 0.508).abs() < 1e-9 && (pad.size.y - 1.016).abs() < 1e-9);
        assert_eq!(pad.rotation, 90.0);
        // The long side, the pad's y axis, turned by the pad and placed by
        // the part, runs on the board along the same line as the source's
        // 210 degrees (Y up) seen Y down: 150 degrees.
        let (s, c) = pad.rotation.to_radians().sin_cos();
        let tip = Point::new(pad.position.x - s, pad.position.y + c);
        let (a, b) = (
            crate::check::signex_world(fp, pad.position),
            crate::check::signex_world(fp, tip),
        );
        let long_side = deg((b.y - a.y).atan2(b.x - a.x).to_degrees()) % 180.0;
        assert!((long_side - 150.0).abs() < 1e-9, "{long_side}");
        let world = crate::check::signex_world(fp, pad.position);
        assert!((world.x - fp.position.x - 2.54).abs() < 1e-6);
        assert!((world.y - fp.position.y + 1.27).abs() < 1e-6);
    }
}
