//! Regions and fills inside a library footprint, the narrow way: only what
//! is proven is converted (pad outlines, pads of copper that belongs to one
//! pad number, board cutouts, filled silkscreen and fab graphics); anything
//! else is a reason not to write the footprint at all. The rules are in
//! `docs/CONVERSION.md`, "Footprint regions and fills".

use altium_format::pcb::{self as apcb, Common, Layer};
use altium_format::sch::Pt;
use signex_library::primitive::Footprint;
use signex_library::primitive::footprint::{
    FpCutout, FpGraphic, FpGraphicKind, LayerId, Pad, PadKind, PadShape, Polygon,
};
use signex_types::pcb::Point;
use signex_types::pcb_pad_shape::outline_fault;

use crate::area_geom::{EDGE_MILS, covers, fill_outline, meet, pad_outline, shapes_pad};
use crate::keepouts::report_odd_flag;
use crate::library::fxy;
use crate::pad_joins::JoinProof;
use crate::pcb::LayerNames;
use crate::report::Report;

/// Proves that the pads of the given numbers are one net in every use of
/// the footprint (`crate::pad_joins`); `None` when nothing proves it.
pub(crate) type ProveJoin<'a> = dyn Fn(&[String]) -> Option<JoinProof> + 'a;

/// The most corners a region outline may have: the pad and touch checks
/// compare every edge with every other.
const MAX_CORNERS: usize = 2000;

const NAMED_OUTLINE: &str = "named outline region (kind 2) in a footprint not imported: the \
     source does not draw it";
const CAVITY: &str = "cavity region (kind 4) in a footprint not imported: Signex has no place \
     for a cavity";

/// Why paste windows refuse a footprint.
const PASTE_WINDOWS: &str = "paste windows have no form a board places: a pad holds one paste opening of its own shape, a board does not take a pad's paste margin, and a pad on paste alone gets copper";

/// One region or fill whose kind and outline are confirmed, in the source
/// frame (mils, Y up).
struct Area<'a> {
    common: &'a Common,
    /// `region 3` or `fill 1` (1-based, in file order), for the report.
    name: String,
    outline: Vec<Pt>,
    /// The pad record a region names (`PADINDEX`).
    link: Option<usize>,
    board_cutout: bool,
}

/// Convert every region and fill of `f` into `fp`, whose first pads are
/// `f`'s in the same order. Filled graphics (silkscreen, fab, courtyard
/// and layers the footprint format has no list for) come back with their
/// layer for the caller to place, as it places lines and arcs. Each reason
/// not to write the footprint is pushed to `refusals`.
pub(crate) fn add_areas(
    f: &apcb::Footprint,
    names: &LayerNames,
    prove: &ProveJoin<'_>,
    fp: &mut Footprint,
    refusals: &mut Vec<String>,
    report: &mut Report,
) -> (Vec<(Layer, FpGraphic)>, Vec<Vec<Pt>>) {
    let mut areas: Vec<Area<'_>> = Vec::new();
    for (i, r) in f.primitives.regions.iter().enumerate() {
        report_odd_flag(
            "footprint.keepout_flag_unexpected",
            "region",
            &r.common,
            report,
        );
        // No mask report here: a keepout refuses a library footprint, and
        // a refused footprint's reports give way to its refusal.
        let name = format!("region {} on {}", i + 1, names.of(r.common.layer));
        // A named outline (kind 2), which the source never draws, and a
        // cavity (kind 4), which Signex has no place for, are left out and
        // said, as on a board (#58): the footprint is still written. One
        // flagged a board cutout may be a cutout stated oddly: confirmed.
        if !r.params.bool("ISBOARDCUTOUT") {
            let detail = serde_json::json!({ "region": name });
            match r.stated_kind() {
                Some(2) => {
                    report.warn_detail("footprint.region_not_drawn", NAMED_OUTLINE, detail);
                    continue;
                }
                Some(4) => {
                    report.warn_detail("footprint.cavity_dropped", CAVITY, detail);
                    continue;
                }
                _ => {}
            }
        }
        match confirmed(r) {
            Ok(link) => areas.push(Area {
                common: &r.common,
                name,
                outline: r.outline.clone(),
                link,
                board_cutout: r.is_board_cutout(),
            }),
            Err(why) => refusals.push(format!("{name}: {why}")),
        }
    }
    for (i, x) in f.primitives.fills.iter().enumerate() {
        report_odd_flag(
            "footprint.keepout_flag_unexpected",
            "fill",
            &x.common,
            report,
        );
        areas.push(Area {
            common: &x.common,
            name: format!("fill {} on {}", i + 1, names.of(x.common.layer)),
            outline: fill_outline(x),
            link: None,
            board_cutout: false,
        });
    }
    let mut graphics = Vec::new();
    let mut copper: Vec<(Area<'_>, Polygon)> = Vec::new();
    let (mut keepouts, mut pastes, mut masks) = (0, 0, 0);
    for area in areas {
        let layer = area.common.layer;
        let boundary = footprint_polygon(&area.outline);
        if boundary.points.len() < 3 {
            refusals.push(format!("{}: it has fewer than 3 corners", area.name));
            continue;
        }
        if boundary.points.len() > MAX_CORNERS {
            refusals.push(format!(
                "{}: it has more than {MAX_CORNERS} corners",
                area.name
            ));
            continue;
        }
        if area.board_cutout {
            report.warn_detail(
                "footprint.cutout",
                format!("{} written as a board cutout", area.name),
                serde_json::json!({ "region": area.name }),
            );
            fp.cutouts.push(FpCutout {
                boundary,
                edge_radius_mm: 0.0,
                through: true,
                depth_mm: None,
                side: Default::default(),
            });
            continue;
        }
        if area.common.keepout || layer == Layer::KEEP_OUT {
            keepouts += 1;
            continue;
        }
        if layer.is_copper() || layer == Layer::MULTI_LAYER {
            if copper_label(layer).is_some() {
                copper.push((area, boundary));
            } else {
                refusals.push(format!(
                    "{}: copper on an inner layer or on every layer, and a library footprint has no layer stack",
                    area.name
                ));
            }
            continue;
        }
        match layer {
            Layer::TOP_PASTE | Layer::BOTTOM_PASTE => pastes += 1,
            Layer::TOP_SOLDER | Layer::BOTTOM_SOLDER => masks += 1,
            _ => graphics.push((
                layer,
                FpGraphic {
                    sketch_entity: None,
                    kind: FpGraphicKind::Polygon {
                        vertices: boundary.points,
                    },
                    stroke_width: 0.0,
                    filled: true,
                },
            )),
        }
    }
    for (what, n, why) in [
        (
            "keepout",
            keepouts,
            "Signex refuses to place a footprint that holds a keepout",
        ),
        ("paste window", pastes, PASTE_WINDOWS),
        (
            "solder mask opening",
            masks,
            "Signex refuses to place a footprint with a solder mask region or fill of its own (lines and text on the mask are drawn)",
        ),
    ] {
        if n > 0 {
            refusals.push(format!("{n} {what} region(s) or fill(s): {why}"));
        }
    }
    for layer in [Layer::TOP, Layer::BOTTOM] {
        let on: Vec<&(Area<'_>, Polygon)> = copper
            .iter()
            .filter(|(a, _)| a.common.layer == layer)
            .collect();
        for group in groups(&on) {
            let members: Vec<&(Area<'_>, Polygon)> = group.iter().map(|&i| on[i]).collect();
            add_copper_group(&members, layer, f, prove, fp, refusals, report);
        }
    }
    // The copper of the pads, for the via check: each surface pad's own
    // outline, shrunk by what its round parts are held by, and each copper
    // region (a pad's outline or a pad of its own, when written at all).
    let mut pad_copper: Vec<Vec<Pt>> = f
        .primitives
        .pads
        .iter()
        .filter(|p| p.hole <= 0.0 && copper_label(p.common.layer).is_some())
        .map(|p| {
            let short = p.size_top.x.abs().min(p.size_top.y.abs()) / 2.0;
            pad_outline(p, p.common.layer, -(0.005 * short + EDGE_MILS))
        })
        .collect();
    pad_copper.extend(copper.into_iter().map(|(a, _)| a.outline));
    (graphics, pad_copper)
}

/// Vias refuse the footprint, unless every one lies wholly inside the
/// copper of one pad (`pad_copper`, source frame): then the footprint is
/// written without them and reported, and each part that uses it says so.
pub(crate) fn check_vias(
    f: &apcb::Footprint,
    pad_copper: &[Vec<Pt>],
    refusals: &mut Vec<String>,
    report: &mut Report,
) {
    let vias = &f.primitives.vias;
    if vias.is_empty() {
        return;
    }
    // A polygon that holds the via's round copper.
    let disc = |v: &apcb::Via| -> Vec<Pt> {
        let r = v.diameter.abs() / 2.0 / (std::f64::consts::PI / 32.0).cos();
        (0..32)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / 32.0;
                Pt::new(v.position.x + r * a.cos(), v.position.y + r * a.sin())
            })
            .collect()
    };
    let outside = vias
        .iter()
        .filter(|v| {
            let d = disc(v);
            !pad_copper.iter().any(|pad| covers(pad, &d))
        })
        .count();
    if outside > 0 {
        refusals.push(format!(
            "{outside} of its {} via(s) do not lie wholly inside one pad's copper, and vias are not imported",
            vias.len()
        ));
        return;
    }
    report.warn_detail(
        "footprint.via_dropped",
        format!(
            "{} via(s) inside pads not imported: the copper and drills they add are missing",
            vias.len()
        ),
        serde_json::json!({ "vias": vias.len() }),
    );
}

/// The pad link of a region whose kind and outline are confirmed; why not
/// otherwise. Confirmed: `KIND=0` (copper or a board cutout flagged
/// `ISBOARDCUTOUT`), an outline read whole, and a link that is a number.
fn confirmed(r: &apcb::Region) -> Result<Option<usize>, String> {
    match r.stated_kind() {
        Some(0) => {}
        Some(1) => {
            return Err(
                "a cutout in a copper pour, and Signex footprints have no pour cutout".into(),
            );
        }
        Some(k) => {
            return Err(format!(
                "its kind {k} is not one any file read so far confirms"
            ));
        }
        None => return Err("it states no kind that reads as a number".into()),
    }
    if r.outline_lossy {
        return Err(
            "its outline was not read whole (a corner that is no number, holes, or holes that did not read)".into(),
        );
    }
    r.pad_record()
        .map_err(|raw| format!("its pad link PADINDEX={raw} is not a record number"))
}

/// The groups of `copper` (one layer) whose outlines meet, each as indices
/// into `copper`, in first-member order.
fn groups(copper: &[&(Area<'_>, Polygon)]) -> Vec<Vec<usize>> {
    let n = copper.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            if meet(&copper[i].0.outline, &copper[j].0.outline) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut slot: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let r = root(&mut parent, i);
        match slot[r] {
            Some(g) => out[g].push(i),
            None => {
                slot[r] = Some(out.len());
                out.push(vec![i]);
            }
        }
    }
    out
}

/// One group of copper regions and fills that meet on `layer`. It becomes
/// the outline of the one pad its single region names and covers, else a
/// pad per member with the one number the group's pads carry (or the
/// first of several numbers every use proves one net); anything else
/// refuses the footprint.
fn add_copper_group(
    members: &[&(Area<'_>, Polygon)],
    layer: Layer,
    f: &apcb::Footprint,
    prove: &ProveJoin<'_>,
    fp: &mut Footprint,
    refusals: &mut Vec<String>,
    report: &mut Report,
) {
    let pads = &f.primitives.pads;
    let mut touched: Vec<usize> = Vec::new();
    let mut ok = true;
    for (area, _) in members {
        let here: Vec<usize> = (0..pads.len())
            .filter(|&i| has_copper_on(&pads[i], layer))
            .filter(|&i| meet(&area.outline, &pad_outline(&pads[i], layer, EDGE_MILS)))
            .collect();
        if let Some(record) = area.link {
            match pads.iter().position(|p| p.record == record) {
                None => {
                    refusals.push(format!(
                        "{}: its pad link names record {record}, which is no pad",
                        area.name
                    ));
                    ok = false;
                }
                Some(i) if !here.contains(&i) => {
                    refusals.push(format!(
                        "{}: its pad link names pad {}, which it does not touch",
                        area.name, pads[i].name
                    ));
                    ok = false;
                }
                Some(_) => {}
            }
        }
        touched.extend(here);
    }
    if !ok {
        return;
    }
    touched.sort_unstable();
    touched.dedup();
    let mut numbers: Vec<String> = touched.iter().map(|&i| fp.pads[i].number.clone()).collect();
    numbers.sort_unstable();
    numbers.dedup();
    let names: Vec<&str> = members.iter().map(|(a, _)| a.name.as_str()).collect();
    let label = copper_label(layer).unwrap_or("Top Layer");
    let number = match numbers.as_slice() {
        [] => {
            refusals.push(format!(
                "{}: copper that touches no pad (a copper area, which Signex refuses to place)",
                names.join(", ")
            ));
            return;
        }
        [one] => one.clone(),
        several => match prove(several) {
            Some(proof) => {
                report.warn_detail(
                    "footprint.region_pads_joined",
                    format!(
                        "{} join pads {} of footprint {}; every one of the {} database rows that use the footprint lands them on pin {}, so they count as one net (the next item says how the copper is written)",
                        names.join(", "),
                        several.join(", "),
                        fp.name,
                        proof.rows,
                        proof.pin
                    ),
                    serde_json::json!({
                        "footprint": fp.name,
                        "pads": several,
                        "pin": proof.pin,
                        "rows": proof.rows,
                        "layer": label,
                    }),
                );
                several[0].clone()
            }
            None => {
                refusals.push(format!(
                    "{}: copper that joins pads {}, which no database row proves one net",
                    names.join(", "),
                    several.join(", ")
                ));
                return;
            }
        },
    };
    // A single region that names the surface pad it covers is that pad's
    // outline.
    if let [(area, boundary)] = members
        && let Some(i) = area
            .link
            .and_then(|r| pads.iter().position(|p| p.record == r))
        && shapes_pad(&area.outline, &pads[i], layer)
    {
        // Name the pad that was changed: with several proven numbers it need
        // not carry the first of them.
        let changed = fp.pads[i].number.clone();
        let lists = |end: &str| fp.pads[i].layers.iter().any(|l| l.as_str().ends_with(end));
        let paste = match (lists("Solder"), lists("Paste")) {
            (true, true) => "its solder mask and paste open over the whole outline",
            (true, false) => "its solder mask opens over the whole outline (it has no paste)",
            _ => "its paste opens over the whole outline (it has no mask opening)",
        };
        match set_outline(&mut fp.pads[i], boundary) {
            Ok(()) => report.warn_detail(
                "footprint.region_pad_shape",
                format!("{} became the outline of pad {changed}; {paste}", area.name),
                serde_json::json!({ "pad": changed, "region": area.name }),
            ),
            Err(fault) => refusals.push(format!("{}: {fault}", area.name)),
        }
        return;
    }
    for (area, boundary) in members {
        match copper_pad(&number, label, boundary) {
            Ok(pad) => {
                report.warn_detail(
                    "footprint.region_pad_copper",
                    format!(
                        "{} of pad {number} written as a pad with that number and no paste; Signex opens the solder mask over it (a copper region alone opens none)",
                        area.name
                    ),
                    serde_json::json!({ "pad": number, "layer": label, "region": area.name }),
                );
                fp.pads.push(pad);
            }
            Err(fault) => refusals.push(format!("{}: {fault}", area.name)),
        }
    }
}

/// The library layer label of an outer copper layer; `None` for any other.
fn copper_label(layer: Layer) -> Option<&'static str> {
    match layer {
        Layer::TOP => Some("Top Layer"),
        Layer::BOTTOM => Some("Bottom Layer"),
        _ => None,
    }
}

/// Give `pad` the custom outline `boundary` (footprint frame), in the
/// pad's own frame; the fault, and `pad` unchanged, when the outline
/// cannot make a pad.
fn set_outline(pad: &mut Pad, boundary: &Polygon) -> Result<(), String> {
    let (local, size) = pad_frame_outline(&boundary.points, pad.position, pad.rotation)?;
    pad.size = size;
    pad.shape = PadShape::Custom(Polygon::new(local));
    pad.corner_radius_pct = None;
    Ok(())
}

/// `boundary` (footprint frame, mm) in the frame of a pad at `position`
/// turned `rotation` degrees, with the size of the box about the pad that
/// holds it; the fault when the outline cannot make a pad. Library and
/// board pads both take their custom outline from here.
pub(crate) fn pad_frame_outline(
    boundary: &[[f64; 2]],
    position: [f64; 2],
    rotation: f64,
) -> Result<(Vec<[f64; 2]>, [f64; 2]), String> {
    let (sin, cos) = (-rotation).to_radians().sin_cos();
    let local: Vec<[f64; 2]> = boundary
        .iter()
        .map(|q| {
            let (dx, dy) = (q[0] - position[0], q[1] - position[1]);
            [round(dx * cos - dy * sin), round(dx * sin + dy * cos)]
        })
        .collect();
    if let Some(fault) = fault_of(&local) {
        return Err(fault);
    }
    let size = extent_about_origin(&local);
    Ok((local, size))
}

/// A surface pad with copper on `label` and no paste, centred on the box
/// around `boundary`, with `boundary` as its outline. It lists its mask
/// layer: a pad that lists neither mask nor paste gets both by default
/// when a board is fabricated, so no listing gives copper alone.
fn copper_pad(number: &str, label: &str, boundary: &Polygon) -> Result<Pad, String> {
    let mask = if label == "Top Layer" {
        "Top Solder"
    } else {
        "Bottom Solder"
    };
    let (lo, hi) = bounds(&boundary.points);
    let centre = [round((lo[0] + hi[0]) / 2.0), round((lo[1] + hi[1]) / 2.0)];
    let local: Vec<[f64; 2]> = boundary
        .points
        .iter()
        .map(|q| [round(q[0] - centre[0]), round(q[1] - centre[1])])
        .collect();
    if let Some(fault) = fault_of(&local) {
        return Err(fault);
    }
    Ok(Pad {
        number: number.to_string(),
        kind: PadKind::Smd,
        size: extent_about_origin(&local),
        shape: PadShape::Custom(Polygon::new(local)),
        position: centre,
        rotation: 0.0,
        layers: vec![LayerId::new(label), LayerId::new(mask)],
        ..Default::default()
    })
}

/// Why `outline` cannot be a pad outline, as the board would refuse it.
fn fault_of(outline: &[[f64; 2]]) -> Option<String> {
    let points: Vec<Point> = outline.iter().map(|p| Point::new(p[0], p[1])).collect();
    outline_fault(&points).map(|f| format!("its outline cannot be a pad: {f}"))
}

/// The size of the box centred on the origin that holds `points`.
fn extent_about_origin(points: &[[f64; 2]]) -> [f64; 2] {
    let reach = |axis: usize| points.iter().map(|p| p[axis].abs()).fold(0.0, f64::max);
    [round(2.0 * reach(0)), round(2.0 * reach(1))]
}

fn bounds(points: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    let lo = |axis: usize| points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
    let hi = |axis: usize| {
        points
            .iter()
            .map(|p| p[axis])
            .fold(f64::NEG_INFINITY, f64::max)
    };
    ([lo(0), lo(1)], [hi(0), hi(1)])
}

/// Round to 10 nm, as `units::mm` does.
fn round(v: f64) -> f64 {
    (v * 1e5).round() / 1e5
}

/// `outline` in the footprint frame, without repeated corners or a closing
/// corner equal to the first.
fn footprint_polygon(outline: &[Pt]) -> Polygon {
    Polygon::new(open_ring(outline.iter().map(|p| fxy(*p)).collect()))
}

/// `points` without repeated corners or a closing corner equal to the
/// first.
pub(crate) fn open_ring(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.dedup();
    while points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

/// Whether `pad` has copper on the copper layer `layer`: a drilled pad on
/// every one, a surface pad on its own.
pub(crate) fn has_copper_on(pad: &apcb::Pad, layer: Layer) -> bool {
    pad.hole > 0.0 || pad.common.layer == layer || pad.common.layer == Layer::MULTI_LAYER
}
