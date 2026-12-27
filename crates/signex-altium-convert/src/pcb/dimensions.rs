//! Board dimensions (#97, #83): each source dimension this build of
//! Signex can hold becomes a board dimension in `PcbBoard::free`; the rest
//! is reported, never imported half-drawn. Signex holds aligned,
//! horizontal, vertical and radial dimensions here: a linear source
//! dimension along 0/90/180/270 degrees or along its own two points, and
//! a radial one. Its look is mapped where Signex has the setting; what is
//! lost is said once per kind per import. Rules: `docs/CONVERSION.md`,
//! "Dimensions".

use std::collections::BTreeSet;

use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_dimensions::{DimRef, DimText, Dimension, DimensionStorage, RefObject};
use altium_format::sch::Pt;
use signex_types::pcb_dimension::{BoardDimension, DIMENSION_MAX_PRECISION};
use signex_types::pcb_dimension_kind::DimensionKind;
use signex_types::pcb_dimension_style::{
    ArrowStyle, BoardFont, DimensionStyle, DimensionTextPosition, DimensionUnits,
};
use signex_types::schematic::Point;
use uuid::Uuid;

use super::Frame;
use super::layers::LayerNames;
use crate::report::Report;
use crate::units::mm;

/// How far, in degrees, an angle may sit off a quarter turn or off its
/// own points' direction and still count as on it.
const ANGLE_TOLERANCE: f64 = 0.01;

/// The source's name for a dimension kind.
fn kind_name(kind: u8) -> &'static str {
    match kind {
        1 => "linear",
        2 => "angular",
        3 => "radial",
        4 => "leader",
        5 => "datum",
        6 => "baseline",
        7 => "centre",
        8 => "older-format",
        9 => "linear diameter",
        10 => "radial diameter",
        _ => "unknown-kind",
    }
}

/// Add the dimensions of `doc` to `board.free`, reporting what is not
/// carried. `doc` is the board as read: references index its primitive
/// lists in file order.
pub(super) fn add_dimensions(
    doc: &PcbDoc,
    frame: &Frame,
    names: &LayerNames,
    dimensions: &mut Vec<BoardDimension>,
    report: &mut Report,
) {
    report_storage(&doc.dimension_storage, report);
    let mut looks: BTreeSet<(&'static str, &'static str)> = BTreeSet::new();
    for (index, d) in doc.dimensions.iter().enumerate() {
        let kind = kind_name(d.kind);
        let dropped = |why: String, layer: Option<&str>, report: &mut Report| {
            let mut detail = serde_json::json!({ "kind": d.kind, "record": index });
            if let Some(layer) = layer {
                detail["layer"] = serde_json::json!(layer);
            }
            report.warn_detail(
                "pcb.dimension_dropped",
                format!("{kind} dimension not imported: {why}"),
                detail,
            );
        };
        let Some(layer) = d.layer else {
            let token = if d.layer_token.is_empty() {
                "(none)"
            } else {
                d.layer_token.as_str()
            };
            dropped(
                format!("its layer {token} is not one this importer knows"),
                None,
                report,
            );
            continue;
        };
        if !is_drawing_layer(layer) {
            let token = if d.layer_token.is_empty() {
                format!("layer {}", layer.0)
            } else {
                d.layer_token.clone()
            };
            dropped(
                format!(
                    "it is on {token}, not a mechanical, overlay or drawing layer, and is never placed as copper or other board artwork"
                ),
                Some(token.as_str()),
                report,
            );
            continue;
        }
        if d.layer_disagrees {
            report.warn_detail(
                "pcb.dimension_layer_disagrees",
                format!("{kind} dimension's layer keys name different layers; it is placed on the first the format's drawing reads"),
                serde_json::json!({ "kind": d.kind, "record": index }),
            );
        }
        let placed = match d.kind {
            1 => linear(d, frame),
            3 => radial(d, doc, frame),
            2 | 5 | 6 | 7 | 9 | 10 => Err(format!("Signex has no {kind} dimension yet")),
            4 => Err("the layout of a leader is not known".into()),
            _ => Err(format!("kind {} is not one this importer knows", d.kind)),
        };
        let (kind_of, start, end) = match placed {
            Ok(p) => p,
            Err(why) => {
                dropped(why, None, report);
                continue;
            }
        };
        if d.kind == 3 && d.refs.first().is_some_and(|r| circle(r, doc).is_some()) {
            looks.insert((
                kind,
                "does not follow its arc or pad after the import: Signex keeps no link to it",
            ));
        }
        let mut dim = BoardDimension::new(Uuid::new_v4(), start, end, 0.0);
        dim.set_kind(kind_of);
        dim.layer = names.of(layer);
        dim.locked = d.locked;
        if kind_of != DimensionKind::Radial
            && let (Some(t), Some((along, _))) = (d.text_point, kind_of.measure(start, end))
        {
            let t = frame.world(t);
            let normal = Point::new(-along.y, along.x);
            dim.offset = (t.x - start.x) * normal.x + (t.y - start.y) * normal.y;
        }
        apply_look(d, kind, &mut dim, &mut looks);
        place_text(d, frame, kind, &mut dim, &mut looks);
        dimensions.push(dim);
    }
    for (kind, what) in looks {
        report.warn_detail(
            "pcb.dimension_look",
            format!("{kind} dimension {what}"),
            serde_json::json!({ "kind": kind }),
        );
    }
}

/// A dimension storage that does not read, or reads cut short: said once
/// each, the records read before a cut kept.
fn report_storage(storage: &DimensionStorage, report: &mut Report) {
    if storage.unread {
        report.warn_detail(
            "pcb.dimension_dropped",
            "dimension storage not read: the board's dimensions are not imported",
            serde_json::json!({ "error": storage.error }),
        );
    }
    if storage.bytes_unread > 0 || storage.record_limit {
        report.warn_detail(
            "pcb.dimension_dropped",
            format!(
                "dimension storage not read whole: the {} bytes after the last record read are not imported",
                storage.bytes_unread
            ),
            serde_json::json!({
                "bytes_unread": storage.bytes_unread,
                "record_limit": storage.record_limit,
            }),
        );
    }
}

/// A layer a dimension may be drawn on: mechanical, overlay or the drill
/// drawing. Copper, the multi-layer, the drill guide and the rest are not.
fn is_drawing_layer(layer: Layer) -> bool {
    layer.mechanical().is_some()
        || [
            Layer::TOP_OVERLAY,
            Layer::BOTTOM_OVERLAY,
            Layer::DRILL_DRAWING,
        ]
        .contains(&layer)
}

type Placed = Result<(DimensionKind, Point, Point), String>;

/// A linear dimension: horizontal or vertical along a quarter turn,
/// aligned along its own points, else not held.
fn linear(d: &Dimension, frame: &Frame) -> Placed {
    let [a, b] = two_refs(d)?;
    let angle = d.angle.rem_euclid(360.0);
    let near = |x: f64, to: f64| (x - to).abs() < ANGLE_TOLERANCE;
    let kind = if [0.0, 180.0, 360.0].iter().any(|&q| near(angle, q)) {
        DimensionKind::Horizontal
    } else if near(angle, 90.0) || near(angle, 270.0) {
        DimensionKind::Vertical
    } else {
        let own = (b.y - a.y).atan2(b.x - a.x).to_degrees().rem_euclid(360.0);
        // Its own direction or the reverse: the same measured length.
        let off = (own - angle).rem_euclid(360.0);
        if ![0.0, 180.0, 360.0].iter().any(|&q| near(off, q)) {
            return Err(format!(
                "it measures along {angle} degrees, neither a quarter turn nor the direction of its own points, and Signex has no such dimension"
            ));
        }
        DimensionKind::Aligned
    };
    let (start, end) = (frame.world(a), frame.world(b));
    kind.measure(start, end)
        .ok_or_else(|| "it measures nothing: its points are one".to_string())?;
    Ok((kind, start, end))
}

fn two_refs(d: &Dimension) -> Result<[Pt; 2], String> {
    match d.refs.as_slice() {
        [_, _, ..] if point_missing(d, 0) || point_missing(d, 1) => {
            Err("a measured point has no x or y".into())
        }
        [a, b, ..] => Ok([a.point, b.point]),
        _ => Err("it has fewer than two measured points".into()),
    }
}

/// Reference `i`'s point has no x or y as read.
fn point_missing(d: &Dimension, i: usize) -> bool {
    d.refs_point_missing.contains(&i)
}

/// The circle a reference names: an arc's or a pad's, by its index;
/// `None` for a free point or an index that does not resolve.
fn circle(r: &DimRef, doc: &PcbDoc) -> Option<(Pt, f64)> {
    let p = &doc.primitives;
    match (&r.object, r.prim) {
        (RefObject::Arc, Some(i)) => p.arcs.get(i).map(|a| (a.center, a.radius)),
        (RefObject::Pad, Some(i)) => p.pads.get(i).map(|x| (x.position, x.size_top.x / 2.0)),
        _ => None,
    }
}

/// A radial dimension: from the circle's centre to its edge, toward the
/// leader's kink (else the text end).
fn radial(d: &Dimension, doc: &PcbDoc, frame: &Frame) -> Placed {
    let Some(first) = d.refs.first() else {
        return Err("it names no circle".into());
    };
    // A free point is a circle of no size.
    let (centre, radius) = match circle(first, doc) {
        Some(found) => found,
        None if point_missing(d, 0) => return Err("its centre point has no x or y".into()),
        None => (first.point, 0.0),
    };
    if !(radius.is_finite() && radius > 0.0) {
        return Err("it measures nothing: its circle has no size".into());
    }
    let kink = (d.refs.get(1)).filter(|_| !point_missing(d, 1));
    let toward = (kink.map(|r| r.point))
        .into_iter()
        .chain(d.text_point)
        .find(|t| (t.x - centre.x).hypot(t.y - centre.y) > 1e-9);
    let (dx, dy) = toward.map_or((1.0, 0.0), |t| {
        let (dx, dy) = (t.x - centre.x, t.y - centre.y);
        let l = dx.hypot(dy);
        (dx / l, dy / l)
    });
    let edge = Pt::new(centre.x + dx * radius, centre.y + dy * radius);
    Ok((
        DimensionKind::Radial,
        frame.world(centre),
        frame.world(edge),
    ))
}

/// Line widths, text and arrows where Signex has the setting.
fn apply_look(
    d: &Dimension,
    kind: &'static str,
    dim: &mut BoardDimension,
    looks: &mut BTreeSet<(&'static str, &'static str)>,
) {
    let mm_of = |v: Option<f64>| v.map(mm).filter(|v| v.is_finite() && *v > 0.0);
    if let Some(h) = mm_of(d.text_height) {
        dim.text_height = h;
    }
    if let Some(w) = mm_of(d.arrow_line_width.or(d.line_width)) {
        dim.line_width = w;
    }
    if let Some(p) = d.precision {
        dim.precision = p.clamp(0, i64::from(DIMENSION_MAX_PRECISION)) as u8;
    }
    let mut style = DimensionStyle::for_text_height(dim.text_height, dim.line_width);
    style.arrow_style = ArrowStyle::Open;
    if let Some(a) = mm_of(d.arrow_size) {
        style.arrow_length = a;
        style.arrow_width = a * 2.0 / 3.0;
    }
    let or_zero = |v: Option<f64>| v.map(mm).filter(|v| v.is_finite() && *v >= 0.0);
    if let Some(g) = or_zero(d.text_gap) {
        style.text_gap = g;
    }
    if let Some(g) = or_zero(d.extension_pick_gap) {
        style.extension_offset = g;
    }
    if let Some(o) = or_zero(d.extension_offset) {
        style.extension_overshoot = o;
    }
    if let Some(w) = mm_of(d.extension_line_width) {
        style.extension_width = w;
    }
    style.unit = match d.unit.trim().to_ascii_lowercase().as_str() {
        "mils" => DimensionUnits::Mil,
        "inches" => DimensionUnits::In,
        "millimeters" | "" => DimensionUnits::Mm,
        _ => {
            looks.insert((kind, "shown in a unit Signex has no setting for (centimetres or automatic) is shown in mm"));
            DimensionUnits::Mm
        }
    };
    let format = d.format.trim();
    style.show_unit = format.chars().any(|c| c.is_ascii_alphabetic());
    if format.contains('(') {
        looks.insert((kind, "unit in brackets is shown without them"));
    }
    style.prefix = d.prefix.clone();
    style.suffix = d.suffix.clone();
    style.bold = d.bold;
    style.italic = d.italic;
    if d.truetype {
        style.font = BoardFont::Sans;
        looks.insert((
            kind,
            "TrueType font face is shown in Signex's own sans face",
        ));
    } else {
        let font = d.font.trim().to_ascii_lowercase();
        if font == "sansserif" || font == "serif" {
            looks.insert((
                kind,
                "stroke font other than the default is drawn in Signex's own face",
            ));
        }
        if mm_of(d.text_line_width).is_some() {
            looks.insert((
                kind,
                "text stroke width is not kept: Signex draws its text at its own width",
            ));
        }
    }
    if d.arrow_position.trim().eq_ignore_ascii_case("outside") {
        looks.insert((kind, "arrows outside its extension lines are drawn inside"));
    }
    if d.text_value.is_some() || d.text_override.is_some() {
        looks.insert((
            kind,
            "stored text or value is not kept: Signex shows the measured value",
        ));
    }
    dim.style = style;
}

/// The value's place: a manual one where the source keeps it, centred on
/// the line for a centre one, else beside the line.
fn place_text(
    d: &Dimension,
    frame: &Frame,
    kind: &'static str,
    dim: &mut BoardDimension,
    looks: &mut BTreeSet<(&'static str, &'static str)>,
) {
    let position = d.text_position.trim().to_ascii_lowercase();
    dim.style.text_position = match position.as_str() {
        "" | "auto" => DimensionTextPosition::Above,
        "center" => DimensionTextPosition::Inline,
        "manual" => DimensionTextPosition::Manual,
        _ => {
            looks.insert((
                kind,
                "text placed by a rule Signex has no setting for is placed beside the line",
            ));
            DimensionTextPosition::Above
        }
    };
    if position == "manual" && d.texts_unplaced.contains(&1) {
        looks.insert((
            kind,
            "manual text place with no x or y is placed beside the line",
        ));
    }
    if let Some(t) = first_text(d) {
        if is_turned(t.angle) && position == "manual" {
            looks.insert((kind, "text turned on its own is drawn along the line"));
        }
        if t.mirror {
            looks.insert((kind, "mirrored text is drawn unmirrored"));
        }
    }
    if dim.style.text_position != DimensionTextPosition::Manual {
        dim.text_at = dim.above_text_at();
        return;
    }
    let measured = (dim.effective_kind()).and_then(|k| k.measure(dim.start, dim.end));
    let (Some(t), Some((along, length))) = (first_text(d), measured) else {
        dim.text_at = dim.above_text_at();
        return;
    };
    let normal = Point::new(-along.y, along.x);
    let middle = Point::new(
        dim.start.x + along.x * length / 2.0 + normal.x * dim.offset,
        dim.start.y + along.y * length / 2.0 + normal.y * dim.offset,
    );
    let at = frame.world(t.at);
    let (dx, dy) = (at.x - middle.x, at.y - middle.y);
    dim.text_at = Point::new(dx * along.x + dy * along.y, dx * normal.x + dy * normal.y);
}

/// `TEXT1`, the value's text; `None` when it was skipped for a missing X
/// or Y (a later text is not the value's).
fn first_text(d: &Dimension) -> Option<&DimText> {
    if d.texts_unplaced.contains(&1) {
        None
    } else {
        d.texts.first()
    }
}

/// An angle off 0 by more than the tolerance either way, 360 counting as 0.
fn is_turned(angle: f64) -> bool {
    let a = angle.rem_euclid(360.0);
    a > ANGLE_TOLERANCE && a < 360.0 - ANGLE_TOLERANCE
}

#[cfg(test)]
#[path = "dimensions_tests.rs"]
mod tests;
