//! `PcbDoc` -> `PcbBoard`.
//!
//! Frames: Altium boards are mils, Y up, absolute. Signex boards are mm,
//! Y down; the outline's top-left lands on (0, 0). Footprint pads and
//! graphics are footprint-local, rotated by the footprint's rotation; on a
//! bottom-side footprint Signex also mirrors local x, so the local
//! coordinates written here undo that mirror.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use altium_format::pcb::{self as apcb, Layer, LayerKind, PadShape as APadShape, PcbDoc, Vertex};
use altium_format::sch::Pt;
use signex_sketch::geom::{CornerStyle, Point2, offset_polygon, signed_area};
use signex_types::pcb::{
    BoardGraphic, BoardText, DrillDef, Footprint, FpGraphic, LayerDef, NetDef, Pad, PadNet,
    PadShape, PadType, PcbBoard, PcbSetup, Point, Segment, Via, ViaType, Zone,
};
use signex_types::property::PcbProperty;
use uuid::Uuid;

use crate::board_areas::{
    PlacedPads, place_fill, place_region, report_pad_openings, surface_layers,
};
use crate::board_mask::{mask_rule, pad_mask, report_drilled_mask, report_modes, with_rule_cache};
use crate::keepouts::{keepout_area, keepout_line, plane_void};
use crate::pad_layer_sizes::pad_layer_sizes;
use crate::pad_openings::decide;
use crate::report::Report;
use crate::units::{deg, mm};

/// Arcs flattened to chords of at most this many degrees.
const ARC_STEP_DEG: f64 = 10.0;

/// The footprint id of the holder a free pad (one in no component) gets.
const FREE_PAD_FOOTPRINT: &str = "import:free-pad";

/// The most copper layers a Signex board holds: top, bottom and 30 inner.
pub const MAX_COPPER_LAYERS: usize = 32;

/// Why a board cannot be converted.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("the board has {count} copper layers; Signex boards hold at most {max}")]
    TooManyCopperLayers { count: usize, max: usize },
}

pub fn convert(doc: &PcbDoc, report: &mut Report) -> Result<PcbBoard, ConvertError> {
    let frame = Frame::for_doc(doc);
    let names = LayerNames::for_doc(doc)?;
    let copper = names.copper_tokens();
    let mut board = PcbBoard {
        free: Default::default(),
        options: Default::default(),
        rooms: Vec::new(),
        sketch: None,
        stackup: None,
        uuid: Uuid::new_v4(),
        version: 1,
        generator: crate::GENERATOR.into(),
        thickness: signex_types::pcb::PCB_DEFAULT_THICKNESS_MM,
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
        }),
        nets: doc
            .nets
            .iter()
            .enumerate()
            .map(|(i, n)| NetDef {
                number: i as u32 + 1,
                name: n.clone(),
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
    report_modes(doc, report);
    // From here the pads carry the rule cache where narrower rules apply
    // or the rules do not read.
    let cached = with_rule_cache(doc, &rules, report);
    let doc: &PcbDoc = &cached.doc;

    // Footprints first, so owned primitives can find their parent. Slot i
    // of `board.footprints` is Altium component i.
    for (i, c) in doc.components.iter().enumerate() {
        if !c.unique_id.is_empty() {
            report.warn(
                "pcb.component_uid_dropped",
                "source-tool component unique id dropped",
            );
        }
        board.footprints.push(footprint(i as u16, c, doc, &frame));
    }
    let owner = |c: Option<u16>| c.map(usize::from).filter(|&i| i < doc.components.len());
    let comp_rotation = |slot: usize| doc.components[slot].rotation;

    let p = &doc.primitives;
    let mut placed = PlacedPads {
        doc,
        at: vec![None; p.pads.len()],
        cache: &cached,
    };
    for (i, pad) in p.pads.iter().enumerate() {
        let net = pad_net(doc, pad.common.net);
        match owner(pad.common.component) {
            Some(slot) => {
                let fp = &board.footprints[slot];
                let pad = convert_pad(pad, fp, comp_rotation(slot), &frame, &names, net, report);
                placed.at[i] = Some((slot, board.footprints[slot].pads.len()));
                board.footprints[slot].pads.push(pad);
            }
            None => {
                report.warn(
                    "pcb.free_pad_holder",
                    "free pad (not in a component) imported into its own footprint",
                );
                let mut fp = free_pad_holder(pad, &frame);
                let pad = convert_pad(pad, &fp, 0.0, &frame, &names, net, report);
                placed.at[i] = Some((board.footprints.len(), 0));
                fp.pads.push(pad);
                board.footprints.push(fp);
            }
        }
        // A drilled pad's mask is judged per face once the pad is built.
        if let Some((slot, k)) = placed.at[i].filter(|_| pad.hole > 0.0) {
            let out = &board.footprints[slot].pads[k];
            report_drilled_mask(pad, out, cached.saved(i), report);
        }
    }

    // Planes with split lines, whose other nets' areas are lost.
    let mut split_planes: BTreeSet<u8> = BTreeSet::new();
    for t in &p.tracks {
        if is_keepout(&t.common) {
            let line = [frame.world(t.a), frame.world(t.b)];
            board.zones.extend(keepout_line(
                &t.common,
                &line,
                mm(t.width),
                &names,
                &copper,
                report,
            ));
            continue;
        }
        if let Some(n) = t.common.layer.plane() {
            report.warn("pcb.plane_split_line_dropped", SPLIT_LINE_DROPPED);
            split_planes.insert(n);
            continue;
        }
        let layer = names.of(t.common.layer);
        if t.common.layer.is_copper() {
            board
                .segments
                .push(segment(&frame, t.a, t.b, t.width, layer, t.common.net));
        } else if let Some(slot) = owner(t.common.component) {
            let fp = &mut board.footprints[slot];
            let (a, b) = (
                fp_local(fp, frame.world(t.a)),
                fp_local(fp, frame.world(t.b)),
            );
            fp.graphics.push(FpGraphic {
                graphic_type: "line".into(),
                layer,
                width: mm(t.width),
                start: Some(a),
                end: Some(b),
                ..fp_graphic_defaults()
            });
        } else {
            board.graphics.push(BoardGraphic {
                uuid: Uuid::new_v4(),
                text: String::new(),
                font_size: 0.0,
                graphic_type: "line".into(),
                layer,
                width: mm(t.width),
                start: Some(frame.world(t.a)),
                end: Some(frame.world(t.b)),
                center: None,
                radius: 0.0,
                points: Vec::new(),
                locked: false,
                end_cap: Default::default(),
            });
        }
    }

    for a in &p.arcs {
        if is_keepout(&a.common) {
            let line: Vec<Point> = arc_polyline(a.center, a.radius, a.start, a.end)
                .into_iter()
                .map(|p| frame.world(p))
                .collect();
            board.zones.extend(keepout_line(
                &a.common,
                &line,
                mm(a.width),
                &names,
                &copper,
                report,
            ));
            continue;
        }
        if let Some(n) = a.common.layer.plane() {
            report.warn("pcb.plane_split_line_dropped", SPLIT_LINE_DROPPED);
            split_planes.insert(n);
            continue;
        }
        let layer = names.of(a.common.layer);
        if a.common.layer.is_copper() {
            report.warn(
                "pcb.copper_arc_flattened",
                "copper arc imported as straight track segments",
            );
            let pts = arc_polyline(a.center, a.radius, a.start, a.end);
            for w in pts.windows(2) {
                board.segments.push(segment(
                    &frame,
                    w[0],
                    w[1],
                    a.width,
                    layer.clone(),
                    a.common.net,
                ));
            }
            continue;
        }
        let full = is_full(a.start, a.end);
        let (s, m, e) = arc_points(a.center, a.radius, a.start, a.end);
        let kind = if full { "circle" } else { "arc" };
        if let Some(slot) = owner(a.common.component) {
            let fp = &mut board.footprints[slot];
            let l = |p: Pt| fp_local(fp, frame.world(p));
            let g = FpGraphic {
                graphic_type: kind.into(),
                layer,
                width: mm(a.width),
                start: Some(l(s)),
                end: (!full).then(|| l(e)),
                center: Some(l(a.center)),
                mid: (!full).then(|| l(m)),
                radius: mm(a.radius),
                ..fp_graphic_defaults()
            };
            fp.graphics.push(g);
        } else {
            // A board arc has no mid point: it runs from start to end with
            // the angle rising in the board's Y-down frame. The source
            // sweeps counter-clockwise with Y up, which the Y flip turns
            // around, so start and end swap.
            let (first, last) = if full { (s, e) } else { (e, s) };
            board.graphics.push(BoardGraphic {
                uuid: Uuid::new_v4(),
                text: String::new(),
                font_size: 0.0,
                graphic_type: kind.into(),
                layer,
                width: mm(a.width),
                start: Some(frame.world(first)),
                end: (!full).then(|| frame.world(last)),
                center: Some(frame.world(a.center)),
                radius: mm(a.radius),
                points: Vec::new(),
                locked: false,
                end_cap: Default::default(),
            });
        }
    }

    for v in &p.vias {
        let through = v.start_layer == Layer::TOP && v.end_layer == Layer::BOTTOM;
        board.vias.push(Via {
            attributes: Default::default(),
            layer_sizes: None,
            locked: false,
            uuid: Uuid::new_v4(),
            position: frame.world(v.position),
            diameter: mm(v.diameter),
            drill: mm(v.hole),
            layers: vec![names.of(v.start_layer), names.of(v.end_layer)],
            net: net_number(v.common.net),
            via_type: if through {
                ViaType::Through
            } else {
                ViaType::Blind
            },
            unknown_columns: Default::default(),
        });
    }

    for t in &p.texts {
        match owner(t.common.component) {
            // The designator and comment strings are the footprint's own
            // reference and value.
            Some(_) if t.is_designator || t.is_comment => {}
            Some(slot) => {
                let fp = &mut board.footprints[slot];
                let pos = fp_local(fp, frame.world(t.position));
                let rotation = text_own_turn(fp, comp_rotation(slot), t.rotation);
                fp.graphics.push(FpGraphic {
                    graphic_type: "text".into(),
                    layer: names.of(t.common.layer),
                    width: mm(t.stroke_width),
                    text: t.text.clone(),
                    font_size: mm(t.height),
                    position: Some(pos),
                    rotation,
                    ..fp_graphic_defaults()
                });
            }
            // Altium turns counter-clockwise with Y up; on the Y-down board
            // the same visual turn is negative, as for footprints.
            None if !t.text.is_empty() => board.texts.push(BoardText {
                uuid: Uuid::new_v4(),
                text: t.text.clone(),
                position: frame.world(t.position),
                layer: names.of(t.common.layer),
                font_size: mm(t.height),
                rotation: deg(-t.rotation),
                locked: false,
            }),
            None => {}
        }
    }

    for f in &p.fills {
        let pts: Vec<Point> = rect_corners(f.a, f.b, f.rotation)
            .into_iter()
            .map(|p| frame.world(p))
            .collect();
        if is_keepout(&f.common) {
            board
                .zones
                .extend(keepout_area(&f.common, &pts, &names, &copper, report));
        } else if f.common.layer.plane().is_some() {
            report.warn("pcb.plane_void_keepout", PLANE_VOID);
            board.zones.push(plane_void(names.of(f.common.layer), pts));
        } else {
            place_fill(f, pts, &placed, &mut board, &names, report);
        }
    }

    let last_pour = doc
        .polygons
        .iter()
        .filter_map(|poly| poly.params.i64("POURINDEX"))
        .max()
        .unwrap_or(0)
        .max(0);
    for poly in &doc.polygons {
        let pts: Vec<Point> = outline(&poly.vertices)
            .into_iter()
            .map(|p| frame.world(p))
            .collect();
        if pts.len() < 3 {
            continue;
        }
        let hatch = poly.params.str("HATCHSTYLE");
        if !hatch.is_empty() && !hatch.eq_ignore_ascii_case("Solid") {
            report.warn(
                "pcb.pour_hatch_solid",
                "hatched polygon pour imported as a solid pour",
            );
        }
        board
            .zones
            .push(pour(doc, poly, last_pour, names.of(poly.layer), pts));
    }
    board.zones.extend(plane_pours(
        doc,
        &names,
        &board.outline,
        &split_planes,
        report,
    ));

    for r in &p.regions {
        let keepout = is_keepout(&r.common);
        // Poured copper belongs to its polygon, imported above.
        if r.common.polygon.is_some() && !keepout {
            continue;
        }
        let pts: Vec<Point> = r.outline.iter().map(|p| frame.world(*p)).collect();
        if pts.len() < 3 {
            report.warn(
                "pcb.region_too_few_points",
                "region with fewer than 3 points not imported",
            );
            continue;
        }
        // A keepout region is a rule, also inside a footprint.
        if keepout {
            board
                .zones
                .extend(keepout_area(&r.common, &pts, &names, &copper, report));
            continue;
        }
        if r.common.component.is_some() {
            place_region(r, &pts, &placed, &mut board, &names, report);
            continue;
        }
        let solid = r.kind == 0 && !r.params.bool("ISBOARDCUTOUT");
        if solid && r.common.layer.plane().is_some() {
            report.warn("pcb.plane_void_keepout", PLANE_VOID);
            board.zones.push(plane_void(names.of(r.common.layer), pts));
        } else if solid && r.common.layer.is_copper() {
            board
                .zones
                .push(zone(doc, r.common.net, names.of(r.common.layer), pts));
        } else {
            report.warn(
                "pcb.region_cutout_dropped",
                "cutout or non-copper region not imported",
            );
        }
    }
    // Once regions have given pads their shapes: the openings each pad's
    // own expansion took away.
    report_pad_openings(&placed, &board, report);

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
    names.report_unmapped(report);
    Ok(board)
}

const SPLIT_LINE_DROPPED: &str = "plane split line not imported: the plane is one pour on its net";

const SPLIT_PLANE_NETS_LOST: &str = "split plane written as one pour on its plane net: \
     the plane areas of its other nets are lost";

const PLANE_VOID: &str =
    "fill or region on an internal plane imported as a void (keepout) in the plane's pour";

const PULLBACK_NOT_APPLIED: &str =
    "plane pullback could not be applied to the board outline; the plane pours to the board edge";

/// A footprint text's own turn: Altium's turns are counter-clockwise with
/// Y up, Signex's run the other way on its Y-down board, and on a
/// bottom-side footprint (mirrored) the own turn counts the other way again.
fn text_own_turn(fp: &Footprint, comp_rotation: f64, text_rotation: f64) -> f64 {
    if fp.layer == "BottomCopper" {
        deg(text_rotation - comp_rotation)
    } else {
        deg(comp_rotation - text_rotation)
    }
}

/// Each internal plane as a pour over the board outline, pulled back from
/// the edge by `PLANEnPULLBACK`, on the plane's net (`PLANEnNETNAME`), so
/// Signex fills it; a plane with no net is written without one and
/// reported. A split plane keeps only its plane net (reported).
fn plane_pours(
    doc: &PcbDoc,
    names: &LayerNames,
    outline: &[Point],
    split_planes: &BTreeSet<u8>,
    report: &mut Report,
) -> Vec<Zone> {
    let mut pours = Vec::new();
    for (n, token) in &names.planes {
        if outline.len() < 3 {
            report.warn(
                "pcb.plane_no_outline",
                "plane not written: the board has no outline to pour it over",
            );
            continue;
        }
        if split_planes.contains(n) {
            report.warn("pcb.split_plane_nets_lost", SPLIT_PLANE_NETS_LOST);
        }
        let pullback = doc
            .board
            .params
            .pcb_mils(&format!("PLANE{n}PULLBACK"))
            .map_or(0.0, mm);
        let net_name = doc.board.params.string(&format!("PLANE{n}NETNAME"));
        let net = doc
            .nets
            .iter()
            .position(|name| *name == net_name)
            .and_then(|i| u16::try_from(i).ok());
        if net.is_none() {
            report.warn(
                "pcb.plane_no_net",
                "plane with no net written as a pour without a net",
            );
        }
        let area = pulled_back(outline, pullback, report);
        let mut z = zone(doc, net, token.clone(), area);
        z.fill_type = POUR_FILL.into();
        z.clearance = 0.0;
        pours.push(z);
    }
    pours
}

/// `outline` shrunk by `pullback` mm. An offset that collapses or turns
/// the outline inside out is not applied, and reported.
fn pulled_back(outline: &[Point], pullback: f64, report: &mut Report) -> Vec<Point> {
    if pullback <= 0.0 {
        return outline.to_vec();
    }
    let mut ring: Vec<Point2> = outline.iter().map(|p| Point2::new(p.x, p.y)).collect();
    // The offset needs every edge to have a length: drop a closing repeat.
    if let (Some(first), Some(last)) = (ring.first(), ring.last())
        && ring.len() > 1
        && first.distance(*last) < 1e-9
    {
        ring.pop();
    }
    let inner = offset_polygon(&ring, -pullback, CornerStyle::Miter { miter_limit: 4.0 });
    let (before, after) = (signed_area(&ring), signed_area(&inner));
    if inner.len() < 3 || before * after <= 0.0 || after.abs() >= before.abs() {
        report.warn("pcb.pullback_not_applied", PULLBACK_NOT_APPLIED);
        return outline.to_vec();
    }
    inner.into_iter().map(|p| Point::new(p.x, p.y)).collect()
}

/// Whether an item is a keepout: flagged as one, or on the keep-out layer.
fn is_keepout(c: &apcb::Common) -> bool {
    c.keepout || c.layer == Layer::KEEP_OUT
}

/// Signex numbers nets from 1; 0 is "no net".
fn net_number(n: Option<u16>) -> u32 {
    n.map_or(0, |n| u32::from(n) + 1)
}

fn pad_net(doc: &PcbDoc, n: Option<u16>) -> Option<PadNet> {
    let i = n?;
    let name = doc.nets.get(usize::from(i))?;
    Some(PadNet {
        number: u32::from(i) + 1,
        name: name.clone(),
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

/// Altium layer -> the layer name `.snxpcb` files use.
pub(crate) struct LayerNames {
    mech_names: HashMap<u8, String>,
    kinds: HashMap<u8, LayerKind>,
    /// A board's copper layers by Altium id: top, the inner layers in stack
    /// order (mid and plane layers alike) and bottom. Empty for a library.
    copper: HashMap<u8, String>,
    /// The copper stack top to bottom: token and whether it is a plane.
    pub(crate) stack: Vec<(String, bool)>,
    /// The internal planes in the stack: plane number and token.
    pub(crate) planes: Vec<(u8, String)>,
    /// Source layers with no Signex layer that items used, for the report.
    unmapped: RefCell<BTreeSet<u8>>,
}

impl LayerNames {
    /// A board's names: its copper stack numbered top to bottom as Signex
    /// numbers it (`TopCopper`, `Inner1Copper`, .., `BottomCopper`), planes
    /// in their stack place. A stack Signex cannot hold is refused.
    fn for_doc(doc: &PcbDoc) -> Result<Self, ConvertError> {
        let mut names = Self::from_params(&doc.board.params, &doc.layer_kinds);
        let mut stack: Vec<Layer> = doc.board.copper_stack.iter().map(|(l, _)| *l).collect();
        if stack.is_empty() {
            stack = vec![Layer::TOP, Layer::BOTTOM];
        }
        if stack.len() > MAX_COPPER_LAYERS {
            return Err(ConvertError::TooManyCopperLayers {
                count: stack.len(),
                max: MAX_COPPER_LAYERS,
            });
        }
        let last = stack.len() - 1;
        for (i, layer) in stack.iter().enumerate() {
            let token = match i {
                0 => "TopCopper".to_string(),
                i if i == last => "BottomCopper".to_string(),
                i => format!("Inner{i}Copper"),
            };
            names.copper.insert(layer.0, token.clone());
            if let Some(n) = layer.plane() {
                names.planes.push((n, token.clone()));
            }
            names.stack.push((token, layer.plane().is_some()));
        }
        Ok(names)
    }

    /// The board's copper tokens, top to bottom.
    pub(crate) fn copper_tokens(&self) -> Vec<String> {
        self.stack.iter().map(|(token, _)| token.clone()).collect()
    }

    /// From a header carrying `LAYERnNAME` (`Board6`, or a PcbLib's
    /// `Library/Data`) and the file's layer-kind table.
    pub(crate) fn from_params(
        params: &altium_format::Params,
        kinds: &HashMap<u8, LayerKind>,
    ) -> Self {
        let mech_names = (1..=16u8)
            .filter_map(|n| {
                let name = params.string(&format!("LAYER{}NAME", n + 56));
                (!name.is_empty()).then_some((n, name))
            })
            .collect();
        Self {
            mech_names,
            kinds: kinds.clone(),
            copper: HashMap::new(),
            stack: Vec::new(),
            planes: Vec::new(),
            unmapped: RefCell::new(BTreeSet::new()),
        }
    }

    /// One report line per source layer that had no Signex layer.
    pub(crate) fn report_unmapped(&self, report: &mut Report) {
        for n in self.unmapped.borrow().iter() {
            report.warn_detail(
                "pcb.layer_unmapped",
                format!("source layer {n} has no Signex layer; its items are on Unmapped{n}"),
                serde_json::json!({ "layer": n }),
            );
        }
    }

    /// The token for `l`. Keepout items do not come here: they become
    /// keepout zones (`crate::keepouts`), so the keep-out layer itself,
    /// like any layer Signex has no name for, is reported as unmapped. On
    /// a board, a mid or plane layer outside the copper stack is unmapped
    /// too: its raw number could name a stack layer.
    pub(crate) fn of(&self, l: Layer) -> String {
        if let Some(token) = self.copper.get(&l.0) {
            return token.clone();
        }
        match l {
            Layer::TOP => "TopCopper".into(),
            Layer::BOTTOM => "BottomCopper".into(),
            Layer::TOP_OVERLAY => "TopSilkscreen".into(),
            Layer::BOTTOM_OVERLAY => "BottomSilkscreen".into(),
            Layer::TOP_SOLDER => "TopSolderMask".into(),
            Layer::BOTTOM_SOLDER => "BottomSolderMask".into(),
            Layer::TOP_PASTE => "TopPaste".into(),
            Layer::BOTTOM_PASTE => "BottomPaste".into(),
            Layer::MULTI_LAYER => "TopCopper".into(),
            Layer::DRILL_DRAWING => "DrillDrawing".into(),
            Layer::DRILL_GUIDE => "Notes".into(),
            _ => {
                if let Some(n) = l.mid().filter(|_| self.copper.is_empty()) {
                    // A library has no stack: the mid number is all there is.
                    format!("Inner{n}Copper")
                } else if let Some(n) = l.mechanical() {
                    self.mechanical(n)
                } else {
                    self.unmapped.borrow_mut().insert(l.0);
                    format!("Unmapped{}", l.0)
                }
            }
        }
    }

    /// A mechanical layer's role: the kind table first, else its name.
    fn mechanical(&self, n: u8) -> String {
        match self.kinds.get(&(n + 56)) {
            Some(LayerKind::CourtyardTop) => return "TopCourtyard".into(),
            Some(LayerKind::CourtyardBottom) => return "BottomCourtyard".into(),
            Some(LayerKind::AssemblyTop) => return "TopFab".into(),
            Some(LayerKind::AssemblyBottom) => return "BottomFab".into(),
            Some(LayerKind::BodyTop | LayerKind::BodyBottom) | None => {}
        }
        let name = self
            .mech_names
            .get(&n)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let bottom = name.contains("bottom");
        if name.contains("courtyard") {
            if bottom {
                "BottomCourtyard"
            } else {
                "TopCourtyard"
            }
            .into()
        } else if name.contains("assembly") {
            if bottom { "BottomFab" } else { "TopFab" }.into()
        } else if name.contains("outline") || name.contains("board shape") {
            "EdgeCuts".into()
        } else {
            format!("Mechanical{n}")
        }
    }
}

/// Text-record outline -> points, with arc edges flattened.
fn outline(vertices: &[Vertex]) -> Vec<Pt> {
    let mut out = Vec::new();
    for v in vertices {
        match v.arc {
            Some(a) if a.radius > 0.0 => {
                // Walk the arc from whichever end the vertex sits on.
                let mut pts = arc_polyline(a.center, a.radius, a.start, a.end);
                let d = |p: &Pt| (p.x - v.at.x).hypot(p.y - v.at.y);
                if let (Some(first), Some(last)) = (pts.first(), pts.last())
                    && d(last) < d(first)
                {
                    pts.reverse();
                }
                out.extend(pts);
            }
            _ => out.push(v.at),
        }
    }
    out.dedup_by(|a, b| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
    out
}

pub(crate) fn is_full(start: f64, end: f64) -> bool {
    let s = (end - start).rem_euclid(360.0);
    s < 1e-6 || (s - 360.0).abs() < 1e-6
}

fn sweep(start: f64, end: f64) -> f64 {
    let s = (end - start).rem_euclid(360.0);
    if s < 1e-9 { 360.0 } else { s }
}

fn on_arc(c: Pt, r: f64, a: f64) -> Pt {
    let t = a.to_radians();
    Pt::new(c.x + r * t.cos(), c.y + r * t.sin())
}

fn arc_points(c: Pt, r: f64, start: f64, end: f64) -> (Pt, Pt, Pt) {
    let s = sweep(start, end);
    (
        on_arc(c, r, start),
        on_arc(c, r, start + s / 2.0),
        on_arc(c, r, start + s),
    )
}

pub(crate) fn arc_polyline(c: Pt, r: f64, start: f64, end: f64) -> Vec<Pt> {
    let s = sweep(start, end);
    let n = (s / ARC_STEP_DEG).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| on_arc(c, r, start + s * i as f64 / n as f64))
        .collect()
}

pub(crate) fn rect_corners(a: Pt, b: Pt, rotation: f64) -> Vec<Pt> {
    let c = Pt::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let (hw, hh) = ((b.x - a.x).abs() / 2.0, (b.y - a.y).abs() / 2.0);
    let (s, co) = rotation.to_radians().sin_cos();
    [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)]
        .iter()
        .map(|(x, y)| Pt::new(c.x + x * co - y * s, c.y + x * s + y * co))
        .collect()
}

/// The `fill_type` of a polygon pour, whose copper Signex computes.
const POUR_FILL: &str = "pour";

/// A polygon pour as a Signex pour: its net, its pour order as the
/// priority, and the board's clearance rule (a 0 clearance defers to it);
/// Signex refills it rather than taking the poured copper as drawn.
///
/// Altium pours the lowest `POURINDEX` first, and later pours give way to
/// it; Signex fills the highest priority first. So the priority counts
/// down from the board's last pour index: `last_pour - POURINDEX`.
fn pour(
    doc: &PcbDoc,
    poly: &apcb::Polygon,
    last_pour: i64,
    layer: String,
    outline: Vec<Point>,
) -> Zone {
    let mut z = zone(doc, poly.net, layer, outline);
    z.fill_type = POUR_FILL.into();
    let index = poly.params.i64("POURINDEX").unwrap_or(0).max(0);
    z.priority = u32::try_from((last_pour - index).max(0)).unwrap_or(u32::MAX);
    z.clearance = 0.0;
    z
}

/// Solid copper exactly `outline` (a fill or a copper region).
pub(crate) fn zone(doc: &PcbDoc, net: Option<u16>, layer: String, outline: Vec<Point>) -> Zone {
    let (net, net_name) = pad_net(doc, net)
        .map(|n| (n.number, n.name))
        .unwrap_or_default();
    Zone {
        min_island_area: 0.0,
        remove_dead_islands: false,
        shelved: false,
        unfilled: false,
        uuid: Uuid::new_v4(),
        net,
        net_name,
        layer,
        outline,
        holes: Vec::new(),
        priority: 0,
        fill_type: "solid".into(),
        thermal_relief: true,
        thermal_gap: signex_types::pcb::PCB_THERMAL_GAP_MM,
        thermal_width: signex_types::pcb::PCB_THERMAL_BRIDGE_MM,
        clearance: signex_types::pcb::PCB_DEFAULT_CLEARANCE_MM,
        min_thickness: signex_types::pcb::PCB_ZONE_MIN_THICKNESS_MM,
        corners: Default::default(),
        corner_size: 0.0,
        fill_mode: Default::default(),
        hatch_width: 0.0,
        hatch_gap: 0.0,
        blanket: None,
        locked: false,
        unknown: Default::default(),
    }
}

/// Rotate `v` by `deg` degrees with the plain matrix, as the renderer does.
fn rotate(v: Point, deg: f64) -> Point {
    let (s, c) = deg.to_radians().sin_cos();
    Point::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// World -> footprint-local, inverting Signex's placement
/// `world = origin + R(rotation) * M * local`, where `M` mirrors x on a
/// bottom-side footprint and is the identity on top.
pub(crate) fn fp_local(fp: &Footprint, world: Point) -> Point {
    let d = Point::new(world.x - fp.position.x, world.y - fp.position.y);
    let l = rotate(d, -fp.rotation);
    let l = if fp.layer == "BottomCopper" {
        Point::new(-l.x, l.y)
    } else {
        l
    };
    Point::new((l.x * 1e6).round() / 1e6, (l.y * 1e6).round() / 1e6)
}

pub(crate) fn fp_graphic_defaults() -> FpGraphic {
    FpGraphic {
        graphic_type: String::new(),
        layer: String::new(),
        width: 0.0,
        start: None,
        end: None,
        center: None,
        mid: None,
        radius: 0.0,
        points: Vec::new(),
        text: String::new(),
        font_size: 0.0,
        position: None,
        rotation: 0.0,
        fill: String::new(),
    }
}

fn property(key: &str, value: &str) -> PcbProperty {
    PcbProperty {
        key: key.into(),
        value: value.into(),
        hidden: true,
        ..Default::default()
    }
}

fn footprint(index: u16, c: &apcb::Component, doc: &PcbDoc, frame: &Frame) -> Footprint {
    let texts: Vec<&apcb::Text> = doc
        .primitives
        .texts
        .iter()
        .filter(|t| t.common.component == Some(index))
        .collect();
    let non_empty = |s: String| (!s.is_empty()).then_some(s);
    let designator = non_empty(c.params.string("SOURCEDESIGNATOR"))
        .or_else(|| {
            texts
                .iter()
                .find(|t| t.is_designator)
                .and_then(|t| non_empty(t.text.clone()))
        })
        .unwrap_or_default();
    let comment = texts
        .iter()
        .find(|t| t.is_comment)
        .and_then(|t| non_empty(t.text.clone()))
        .or_else(|| non_empty(c.params.string("COMMENT")))
        .unwrap_or_default();
    let properties = [
        ("Description", c.description.as_str()),
        ("Source Library", c.source_library.as_str()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .map(|(k, v)| property(k, v))
    .collect();
    Footprint {
        component: Default::default(),
        library_ref: None,
        schematic_link: None,
        uuid: Uuid::new_v4(),
        reference: designator,
        value: comment,
        footprint_id: c.pattern.clone(),
        position: frame.world(c.position),
        // Altium turns counter-clockwise with Y up; on the Y-down board the
        // same visual turn is negative under the renderer's rotation matrix.
        rotation: deg(-c.rotation),
        layer: if c.layer == Layer::BOTTOM {
            "BottomCopper"
        } else {
            "TopCopper"
        }
        .into(),
        locked: c.locked,
        pads: Vec::new(),
        graphics: Vec::new(),
        cutouts: Vec::new(),
        properties,
        unknown: Default::default(),
        unknown_columns: Default::default(),
    }
}

fn free_pad_holder(pad: &apcb::Pad, frame: &Frame) -> Footprint {
    Footprint {
        component: Default::default(),
        library_ref: None,
        schematic_link: None,
        uuid: Uuid::new_v4(),
        reference: String::new(),
        value: String::new(),
        footprint_id: FREE_PAD_FOOTPRINT.into(),
        position: frame.world(pad.position),
        rotation: 0.0,
        layer: "TopCopper".into(),
        locked: false,
        pads: Vec::new(),
        graphics: Vec::new(),
        cutouts: Vec::new(),
        properties: Vec::new(),
        unknown: Default::default(),
        unknown_columns: Default::default(),
    }
}

fn convert_pad(
    pad: &apcb::Pad,
    fp: &Footprint,
    comp_rotation: f64,
    frame: &Frame,
    names: &LayerNames,
    net: Option<PadNet>,
    report: &mut Report,
) -> Pad {
    let drilled = pad.hole > 0.0;
    let pad_type = match (drilled, pad.plated) {
        (true, true) => PadType::Thru,
        (true, false) => PadType::NpThru,
        _ => PadType::Smd,
    };
    let bottom = pad.common.layer == Layer::BOTTOM;
    let (size, shape) = if bottom {
        (pad.size_bottom, pad.shape_bottom)
    } else {
        (pad.size_top, pad.shape_top)
    };

    // A Signex pad takes its footprint's rotation; a pad turned against
    // its footprint survives only as a quarter turn (width/height swap).
    let rel = deg(pad.rotation - comp_rotation) % 180.0;
    let swap = (rel - 90.0).abs() < 0.01;
    if !swap && rel > 0.01 && rel < 179.99 {
        report.warn(
            "pcb.pad_rotation_dropped",
            "pad rotated off a quarter turn from its footprint imported unrotated",
        );
    }
    let (sx, sy) = if swap {
        (size.y, size.x)
    } else {
        (size.x, size.y)
    };
    let shape = match shape {
        APadShape::Round if (sx - sy).abs() < 1e-6 => PadShape::Circle,
        APadShape::Round => PadShape::Oval,
        APadShape::Rect => PadShape::Rect,
        APadShape::RoundedRect => PadShape::RoundRect,
        APadShape::Octagonal => {
            report.warn(
                "pcb.pad_octagon_rect",
                "octagonal pad imported as a rectangle",
            );
            PadShape::Rect
        }
    };
    let layers: Vec<String> = match pad_type {
        // A drilled pad lists no mask layer: fabrication opens mask on both
        // faces, each grown by the pad's own value (`board_mask::pad_mask`),
        // reported per face once the pad is built (`report_drilled_mask`).
        PadType::Thru | PadType::NpThru => vec!["TopCopper".into(), "BottomCopper".into()],
        // Reported once the pad's shape is final (`report_pad_openings`).
        _ => surface_layers(names.of(pad.common.layer), bottom, decide(pad, size, true)),
    };
    let drill = drilled.then(|| DrillDef {
        diameter: mm(pad.hole),
        shape: match pad.hole_shape {
            apcb::HoleShape::Slot => "oval".into(),
            apcb::HoleShape::Square => "square".into(),
            apcb::HoleShape::Round => String::new(),
        },
        slot: None,
    });
    // Only a drilled pad has copper on more than one layer.
    let inner = names.stack.len() > 2;
    let layer_sizes = if drilled {
        pad_layer_sizes(pad, swap, inner, report)
    } else {
        None
    };
    Pad {
        custom_outline: Vec::new(),
        layer_sizes,
        net_locked: false,
        rotation: 0.0,
        trapezoid_delta: Point::new(0.0, 0.0),
        uuid: Uuid::new_v4(),
        number: pad.name.clone(),
        pad_type,
        shape,
        position: fp_local(fp, frame.world(pad.position)),
        size: Point::new(mm(sx), mm(sy)),
        drill,
        layers,
        net,
        // Altium: radius as a percentage of half the short side.
        // Signex: radius as a fraction of the short side.
        roundrect_ratio: if shape == PadShape::RoundRect {
            f64::from(pad.corner_radius_pct.min(100)) / 200.0
        } else {
            0.0
        },
        thermal: Default::default(),
        // A value that removes an opening is carried too: a layer it
        // dropped stays dropped, and a default opening shrinks to nothing.
        mask: pad_mask(pad),
        unknown: Default::default(),
        unknown_columns: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board_areas;
    use crate::keepouts::KEEPOUT_FILL;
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

    #[test]
    fn arc_polyline_covers_the_sweep() {
        let pts = arc_polyline(Pt::new(0.0, 0.0), 10.0, 350.0, 10.0);
        assert_eq!(pts.len(), 3);
        assert!((pts[1].x - 10.0).abs() < 1e-9 && pts[1].y.abs() < 1e-9);
    }

    /// A one-component board: the component on `layer` at (1000, 2000) mil
    /// turned by `rotation`, with one surface pad at (1100, 2050) mil.
    fn one_pad_board(layer: Layer, rotation: f64) -> PcbDoc {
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
        assert!(
            board
                .footprints
                .iter()
                .any(|f| f.footprint_id == FREE_PAD_FOOTPRINT)
        );
        assert!(board.graphics.iter().any(|g| g.layer == "Unmapped80"));
        assert!(
            board.footprints[0]
                .properties
                .iter()
                .all(|p| !p.key.to_ascii_lowercase().contains("unique"))
        );
        let text = signex_types::format::SnxPcb::new(board)
            .write_string()
            .expect("writes");
        assert!(!text.to_ascii_lowercase().contains("altium"), "{text}");
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(
            messages.contains(&"source layer 80 has no Signex layer; its items are on Unmapped80")
        );
        assert!(messages.contains(&"source-tool component unique id dropped"));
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
        stack.extend((2..=31u8).map(Layer));
        stack.extend((39..=41u8).map(Layer));
        stack.push(Layer::BOTTOM);
        assert_eq!(stack.len(), 35);
        let err = convert(&stacked(&stack), &mut Report::default()).unwrap_err();
        assert!(matches!(
            err,
            ConvertError::TooManyCopperLayers { count: 35, max: 32 }
        ));
        let mut fits = vec![Layer::TOP];
        fits.extend((2..=31u8).map(Layer));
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
        assert_eq!(on_plane, [KEEPOUT_FILL, POUR_FILL, KEEPOUT_FILL]);
        assert!(board.zones.iter().all(|z| z.fill_type != "solid"));
        assert!(report.entries().any(|(m, n)| m == PLANE_VOID && n == 2));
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
        // Copper whose outline crosses itself is no simple path, so it is
        // not made board copper; silkscreen inside a footprint is not
        // carried either.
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
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert!(board.zones.is_empty());
        assert!(board.footprints[0].graphics.is_empty());
        let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
        assert!(messages.contains(&"region with fewer than 3 points not imported"));
        assert!(messages.contains(&"region inside a placed footprint not imported"));
        assert!(
            report
                .entries()
                .any(|(m, n)| m == board_areas::FOOTPRINT_REGION_DROPPED && n == 3)
        );
        let reasons: Vec<&str> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.footprint_region_dropped")
            .map(|i| i.detail["reason"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            reasons,
            [
                "its copper outline is not a simple polygon",
                "a region on this layer is not carried",
                "it does not state kind 0 (copper or an opening)",
            ]
        );
    }

    /// A free pad's openings are reported once, from its holder footprint.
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
        let holder = board
            .footprints
            .iter()
            .find(|f| f.footprint_id == FREE_PAD_FOOTPRINT)
            .expect("the free pad's holder");
        assert_eq!(holder.pads[0].layers, ["TopCopper", "TopSolderMask"]);
        let removed: Vec<&crate::report::Item> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_paste_removed")
            .collect();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].detail["pad"], "F");
    }

    /// A region outline (mils) around `centre`: an L whose upright holds
    /// the centre, clear of its corners.
    fn l_around(centre: Pt) -> Vec<Pt> {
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

    fn linked_region(layer: Layer, outline: Vec<Pt>) -> apcb::Region {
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
    fn placeholder_pad(doc: &mut PcbDoc) {
        let pad = &mut doc.primitives.pads[0];
        pad.size_top = Pt::new(1.0, 1.0);
        pad.size_bottom = Pt::new(1.0, 1.0);
        pad.shape_top = APadShape::Round;
        pad.shape_bottom = APadShape::Round;
    }

    /// Placed the way Signex places a pad, each corner of the custom
    /// outline lands on the region's corner, on both sides and at every
    /// quarter turn.
    #[test]
    fn a_linked_region_becomes_the_custom_outline_of_its_pad() {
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
                let frame = Frame::for_doc(&doc);
                for (corner, source) in pad.custom_outline.iter().zip(&outline) {
                    let local = Point::new(pad.position.x + corner.x, pad.position.y + corner.y);
                    let drawn = crate::check::signex_world(fp, local);
                    let want = frame.world(*source);
                    assert!(
                        (drawn.x - want.x).abs() < 1e-4 && (drawn.y - want.y).abs() < 1e-4,
                        "{} at {rotation}: corner at {drawn:?}, region at {want:?}",
                        fp.layer
                    );
                }
                let messages: Vec<&str> = report.entries().map(|(m, _)| m).collect();
                assert!(messages.contains(&board_areas::REGION_PAD_SHAPE));
                assert!(!messages.contains(&board_areas::FOOTPRINT_REGION_DROPPED));
                assert!(board.zones.is_empty());
            }
        }
    }

    /// A board's pad link is not read, so a region over two pads of its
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
        assert_eq!(
            board.pad_opening(pad, MaskKind::Solder).size,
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
        // Listing no opening, the pad gets both by default; its own values
        // shrink each to nothing, so it opens neither, as in the source.
        for kind in [MaskKind::Solder, MaskKind::Paste] {
            assert_eq!(board.pad_opening(pad, kind).size.x, 0.0, "{kind:?}");
        }
        // The netlist still marks it open (signex #4298): reported once.
        let open: Vec<_> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_netlist_mask_open")
            .collect();
        assert_eq!(open.len(), 1, "{codes:?}");
        assert_eq!(open[0].detail["pad"], "1");
        assert_eq!(open[0].detail["face"], "top");

        // A free pad takes the netlist's face from its holder, which is on
        // top, even when the pad is on the bottom.
        let mut doc = one_pad_board(Layer::BOTTOM, 0.0);
        let mut free = doc.primitives.pads[0].clone();
        free.common.component = None;
        free.name = "F".into();
        free.paste_expansion = Some(-10.0);
        free.mask_expansion = Some(-12.0);
        doc.primitives.pads.push(free);
        let mut report = Report::default();
        convert(&doc, &mut report).expect("converts");
        let faces: Vec<&serde_json::Value> = report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_netlist_mask_open")
            .map(|i| &i.detail)
            .collect();
        assert_eq!(faces.len(), 1, "{faces:?}");
        assert_eq!(faces[0]["pad"], "F");
        assert_eq!(faces[0]["face"], "top");

        // A pad that keeps its mask is not.
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.pads[0].paste_expansion = Some(-10.0);
        let mut report = Report::default();
        convert(&doc, &mut report).expect("converts");
        assert!(
            report
                .items()
                .iter()
                .all(|i| i.code != "pcb.pad_netlist_mask_open")
        );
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
    /// reported, with the netlist that still marks it open (signex #4298).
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
        assert_eq!(board.pad_opening(pad, MaskKind::Solder).size.x, 0.0);
        let faces = |code: &str| -> Vec<String> {
            report
                .items()
                .iter()
                .filter(|i| i.code == code)
                .map(|i| i.detail["face"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(faces("pcb.pad_mask_removed"), ["top", "bottom"]);
        assert_eq!(faces("pcb.pad_netlist_mask_open"), ["top", "bottom"]);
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
        assert_eq!(
            got,
            [
                ("pcb.pad_mask_removed", "top"),
                ("pcb.pad_netlist_mask_open", "top")
            ]
        );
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
            "|SCOPE1EXPRESSION=InComponent('U1')|PRIORITY=1|EXPANSION=-20mil",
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
            "|SCOPE1EXPRESSION=InNet('GND')|PRIORITY=1|EXPANSION=-20mil",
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
    fn a_paste_fill_is_filled_in_its_footprint_and_an_outline_outside() {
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
        assert_eq!(board.graphics.len(), 1);
        assert_eq!(board.graphics[0].layer, "TopPaste");
        assert!(
            report
                .entries()
                .any(|(m, n)| m == board_areas::OPENING_FILL_OUTLINE && n == 1)
        );
        assert!(board.zones.is_empty());
    }

    /// Copper a placed footprint's fill draws is board copper, which does
    /// not move with the footprint: said so.
    #[test]
    fn a_footprint_copper_fill_is_board_copper_and_reported() {
        let mut doc = one_pad_board(Layer::TOP, 0.0);
        doc.primitives.fills.push(apcb::Fill {
            common: apcb::Common {
                layer: Layer::TOP,
                component: Some(0),
                ..Default::default()
            },
            a: Pt::new(1080.0, 2040.0),
            b: Pt::new(1120.0, 2060.0),
            rotation: 0.0,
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
    }

    /// An outline not read whole (holes, or data after its corners) is not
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
        assert!(board.zones.iter().any(|z| z.fill_type == KEEPOUT_FILL));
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

    /// An asymmetric pad turned a quarter turn against its bottom-side part
    /// keeps its board position and the direction of its long side.
    #[test]
    fn a_turned_asymmetric_pad_on_a_bottom_part_keeps_its_long_side() {
        let mut doc = one_pad_board(Layer::BOTTOM, 30.0);
        doc.primitives.pads[0].rotation = 120.0;
        let board = convert(&doc, &mut Report::default()).expect("converts");
        let fp = &board.footprints[0];
        let pad = &fp.pads[0];
        // 20 x 40 mil turned a quarter turn against the part: written swapped.
        assert!((pad.size.x - 1.016).abs() < 1e-9 && (pad.size.y - 0.508).abs() < 1e-9);
        // The long side runs along the pad's x axis, at the bottom part's
        // turn: Signex 330 degrees, the same line as the source's 210
        // degrees (Y up) seen Y down, 150 degrees.
        let long_side = deg(fp.rotation) % 180.0;
        assert!((long_side - 150.0).abs() < 1e-9, "{long_side}");
        let world = crate::check::signex_world(fp, pad.position);
        assert!((world.x - fp.position.x - 2.54).abs() < 1e-6);
        assert!((world.y - fp.position.y + 1.27).abs() < 1e-6);
    }

    /// [`one_pad_board`] with its pad drilled through a copper stack of
    /// `inner` mid layers, 20 x 40 mil on every layer.
    fn drilled_pad_board(inner: u8) -> PcbDoc {
        let mut doc = one_pad_board(Layer::MULTI_LAYER, 0.0);
        let mut stack = vec![Layer::TOP];
        stack.extend((2..2 + inner).map(Layer));
        stack.push(Layer::BOTTOM);
        doc.board.copper_stack = stack.into_iter().map(|l| (l, String::new())).collect();
        let pad = &mut doc.primitives.pads[0];
        pad.hole = 10.0;
        pad.plated = true;
        pad.size_mid = pad.size_top;
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: vec![pad.size_top; 29],
            ..Default::default()
        });
        doc
    }

    /// The `pcb.pad_layer_size_dropped` items of `report`, as their `why`.
    fn layer_size_drops(report: &Report) -> Vec<String> {
        report
            .items()
            .iter()
            .filter(|i| i.code == "pcb.pad_layer_size_dropped")
            .map(|i| i.detail["why"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn mm_pt(x: f64, y: f64) -> Point {
        Point::new(mm(x), mm(y))
    }

    /// #37: a drilled pad with another bottom size keeps it, and its mask
    /// is judged on that size on the bottom face.
    #[test]
    fn a_drilled_pad_with_another_bottom_size_keeps_it() {
        let mut doc = drilled_pad_board(0);
        doc.primitives.pads[0].size_bottom = Pt::new(40.0, 60.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let pad = &board.footprints[0].pads[0];
        assert_eq!(pad.size, mm_pt(20.0, 40.0));
        assert_eq!(
            pad.layer_sizes,
            Some(signex_types::pcb::LayerSizes::TopMiddleBottom {
                top: mm_pt(20.0, 40.0),
                middle: mm_pt(20.0, 40.0),
                bottom: mm_pt(40.0, 60.0),
            })
        );
        assert_eq!(
            pad.size_on(signex_types::pcb_layer::CopperLayer::Bottom),
            mm_pt(40.0, 60.0)
        );
        assert!(layer_size_drops(&report).is_empty());
    }

    /// A pad with one size on every layer gets no per-layer sizes and no
    /// report, on a board with inner copper too; a 2-layer board does not
    /// read the mid sizes, which make no copper there.
    #[test]
    fn a_pad_with_one_size_gets_no_layer_sizes_and_no_report() {
        for inner in [0, 2] {
            let mut doc = drilled_pad_board(inner);
            if inner == 0 {
                doc.primitives.pads[0].size_mid = Pt::new(70.0, 70.0);
            }
            let mut report = Report::default();
            let board = convert(&doc, &mut report).expect("converts");
            assert_eq!(board.footprints[0].pads[0].layer_sizes, None, "{inner}");
            assert!(layer_size_drops(&report).is_empty(), "{inner}");
        }
    }

    /// On a board with inner copper the main block's mid size is the
    /// middle size; a quarter turn against the part swaps every size.
    #[test]
    fn a_drilled_pad_keeps_its_mid_size_turned_with_the_pad() {
        let mut doc = drilled_pad_board(2);
        let pad = &mut doc.primitives.pads[0];
        pad.size_mid = Pt::new(30.0, 50.0);
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: vec![Pt::new(30.0, 50.0); 29],
            ..Default::default()
        });
        pad.rotation = 90.0;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        let out = &board.footprints[0].pads[0];
        assert_eq!(out.size, mm_pt(40.0, 20.0));
        assert_eq!(
            out.layer_sizes,
            Some(signex_types::pcb::LayerSizes::TopMiddleBottom {
                top: mm_pt(40.0, 20.0),
                middle: mm_pt(50.0, 30.0),
                bottom: mm_pt(40.0, 20.0),
            })
        );
        assert!(layer_size_drops(&report).is_empty());
    }

    /// A full per-layer stack whose inner sizes differ by layer keeps the
    /// mid size on every inner layer and says so: which inner layer each
    /// per-layer size is for is not proven.
    #[test]
    fn a_full_stack_pad_keeps_its_mid_size_and_reports_the_rest() {
        let mut doc = drilled_pad_board(4);
        let pad = &mut doc.primitives.pads[0];
        pad.size_mid = Pt::new(30.0, 30.0);
        let mut mids = vec![Pt::new(30.0, 30.0); 29];
        mids[0] = Pt::new(50.0, 50.0);
        mids[1] = Pt::new(60.0, 60.0);
        pad.layers = Some(apcb::PadLayers {
            mid_sizes: mids,
            ..Default::default()
        });
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(
            board.footprints[0].pads[0].layer_sizes,
            Some(signex_types::pcb::LayerSizes::TopMiddleBottom {
                top: mm_pt(20.0, 40.0),
                middle: mm_pt(30.0, 30.0),
                bottom: mm_pt(20.0, 40.0),
            })
        );
        assert_eq!(layer_size_drops(&report), ["inner_sizes_differ"]);
        let item = report
            .items()
            .iter()
            .find(|i| i.code == "pcb.pad_layer_size_dropped")
            .expect("reported");
        assert_eq!(item.detail["pad"], "1");
        assert_eq!(item.detail["differing"], 2);
    }

    /// A bottom size the file cannot store takes the top size, reported.
    #[test]
    fn a_bottom_size_that_cannot_be_stored_takes_the_top_size() {
        let mut doc = drilled_pad_board(0);
        doc.primitives.pads[0].size_bottom = Pt::new(0.0, 40.0);
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert_eq!(layer_size_drops(&report), ["not_storable"]);
    }

    /// A per-layer block that does not read leaves the inner sizes unknown
    /// on a board with inner copper: reported, the mid size kept.
    #[test]
    fn an_unread_per_layer_block_is_reported_on_inner_copper() {
        let mut doc = drilled_pad_board(2);
        doc.primitives.pads[0].layers = None;
        doc.primitives.pads[0].size_and_shape_unread = true;
        let mut report = Report::default();
        let board = convert(&doc, &mut report).expect("converts");
        assert_eq!(board.footprints[0].pads[0].layer_sizes, None);
        assert_eq!(layer_size_drops(&report), ["unread"]);
    }
}
