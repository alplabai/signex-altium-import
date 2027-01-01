//! The symbol side of [`super`]: schematic library components to Signex
//! symbols, with their pins and graphics.

use super::*;
use crate::sheet_text::{self, Holds};
use altium_format::sch::SheetSetup;

/// Fill colour for solid symbol bodies (Signex's default body fill).
const BODY_FILL: [u8; 4] = [255, 255, 176, 255];

/// Every symbol of a schematic library, in library order, in one file. Its
/// images are reported as not imported: this caller writes no image files
/// ([`symbol_file_with_images`]).
pub fn symbol_file(lib: &SchLib, name: &str, report: &mut Report) -> SymbolFile {
    let mut names = ImageNames::default();
    let mut pictures = Pictures::new(&mut names, false);
    symbol_file_of(lib, name, &mut pictures, report)
}

/// [`symbol_file`] with its symbols' pictures (#108), and the image files
/// they name, each to be written at its `path` under the library's folder
/// (`assets/images/<hash>.<ext>`, as a Signex library stores them).
pub fn symbol_file_with_images(
    lib: &SchLib,
    name: &str,
    report: &mut Report,
) -> (SymbolFile, Vec<ImageAsset>) {
    let mut names = ImageNames::default();
    let mut pictures = Pictures::new(&mut names, true);
    let file = symbol_file_of(lib, name, &mut pictures, report);
    (file, pictures.into_assets())
}

fn symbol_file_of(
    lib: &SchLib,
    name: &str,
    pictures: &mut Pictures,
    report: &mut Report,
) -> SymbolFile {
    let from = report.items().len();
    let mut symbols = lib
        .components
        .iter()
        .map(|c| symbol(c, &lib.setup, &mut *pictures, &mut *report));
    let first = symbols
        .next()
        .unwrap_or_else(|| Symbol::empty(name.to_string()));
    let mut file = SymbolFile::from_symbol(first);
    file.symbols.extend(symbols);
    file.display_name = name.to_string();
    // One "no value yet" line for the library, naming its symbols (#100).
    crate::refs::merge_value_unset(
        report,
        from,
        "symbol.comment_value_unset",
        "symbol",
        "symbols",
    );
    merge_placement_not_carried(report, from);
    file
}

/// Every symbol of a schematic library with the ids the caller chose (one
/// per component). Report items name `<library>:<symbol>` and carry the id.
/// This caller writes no image files: the symbols' images are reported as
/// not imported ([`symbols_scoped_with`] keeps them).
pub fn symbols_scoped(
    lib: &SchLib,
    library: &str,
    ids: &[uuid::Uuid],
    report: &mut Report,
) -> Vec<Symbol> {
    let mut names = ImageNames::default();
    let mut pictures = Pictures::new(&mut names, false);
    symbols_scoped_with(lib, library, ids, &mut pictures, report)
}

/// [`symbols_scoped`] with the symbols' pictures kept in `pictures`, whose
/// files the caller writes (#141).
pub(crate) fn symbols_scoped_with(
    lib: &SchLib,
    library: &str,
    ids: &[uuid::Uuid],
    pictures: &mut Pictures,
    report: &mut Report,
) -> Vec<Symbol> {
    // Rows are this library's own: another library's row 0 is not this one.
    pictures.next_document();
    let from = report.items().len();
    let out = lib
        .components
        .iter()
        .zip(ids)
        .map(|(c, id)| {
            report.set_scope_with_id(format!("{library}:{}", c.lib_reference), id);
            let mut s = symbol(c, &lib.setup, &mut *pictures, report);
            s.uuid = *id;
            s
        })
        .collect();
    report.set_scope("");
    // One "no value yet" line for the library; each symbol's scope and id
    // stay in its detail (#100).
    crate::refs::merge_value_unset(
        report,
        from,
        "symbol.comment_value_unset",
        "symbol",
        "symbols",
    );
    // The merged line is the library's, not its first symbol's.
    report.rescope_since(from, "symbol.comment_value_unset", library);
    merge_placement_not_carried(report, from);
    report.rescope_since(from, PLACEMENT_NOT_CARRIED, library);
    out
}

/// Pin and pad text goes into TSV cells; clean it (`text.rs`).
fn sanitize_symbol(s: &mut Symbol, report: &mut Report) {
    let mut changed = false;
    let mut fix = |t: &mut String| {
        let (c, ch) = crate::text::cell_safe(t);
        *t = c;
        changed |= ch;
    };
    for p in &mut s.pins {
        fix(&mut p.number);
        fix(&mut p.name);
        fix(&mut p.description);
        for f in &mut p.function {
            fix(f);
        }
    }
    if changed {
        report.warn(
            "symbol.text_sanitized",
            "control characters or a triple apostrophe in a pin text replaced",
        );
    }
}

fn symbol(
    c: &Component,
    setup: &SheetSetup,
    pictures: &mut Pictures,
    report: &mut Report,
) -> Symbol {
    let resolve = |text: &str, report: &mut Report| {
        resolve_in_library(text, c, "symbol.reference_unresolved", report)
    };
    // Notes, parameter sets and blankets in a symbol (#78), and parameters
    // of another record: not imported.
    for (kind, n) in &c.skipped {
        let detail = serde_json::json!({ "record": kind });
        for _ in 0..*n {
            let message = format!("symbol record type {kind} not imported");
            report.warn_detail("symbol.record_dropped", message, detail.clone());
        }
    }
    let mut s = Symbol::empty(c.lib_reference.clone());
    s.description = c.description.clone();
    s.part_count = u8::try_from(c.part_count).unwrap_or(u8::MAX).max(1);
    if let Some(d) = &c.designator {
        if !d.text.is_empty() {
            s.designator = d.text.clone();
        }
        s.designator_pos = Some(xy(d.location));
    }
    if let Some(p) = c
        .parameters
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("Comment"))
    {
        // A Comment of `=Value` with no Value keeps the default, as an empty one.
        if !p.text.text.is_empty() && !comment_unset_in_library(&p.text.text, c, report) {
            s.comment = resolve(&p.text.text, report);
        }
        s.comment_pos = Some(xy(p.text.location));
    }
    let mut params = ParamMap::new();
    for p in &c.parameters {
        if p.name.eq_ignore_ascii_case("Comment") || p.text.text.is_empty() || p.text.text == "*" {
            continue;
        }
        let text = resolve(&p.text.text, report);
        if text.is_empty() || text == "*" {
            continue;
        }
        params.insert(p.name.clone(), ParamValue::Text(text));
    }
    if let Some(fp) = c.footprint() {
        params.insert("Footprint".into(), ParamValue::Text(fp.to_string()));
    }
    s.schematic_params = params;

    // Display modes become body styles: mode 0 is the normal body, mode 1
    // the alternate (De Morgan) body, an item for no particular mode (-1)
    // belongs to both. Further modes have no Signex body.
    let write = |p: &APin, report: &mut Report| {
        let style = body_style(p.display_mode);
        if style.is_none() {
            dropped_mode(p.display_mode, "pin", report);
        }
        style.map(|style| pin(p, style, report))
    };
    s.pins = crate::pin_numbers::library_pins(c, write, report);
    for (part, mode, shape) in &c.shapes {
        match body_style(*mode) {
            Some(style) => {
                let shape = resolve_shape(shape, |t| resolve(t, report));
                let mut gs = graphics(&shape, part_of(*part), setup, report);
                for g in &mut gs {
                    g.body_style = style;
                }
                s.graphics.extend(gs);
            }
            None => dropped_mode(*mode, "graphic", report),
        }
    }
    s.graphics.extend(symbol_pictures(c, pictures, report));
    sanitize_symbol(&mut s, report);
    s
}

/// The pictures of a library symbol's images (#108), in its frame (mm, y
/// up), each in its unit and body. A picture turns with the placed part;
/// a turn of its own is reported.
fn symbol_pictures(
    c: &Component,
    pictures: &mut Pictures,
    report: &mut Report,
) -> Vec<SymbolGraphic> {
    let mut out = Vec::new();
    for image in &c.images {
        let Some(style) = body_style(image.display_mode) else {
            dropped_mode(image.display_mode, "image", report);
            continue;
        };
        let name = shown_name(&image.file_name);
        let symbol = c.lib_reference.as_str();
        let detail = serde_json::json!({ "file": name, "symbol": symbol });
        let turn = (image.orientation.rem_euclid(4) != 0 || image.rotation != 0.0).then(|| {
            (
                format!(
                    "image {name} in symbol {symbol} turns with the part only: its own turn is not kept"
                ),
                serde_json::json!({
                    "file": name,
                    "symbol": symbol,
                    "orientation": image.orientation,
                    "rotation": image.rotation,
                }),
            )
        });
        let Some(ready) = pictures.ready(image, PathKind::Symbol, &detail, turn, report) else {
            continue;
        };
        let part = part_of(image.part);
        let corners = (image.location, image.corner);
        let picture = symbol_picture(image, corners, (u32::from(part), style), ready);
        out.push(SymbolGraphic {
            kind: SymbolGraphicKind::Image(picture),
            stroke_width: 0.0,
            fill: None,
            part_number: part,
            body_style: style,
            unfilled: false,
        });
    }
    out
}

/// The Signex body style of an Altium display mode; `None` for a mode
/// Signex has no body for.
fn body_style(mode: i32) -> Option<u8> {
    match mode {
        m if m < 0 => Some(0),
        0 => Some(1),
        1 => Some(2),
        _ => None,
    }
}

fn dropped_mode(mode: i32, what: &str, report: &mut Report) {
    report.warn_detail(
        "symbol.display_mode_dropped",
        format!("{what} of display mode {mode} not imported: Signex has two bodies"),
        serde_json::json!({ "display_mode": mode }),
    );
}

/// Altium part -1 / 0 (every part) -> Signex unit 0 (shared).
fn part_of(part: i32) -> u8 {
    u8::try_from(part).ok().filter(|&p| p > 0).unwrap_or(0)
}

fn xy(p: Pt) -> [f64; 2] {
    [mm(p.x), mm(p.y)]
}

fn pin(p: &APin, body_style: u8, report: &mut Report) -> SymbolPin {
    let mut pin = SymbolPin::new(p.designator.clone(), crate::overline::name(&p.name));
    pin.body_style = body_style;
    pin.electrical = match p.electrical {
        Electrical::Input => PinDirection::Input,
        Electrical::InputOutput => PinDirection::Bidirectional,
        Electrical::Output => PinDirection::Output,
        Electrical::OpenCollector => PinDirection::OpenDrainLow,
        Electrical::Passive => PinDirection::Passive,
        Electrical::HiZ => PinDirection::ThreeStatable,
        Electrical::OpenEmitter => PinDirection::OpenDrainHigh,
        Electrical::Power => PinDirection::PowerInput,
    };
    // Signex: position at the electrical end, orientation toward the body.
    pin.position = xy(p.hot_end());
    pin.orientation = match (p.rotation + 2) & 3 {
        0 => PinOrientation::Right,
        1 => PinOrientation::Up,
        2 => PinOrientation::Left,
        _ => PinOrientation::Down,
    };
    pin.length = mm(p.length);
    pin.description = p.description.clone();
    pin.hidden = p.hidden;
    pin.name_visible = p.show_name;
    pin.designator_visible = p.show_designator;
    pin.part_number = part_of(p.owner_part_id);
    // Schematic placement reads only the outside-edge column. A dot takes
    // it; a clock beside a dot goes to the inside-edge column, kept in the
    // file though placement shows the dot. A clock alone is outside.
    let inner = edge_symbol(p.symbols.inner_edge, "inner_edge", report);
    let outer = edge_symbol(p.symbols.outer_edge, "outer_edge", report);
    if outer != PinSymbolKind::None && inner != PinSymbolKind::None {
        pin.outside_edge_symbol = outer;
        pin.inside_edge_symbol = inner;
        report.warn_detail(
            "symbol.pin_decoration_merged",
            format!(
                "pin {} has an inner and an outer edge symbol; both are kept, placement shows the outer",
                p.designator
            ),
            serde_json::json!({ "pin": p.designator }),
        );
    } else {
        pin.outside_edge_symbol = if outer != PinSymbolKind::None {
            outer
        } else {
            inner
        };
    }
    for (code, slot) in [(p.symbols.inside, "inside"), (p.symbols.outside, "outside")] {
        if code != 0 {
            report.warn_detail(
                "symbol.pin_ieee_unmapped",
                format!("pin IEEE symbol code {code} ({slot}) not mapped"),
                serde_json::json!({ "ieee_code": code, "slot": slot }),
            );
        }
    }
    pin
}

/// The edge codes the samples confirm; anything else is reported.
fn edge_symbol(code: u8, slot: &str, report: &mut Report) -> PinSymbolKind {
    match code {
        0 => PinSymbolKind::None,
        PinSymbols::DOT => PinSymbolKind::Dot,
        PinSymbols::CLOCK => PinSymbolKind::ClockEdge,
        other => {
            report.warn_detail(
                "symbol.pin_ieee_unmapped",
                format!("pin IEEE symbol code {other} ({slot}) not mapped"),
                serde_json::json!({ "ieee_code": other, "slot": slot }),
            );
            PinSymbolKind::None
        }
    }
}

/// The code of a library text whose orientation or justification Signex
/// does not keep (#178).
const PLACEMENT_NOT_CARRIED: &str = "symbol.text_placement_not_carried";

/// Reports visible symbol text `t` when it is turned or justified other
/// than left-bottom: a Signex symbol text holds neither, so it is drawn
/// unturned from its location. Merged to one line per library by
/// [`merge_placement_not_carried`].
fn placement_not_carried(t: &altium_format::sch::Text, report: &mut Report) {
    if t.orientation == 0 && t.justification.0 == 0 {
        return;
    }
    report.warn_detail(
        PLACEMENT_NOT_CARRIED,
        "a symbol text keeps no orientation or justification",
        serde_json::json!({
            "text": t.text,
            "orientation": t.orientation,
            "justification": t.justification.0,
        }),
    );
}

/// One line for the library's texts [`placement_not_carried`] reported
/// after the first `from` items, counting the turned and the justified
/// ones (a text may be both).
fn merge_placement_not_carried(report: &mut Report, from: usize) {
    report.collapse(
        from,
        PLACEMENT_NOT_CARRIED,
        |_| Some(String::new()),
        |group| {
            let count = |key: &str| (group.iter()).filter(|i| i.detail[key] != 0).count();
            let (turned, justified) = (count("orientation"), count("justification"));
            let message = format!(
                "{} symbol text(s) keep no orientation or justification and are drawn \
                 unturned from their location ({turned} turned, {justified} justified \
                 other than left-bottom)",
                group.len()
            );
            let detail = serde_json::json!({
                "texts": group.len(),
                "turned": turned,
                "justified": justified,
            });
            (message, detail)
        },
    );
}

fn line(a: Pt, b: Pt) -> SymbolGraphicKind {
    SymbolGraphicKind::Line {
        from: xy(a),
        to: xy(b),
    }
}

/// The graphics of one body shape; a text takes the family and size of its
/// font in the library's font table `setup` (#174).
fn graphics(
    shape: &Shape,
    part_number: u8,
    setup: &SheetSetup,
    report: &mut Report,
) -> Vec<SymbolGraphic> {
    let g = |kind, width: f64, filled: bool| SymbolGraphic {
        body_style: 1,
        kind,
        stroke_width: mm(width),
        fill: filled.then_some(BODY_FILL),
        part_number,
        unfilled: false,
    };
    let lines = |pts: &[Pt], width: f64| -> Vec<SymbolGraphic> {
        pts.windows(2)
            .map(|w| g(line(w[0], w[1]), width, false))
            .collect()
    };
    match shape {
        Shape::Line { a, b, width } => vec![g(line(*a, *b), *width, false)],
        Shape::Polyline { points, width } => lines(points, *width),
        // A cubic Bezier is four points; a longer run of 3n+1 points is n
        // curves joined end to end.
        Shape::Bezier { points, width } if points.len() >= 4 && (points.len() - 1) % 3 == 0 => {
            points
                .windows(4)
                .step_by(3)
                .map(|w| {
                    g(
                        SymbolGraphicKind::Bezier {
                            points: [xy(w[0]), xy(w[1]), xy(w[2]), xy(w[3])],
                        },
                        *width,
                        false,
                    )
                })
                .collect()
        }
        Shape::Bezier { points, width } => {
            report.warn(
                "symbol.bezier_polygon",
                "symbol bezier that is not a run of cubic curves imported as its control polygon",
            );
            lines(points, *width)
        }
        Shape::Polygon {
            points,
            width,
            filled,
        } => vec![g(
            SymbolGraphicKind::Polygon {
                vertices: points.iter().map(|p| xy(*p)).collect(),
            },
            *width,
            *filled,
        )],
        Shape::Rectangle {
            a,
            b,
            width,
            filled,
        } => vec![g(
            SymbolGraphicKind::Rectangle {
                from: xy(*a),
                to: xy(*b),
            },
            *width,
            *filled,
        )],
        Shape::RoundRect {
            a,
            b,
            rx,
            ry,
            width,
            filled,
        } => {
            if (rx - ry).abs() > 1e-6 {
                report.warn(
                    "symbol.rounded_rect_radius",
                    "rounded rectangle with different corner radii imported with the smaller one",
                );
            }
            vec![g(
                SymbolGraphicKind::RoundRectangle {
                    from: xy(*a),
                    to: xy(*b),
                    corner_radius: mm(rx.min(*ry)),
                },
                *width,
                *filled,
            )]
        }
        Shape::Arc {
            center,
            radius,
            start,
            end,
            width,
        } => {
            let kind = if is_full(*start, *end) {
                SymbolGraphicKind::Circle {
                    center: xy(*center),
                    radius: mm(*radius),
                }
            } else {
                SymbolGraphicKind::Arc {
                    center: xy(*center),
                    radius: mm(*radius),
                    start_deg: deg(*start),
                    end_deg: deg(*end),
                }
            };
            vec![g(kind, *width, false)]
        }
        Shape::Ellipse {
            center,
            rx,
            ry,
            width,
            filled,
        } => {
            if (rx - ry).abs() < 1e-6 {
                vec![g(
                    SymbolGraphicKind::Circle {
                        center: xy(*center),
                        radius: mm(*rx),
                    },
                    *width,
                    *filled,
                )]
            } else {
                let vertices = (0..32)
                    .map(|i| {
                        let a = f64::from(i) / 32.0 * std::f64::consts::TAU;
                        xy(Pt::new(center.x + rx * a.cos(), center.y + ry * a.sin()))
                    })
                    .collect();
                vec![g(SymbolGraphicKind::Polygon { vertices }, *width, *filled)]
            }
        }
        Shape::Label(t) => {
            if !t.hidden {
                let what = ("symbol text", t.text.as_str());
                sheet_text::report_style(setup, t.font_id, Holds::Family, what, report);
                placement_not_carried(t, report);
            }
            vec![g(
                SymbolGraphicKind::Text {
                    position: xy(t.location),
                    content: t.text.clone(),
                    size: setup.font_size(t.font_id) * MM_PER_PT,
                    font_family: sheet_text::family(setup, t.font_id),
                },
                0.0,
                false,
            )]
        }
        Shape::TextFrame {
            a,
            b,
            text,
            font_id,
            ..
        } => {
            let what = ("symbol text frame", text.as_str());
            sheet_text::report_style(setup, *font_id, Holds::Family, what, report);
            vec![g(
                SymbolGraphicKind::Text {
                    position: xy(Pt::new(a.x.min(b.x), a.y.max(b.y))),
                    content: text.clone(),
                    size: setup.font_size(*font_id) * MM_PER_PT,
                    font_family: sheet_text::family(setup, *font_id),
                },
                0.0,
                false,
            )]
        }
    }
}

// ---------------------------------------------------------------------------
// Footprints
// ---------------------------------------------------------------------------
