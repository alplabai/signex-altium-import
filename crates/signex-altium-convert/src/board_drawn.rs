//! Pad openings the board draws instead of computing them (#45). A paste
//! or solder mask region linked to a pad (`PADINDEX`, the pad's place in
//! the board's pad list), and a custom mask shape slot of the pad's
//! (`CustomMaskShapes/Data`), replace the pad's opening on that layer: a
//! linked region is the opening; a slot with no region drawn opens
//! nothing. The mapping is in `docs/CONVERSION.md`, "PCB".

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use signex_types::pcb::PcbBoard;
use signex_types::pcb_pad_mask::MaskValue;

use crate::area_geom::{meet, pad_outline};
use crate::board_areas::PlacedPads;
use crate::board_paste::NO_PASTE_MILS;
use crate::report::Report;
use crate::units::mm;

/// What replaces a pad's opening on one layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Drawn {
    /// Nothing: the pad's own or the rule's opening.
    #[default]
    Not,
    /// A region linked to the pad is the opening.
    Region,
    /// A custom mask shape with no region drawn: no opening.
    Gone,
}

/// What replaces a pad's paste and solder mask openings, top then bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct DrawnFaces {
    pub(crate) paste: [Drawn; 2],
    pub(crate) mask: [Drawn; 2],
}

impl DrawnFaces {
    /// Whether the paste on its bottom face when `bottom`, else its top,
    /// is drawn: no rule, expansion or other report applies to it.
    pub(crate) fn owns_paste(&self, bottom: bool) -> bool {
        self.paste[usize::from(bottom)] != Drawn::Not
    }

    /// Whether the solder mask on that face is gone (a slot with no
    /// region): no other report applies to it. A linked solder region
    /// leaves the mask as it is (`pcb.pad_mask_drawn_unread`).
    pub(crate) fn owns_mask(&self, bottom: bool) -> bool {
        self.mask[usize::from(bottom)] == Drawn::Gone
    }

    /// The paste faces when `paste`, else the solder mask ones.
    fn kind(&mut self, paste: bool) -> &mut [Drawn; 2] {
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

/// What replaces each pad's openings on `doc`, by pad index; reported:
/// each linked region whose pad is not under it or is past the end (not
/// linked), and once the custom mask shape records that do not read.
pub(crate) fn drawn_openings(doc: &PcbDoc, report: &mut Report) -> Vec<DrawnFaces> {
    let pads = &doc.primitives.pads;
    let mut out = vec![DrawnFaces::default(); pads.len()];
    for r in &doc.primitives.regions {
        let Some((paste, bottom)) = kind_face(r.common.layer) else {
            continue;
        };
        let index = match r.pad_index() {
            Ok(None) => continue,
            Ok(Some(i)) => Some(i),
            Err(_) => None,
        };
        let pad = index.and_then(|i| pads.get(i).map(|p| (i, p)));
        let linked = pad.filter(|(_, p)| meet(&r.outline, &pad_outline(p, copper_layer(p), 0.0)));
        let Some((i, _)) = linked else {
            report.warn_detail(
                "pcb.opening_region_link_mismatch",
                "a paste or solder mask region names a pad that is not under it; it is not linked and stays a drawing",
                serde_json::json!({
                    "layer": r.common.layer.0,
                    "padindex": r.params.str("PADINDEX"),
                }),
            );
            continue;
        };
        out[i].kind(paste)[usize::from(bottom)] = Drawn::Region;
    }
    let mut unread = doc.mask_shapes.unread;
    for rec in &doc.mask_shapes.pads {
        let Some(faces) = out.get_mut(rec.pad) else {
            unread += 1;
            continue;
        };
        for s in &rec.slots {
            let Some((paste, bottom)) = kind_face(s.layer) else {
                continue;
            };
            let face = &mut faces.kind(paste)[usize::from(bottom)];
            if *face == Drawn::Not {
                *face = Drawn::Gone;
            }
        }
    }
    if unread > 0 {
        report.warn_detail(
            "pcb.mask_shapes_unread",
            format!(
                "{unread} custom mask shape record(s) do not read; their pads keep their openings"
            ),
            serde_json::json!({ "count": unread }),
        );
    }
    out
}

/// The no-paste value as a pad's own, so a pad left listing its copper
/// alone opens nothing.
fn closed() -> MaskValue {
    MaskValue::Length {
        mm: mm(NO_PASTE_MILS),
    }
}

/// The face name of `bottom`.
fn face_name(bottom: bool) -> &'static str {
    if bottom { "bottom" } else { "top" }
}

/// Apply the drawn openings to the board's pads, once regions are placed
/// and before the openings are reported: a drawn paste face drops the
/// pad's paste layer (the region stays its paste drawing), a gone mask face
/// its mask layer; each is reported pad by pad, as is a linked solder
/// region, whose effect is not known and which leaves the mask as it is.
pub(crate) fn apply_drawn(placed: &PlacedPads<'_>, board: &mut PcbBoard, report: &mut Report) {
    let pads = &placed.doc.primitives.pads;
    for (i, (src, at)) in pads.iter().zip(&placed.at).enumerate() {
        let Some((slot, k)) = *at else { continue };
        let faces = placed.drawn.get(i).copied().unwrap_or_default();
        if faces == DrawnFaces::default() {
            continue;
        }
        let pad = &mut board.footprints[slot].pads[k];
        let drilled = src.hole > 0.0;
        let own = src.common.layer == Layer::BOTTOM;
        let name = &src.name;
        for bottom in [false, true] {
            let face = face_name(bottom);
            let on_copper = drilled || bottom == own;
            match faces.paste[usize::from(bottom)] {
                Drawn::Region => {
                    let had = drop_layer(&mut pad.layers, bottom, "Paste");
                    if on_copper && !drilled {
                        pad.mask.paste = Some(closed());
                    }
                    report.warn_detail(
                        "pcb.pad_paste_drawn",
                        format!("pad {name}: its {face} paste opening is the drawn region"),
                        serde_json::json!({
                            "pad": name,
                            "face": face,
                            "had_paste": had,
                            "on_copper": on_copper && !drilled,
                        }),
                    );
                }
                Drawn::Gone if on_copper && !drilled => {
                    drop_layer(&mut pad.layers, bottom, "Paste");
                    pad.mask.paste = Some(closed());
                    report_no_region(name, "paste", face, true, report);
                }
                _ => {}
            }
            match faces.mask[usize::from(bottom)] {
                Drawn::Region => report.warn_detail(
                    "pcb.pad_mask_drawn_unread",
                    format!(
                        "pad {name}: a solder mask region is linked to its {face} face; what it does to the opening is not known, so the opening is left as computed"
                    ),
                    serde_json::json!({ "pad": name, "face": face }),
                ),
                Drawn::Gone if on_copper && !drilled => {
                    drop_layer(&mut pad.layers, bottom, "SolderMask");
                    pad.mask.solder = Some(closed());
                    report_no_region(name, "solder mask", face, true, report);
                }
                Drawn::Gone if drilled => {
                    // A drilled pad lists no mask layer: only both faces
                    // gone can be held, by a value that closes both.
                    let both = faces.mask == [Drawn::Gone; 2];
                    if both {
                        pad.mask.solder = Some(closed());
                    }
                    report_no_region(name, "solder mask", face, both, report);
                }
                _ => {}
            }
            // A surface pad this pass left listing its copper alone (no
            // paste and no mask there, as when it is tented) would open
            // both: both values close, as for a pad its own values close.
            let touched = faces.owns_paste(bottom) || faces.owns_mask(bottom);
            if touched && on_copper && !drilled && !lists_any(&pad.layers, bottom) {
                pad.mask.paste = Some(closed());
                pad.mask.solder = Some(closed());
            }
        }
    }
}

/// Whether `layers` list a paste or solder mask layer on the bottom face
/// when `bottom`, else the top.
fn lists_any(layers: &[String], bottom: bool) -> bool {
    let side = if bottom { "Bottom" } else { "Top" };
    [format!("{side}Paste"), format!("{side}SolderMask")]
        .iter()
        .any(|name| layers.contains(name))
}

/// Drop `pad`'s `what` layer on its bottom face when `bottom`, else its
/// top; whether it had one.
fn drop_layer(layers: &mut Vec<String>, bottom: bool, what: &str) -> bool {
    let name = format!("{}{what}", if bottom { "Bottom" } else { "Top" });
    let had = layers.iter().any(|l| *l == name);
    layers.retain(|l| *l != name);
    had
}

/// Report a custom mask shape slot with no region drawn: the source opens
/// nothing there; `carried` says whether the board pad holds it.
fn report_no_region(pad: &str, what: &str, face: &str, carried: bool, report: &mut Report) {
    let held = if carried {
        "it opens nothing there"
    } else {
        "the board pad, drilled, closes both faces or neither, so it keeps this one open"
    };
    report.warn_detail(
        "pcb.pad_mask_shape_no_region",
        format!(
            "pad {pad}: a custom mask shape replaces its {face} {what} opening, but no region is drawn there; {held}"
        ),
        serde_json::json!({ "pad": pad, "layer": format!("{face} {what}"), "carried": carried }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::Params;
    use altium_format::pcb::PadShape as APadShape;
    use altium_format::pcb_mask_shapes::{MaskShapeSlot, MaskShapes, PadMaskShapes, SlotShape};
    use altium_format::pcb_rules::{Rule, Rules};
    use altium_format::sch::Pt;
    use signex_types::pcb::Pad;

    use crate::pcb::convert;
    use crate::pcb::tests::one_pad_board;

    /// A region on `layer` of component 0 around `centre` (a 30 mil
    /// square), linked to pad index `index` when given.
    fn opening_region(layer: Layer, centre: Pt, index: Option<&str>) -> apcb::Region {
        let params = match index {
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
        pad.layers.iter().any(|l| l == layer)
    }

    fn says(report: &Report, prefix: &str) -> bool {
        codes(report).iter().any(|c| c.starts_with(prefix))
    }

    fn of<'a>(report: &'a Report, code: &str) -> Vec<&'a crate::report::Item> {
        (report.items().iter()).filter(|i| i.code == code).collect()
    }

    /// A paste region linked to the pad under it replaces its paste
    /// opening: the pad lists no paste, takes the no-paste value as its
    /// own, and the region stays the footprint's paste drawing.
    #[test]
    fn a_linked_paste_region_replaces_the_paste_opening() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let centre = doc.primitives.pads[0].position;
        doc.primitives
            .regions
            .push(opening_region(Layer::TOP_PASTE, centre, Some("0")));
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper", "TopSolderMask"]);
        assert_eq!(pad(&board).mask.paste, Some(closed()));
        let drawn = of(&report, "pcb.pad_paste_drawn");
        assert_eq!(drawn.len(), 1, "{:?}", codes(&report));
        assert_eq!(drawn[0].detail["face"], "top");
        assert_eq!(drawn[0].detail["had_paste"], true);
        let graphics = &board.footprints[0].graphics;
        assert!(graphics.iter().any(|g| g.layer == "TopPaste"));
    }

    /// A region naming a pad that is not under it, or an index past the
    /// end, is not linked and is reported; the pad keeps its paste.
    #[test]
    fn a_region_whose_pad_is_not_under_it_is_not_linked() {
        for (offset, index) in [(500.0, "0"), (0.0, "5")] {
            let mut doc = one_pad_board(Layer::TOP, 0.0);
            let p = doc.primitives.pads[0].position;
            let centre = Pt::new(p.x + offset, p.y);
            doc.primitives
                .regions
                .push(opening_region(Layer::TOP_PASTE, centre, Some(index)));
            let (board, report) = converted(&doc);
            assert!(lists(pad(&board), "TopPaste"), "{index}");
            assert_eq!(of(&report, "pcb.opening_region_link_mismatch").len(), 1);
            assert!(of(&report, "pcb.pad_paste_drawn").is_empty());
        }
    }

    /// A linked solder mask region leaves the mask as computed, reported.
    #[test]
    fn a_linked_solder_region_leaves_the_mask() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let centre = doc.primitives.pads[0].position;
        doc.primitives
            .regions
            .push(opening_region(Layer::TOP_SOLDER, centre, Some("0")));
        let (board, report) = converted(&doc);
        assert_eq!(
            pad(&board).layers,
            ["TopCopper", "TopPaste", "TopSolderMask"]
        );
        assert_eq!(of(&report, "pcb.pad_mask_drawn_unread").len(), 1);
    }

    /// A custom mask shape with no region opens nothing there: its layer
    /// is dropped, the pad closes it with its own value, and no other
    /// report of that opening is said.
    #[test]
    fn a_mask_shape_with_no_region_drops_its_layer() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].mask_expansion = Some(2.0);
        with_slots(&mut doc, &[Layer::TOP_SOLDER]);
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper", "TopPaste"]);
        assert_eq!(pad(&board).mask.solder, Some(closed()));
        let gone = of(&report, "pcb.pad_mask_shape_no_region");
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].detail["layer"], "top solder mask");
        assert!(of(&report, "pcb.pad_mask_removed").is_empty());
    }

    /// A custom mask shape with a linked region: the region is the opening,
    /// nothing is said of a missing one.
    #[test]
    fn a_mask_shape_with_a_region_is_the_region() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let centre = doc.primitives.pads[0].position;
        doc.primitives
            .regions
            .push(opening_region(Layer::TOP_PASTE, centre, Some("0")));
        with_slots(&mut doc, &[Layer::TOP_PASTE]);
        let (board, report) = converted(&doc);
        assert!(!lists(pad(&board), "TopPaste"));
        assert_eq!(of(&report, "pcb.pad_paste_drawn").len(), 1);
        assert!(of(&report, "pcb.pad_mask_shape_no_region").is_empty());
    }

    /// Records that do not read are reported once, and their pads stay as
    /// they are.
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

    /// A tented pad whose paste a region replaces lists its copper alone,
    /// so both values close and it opens nothing, as in the source.
    #[test]
    fn a_tented_pad_with_a_drawn_paste_opens_nothing() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].mask_mode = Some(2);
        doc.primitives.pads[0].common.tent_top = true;
        let centre = doc.primitives.pads[0].position;
        doc.primitives
            .regions
            .push(opening_region(Layer::TOP_PASTE, centre, Some("0")));
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).layers, ["TopCopper"]);
        assert_eq!(pad(&board).mask.solder, Some(closed()));
        assert!(of(&report, "pcb.pad_tenting_lost").is_empty());
    }

    /// A percent paste rule does not size a pad whose paste is drawn, and
    /// an octagon whose mask a slot replaced says nothing of that opening.
    #[test]
    fn drawn_faces_take_no_percent_or_octagon_report() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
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
        let centre = doc.primitives.pads[0].position;
        doc.primitives
            .regions
            .push(opening_region(Layer::TOP_PASTE, centre, Some("0")));
        let (board, report) = converted(&doc);
        assert_eq!(pad(&board).mask.paste, Some(closed()));
        assert!(!says(&report, "pcb.paste_percent"));

        let mut doc = one_pad_board(Layer::TOP, 0.0);
        let p = &mut doc.primitives.pads[0];
        (p.shape_top, p.shape_bottom) = (APadShape::Octagonal, APadShape::Octagonal);
        (p.mask_mode, p.mask_expansion) = (Some(2), Some(2.0));
        with_slots(&mut doc, &[Layer::TOP_SOLDER]);
        let (board, report) = converted(&doc);
        assert!(!lists(pad(&board), "TopSolderMask"));
        let octagon: Vec<&str> = (report.items().iter())
            .filter(|i| i.code == "pcb.pad_octagon_opening")
            .map(|i| i.detail["opening"].as_str().unwrap_or_default())
            .collect();
        assert!(!octagon.contains(&"solder mask"), "{octagon:?}");
    }
}
