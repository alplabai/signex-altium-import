//! Sheet symbols as child sheets, sheet file names, and the drawings of a
//! sheet.

use super::graphics::{arc_points, closed, ellipse_points, fill, is_full_circle};
use super::*;

/// The child sheet of sheet symbol `s`; its name, file name and entries keep
/// their fonts from `setup` (#135).
pub(super) fn child_sheet(
    s: &SheetSymbol,
    frame: &Frame,
    opts: &SchOptions,
    setup: &altium_format::sch::SheetSetup,
) -> ChildSheet {
    let top_left = frame.world(s.location);
    let size = (mm(s.size.x), mm(s.size.y));
    let filename = opts
        .sheet_files
        .get(&base_name(&s.file_name).to_ascii_lowercase())
        .cloned()
        .unwrap_or_else(|| snx_sheet_name(&s.file_name));
    let pins = s
        .entries
        .iter()
        .map(|e| {
            let d = mm(e.distance);
            let (position, rotation) = match e.side {
                1 => (Point::new(top_left.x + size.0, top_left.y + d), 180.0),
                2 => (Point::new(top_left.x + d, top_left.y), 270.0),
                3 => (Point::new(top_left.x + d, top_left.y + size.1), 90.0),
                _ => (Point::new(top_left.x, top_left.y + d), 0.0),
            };
            SheetPin {
                uuid: Uuid::new_v4(),
                name: overline::name(&e.name),
                direction: io_direction(e.io_type).into(),
                position,
                rotation,
                auto_generated: false,
                user_moved: true,
                font: sheet_text::sheet_font(setup, e.font_id),
            }
        })
        .collect();
    ChildSheet {
        uuid: Uuid::new_v4(),
        name: child_sheet_name(s),
        filename,
        position: top_left,
        size,
        stroke_width: 0.0,
        fill: FillType::None,
        stroke_color: None,
        fill_color: None,
        fields_autoplaced: false,
        pins,
        instances: Vec::new(),
        library_sheet: None,
        name_font: sheet_text::sheet_font(setup, s.name_font_id),
        filename_font: sheet_text::sheet_font(setup, s.file_name_font_id),
    }
}

/// The name a sheet symbol's child sheet is written with: its sheet name,
/// else its file's stem. Signex reads a `Repeat(...)` form in it.
pub(crate) fn child_sheet_name(s: &SheetSymbol) -> String {
    if s.name.is_empty() {
        stem(&s.file_name)
    } else {
        s.name.clone()
    }
}

/// `Sub\Power.SchDoc` -> `Power.SchDoc`.
pub fn base_name(altium_path: &str) -> &str {
    altium_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(altium_path)
}

fn stem(file: &str) -> String {
    std::path::Path::new(&file.replace('\\', "/"))
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file)
        .to_string()
}

/// `Power\Supply.SchDoc` -> `Supply.snxsch`.
pub fn snx_sheet_name(file: &str) -> String {
    format!("{}.snxsch", stem(file))
}

pub(super) fn sheet_shape(
    shape: &Shape,
    frame: &Frame,
    setup: &altium_format::sch::SheetSetup,
    params: &Params,
    sheet: &mut SchematicSheet,
    report: &mut Report,
) {
    let shape = resolve_shape(shape, |t| params.resolve(t, None, report));
    let shape: &Shape = &shape;
    let w = |p: Pt| frame.world(p);
    let poly = |pts: &[Pt]| pts.iter().map(|p| w(*p)).collect::<Vec<_>>();
    let id = Uuid::new_v4;
    let drawing = match shape {
        Shape::Line { a, b, width } => SchDrawing::Line {
            locked: false,
            uuid: id(),
            start: w(*a),
            end: w(*b),
            width: mm(*width),
            stroke_color: None,
        },
        Shape::Polyline { points, width } | Shape::Bezier { points, width } => {
            if matches!(shape, Shape::Bezier { .. }) {
                report.warn(
                    "sch.bezier_polygon",
                    "sheet bezier imported as its control polygon",
                );
            }
            SchDrawing::Polyline {
                locked: false,
                uuid: id(),
                points: poly(points),
                width: mm(*width),
                fill: FillType::None,
                stroke_color: None,
            }
        }
        Shape::Polygon {
            points,
            width,
            filled,
        } => SchDrawing::Polyline {
            locked: false,
            uuid: id(),
            points: poly(&closed(points.clone())),
            width: mm(*width),
            fill: fill(*filled),
            stroke_color: None,
        },
        Shape::Rectangle {
            a,
            b,
            width,
            filled,
        }
        | Shape::RoundRect {
            a,
            b,
            width,
            filled,
            ..
        } => SchDrawing::Rect {
            locked: false,
            uuid: id(),
            start: w(*a),
            end: w(*b),
            width: mm(*width),
            fill: fill(*filled),
            stroke_color: None,
        },
        Shape::Arc {
            center,
            radius,
            start,
            end,
            width,
        } => {
            if is_full_circle(*start, *end) {
                SchDrawing::Circle {
                    locked: false,
                    uuid: id(),
                    center: w(*center),
                    radius: mm(*radius),
                    width: mm(*width),
                    fill: FillType::None,
                    stroke_color: None,
                }
            } else {
                let (s, m, e) = arc_points(*center, *radius, *start, *end);
                SchDrawing::Arc {
                    locked: false,
                    uuid: id(),
                    start: w(s),
                    mid: w(m),
                    end: w(e),
                    width: mm(*width),
                    fill: FillType::None,
                    stroke_color: None,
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
                SchDrawing::Circle {
                    locked: false,
                    uuid: id(),
                    center: w(*center),
                    radius: mm(*rx),
                    width: mm(*width),
                    fill: fill(*filled),
                    stroke_color: None,
                }
            } else {
                SchDrawing::Polyline {
                    locked: false,
                    uuid: id(),
                    points: poly(&ellipse_points(*center, *rx, *ry)),
                    width: mm(*width),
                    fill: fill(*filled),
                    stroke_color: None,
                }
            }
        }
        Shape::Label(t) => {
            let (rotation, h, v) = sheet_text::free(&sheet_text::turned_by_font(t, setup));
            let holds = sheet_text::Holds::StyleAndTurn;
            let what = ("text", t.text.as_str());
            sheet_text::report_style(setup, t.font_id, holds, what, report);
            sheet.text_notes.push(TextNote {
                font_family: sheet_text::family(setup, t.font_id),
                style: sheet_text::style(setup, t.font_id),
                locked: false,
                uuid: id(),
                text: t.text.clone(),
                position: w(t.location),
                rotation,
                font_size: setup.font_size(t.font_id) * MM_PER_PT,
                justify_h: h,
                justify_v: v,
                format: Default::default(),
                rich: Default::default(),
                fill: None,
                border_color: None,
                text_color: None,
                author: None,
            });
            return;
        }
        Shape::TextFrame {
            a,
            b,
            text,
            font_id,
            ..
        } => {
            let top_left = Pt::new(a.x.min(b.x), a.y.max(b.y));
            let holds = sheet_text::Holds::Style;
            let what = ("text frame", text.as_str());
            sheet_text::report_style(setup, *font_id, holds, what, report);
            sheet.text_notes.push(TextNote {
                font_family: sheet_text::family(setup, *font_id),
                style: sheet_text::style(setup, *font_id),
                locked: false,
                uuid: id(),
                text: text.clone(),
                position: w(top_left),
                rotation: 0.0,
                font_size: setup.font_size(*font_id) * MM_PER_PT,
                justify_h: HAlign::Left,
                justify_v: VAlign::Top,
                format: Default::default(),
                rich: Default::default(),
                fill: None,
                border_color: None,
                text_color: None,
                author: None,
            });
            return;
        }
    };
    sheet.drawings.push(drawing);
}
