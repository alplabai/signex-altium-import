//! Pad openings the board draws instead of computing them (#45). A custom
//! mask shape slot of the pad's (`CustomMaskShapes/Data`) replaces the
//! pad's opening on its layer: a region drawn there and linked to the pad
//! (`PADINDEX`, the pad's record from 1 as for copper regions, 0 no link)
//! is the opening; with none, the source opens nothing there. A linked
//! paste region is the
//! pad's paste opening whether a slot names it or not; a linked solder mask
//! region with no slot leaves the mask as computed. The mapping is in
//! `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use signex_types::format::parse_pcb_layer;
use signex_types::pcb::{Footprint, Pad, PcbBoard};
use signex_types::pcb_layer::{BoardSide, CopperLayer, TechnicalLayer};
use signex_types::pcb_pad_mask::MaskKind;

use crate::area_geom::{meet, pad_outline};
use crate::board_areas::{PlacedPads, draws_opening, face_layer, record_pad};
use crate::board_mask::drilled_faces;
use crate::board_paste::no_paste_value;
use crate::board_tenting::tented_on;
use crate::report::Report;

/// What draws one face's opening of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Face {
    /// A region the board draws, linked to the pad.
    pub(crate) region: bool,
    /// A custom mask shape slot of the pad's.
    pub(crate) slot: bool,
}

/// What draws a pad's paste and solder mask openings, top then bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct DrawnFaces {
    pub(crate) paste: [Face; 2],
    pub(crate) mask: [Face; 2],
}

impl DrawnFaces {
    /// Whether the paste on its bottom face when `bottom`, else its top,
    /// is drawn: no rule, expansion or removal report applies to it.
    pub(crate) fn owns_paste(&self, bottom: bool) -> bool {
        let face = self.paste[usize::from(bottom)];
        face.region || face.slot
    }

    /// Whether a slot replaces the solder mask on that face: no other
    /// report applies to it. A linked solder region with no slot leaves
    /// the mask as it is (`pcb.pad_mask_drawn_unread`).
    pub(crate) fn owns_mask(&self, bottom: bool) -> bool {
        self.mask[usize::from(bottom)].slot
    }

    /// Whether a slot replaces the solder mask on both faces: a drilled pad
    /// then holds it closed on both.
    pub(crate) fn mask_slots_both(&self) -> bool {
        self.mask.iter().all(|f| f.slot)
    }

    /// The paste faces when `paste`, else the solder mask ones.
    fn kind(&mut self, paste: bool) -> &mut [Face; 2] {
        if paste {
            &mut self.paste
        } else {
            &mut self.mask
        }
    }
}

/// The kind (paste or not) and face (bottom or not) of an opening layer.
fn kind_face(layer: Layer) -> Option<(bool, bool)> {
    match layer {
        Layer::TOP_PASTE => Some((true, false)),
        Layer::BOTTOM_PASTE => Some((true, true)),
        Layer::TOP_SOLDER => Some((false, false)),
        Layer::BOTTOM_SOLDER => Some((false, true)),
        _ => None,
    }
}

/// The layer `pad`'s copper is judged on: its own, or the top for a
/// drilled pad.
fn copper_layer(pad: &apcb::Pad) -> Layer {
    if pad.hole > 0.0 {
        Layer::TOP
    } else {
        pad.common.layer
    }
}

/// What draws each pad's openings on `doc`, by pad index. Only a region
/// the board draws (`board_areas::draws_opening`) is linked, and only to a
/// pad under it; one whose pad is not under it is reported and stays a
/// drawing. Custom mask shape records that do not read or name no pad are
/// reported once.
pub(crate) fn drawn_openings(doc: &PcbDoc, report: &mut Report) -> Vec<DrawnFaces> {
    let pads = &doc.primitives.pads;
    let mut out = vec![DrawnFaces::default(); pads.len()];
    for r in &doc.primitives.regions {
        let Some((paste, bottom)) = kind_face(r.common.layer) else {
            continue;
        };
        // A region dropped, or one naming no pad (0 is no link), is no
        // pad's opening.
        let Some(i) = record_pad(r, pads) else {
            continue;
        };
        if !draws_opening(r, doc) {
            continue;
        }
        let pad = &pads[i];
        if !meet(&r.outline, &pad_outline(pad, copper_layer(pad), 0.0)) {
            // The byte's number, or "Mechanical <n>" past a byte (#80).
            let layer = match u8::try_from(r.common.layer.0) {
                Ok(byte) => serde_json::json!(byte),
                Err(_) => serde_json::json!(r.common.layer.to_string()),
            };
            report.warn_detail(
                "pcb.opening_region_link_mismatch",
                "a paste or solder mask region names a pad that is not under it; it is not linked and stays a drawing",
                serde_json::json!({
                    "layer": layer,
                    "padindex": r.params.str("PADINDEX"),
                }),
            );
            continue;
        }
        out[i].kind(paste)[usize::from(bottom)].region = true;
    }
    let mut unread = doc.mask_shapes.unread;
    for rec in &doc.mask_shapes.pads {
        let Some(faces) = out.get_mut(rec.pad) else {
            unread += 1;
            continue;
        };
        for s in &rec.slots {
            if let Some((paste, bottom)) = kind_face(s.layer) {
                faces.kind(paste)[usize::from(bottom)].slot = true;
            }
        }
    }
    if unread > 0 {
        report.warn_detail(
            "pcb.mask_shapes_unread",
            format!(
                "{unread} custom mask shape record(s) do not read or name no pad; their pads keep their openings"
            ),
            serde_json::json!({ "count": unread }),
        );
    }
    out
}

/// The face name of `bottom`.
fn face_name(bottom: bool) -> &'static str {
    if bottom { "bottom" } else { "top" }
}

/// Apply the drawn openings to the board's pads, once regions are placed
/// and before the openings are reported. On a surface pad's copper face a
/// drawn paste (a linked region, or a slot) drops the paste layer, and a
/// slot drops the solder mask layer; each takes the no-paste value as its
/// own. A drawn paste on a tented face drops the mask too, as the source
/// covers it. A drilled pad lists no mask layer: a slot on both faces is
/// held by a value that closes both; one face only is held where the
/// board's own value already closes it. Each is reported pad by pad.
pub(crate) fn apply_drawn(placed: &PlacedPads<'_>, board: &mut PcbBoard, report: &mut Report) {
    let pads = &placed.doc.primitives.pads;
    for (i, (src, at)) in pads.iter().zip(&placed.at).enumerate() {
        let Some((slot, k)) = *at else { continue };
        let faces = placed.drawn.get(i).copied().unwrap_or_default();
        if faces == DrawnFaces::default() {
            continue;
        }
        let before = report.items().len();
        let pad = &mut board.footprints[slot].pads[k];
        let drilled = src.hole > 0.0;
        let own = src.common.layer == Layer::BOTTOM;
        for bottom in [false, true] {
            let surface_face = !drilled && bottom == own;
            let at = usize::from(bottom);
            let (paste, mask) = (faces.paste[at], faces.mask[at]);
            apply_paste(src, pad, paste, bottom, surface_face, report);
            if drilled {
                apply_drilled_mask(src, pad, &faces, bottom, report);
            } else {
                apply_surface_mask(src, pad, mask, bottom, surface_face, report);
            }
            // A surface pad this pass left listing its copper alone (no
            // paste and no mask there) would open both: both values close,
            // as for a pad its own values close.
            let touched = faces.owns_paste(bottom) || faces.owns_mask(bottom);
            if touched && surface_face && !lists_any(&pad.layers, bottom) {
                pad.mask.paste = Some(no_paste_value());
                pad.mask.solder = Some(no_paste_value());
            }
        }
        report_still_open(board, (slot, k), &src.name, before, report);
    }
}

/// #153: each face said since `from` to open nothing
/// (`pcb.pad_mask_shape_no_region`) is checked on the final pad by the rule
/// the fabrication images read; one Signex still opens is a loss, said.
fn report_still_open(
    board: &PcbBoard,
    (slot, k): (usize, usize),
    name: &str,
    from: usize,
    report: &mut Report,
) {
    let fp = &board.footprints[slot];
    let said: Vec<String> = (report.items()[from..].iter())
        .filter(|i| i.code == NO_REGION)
        .filter_map(|i| i.detail["layer"].as_str().map(str::to_string))
        .collect();
    for layer in said {
        let Some((face, what)) = layer.split_once(' ') else {
            continue;
        };
        let kind = if what == "paste" {
            MaskKind::Paste
        } else {
            MaskKind::Solder
        };
        let side = if face == "bottom" {
            BoardSide::Bottom
        } else {
            BoardSide::Top
        };
        if signex_opens(board, fp, &fp.pads[k], kind, side) {
            report.warn_detail(
                "pcb.pad_mask_shape_opened",
                format!(
                    "pad {name}: a custom mask shape with no linked region closes its {layer} opening in the source, but Signex still opens it there"
                ),
                serde_json::json!({ "pad": name, "layer": layer }),
            );
        }
    }
}

/// Whether Signex opens `kind` on `side` of board pad `pad` of `fp`: a face
/// `Pad::opening_layers` names (the layers it lists, or its type's default
/// when it lists none) where `pcb_geom::pad_openings_on` leaves a piece,
/// the two steps the fabrication images and the netlist read
/// (`signex_drc::grown_openings`).
pub(crate) fn signex_opens(
    board: &PcbBoard,
    fp: &Footprint,
    pad: &Pad,
    kind: MaskKind,
    side: BoardSide,
) -> bool {
    use TechnicalLayer as T;
    let placed = match parse_pcb_layer(&fp.layer).and_then(|l| l.side()) {
        Some(BoardSide::Bottom) => BoardSide::Bottom,
        _ => BoardSide::Top,
    };
    let (layer, copper) = match (kind, side) {
        (MaskKind::Paste, BoardSide::Top) => (T::PasteTop, CopperLayer::Top),
        (MaskKind::Paste, BoardSide::Bottom) => (T::PasteBottom, CopperLayer::Bottom),
        (MaskKind::Solder, BoardSide::Top) => (T::SolderMaskTop, CopperLayer::Top),
        (MaskKind::Solder, BoardSide::Bottom) => (T::SolderMaskBottom, CopperLayer::Bottom),
    };
    pad.opening_layers(placed).contains(&layer)
        && !pcb_geom::pad_openings_on(board, pad, kind, copper).is_empty()
}

/// One face's drawn paste.
fn apply_paste(
    src: &apcb::Pad,
    pad: &mut Pad,
    face: Face,
    bottom: bool,
    surface_face: bool,
    report: &mut Report,
) {
    let (name, side) = (&src.name, face_name(bottom));
    if face.region {
        let had = drop_layer(&mut pad.layers, bottom, "Paste");
        if surface_face {
            pad.mask.paste = Some(no_paste_value());
            // A tented face opens no mask in the source (#41).
            if tented_on(src, bottom) {
                drop_layer(&mut pad.layers, bottom, "SolderMask");
            }
        }
        report.warn_detail(
            "pcb.pad_paste_drawn",
            format!("pad {name}: its {side} paste opening is the drawn region"),
            serde_json::json!({
                "pad": name,
                "face": side,
                "had_paste": had,
                "on_copper": surface_face,
            }),
        );
    } else if face.slot && surface_face {
        drop_layer(&mut pad.layers, bottom, "Paste");
        pad.mask.paste = Some(no_paste_value());
        report_no_region(name, "paste", side, true, report);
    }
}

/// One face's drawn solder mask on a surface pad.
fn apply_surface_mask(
    src: &apcb::Pad,
    pad: &mut Pad,
    face: Face,
    bottom: bool,
    surface_face: bool,
    report: &mut Report,
) {
    let (name, side) = (&src.name, face_name(bottom));
    match (face.region, face.slot) {
        (true, false) => report_mask_unread(name, side, report),
        (region, true) if surface_face => {
            drop_layer(&mut pad.layers, bottom, "SolderMask");
            pad.mask.solder = Some(no_paste_value());
            if region {
                report.warn_detail(
                    "pcb.pad_mask_drawn",
                    format!("pad {name}: its {side} solder mask opening is the drawn region"),
                    serde_json::json!({ "pad": name, "face": side }),
                );
            } else {
                report_no_region(name, "solder mask", side, true, report);
            }
        }
        _ => {}
    }
}

/// Whether the board holds a drilled pad's slotted mask face closed: both
/// faces are slotted (the pad's value closes them), or the face's own
/// opening, as the board's mask judgement has it (`open`, from
/// [`drilled_faces`]), is closed already. Shared by the change and its
/// reports.
pub(crate) fn drilled_slot_held(faces: &DrawnFaces, open: bool) -> bool {
    faces.mask_slots_both() || !open
}

/// One face's drawn solder mask on a drilled pad, which lists no mask
/// layer: a slot on both faces is held by a value that closes both, a slot
/// on one face where the board's own value closes it anyway.
fn apply_drilled_mask(
    src: &apcb::Pad,
    pad: &mut Pad,
    faces: &DrawnFaces,
    bottom: bool,
    report: &mut Report,
) {
    let face = faces.mask[usize::from(bottom)];
    let (name, side) = (&src.name, face_name(bottom));
    if face.region && !face.slot {
        return report_mask_unread(name, side, report);
    }
    if !face.slot {
        return;
    }
    let both = faces.mask_slots_both();
    let open = drilled_faces(src, pad)[usize::from(bottom)].open.mask;
    let held = drilled_slot_held(faces, open);
    if both {
        pad.mask.solder = Some(no_paste_value());
    }
    if face.region {
        let code = if held {
            "pcb.pad_mask_drawn"
        } else {
            "pcb.pad_mask_drawn_open"
        };
        report.warn_detail(
            code,
            format!("pad {name}: its {side} solder mask opening is the drawn region"),
            serde_json::json!({ "pad": name, "face": side }),
        );
    } else {
        report_no_region(name, "solder mask", side, held, report);
    }
}

/// Drop `pad`'s `what` layer on its bottom face when `bottom`, else its
/// top; whether it had one.
fn drop_layer(layers: &mut Vec<String>, bottom: bool, what: &str) -> bool {
    let name = face_layer(bottom, what);
    let had = layers.contains(&name);
    layers.retain(|l| *l != name);
    had
}

/// Whether `layers` list a paste or solder mask layer on the bottom face
/// when `bottom`, else the top.
fn lists_any(layers: &[String], bottom: bool) -> bool {
    ["Paste", "SolderMask"]
        .iter()
        .any(|what| layers.contains(&face_layer(bottom, what)))
}

/// Report a solder mask region linked to pad `pad`'s `face` with no custom
/// mask shape there: the opening is left as computed.
fn report_mask_unread(pad: &str, face: &str, report: &mut Report) {
    report.warn_detail(
        "pcb.pad_mask_drawn_unread",
        format!(
            "pad {pad}: a solder mask region is linked to its {face} face with no custom mask shape; what it does to the opening is not known, so the opening is left as computed"
        ),
        serde_json::json!({ "pad": pad, "face": face }),
    );
}

/// The code of a face a custom mask shape closes and the board holds
/// closed: info, as Signex opens nothing there either (checked per pad by
/// `report_still_open`, #153).
const NO_REGION: &str = "pcb.pad_mask_shape_no_region";

/// Report a custom mask shape slot with no region linked to it: the source
/// opens nothing there. Held (`carried`, info, #153) or, on a drilled pad
/// whose other face opens, not: the board opens it (dropped).
fn report_no_region(pad: &str, what: &str, face: &str, carried: bool, report: &mut Report) {
    let detail = serde_json::json!({ "pad": pad, "layer": format!("{face} {what}") });
    if carried {
        report.warn_detail(
            NO_REGION,
            format!(
                "pad {pad}: a custom mask shape replaces its {face} {what} opening, and no region linked by PADINDEX is drawn there: it opens nothing there"
            ),
            detail,
        );
    } else {
        report.warn_detail(
            "pcb.pad_mask_shape_open",
            format!(
                "pad {pad}: a custom mask shape replaces its {face} {what} opening, and no region linked by PADINDEX is drawn there, so the source opens nothing; the board pad, drilled, opens both faces or neither, so it opens this one"
            ),
            detail,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::Params;
    use altium_format::pcb::PadShape as APadShape;
    use altium_format::pcb_mask_shapes::{MaskShapeSlot, MaskShapes, PadMaskShapes, SlotShape};
    use altium_format::pcb_rules::{Rule, Rules};
    use altium_format::sch::Pt;
    use signex_types::pcb_pad_mask::MaskValue;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    /// A region on `layer` of component 0 around `centre` (a 30 mil
    /// square), linked by `PADINDEX` `record` when given.
    fn opening_region(layer: Layer, centre: Pt, record: Option<&str>) -> apcb::Region {
        let params = match record {
            Some(i) => format!("|KIND=0|PADINDEX={i}|"),
            None => "|KIND=0|".to_string(),
        };
        apcb::Region {
            common: apcb::Common {
                layer,
                component: Some(0),
                ..Default::default()
            },
            outline: [(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0), (-15.0, 15.0)]
                .iter()
                .map(|&(x, y)| Pt::new(centre.x + x, centre.y + y))
                .collect(),
            params: Params::parse(params.as_bytes()),
            ..Default::default()
        }
    }

    /// A slot of pad 0 on `layer`.
    fn slot(layer: Layer) -> MaskShapeSlot {
        MaskShapeSlot {
            layer,
            shape: SlotShape::Rectangle,
            width: 10.0,
            height: 10.0,
            corner_pct: 50,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }

    fn with_slots(doc: &mut PcbDoc, layers: &[Layer]) {
        doc.mask_shapes = MaskShapes {
            pads: vec![PadMaskShapes {
                pad: 0,
                slots: layers.iter().map(|&l| slot(l)).collect(),
            }],
            unread: 0,
        };
    }

    /// The one pad's board, its pad record 1 as the pad stream numbers it,
    /// with a region on `layer` over the pad linked by `PADINDEX` `record`.
    fn with_region(mut doc: PcbDoc, layer: Layer, record: &str) -> PcbDoc {
        doc.primitives.pads[0].record = 1;
        let centre = doc.primitives.pads[0].position;
        doc.primitives
            .regions
            .push(opening_region(layer, centre, Some(record)));
        doc
    }

    /// The one pad's board, drilled through two copper layers, 20 x 40 mil,
    /// mask mode 2 with `mask` mil.
    fn drilled(mask: f64) -> PcbDoc {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        let p = &mut doc.primitives.pads[0];
        (p.hole, p.plated) = (10.0, true);
        (p.mask_mode, p.mask_expansion) = (Some(2), Some(mask));
        doc
    }

    fn converted(doc: &PcbDoc) -> (PcbBoard, Report) {
        let mut report = Report::default();
        let board = convert(doc, &mut report).expect("converts");
        (board, report)
    }

    fn pad(board: &PcbBoard) -> &Pad {
        &board.footprints[0].pads[0]
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    fn lists(pad: &Pad, layer: &str) -> bool {
        pad.layers.contains(&layer.to_string())
    }

    fn says(report: &Report, prefix: &str) -> bool {
        codes(report).iter().any(|c| c.starts_with(prefix))
    }

    fn of<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
        (report.items().iter()).filter(|i| i.code == code).collect()
    }

    /// Whether Signex opens `kind` on `side` of the board's one pad.
    fn opens(board: &PcbBoard, kind: MaskKind, side: BoardSide) -> bool {
        let fp = &board.footprints[0];
        signex_opens(board, fp, &fp.pads[0], kind, side)
    }

    /// #153: a no-region face is info and Signex opens nothing there; no
    /// face is said still open.
    fn closed_in_signex(board: &PcbBoard, report: &Report) {
        for item in of(report, NO_REGION) {
            assert_eq!(item.severity, crate::report::Severity::Info);
            let layer = item.detail["layer"].as_str().unwrap_or_default();
            let (face, what) = layer.split_once(' ').expect("face and what");
            let kind = if what == "paste" {
                MaskKind::Paste
            } else {
                MaskKind::Solder
            };
            let side = if face == "bottom" {
                BoardSide::Bottom
            } else {
                BoardSide::Top
            };
            assert!(!opens(board, kind, side), "{layer}");
        }
        assert!(of(report, "pcb.pad_mask_shape_opened").is_empty());
    }

    /// The `face` details of `report`'s items of `code`.
    fn faces<'a>(report: &'a Report, code: &str) -> Vec<&'a str> {
        (report.items().iter())
            .filter(|i| i.code == code)
            .map(|i| i.detail["face"].as_str().unwrap_or_default())
            .collect()
    }

    /// A paste region linked to the pad under it replaces its paste
    /// opening: the pad lists no paste, takes the no-paste value as its
    /// own, and the region stays the footprint's paste drawing.
    #[test]
    fn a_linked_paste_region_replaces_the_paste_opening() {
        let doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "1");
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper", "TopSolderMask"]);
        assert_eq!(pad(&board).mask.paste, Some(no_paste_value()));
        let drawn = of(&report, "pcb.pad_paste_drawn");
        assert_eq!(drawn.len(), 1, "{:?}", codes(&report));
        assert_eq!(drawn[0].detail["face"], "top");
        assert_eq!(drawn[0].detail["had_paste"], true);
        let graphics = &board.footprints[0].graphics;
        assert!(graphics.iter().any(|g| g.layer == "TopPaste"));
    }

    /// A linked region the board does not draw (here a free one, with no
    /// component) is no pad's opening: the pad keeps its paste, and nothing
    /// says the region is linked.
    #[test]
    fn a_dropped_linked_region_leaves_the_pad_alone() {
        let mut doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "1");
        doc.primitives.regions[0].common.component = None;
        let (board, report) = converted(&doc);
        assert!(lists(pad(&board), "TopPaste"));
        assert!(of(&report, "pcb.pad_paste_drawn").is_empty());
        assert!(of(&report, "pcb.opening_region_link_mismatch").is_empty());
    }

    /// A region naming a pad that is not under it is not linked and stays a
    /// drawing; one naming no pad is drawn nowhere; a negative index is
    /// dropped as any unreadable pad link is. The pad keeps its paste.
    #[test]
    fn an_unlinked_region_is_reported_by_why() {
        let mut far = one_pad_board(Layer::TOP, 0.0);
        far.primitives.pads[0].record = 1;
        let p = far.primitives.pads[0].position;
        far.primitives.regions.push(opening_region(
            Layer::TOP_PASTE,
            Pt::new(p.x + 500.0, p.y),
            Some("1"),
        ));
        let (board, report) = converted(&far);
        assert!(lists(pad(&board), "TopPaste"));
        assert_eq!(of(&report, "pcb.opening_region_link_mismatch").len(), 1);
        let paste_drawing =
            |b: &PcbBoard| (b.footprints[0].graphics.iter()).any(|g| g.layer == "TopPaste");
        assert!(paste_drawing(&board));

        let doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "5");
        let (board, report) = converted(&doc);
        assert!(lists(pad(&board), "TopPaste"));
        assert_eq!(of(&report, "pcb.opening_region_no_pad").len(), 1);
        assert!(!paste_drawing(&board));
        assert!(of(&report, "pcb.opening_region_link_mismatch").is_empty());

        let doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "-1");
        let (board, report) = converted(&doc);
        assert!(lists(pad(&board), "TopPaste"));
        assert!(says(&report, "pcb.footprint_region_dropped"));
        assert!(of(&report, "pcb.opening_region_link_mismatch").is_empty());
    }

    /// `PADINDEX` names a pad by record, from 1: a region naming the last
    /// pad (record 2 of 2) is that pad's paste opening, not a region that
    /// names no pad; the first pad keeps its paste.
    #[test]
    fn a_region_linked_to_the_last_pad_links_it() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].record = 1;
        let mut second = doc.primitives.pads[0].clone();
        (second.name, second.record) = ("2".into(), 2);
        second.position = Pt::new(1100.0, 2200.0);
        let centre = second.position;
        doc.primitives.pads.push(second);
        let region = opening_region(Layer::TOP_PASTE, centre, Some("2"));
        doc.primitives.regions.push(region);
        let (board, report) = converted(&doc);
        let pads = &board.footprints[0].pads;
        assert!(lists(&pads[0], "TopPaste"));
        assert!(!lists(&pads[1], "TopPaste"));
        let drawn = of(&report, "pcb.pad_paste_drawn");
        assert_eq!(drawn.len(), 1, "{:?}", codes(&report));
        assert_eq!(drawn[0].detail["pad"], "2");
        assert!(of(&report, "pcb.opening_region_no_pad").is_empty());
        assert!(of(&report, "pcb.opening_region_link_mismatch").is_empty());
        let graphics = &board.footprints[0].graphics;
        assert!(graphics.iter().any(|g| g.layer == "TopPaste"));
    }

    /// `PADINDEX=0` is no link: the region over the pad stays a paste
    /// drawing, the pad keeps its paste, and nothing says a link.
    #[test]
    fn a_region_with_padindex_0_links_no_pad() {
        let doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "0");
        let (board, report) = converted(&doc);
        assert!(lists(pad(&board), "TopPaste"));
        assert_ne!(pad(&board).mask.paste, Some(no_paste_value()));
        assert!(of(&report, "pcb.pad_paste_drawn").is_empty());
        assert!(of(&report, "pcb.opening_region_no_pad").is_empty());
        assert!(of(&report, "pcb.opening_region_link_mismatch").is_empty());
        let graphics = &board.footprints[0].graphics;
        assert!(graphics.iter().any(|g| g.layer == "TopPaste"));
    }

    /// A linked solder mask region with no slot leaves the mask, reported.
    #[test]
    fn a_linked_solder_region_leaves_the_mask() {
        let doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_SOLDER, "1");
        let (board, report) = converted(&doc);
        assert_eq!(
            pad(&board).layers,
            ["TopCopper", "TopPaste", "TopSolderMask"]
        );
        assert_eq!(of(&report, "pcb.pad_mask_drawn_unread").len(), 1);
    }

    /// A slot with a linked solder region: the region is the mask opening,
    /// so the pad drops its mask layer and closes it.
    #[test]
    fn a_slot_with_a_solder_region_is_the_region() {
        let mut doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_SOLDER, "1");
        with_slots(&mut doc, &[Layer::TOP_SOLDER]);
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper", "TopPaste"]);
        assert_eq!(pad(&board).mask.solder, Some(no_paste_value()));
        assert_eq!(of(&report, "pcb.pad_mask_drawn").len(), 1);
        assert!(of(&report, "pcb.pad_mask_drawn_unread").is_empty());
    }

    /// A custom mask shape with no region opens nothing there: its layer
    /// is dropped, the pad closes it with its own value, and no removal
    /// report of that opening is said.
    #[test]
    fn a_mask_shape_with_no_region_drops_its_layer() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].mask_expansion = Some(2.0);
        with_slots(&mut doc, &[Layer::TOP_SOLDER]);
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper", "TopPaste"]);
        assert_eq!(pad(&board).mask.solder, Some(no_paste_value()));
        let gone = of(&report, "pcb.pad_mask_shape_no_region");
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].detail["layer"], "top solder mask");
        assert!(of(&report, "pcb.pad_mask_removed").is_empty());
        closed_in_signex(&board, &report);
        assert!(opens(&board, MaskKind::Paste, BoardSide::Top));
    }

    /// A bottom pad's bottom slot drops its bottom mask.
    #[test]
    fn a_bottom_pad_drops_its_bottom_slot_layer() {
        let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
        with_slots(&mut doc, &[Layer::BOTTOM_SOLDER]);
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["BottomCopper", "BottomPaste"]);
        assert_eq!(of(&report, "pcb.pad_mask_shape_no_region").len(), 1);
        closed_in_signex(&board, &report);
    }

    /// #153: every carried no-region face, surface paste and mask, both
    /// at once (the pad then lists its copper alone and takes its type's
    /// openings, which its closing values shut), and a drilled pad's two
    /// held faces, opens nothing in Signex, so each is info.
    #[test]
    fn every_carried_no_region_face_opens_nothing_in_signex() {
        let cases: [(PcbDoc, &[Layer]); 4] = [
            (one_pad_board(Layer::TOP, 0.0), &[Layer::TOP_PASTE]),
            (one_pad_board(Layer::TOP, 0.0), &[Layer::TOP_SOLDER]),
            (
                one_pad_board(Layer::TOP, 0.0),
                &[Layer::TOP_PASTE, Layer::TOP_SOLDER],
            ),
            (drilled(2.0), &[Layer::TOP_SOLDER, Layer::BOTTOM_SOLDER]),
        ];
        for (mut doc, slots) in cases {
            with_slots(&mut doc, slots);
            let (board, report) = converted(&doc);
            assert_eq!(of(&report, NO_REGION).len(), slots.len(), "{slots:?}");
            closed_in_signex(&board, &report);
        }
    }

    /// #153: the check says a face Signex still opens: here a board pad
    /// that lists copper only and keeps no closing value takes its type's
    /// paste and mask.
    #[test]
    fn a_face_signex_still_opens_is_said() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        with_slots(&mut doc, &[Layer::TOP_PASTE]);
        let (mut board, mut report) = converted(&doc);
        let pad = &mut board.footprints[0].pads[0];
        pad.layers = vec!["TopCopper".into()];
        pad.mask = Default::default();
        report_still_open(&board, (0, 0), "1", 0, &mut report);
        let opened = of(&report, "pcb.pad_mask_shape_opened");
        assert_eq!(opened.len(), 1, "{:?}", codes(&report));
        assert_eq!(opened[0].detail["layer"], "top paste");
    }

    /// A custom mask shape with a linked paste region: the region is the
    /// opening, nothing is said of a missing one.
    #[test]
    fn a_mask_shape_with_a_region_is_the_region() {
        let mut doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "1");
        with_slots(&mut doc, &[Layer::TOP_PASTE]);
        let (board, report) = converted(&doc);
        assert!(!lists(pad(&board), "TopPaste"));
        assert_eq!(of(&report, "pcb.pad_paste_drawn").len(), 1);
        assert!(of(&report, "pcb.pad_mask_shape_no_region").is_empty());
    }

    /// Records that do not read or name no pad are reported once, and
    /// their pads stay as they are.
    #[test]
    fn unreadable_mask_shapes_are_reported_once() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.mask_shapes = MaskShapes {
            pads: vec![PadMaskShapes {
                pad: 9,
                slots: vec![slot(Layer::TOP_PASTE)],
            }],
            unread: 2,
        };
        let (board, report) = converted(&doc);
        assert_eq!(
            pad(&board).layers,
            ["TopCopper", "TopPaste", "TopSolderMask"]
        );
        let unread = of(&report, "pcb.mask_shapes_unread");
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].detail["count"], 3);
    }

    /// A tented pad whose paste a region replaces opens no mask either (the
    /// source covers it): it lists its copper alone, both values close, so
    /// Signex opens neither; its netlist reads the same openings (signex
    /// #4313), so no netlist line (#153).
    #[test]
    fn a_tented_pad_with_a_drawn_paste_opens_nothing() {
        let mut doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "1");
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].common.tent_top = true;
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper"]);
        assert_eq!(pad(&board).mask.solder, Some(no_paste_value()));
        assert!(of(&report, "pcb.pad_tenting_lost").is_empty());
        assert!(!opens(&board, MaskKind::Solder, BoardSide::Top));
        assert!(!opens(&board, MaskKind::Paste, BoardSide::Top));
        assert!(faces(&report, "pcb.pad_netlist_mask_open").is_empty());
    }

    /// A drilled pad with a slot on both faces is held closed: each face is
    /// said once, as info, and Signex opens neither, netlist included
    /// (#153).
    #[test]
    fn a_drilled_pad_with_both_mask_faces_gone_is_closed() {
        let mut doc = drilled(2.0);
        with_slots(&mut doc, &[Layer::TOP_SOLDER, Layer::BOTTOM_SOLDER]);
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).mask.solder, Some(no_paste_value()));
        assert_eq!(of(&report, "pcb.pad_mask_shape_no_region").len(), 2);
        closed_in_signex(&board, &report);
        assert!(faces(&report, "pcb.pad_netlist_mask_open").is_empty());
    }

    /// One face only: the board, drilled, opens it (not carried); the other
    /// face's reports are still said (its tenting here), and the #44 bottom
    /// report is not said for the slotted bottom.
    #[test]
    fn a_drilled_pad_with_one_mask_face_gone_is_not_carried() {
        let mut doc = drilled(1.0);
        doc.primitives.pads[0].mask_expansion_bottom = Some(-12.0);
        doc.primitives.pads[0].common.tent_top = true;
        with_slots(&mut doc, &[Layer::BOTTOM_SOLDER]);
        let (board, report) = converted(&doc);
        let top = MaskValue::Length { mm: 0.0254 };
        assert_eq!(pad(&board).mask.solder, Some(top));
        let open = of(&report, "pcb.pad_mask_shape_open");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].detail["layer"], "bottom solder mask");
        assert_eq!(faces(&report, "pcb.pad_tenting_lost"), ["top"]);
        assert!(of(&report, "pcb.pad_mask_bottom_lost").is_empty());
        assert!(of(&report, "pcb.pad_mask_bottom_unheld").is_empty());
    }

    /// A pad whose mask is measured from its hole (#47) says nothing of a
    /// face a custom mask shape owns: a closing disk (-15 mil on a 30 mil
    /// hole) is reported removed on the top alone, and a separate bottom
    /// value's other disk is not said under the slotted bottom.
    #[test]
    fn a_held_hole_mask_says_nothing_of_a_slotted_face() {
        let held = |top: f64, bottom: Option<f64>| {
            let mut doc = drilled(top);
            let p = &mut doc.primitives.pads[0];
            (p.hole, p.mask_from_hole, p.mask_expansion_bottom) = (30.0, true, bottom);
            (p.shape_top, p.shape_bottom) = (APadShape::Round, APadShape::Round);
            (p.size_top, p.size_bottom) = (Pt::new(60.0, 60.0), Pt::new(60.0, 60.0));
            with_slots(&mut doc, &[Layer::BOTTOM_SOLDER]);
            converted(&doc).1
        };
        let report = held(-15.0, None);
        assert_eq!(faces(&report, "pcb.pad_mask_removed"), ["top"]);
        let report = held(2.0, Some(5.0));
        assert!(!says(&report, "pcb.pad_mask_from_hole"));
    }

    /// One face only, held: the pad's own -12 mil closes its 20 x 40 mil
    /// bottom copper but not its 60 mil top. The slotted bottom is held
    /// closed: Signex opens nothing there, netlist included (#153), so the
    /// line is info; the open top says nothing and Signex opens it.
    #[test]
    fn a_slotted_face_its_own_value_closes_is_closed_in_signex() {
        let mut doc = drilled(-12.0);
        let p = &mut doc.primitives.pads[0];
        (p.size_top, p.size_bottom) = (Pt::new(60.0, 60.0), Pt::new(20.0, 40.0));
        with_slots(&mut doc, &[Layer::BOTTOM_SOLDER]);
        let (board, report) = converted(&doc);
        let held = of(&report, "pcb.pad_mask_shape_no_region");
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].detail["layer"], "bottom solder mask");
        assert!(of(&report, "pcb.pad_mask_shape_open").is_empty());
        closed_in_signex(&board, &report);
        assert!(opens(&board, MaskKind::Solder, BoardSide::Top));
        assert!(faces(&report, "pcb.pad_netlist_mask_open").is_empty());
        assert!(faces(&report, "pcb.pad_mask_removed").is_empty());
    }

    /// A percent paste rule does not size a pad whose paste is drawn, and
    /// an octagon whose mask a slot replaced says nothing of that opening.
    #[test]
    fn drawn_faces_take_no_percent_or_octagon_report() {
        let mut doc = with_region(one_pad_board(Layer::TOP, 0.0), Layer::TOP_PASTE, "1");
        doc.rules = Rules {
            rules: vec![Rule {
                number: 14,
                params: Params::parse(
                    b"|RULEKIND=PasteMaskExpansion|ENABLED=TRUE|SCOPE1EXPRESSION=All\
                      |PRIORITY=1|PERCENT=25",
                ),
            }],
            unread: false,
            error: None,
        };
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).mask.paste, Some(no_paste_value()));
        assert!(!says(&report, "pcb.paste_percent"));

        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let p = &mut doc.primitives.pads[0];
        (p.shape_top, p.shape_bottom) = (APadShape::Octagonal, APadShape::Octagonal);
        (p.mask_mode, p.mask_expansion) = (Some(2), Some(2.0));
        with_slots(&mut doc, &[Layer::TOP_SOLDER]);
        let (board, report) = converted(&doc);
        assert!(!lists(pad(&board), "TopSolderMask"));
        assert_eq!(of(&report, "pcb.pad_mask_shape_no_region").len(), 1);
        let octagon: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_opening")
            .map(|i| i.detail["opening"].as_str().unwrap_or_default())
            .collect();
        assert!(!octagon.contains(&"solder mask"), "{octagon:?}");
    }
}
