//! Regions and fills inside a library footprint: pad copper, copper areas,
//! paste and mask openings, cutouts, keepouts and filled graphics. The
//! rules are in `docs/CONVERSION.md`, "Footprint regions and fills".

use altium_format::pcb::{self as apcb, Common, Layer};
use altium_format::sch::Pt;
use signex_library::primitive::Footprint;
use signex_library::primitive::footprint::{
    FpCutout, FpGraphic, FpGraphicKind, FpKeepout, FpMaskOpening, FpPasteAperture, FpPour,
    KeepoutForbid, LayerId, NetRef, Pad, PadKind, PadShape, Polygon, PourFillType,
    ThermalReliefStyle,
};
use signex_types::pcb::Point;
use signex_types::pcb_pad_shape::outline_fault;

use crate::library::fxy;
use crate::pad_joins::JoinProof;
use crate::pcb::{LayerNames, rect_corners};
use crate::report::Report;

/// Proves that the pads of the given numbers are one net in every use of
/// the footprint (`crate::pad_joins`); `None` when nothing proves it.
pub(crate) type ProveJoin<'a> = dyn Fn(&[String]) -> Option<JoinProof> + 'a;

/// How far (mils) a pad's box is shrunk to test that a region covers it,
/// and grown to test that the two touch: a region drawn on the pad's own
/// edges must count as covering it.
const EDGE_MILS: f64 = 0.01;

/// One region or fill, in the source frame (mils, Y up).
struct Area<'a> {
    common: &'a Common,
    /// `region` or `fill`, for the report.
    what: &'static str,
    outline: Vec<Pt>,
    /// The pad record a region names (`PADINDEX`).
    pad_record: Option<usize>,
    board_cutout: bool,
    /// A polygon cutout (`KIND=1`): a hole in a pour, not copper.
    pour_cutout: bool,
    /// Per-object keepout restrictions, as the source stores them.
    restrictions: Option<i64>,
}

/// Convert every region and fill of `f` into `fp`, whose pads are `f`'s in
/// the same order. Filled graphics (silkscreen, fab, courtyard and layers
/// the footprint format has no list for) come back with their layer for
/// the caller to place, as it places lines and arcs.
pub(crate) fn add_areas(
    f: &apcb::Footprint,
    names: &LayerNames,
    prove: &ProveJoin<'_>,
    fp: &mut Footprint,
    report: &mut Report,
) -> Vec<(Layer, FpGraphic)> {
    let regions = f.primitives.regions.iter().map(|r| Area {
        common: &r.common,
        what: "region",
        outline: r.outline.clone(),
        pad_record: r.pad_record(),
        board_cutout: r.is_board_cutout(),
        pour_cutout: r.kind == 1,
        restrictions: r.params.i64("KEEPOUTRESTRICTIONS"),
    });
    let fills = f.primitives.fills.iter().map(|x| Area {
        common: &x.common,
        what: "fill",
        outline: rect_corners(x.a, x.b, x.rotation),
        pad_record: None,
        board_cutout: false,
        pour_cutout: false,
        restrictions: None,
    });
    let mut graphics = Vec::new();
    for area in regions.chain(fills) {
        if let Some(g) = add_area(&area, f, names, prove, fp, report) {
            graphics.push((area.common.layer, g));
        }
    }
    graphics
}

fn add_area(
    area: &Area<'_>,
    f: &apcb::Footprint,
    names: &LayerNames,
    prove: &ProveJoin<'_>,
    fp: &mut Footprint,
    report: &mut Report,
) -> Option<FpGraphic> {
    let layer = area.common.layer;
    let boundary = footprint_polygon(&area.outline);
    if boundary.points.len() < 3 {
        unconvertible(area, names, "it has fewer than 3 corners", fp, report);
        return None;
    }
    if area.board_cutout || names.of(layer) == "EdgeCuts" {
        fp.cutouts.push(FpCutout {
            boundary,
            edge_radius_mm: 0.0,
            through: true,
        });
        return None;
    }
    if area.pour_cutout {
        let reason = "it is a cutout in a copper pour, and Signex footprints have no pour cutout";
        unconvertible(area, names, reason, fp, report);
        return None;
    }
    if area.common.keepout || layer == Layer::KEEP_OUT {
        add_keepout(area, names, boundary, fp, report);
        return None;
    }
    if layer.is_copper() || layer == Layer::MULTI_LAYER {
        add_copper(area, f, names, prove, boundary, fp, report);
        return None;
    }
    match layer {
        Layer::TOP_PASTE | Layer::BOTTOM_PASTE => {
            fp.paste_apertures.push(FpPasteAperture {
                boundary,
                layer: LayerId::new(technical_label(layer)),
            });
        }
        Layer::TOP_SOLDER | Layer::BOTTOM_SOLDER => {
            fp.mask_openings.push(FpMaskOpening {
                boundary,
                layer: LayerId::new(technical_label(layer)),
            });
        }
        _ => {
            return Some(FpGraphic {
                sketch_entity: None,
                kind: FpGraphicKind::Polygon {
                    vertices: boundary.points,
                },
                stroke_width: 0.0,
                filled: true,
            });
        }
    }
    None
}

/// The library layer label of a paste or mask layer.
fn technical_label(layer: Layer) -> &'static str {
    match layer {
        Layer::TOP_PASTE => "Top Paste",
        Layer::BOTTOM_PASTE => "Bottom Paste",
        Layer::TOP_SOLDER => "Top Solder",
        _ => "Bottom Solder",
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

/// A keepout on the keep-out layer keeps every copper layer clear; a
/// library footprint knows two. A keepout flagged on a copper layer keeps
/// that layer clear.
fn add_keepout(
    area: &Area<'_>,
    names: &LayerNames,
    boundary: Polygon,
    fp: &mut Footprint,
    report: &mut Report,
) {
    let layers: Vec<&str> = if area.common.layer == Layer::KEEP_OUT {
        vec!["Top Layer", "Bottom Layer"]
    } else if let Some(label) = copper_label(area.common.layer) {
        vec![label]
    } else {
        let reason = "it is a keepout on a layer other than top or bottom copper, and Signex footprint keepouts are on copper";
        unconvertible(area, names, reason, fp, report);
        return;
    };
    if let Some(r) = area.restrictions {
        report.warn_detail(
            "footprint.keepout_restrictions_merged",
            "footprint keepout imported as a keepout of everything: per-object keepout restrictions not kept",
            serde_json::json!({ "restrictions": r }),
        );
    }
    for label in layers {
        fp.keepouts.push(FpKeepout {
            boundary: boundary.clone(),
            layer: LayerId::new(label),
            forbids: KeepoutForbid::All,
        });
    }
}

/// Copper is a pad's shape when its region names a pad that it covers; a
/// copper-only pad of a pad's number when it belongs to that pad (named by
/// the region, or the only number it touches); else a copper area.
fn add_copper(
    area: &Area<'_>,
    f: &apcb::Footprint,
    names: &LayerNames,
    prove: &ProveJoin<'_>,
    boundary: Polygon,
    fp: &mut Footprint,
    report: &mut Report,
) {
    let layer = area.common.layer;
    let Some(label) = copper_label(layer) else {
        let reason = "it is copper on an inner layer or on every layer, and a library footprint has no layer stack";
        unconvertible(area, names, reason, fp, report);
        return;
    };
    let pads = &f.primitives.pads;
    let linked = area.pad_record.map(|record| {
        pads.iter()
            .position(|p| p.record == record)
            .filter(|&i| i < fp.pads.len())
    });
    if let Some(None) = linked {
        let reason = "it is part of a pad the footprint does not hold";
        unconvertible(area, names, reason, fp, report);
        return;
    }
    let linked = linked.flatten();
    if let Some(i) = linked
        && pads[i].hole <= 0.0
        && pads[i].common.layer == layer
        && covers(&area.outline, &pad_box(&pads[i], layer, -EDGE_MILS))
    {
        if let Err(fault) = pad_outline(&mut fp.pads[i], &boundary) {
            unconvertible(area, names, &fault, fp, report);
            return;
        }
        report.warn_detail(
            "footprint.region_pad_shape",
            format!(
                "copper region of pad {} became the pad's custom outline",
                fp.pads[i].number
            ),
            serde_json::json!({ "pad": fp.pads[i].number }),
        );
        return;
    }
    let owners: Vec<usize> = match linked {
        Some(i) => vec![i],
        None => (0..pads.len().min(fp.pads.len()))
            .filter(|&i| has_copper_on(&pads[i], layer))
            .filter(|&i| touches(&area.outline, &pad_box(&pads[i], layer, EDGE_MILS)))
            .collect(),
    };
    let mut numbers: Vec<String> = owners.iter().map(|&i| fp.pads[i].number.clone()).collect();
    numbers.sort_unstable();
    numbers.dedup();
    if let [number] = numbers.as_slice() {
        match copper_pad(number, label, &boundary) {
            Ok(pad) => {
                report.warn_detail(
                    "footprint.region_pad_copper",
                    format!(
                        "copper {} of pad {number} written as a pad with that number and no paste; Signex opens the solder mask over it (a copper region alone opens none)",
                        area.what
                    ),
                    serde_json::json!({ "pad": number, "layer": label }),
                );
                fp.pads.push(pad);
            }
            Err(fault) => unconvertible(area, names, &fault, fp, report),
        }
        return;
    }
    // Pads of different numbers that every use proves one net: the copper
    // is a pad of the first number, which a board puts on that net.
    if numbers.len() > 1
        && let Some(proof) = prove(&numbers)
    {
        match copper_pad(&numbers[0], label, &boundary) {
            Ok(pad) => {
                report.warn_detail(
                    "footprint.region_pads_joined",
                    format!(
                        "copper {} joins pads {} of footprint {}; every one of the {} database rows that use the footprint lands them on pin {}, so it is written as a pad numbered {} with no paste, and Signex opens the solder mask over it",
                        area.what,
                        numbers.join(", "),
                        fp.name,
                        proof.rows,
                        proof.pin,
                        numbers[0]
                    ),
                    serde_json::json!({
                        "footprint": fp.name,
                        "pads": numbers,
                        "pin": proof.pin,
                        "rows": proof.rows,
                        "layer": label,
                    }),
                );
                fp.pads.push(pad);
            }
            Err(fault) => unconvertible(area, names, &fault, fp, report),
        }
        return;
    }
    report.warn_detail(
        "footprint.region_copper_area",
        format!(
            "copper {} that belongs to no one pad written as a footprint copper area",
            area.what
        ),
        serde_json::json!({ "layer": label, "touches_pads": numbers }),
    );
    fp.pours.push(FpPour {
        boundary,
        layer: LayerId::new(label),
        net: NetRef(None),
        fill_type: PourFillType::Solid,
        thermal_relief: ThermalReliefStyle::default(),
        clearance: 0.0,
        min_thickness: 0.0,
        priority: 0,
    });
}

/// Give `pad` the custom outline `boundary` (footprint frame), in the
/// pad's own frame; the fault, and `pad` unchanged, when the outline
/// cannot make a pad.
fn pad_outline(pad: &mut Pad, boundary: &Polygon) -> Result<(), String> {
    let (sin, cos) = (-pad.rotation).to_radians().sin_cos();
    let local: Vec<[f64; 2]> = boundary
        .points
        .iter()
        .map(|q| {
            let (dx, dy) = (q[0] - pad.position[0], q[1] - pad.position[1]);
            [round(dx * cos - dy * sin), round(dx * sin + dy * cos)]
        })
        .collect();
    if let Some(fault) = fault_of(&local) {
        return Err(fault);
    }
    pad.size = extent_about_origin(&local);
    pad.shape = PadShape::Custom(Polygon::new(local));
    pad.corner_radius_pct = None;
    Ok(())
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
    let mut points: Vec<[f64; 2]> = outline.iter().map(|p| fxy(*p)).collect();
    points.dedup();
    while points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    Polygon::new(points)
}

/// Whether `pad` has copper on the outer layer `layer`: a drilled pad on
/// both, a surface pad on its own.
fn has_copper_on(pad: &apcb::Pad, layer: Layer) -> bool {
    pad.hole > 0.0 || pad.common.layer == layer || pad.common.layer == Layer::MULTI_LAYER
}

/// The corners of `pad`'s box on `layer` (mils, source frame), grown by
/// `grow` on every side (shrunk when negative).
fn pad_box(pad: &apcb::Pad, layer: Layer, grow: f64) -> Vec<Pt> {
    let size = if layer == Layer::BOTTOM {
        pad.size_bottom
    } else {
        pad.size_top
    };
    let (hw, hh) = (size.x / 2.0 + grow, size.y / 2.0 + grow);
    let a = Pt::new(pad.position.x - hw, pad.position.y - hh);
    let b = Pt::new(pad.position.x + hw, pad.position.y + hh);
    rect_corners(a, b, pad.rotation)
}

/// Whether `region` covers the polygon `inner`: every corner of `inner`
/// inside `region` and no corner of `region` inside `inner`.
fn covers(region: &[Pt], inner: &[Pt]) -> bool {
    inner.iter().all(|p| inside(*p, region)) && !region.iter().any(|p| inside(*p, inner))
}

/// Whether the polygons `a` and `b` overlap or touch.
fn touches(a: &[Pt], b: &[Pt]) -> bool {
    a.iter().any(|p| inside(*p, b))
        || b.iter().any(|p| inside(*p, a))
        || edges(a).any(|e| edges(b).any(|f| segments_cross(e, f)))
}

fn edges(poly: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()]))
}

/// Even-odd point in polygon.
fn inside(p: Pt, poly: &[Pt]) -> bool {
    let mut odd = false;
    for (a, b) in edges(poly) {
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
    }
    odd
}

fn segments_cross((a, b): (Pt, Pt), (c, d): (Pt, Pt)) -> bool {
    let side = |p: Pt, q: Pt, r: Pt| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

/// A region or fill that cannot be written: the footprint is not usable,
/// and the report says which and why.
fn unconvertible(
    area: &Area<'_>,
    names: &LayerNames,
    reason: &str,
    fp: &Footprint,
    report: &mut Report,
) {
    let layer = names.of(area.common.layer);
    report.warn_detail(
        "footprint.region_unconvertible",
        format!(
            "footprint {} is not usable: a {} on {layer} was not written, since {reason}",
            fp.name, area.what
        ),
        serde_json::json!({
            "footprint": fp.name,
            "primitive": area.what,
            "layer": layer,
            "reason": reason,
        }),
    );
}

/// The features `fp` holds that Signex keeps in a library but refuses when
/// it places the footprint on a board.
pub(crate) fn report_unplaceable(fp: &Footprint, report: &mut Report) {
    let features: Vec<String> = [
        ("copper areas", fp.pours.len()),
        ("keepouts", fp.keepouts.len()),
        ("solder mask openings", fp.mask_openings.len()),
        ("paste apertures", fp.paste_apertures.len()),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(what, n)| format!("{what} ({n})"))
    .collect();
    if features.is_empty() {
        return;
    }
    // Paste windows have no other placeable form (see `docs/CONVERSION.md`,
    // "Pad paste and paste windows"), so the message says why.
    let paste = if fp.paste_apertures.is_empty() {
        ""
    } else {
        PASTE_WINDOWS_UNPLACEABLE
    };
    report.warn_detail(
        "footprint.not_placeable",
        format!(
            "footprint {} is not usable on a board yet: it holds {}, which Signex keeps in the library but refuses when placing the footprint{paste}",
            fp.name,
            features.join(", ")
        ),
        serde_json::json!({
            "footprint": fp.name,
            "features": features,
            "copper_areas": fp.pours.len(),
            "keepouts": fp.keepouts.len(),
            "mask_openings": fp.mask_openings.len(),
            "paste_apertures": fp.paste_apertures.len(),
        }),
    );
}

/// Why paste windows cannot become something a board places.
const PASTE_WINDOWS_UNPLACEABLE: &str = ". Its paste windows have no placeable form: a pad holds one paste opening of its own shape, a board does not take a pad's paste margin, and a pad on paste alone gets copper of the footprint's side";
