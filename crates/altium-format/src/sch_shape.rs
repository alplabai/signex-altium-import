//! Body graphics records of a schematic: lines, polygons, arcs, labels and
//! text frames, lifted into [`Shape`].

use crate::params::Params;
use crate::sch::{Shape, Text, kind, loc, points};

/// Line width codes: smallest, small, medium, large.
fn line_width(p: &Params) -> f64 {
    match p.i64("LineWidth").unwrap_or(0) {
        0 => 0.0,
        1 => 10.0,
        2 => 30.0,
        _ => 50.0,
    }
}

pub(crate) fn shape(rec: i64, p: &Params) -> Option<Shape> {
    let w = line_width(p);
    let filled = p.bool("IsSolid");
    Some(match rec {
        kind::LINE => Shape::Line {
            a: loc(p, "Location"),
            b: loc(p, "Corner"),
            width: w,
        },
        kind::POLYLINE => Shape::Polyline {
            points: points(p),
            width: w,
        },
        kind::POLYGON => Shape::Polygon {
            points: points(p),
            width: w,
            filled,
        },
        kind::RECTANGLE => Shape::Rectangle {
            a: loc(p, "Location"),
            b: loc(p, "Corner"),
            width: w,
            filled,
        },
        kind::ROUND_RECT => Shape::RoundRect {
            a: loc(p, "Location"),
            b: loc(p, "Corner"),
            rx: p.sch_mils("CornerXRadius"),
            ry: p.sch_mils("CornerYRadius"),
            width: w,
            filled,
        },
        kind::ARC | kind::ELLIPTICAL_ARC | kind::PIE => Shape::Arc {
            center: loc(p, "Location"),
            radius: p.sch_mils("Radius"),
            start: p.f64_or("StartAngle", 0.0),
            end: p.f64_or("EndAngle", 360.0),
            width: w,
        },
        kind::ELLIPSE => {
            let rx = p.sch_mils("Radius");
            let ry = if p.get("SecondaryRadius").is_some() {
                p.sch_mils("SecondaryRadius")
            } else {
                rx
            };
            Shape::Ellipse {
                center: loc(p, "Location"),
                rx,
                ry,
                width: w,
                filled,
            }
        }
        kind::BEZIER => Shape::Bezier {
            points: points(p),
            width: w,
        },
        kind::LABEL => Shape::Label(Text::from_params(p)),
        kind::TEXT_FRAME => Shape::TextFrame {
            a: loc(p, "Location"),
            b: loc(p, "Corner"),
            text: p.string("Text").replace("~1", "\n"),
            filled,
            font_id: p.i64("FontID").unwrap_or(1),
        },
        _ => return None,
    })
}
