//! Library symbol graphics: the shapes of a part, in its library frame.

use super::*;

pub(super) fn fill(filled: bool) -> FillType {
    if filled {
        FillType::Background
    } else {
        FillType::None
    }
}

/// Three points on an arc: start, middle, end (CCW from `start` to `end`).
pub(super) fn arc_points(center: Pt, radius: f64, start: f64, end: f64) -> (Pt, Pt, Pt) {
    let mut sweep = (end - start).rem_euclid(360.0);
    if sweep < 1e-9 {
        sweep = 360.0;
    }
    let at = |a: f64| {
        let r = a.to_radians();
        Pt::new(center.x + radius * r.cos(), center.y + radius * r.sin())
    };
    (at(start), at(start + sweep / 2.0), at(start + sweep))
}

pub(super) fn is_full_circle(start: f64, end: f64) -> bool {
    let sweep = (end - start).rem_euclid(360.0);
    sweep < 1e-6 || (sweep - 360.0).abs() < 1e-6
}

pub(super) fn ellipse_points(center: Pt, rx: f64, ry: f64) -> Vec<Pt> {
    (0..=32)
        .map(|i| {
            let a = f64::from(i) / 32.0 * std::f64::consts::TAU;
            Pt::new(center.x + rx * a.cos(), center.y + ry * a.sin())
        })
        .collect()
}

pub(super) fn closed(mut pts: Vec<Pt>) -> Vec<Pt> {
    if let (Some(a), Some(b)) = (pts.first().copied(), pts.last().copied())
        && a != b
    {
        pts.push(a);
    }
    pts
}

pub(super) fn lib_graphic(
    shape: &Shape,
    place: &Placement,
    setup: &altium_format::sch::SheetSetup,
    report: &mut Report,
) -> Vec<Graphic> {
    let l = |p: Pt| lib_pt(place.local(p));
    let poly = |pts: &[Pt]| pts.iter().map(|p| l(*p)).collect::<Vec<_>>();
    vec![match shape {
        Shape::Line { a, b, width } => Graphic::Polyline {
            points: vec![l(*a), l(*b)],
            width: mm(*width),
            fill: FillType::None,
        },
        Shape::Polyline { points, width } => Graphic::Polyline {
            points: poly(points),
            width: mm(*width),
            fill: FillType::None,
        },
        Shape::Polygon {
            points,
            width,
            filled,
        } => Graphic::Polyline {
            points: poly(&closed(points.clone())),
            width: mm(*width),
            fill: fill(*filled),
        },
        Shape::Rectangle {
            a,
            b,
            width,
            filled,
        } => Graphic::Rectangle {
            start: l(*a),
            end: l(*b),
            width: mm(*width),
            fill: fill(*filled),
        },
        Shape::RoundRect {
            a,
            b,
            width,
            filled,
            ..
        } => {
            report.warn(
                "sch.rounded_rect_square",
                "rounded rectangle imported with square corners",
            );
            Graphic::Rectangle {
                start: l(*a),
                end: l(*b),
                width: mm(*width),
                fill: fill(*filled),
            }
        }
        Shape::Arc {
            center,
            radius,
            start,
            end,
            width,
        } => {
            if is_full_circle(*start, *end) {
                Graphic::Circle {
                    center: l(*center),
                    radius: mm(*radius),
                    width: mm(*width),
                    fill: FillType::None,
                }
            } else {
                let (s, m, e) = arc_points(*center, *radius, *start, *end);
                Graphic::Arc {
                    start: l(s),
                    mid: l(m),
                    end: l(e),
                    width: mm(*width),
                    fill: FillType::None,
                }
            }
        }
        Shape::Ellipse {
            center,
            rx,
            ry,
            width,
            filled,
        } => {
            if (rx - ry).abs() < 1e-6 {
                Graphic::Circle {
                    center: l(*center),
                    radius: mm(*rx),
                    width: mm(*width),
                    fill: fill(*filled),
                }
            } else {
                Graphic::Polyline {
                    points: poly(&ellipse_points(*center, *rx, *ry)),
                    width: mm(*width),
                    fill: fill(*filled),
                }
            }
        }
        Shape::Bezier { points, width } => Graphic::Bezier {
            points: poly(points),
            width: mm(*width),
            fill: FillType::None,
        },
        Shape::Label(t) => {
            let turn = placement(place.quarter_turns, place.mirrored);
            let (rotation, h, v) = sheet_text::on_part(t, turn);
            // A body text holds its family, bold and italic (#135); what it
            // loses is reported once per library body (#106, sch.rs).
            let font = setup.font(t.font_id);
            Graphic::Text {
                text: t.text.clone(),
                position: l(t.location),
                rotation,
                font_size: setup.font_size(t.font_id) * MM_PER_PT,
                bold: font.is_some_and(|f| f.bold),
                italic: font.is_some_and(|f| f.italic),
                font_family: sheet_text::family(setup, t.font_id),
                justify_h: h,
                justify_v: v,
            }
        }
        Shape::TextFrame {
            a,
            b,
            text,
            filled,
            font_id,
        } => {
            let (la, lb) = (l(*a), l(*b));
            let font = setup.font(*font_id);
            Graphic::TextBox {
                text: text.clone(),
                position: Point::new(la.x.min(lb.x), la.y.max(lb.y)),
                rotation: 0.0,
                size: Point::new((lb.x - la.x).abs(), (lb.y - la.y).abs()),
                font_size: setup.font_size(*font_id) * MM_PER_PT,
                bold: font.is_some_and(|f| f.bold),
                italic: font.is_some_and(|f| f.italic),
                width: 0.0,
                fill: fill(*filled),
            }
        }
    }]
}
