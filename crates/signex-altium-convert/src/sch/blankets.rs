//! Schematic blankets (`RECORD=225`, #78): a blanket becomes a Net Blanket
//! directive. A Signex blanket is a rectangle: a rectangular outline maps
//! exactly, any other outline becomes its bounding box (reported). The
//! outline's colour, fill, line style and collapsed state have no place.

use altium_format::sch::Pt;
use altium_format::sch_directives::Blanket;
use signex_types::schematic::SchDirective;
use uuid::Uuid;

use super::Frame;
use super::notes::hex;
use crate::report::Report;

const OUTLINE_BOUNDING_BOX: &str = "blanket outline that is not a rectangle imported as its \
     bounding box";
const STYLE_NOT_CARRIED: &str =
    "blanket imported without its outline colour, fill, line style or collapsed state";
const NO_OUTLINE: &str = "blanket with no outline vertices not imported";

/// How near an outline a point must be to lie on it, in mils.
pub(super) const ON_OUTLINE_MILS: f64 = 0.01;

/// A blanket of the sheet, kept with its source outline so a parameter set
/// on its edge can give it a class.
pub(super) struct Placed<'a> {
    pub(super) source: &'a Blanket,
    pub(super) directive: SchDirective,
}

/// The blankets of `blankets` as directives; one with no vertices is
/// reported and left out.
pub(super) fn convert_blankets<'a>(
    blankets: &'a [Blanket],
    frame: &Frame,
    report: &mut Report,
) -> Vec<Placed<'a>> {
    let mut out = Vec::new();
    for b in blankets {
        if b.outline.is_empty() {
            report.warn_detail("sch.blanket_no_outline", NO_OUTLINE, serde_json::json!({}));
            continue;
        }
        let (low, high) = bounds(&b.outline);
        if !is_rectangle(&b.outline, low, high) {
            let detail = serde_json::json!({ "vertices": b.outline.len() });
            report.warn_detail("sch.blanket_bounding_box", OUTLINE_BOUNDING_BOX, detail);
        }
        let detail = serde_json::json!({
            "color": hex(b.color),
            "fill": hex(b.area_color),
            "line_style": b.line_style,
            "collapsed": b.collapsed,
        });
        report.warn_detail("sch.blanket_style_not_carried", STYLE_NOT_CARRIED, detail);
        let directive = SchDirective::Blanket {
            uuid: Uuid::new_v4(),
            start: frame.world(Pt::new(low.x, high.y)),
            end: frame.world(Pt::new(high.x, low.y)),
            net_class: None,
            erc_exclusions: Vec::new(),
            track_width: None,
            pour: Default::default(),
            include_edge_nets: false,
            board_pour: None,
            display: Default::default(),
            color: None,
            fill: None,
            line_style: None,
        };
        out.push(Placed {
            source: b,
            directive,
        });
    }
    out
}

fn bounds(points: &[Pt]) -> (Pt, Pt) {
    let fold = |f: fn(f64, f64) -> f64, init: f64, x: bool| {
        points
            .iter()
            .map(|p| if x { p.x } else { p.y })
            .fold(init, f)
    };
    (
        Pt::new(
            fold(f64::min, f64::INFINITY, true),
            fold(f64::min, f64::INFINITY, false),
        ),
        Pt::new(
            fold(f64::max, f64::NEG_INFINITY, true),
            fold(f64::max, f64::NEG_INFINITY, false),
        ),
    )
}

/// Whether the closed outline is its bounding box: four distinct corners
/// of it, in either turning order, with no other vertex.
fn is_rectangle(outline: &[Pt], low: Pt, high: Pt) -> bool {
    let mut corners: Vec<Pt> = outline.to_vec();
    corners.dedup();
    if corners.len() > 1 && corners.first() == corners.last() {
        corners.pop();
    }
    if corners.len() != 4 || low.x == high.x || low.y == high.y {
        return false;
    }
    let corner = |p: &Pt| (p.x == low.x || p.x == high.x) && (p.y == low.y || p.y == high.y);
    // Each edge runs along one axis, so the four corners are all different.
    let axis = |a: &Pt, b: &Pt| (a.x == b.x) != (a.y == b.y);
    corners.iter().all(corner) && (0..4).all(|i| axis(&corners[i], &corners[(i + 1) % 4]))
}

/// Whether `p` lies on the closed outline, on a vertex or an edge.
pub(super) fn on_outline(outline: &[Pt], p: Pt) -> bool {
    let n = outline.len();
    (0..n).any(|i| distance(p, outline[i], outline[(i + 1) % n]) <= ON_OUTLINE_MILS)
}

fn distance(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - (a.x + t * dx)).hypot(p.y - (a.y + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blanket(outline: &[(f64, f64)]) -> Blanket {
        Blanket {
            outline: outline.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
            area_color: 0xFF_FFFF,
            line_style: 1,
            ..Default::default()
        }
    }

    fn codes(report: &Report) -> Vec<&'static str> {
        report.items().iter().map(|i| i.code).collect()
    }

    const SQUARE: [(f64, f64); 4] = [
        (100.0, 100.0),
        (500.0, 100.0),
        (500.0, 400.0),
        (100.0, 400.0),
    ];

    /// #78: a rectangular blanket maps exactly: its top-left and
    /// bottom-right on the Y-down sheet; only its style is reported.
    #[test]
    fn a_rectangular_blanket_maps_exactly() {
        let frame = Frame { height: 1000.0 };
        let mut report = Report::default();
        let source = [blanket(&SQUARE)];
        let placed = convert_blankets(&source, &frame, &mut report);
        let [b] = placed.as_slice() else { panic!() };
        let SchDirective::Blanket { start, end, .. } = &b.directive else {
            panic!("{:?}", b.directive)
        };
        assert_eq!((start.x, start.y), (2.54, 15.24));
        assert_eq!((end.x, end.y), (12.7, 22.86));
        assert_eq!(codes(&report), ["sch.blanket_style_not_carried"]);
    }

    /// An L-shaped outline is its bounding box, reported; one with no
    /// vertices is reported and left out.
    #[test]
    fn other_outlines_are_boxed_or_left_out() {
        let l = [
            (100.0, 100.0),
            (500.0, 100.0),
            (500.0, 200.0),
            (300.0, 200.0),
            (300.0, 400.0),
            (100.0, 400.0),
        ];
        let mut report = Report::default();
        let source = [blanket(&l), blanket(&[])];
        let placed = convert_blankets(&source, &Frame { height: 1000.0 }, &mut report);
        assert_eq!(placed.len(), 1);
        assert_eq!(
            codes(&report),
            [
                "sch.blanket_bounding_box",
                "sch.blanket_style_not_carried",
                "sch.blanket_no_outline"
            ]
        );
    }

    #[test]
    fn rectangles_and_points_on_outlines() {
        let pts: Vec<Pt> = SQUARE.iter().map(|&(x, y)| Pt::new(x, y)).collect();
        let (low, high) = bounds(&pts);
        assert!(is_rectangle(&pts, low, high));
        let diamond = [(0.0, 1.0), (1.0, 0.0), (2.0, 1.0), (1.0, 2.0)].map(|(x, y)| Pt::new(x, y));
        let (low, high) = bounds(&diamond);
        assert!(!is_rectangle(&diamond, low, high));
        assert!(on_outline(&pts, Pt::new(300.0, 100.0)));
        assert!(on_outline(&pts, Pt::new(100.0, 400.0)));
        assert!(!on_outline(&pts, Pt::new(300.0, 300.0)));
    }
}
