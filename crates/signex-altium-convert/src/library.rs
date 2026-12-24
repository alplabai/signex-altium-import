//! `SchLib` -> `.snxsym`, `PcbLib` -> `.snxfpt`.
//!
//! Frames: Altium library items are local to their origin. Symbols stay
//! Y up (as Signex symbol libraries are); footprints flip to Y down, the
//! footprint editor's frame, so rotations negate. See `docs/CONVERSION.md`.

use altium_format::pcb::{self as apcb, Layer, PadShape as APadShape, PcbLib};
use altium_format::sch::{Component, Electrical, Pin as APin, PinSymbols, Pt, SchLib, Shape};
use signex_library::param::{ParamMap, ParamValue};
use signex_library::primitive::Footprint;
use signex_library::primitive::footprint::{
    Drill, FootprintFile, FpGraphic, FpGraphicKind, LayerId, Pad, PadKind, PadShape, Polygon,
};
use signex_library::primitive::symbol::{
    PinDirection, PinOrientation, PinSymbolKind, Symbol, SymbolFile, SymbolGraphic,
    SymbolGraphicKind, SymbolPin,
};

use crate::footprint_areas::{self, ProveJoin};
use crate::pad_joins::PadJoins;
use crate::pcb::{LayerNames, arc_polyline, is_full};
use crate::refs::{resolve_in_library, resolve_shape};
use crate::report::Report;
use crate::units::{MM_PER_PT, deg, mm};

/// Fill colour for solid symbol bodies (Signex's default body fill).
const BODY_FILL: [u8; 4] = [255, 255, 176, 255];

/// Every symbol of a schematic library, in library order, in one file.
pub fn symbol_file(lib: &SchLib, name: &str, report: &mut Report) -> SymbolFile {
    let mut symbols = lib.components.iter().map(|c| symbol(c, report));
    let first = symbols
        .next()
        .unwrap_or_else(|| Symbol::empty(name.to_string()));
    let mut file = SymbolFile::from_symbol(first);
    file.symbols.extend(symbols);
    file.display_name = name.to_string();
    file
}

/// Every symbol of a schematic library with the ids the caller chose (one
/// per component). Report items name `<library>:<symbol>` and carry the id.
pub fn symbols_scoped(
    lib: &SchLib,
    library: &str,
    ids: &[uuid::Uuid],
    report: &mut Report,
) -> Vec<Symbol> {
    let out = lib
        .components
        .iter()
        .zip(ids)
        .map(|(c, id)| {
            report.set_scope_with_id(format!("{library}:{}", c.lib_reference), id);
            let mut s = symbol(c, report);
            s.uuid = *id;
            s
        })
        .collect();
    report.set_scope("");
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

fn sanitize_footprint(fp: &mut Footprint, report: &mut Report) {
    let mut changed = false;
    for p in &mut fp.pads {
        let (c, ch) = crate::text::cell_safe(&p.number);
        p.number = c;
        changed |= ch;
    }
    if changed {
        report.warn(
            "footprint.text_sanitized",
            "control characters or a triple apostrophe in a pad number replaced",
        );
    }
}

fn symbol(c: &Component, report: &mut Report) -> Symbol {
    let resolve = |text: &str, report: &mut Report| {
        resolve_in_library(text, c, "symbol.reference_unresolved", report)
    };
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
        if !p.text.text.is_empty() {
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
    for p in &c.pins {
        match body_style(p.display_mode) {
            Some(style) => {
                let mut sp = pin(p, report);
                sp.body_style = style;
                s.pins.push(sp);
            }
            None => dropped_mode(p.display_mode, "pin", report),
        }
    }
    for (part, mode, shape) in &c.shapes {
        match body_style(*mode) {
            Some(style) => {
                let shape = resolve_shape(shape, |t| resolve(t, report));
                let mut gs = graphics(&shape, part_of(*part), report);
                for g in &mut gs {
                    g.body_style = style;
                }
                s.graphics.extend(gs);
            }
            None => dropped_mode(*mode, "graphic", report),
        }
    }
    sanitize_symbol(&mut s, report);
    s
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

fn pin(p: &APin, report: &mut Report) -> SymbolPin {
    let mut pin = SymbolPin::new(p.designator.clone(), p.name.clone());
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

fn line(a: Pt, b: Pt) -> SymbolGraphicKind {
    SymbolGraphicKind::Line {
        from: xy(a),
        to: xy(b),
    }
}

fn graphics(shape: &Shape, part_number: u8, report: &mut Report) -> Vec<SymbolGraphic> {
    let g = |kind, width: f64, filled: bool| SymbolGraphic {
        body_style: 1,
        kind,
        stroke_width: mm(width),
        fill: filled.then_some(BODY_FILL),
        part_number,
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
        Shape::Label(t) => vec![g(
            SymbolGraphicKind::Text {
                position: xy(t.location),
                content: t.text.clone(),
                size: 10.0 * MM_PER_PT,
            },
            0.0,
            false,
        )],
        Shape::TextFrame { a, b, text, .. } => vec![g(
            SymbolGraphicKind::Text {
                position: xy(Pt::new(a.x.min(b.x), a.y.max(b.y))),
                content: text.clone(),
                size: 10.0 * MM_PER_PT,
            },
            0.0,
            false,
        )],
    }
}

// ---------------------------------------------------------------------------
// Footprints
// ---------------------------------------------------------------------------

/// Every footprint of a PCB library, in one file.
/// `None` when the library holds footprints and every one was refused:
/// no file then, rather than a blank footprint. A library that holds none
/// gives a file with one empty footprint, as before.
pub fn footprint_file(lib: &PcbLib, name: &str, report: &mut Report) -> Option<FootprintFile> {
    let names = LayerNames::from_params(&lib.params, &lib.layer_kinds);
    // A footprint library has no rows: copper joining pads stays unproven.
    // A refused footprint is left out (and reported).
    let mut fps = lib
        .footprints
        .iter()
        .filter_map(|f| footprint(f, &names, &|_| None, report))
        .collect::<Vec<_>>()
        .into_iter();
    let first = match fps.next() {
        Some(fp) => fp,
        None if lib.footprints.is_empty() => Footprint::empty(name.to_string()),
        None => return None,
    };
    let mut file = FootprintFile::from_footprint(first);
    file.footprints.extend(fps);
    file.display_name = name.to_string();
    Some(file)
}

/// Every footprint of a PCB library with the ids the caller chose (one per
/// footprint). Report items name `<library>:<footprint>` and carry the id.
/// `joins` holds the database rows that use each footprint, which can prove
/// that copper joining pads of different numbers joins one net. `None` for
/// a footprint that is refused: not written, and reported
/// (`footprint.not_written`).
pub fn footprints_scoped(
    lib: &PcbLib,
    library: &str,
    ids: &[uuid::Uuid],
    joins: &PadJoins,
    report: &mut Report,
) -> Vec<Option<Footprint>> {
    let names = LayerNames::from_params(&lib.params, &lib.layer_kinds);
    let out = lib
        .footprints
        .iter()
        .zip(ids)
        .map(|(f, id)| {
            report.set_scope_with_id(format!("{library}:{}", f.name), id);
            let prove = |pads: &[String]| joins.prove(library, &f.name, pads);
            let mut fp = footprint(f, &names, &prove, report)?;
            fp.uuid = *id;
            Some(fp)
        })
        .collect();
    report.set_scope("");
    out
}

/// Footprint-local Altium (mils, Y up) -> editor mm, Y down.
pub(crate) fn fxy(p: Pt) -> [f64; 2] {
    [mm(p.x), mm(-p.y)]
}

/// Where a footprint graphic lands, by the layer's role.
enum Slot {
    SilkTop,
    SilkBottom,
    FabTop,
    FabBottom,
    Courtyard,
}

fn slot(layer: Layer, names: &LayerNames) -> Option<Slot> {
    match layer {
        Layer::TOP_OVERLAY => Some(Slot::SilkTop),
        Layer::BOTTOM_OVERLAY => Some(Slot::SilkBottom),
        _ => match names.of(layer).as_str() {
            "TopFab" => Some(Slot::FabTop),
            "BottomFab" => Some(Slot::FabBottom),
            "TopCourtyard" | "BottomCourtyard" => Some(Slot::Courtyard),
            _ => None,
        },
    }
}

fn footprint(
    f: &apcb::Footprint,
    names: &LayerNames,
    prove: &ProveJoin<'_>,
    report: &mut Report,
) -> Option<Footprint> {
    // Items reported for a footprint that is then refused are taken back:
    // only the refusal, with every reason, is reported for it.
    let mark = report.items().len();
    let mut refusals: Vec<String> = Vec::new();
    // The checks below compare outlines pairwise and search the courtyard
    // for loops; a footprint whose total would pass the budget is refused
    // before any of them runs.
    let work = check_work(f);
    if work > MAX_WORK {
        report.not_written(
            "footprint.not_written",
            format!(
                "footprint {} is not written: it is too large to check (about {work} steps, the budget is {MAX_WORK})",
                f.name
            ),
            too_large_detail(&f.name, work),
        );
        return None;
    }
    let mut fp = Footprint::empty(f.name.clone());
    let p = &f.primitives;
    fp.pads = p
        .pads
        .iter()
        .map(|x| pad(x, report, &mut refusals))
        .collect();
    unread_primitives(&f.primitives, &mut refusals);
    let zero = p
        .pads
        .iter()
        .filter(|x| x.paste_mode == Some(0) || x.mask_mode == Some(0))
        .count();
    if zero > 0 {
        report.warn_detail(
            "footprint.pad_mode_zero",
            format!(
                "footprint {}: {zero} pad(s) have a paste or mask mode byte of 0, read as following the rule; what 0 means is not proven",
                f.name
            ),
            serde_json::json!({ "pads": zero }),
        );
    }
    let cornered: Vec<&str> = p
        .pads
        .iter()
        .filter(|x| unplated_corners_lost(x))
        .map(|x| x.name.as_str())
        .collect();
    if !cornered.is_empty() {
        report.warn_detail(
            "footprint.unplated_corners_dropped",
            format!(
                "footprint {}: copper corners around the unplated hole of pad(s) {} are not written",
                f.name,
                cornered.join(", ")
            ),
            serde_json::json!({ "footprint": f.name, "pads": cornered }),
        );
    }

    let mut courtyard: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut copper_lines = 0usize;
    let push = |fp: &mut Footprint, layer: Layer, g: FpGraphic, report: &mut Report| {
        match slot(layer, names) {
            Some(Slot::SilkTop) => fp.silk_f.push(g),
            Some(Slot::SilkBottom) => fp.silk_b.push(g),
            Some(Slot::FabTop) => fp.fab_f.push(g),
            Some(Slot::FabBottom) => fp.fab_b.push(g),
            // Lines and arcs on a courtyard layer build the outline;
            // anything else there (text) has no place in it.
            Some(Slot::Courtyard) => report.warn(
                "footprint.courtyard_text_dropped",
                "text on a courtyard layer not imported",
            ),
            None => report.warn_detail(
                "footprint.graphic_layer_unmapped",
                format!(
                    "graphic on {} dropped: Signex footprints have no such layer yet (signex #3133)",
                    names.of(layer)
                ),
                serde_json::json!({ "layer": names.of(layer).to_string() }),
            ),
        }
    };

    for t in &p.tracks {
        if matches!(slot(t.common.layer, names), Some(Slot::Courtyard)) {
            courtyard.push((fxy(t.a), fxy(t.b)));
            continue;
        }
        // Copper drawn as a line has no place in a library footprint: the
        // land it adds would be lost.
        if t.common.layer.is_copper() || t.common.layer == Layer::MULTI_LAYER {
            copper_lines += 1;
            continue;
        }
        let g = FpGraphic {
            sketch_entity: None,
            kind: FpGraphicKind::Line {
                from: fxy(t.a),
                to: fxy(t.b),
            },
            stroke_width: mm(t.width),
            filled: false,
        };
        push(&mut fp, t.common.layer, g, report);
    }
    for a in &p.arcs {
        if matches!(slot(a.common.layer, names), Some(Slot::Courtyard)) {
            let pts = arc_polyline(a.center, a.radius, a.start, a.end);
            courtyard.extend(pts.windows(2).map(|w| (fxy(w[0]), fxy(w[1]))));
            continue;
        }
        if a.common.layer.is_copper() || a.common.layer == Layer::MULTI_LAYER {
            copper_lines += 1;
            continue;
        }
        let kind = if is_full(a.start, a.end) {
            FpGraphicKind::Circle {
                center: fxy(a.center),
                radius: mm(a.radius),
            }
        } else {
            // The Y flip mirrors the sweep: CCW a..b becomes CCW -b..-a.
            FpGraphicKind::Arc {
                center: fxy(a.center),
                radius: mm(a.radius),
                start_deg: deg(-a.end),
                end_deg: deg(-a.start),
            }
        };
        let g = FpGraphic {
            sketch_entity: None,
            kind,
            stroke_width: mm(a.width),
            filled: false,
        };
        push(&mut fp, a.common.layer, g, report);
    }
    for t in &p.texts {
        if t.is_designator || t.is_comment || t.text.is_empty() {
            continue;
        }
        if t.common.layer.is_copper() || t.common.layer == Layer::MULTI_LAYER {
            copper_lines += 1;
            continue;
        }
        let g = FpGraphic {
            sketch_entity: None,
            kind: FpGraphicKind::Text {
                position: fxy(t.position),
                content: t.text.clone(),
                size: mm(t.height),
                frame: None,
            },
            stroke_width: mm(t.stroke_width),
            filled: false,
        };
        push(&mut fp, t.common.layer, g, report);
    }
    if copper_lines > 0 {
        refusals.push(format!(
            "{copper_lines} copper track(s), arc(s) or text(s): copper drawn as lines or text has no place in a library footprint"
        ));
    }
    let (graphics, pad_copper) =
        footprint_areas::add_areas(f, names, prove, &mut fp, &mut refusals, report);
    footprint_areas::check_vias(f, &pad_copper, &mut refusals, report);
    for (layer, g) in graphics {
        // A filled area on a courtyard layer is a closed outline.
        if matches!(slot(layer, names), Some(Slot::Courtyard))
            && let FpGraphicKind::Polygon { vertices } = &g.kind
        {
            let n = vertices.len();
            courtyard.extend((0..n).map(|i| (vertices[i], vertices[(i + 1) % n])));
            continue;
        }
        push(&mut fp, layer, g, report);
    }
    if !courtyard.is_empty() {
        // The search for loops tries every start: past a cap it is not run.
        let found = (courtyard.len() <= MAX_COURTYARD_SEGMENTS)
            .then(|| chain(&courtyard))
            .flatten();
        match found {
            Some(points) => {
                // A loop of n corners uses n segments; the rest (a centre
                // cross, a second loop) are not in the outline.
                let left = courtyard.len().saturating_sub(points.len());
                if left > 0 {
                    report.warn_detail(
                        "footprint.courtyard_segments_dropped",
                        format!(
                            "{left} courtyard line(s) outside the largest closed outline not imported"
                        ),
                        serde_json::json!({ "segments": left }),
                    );
                }
                fp.courtyard = Polygon::new(points);
            }
            None => {
                let lines = courtyard.len();
                let message = if lines > MAX_COURTYARD_SEGMENTS {
                    format!(
                        "courtyard of {lines} lines, more than the {MAX_COURTYARD_SEGMENTS} that are searched for an outline, replaced by its bounding box"
                    )
                } else {
                    format!("open courtyard outline of {lines} lines replaced by its bounding box")
                };
                report.warn_detail(
                    "footprint.courtyard_open_bbox",
                    message,
                    serde_json::json!({ "lines": lines, "limit": MAX_COURTYARD_SEGMENTS }),
                );
                fp.courtyard = Polygon::new(bounding_box(&courtyard));
            }
        }
    }
    sanitize_footprint(&mut fp, report);
    if fp
        .pads
        .iter()
        .any(|p| p.drill.as_ref().is_some_and(|d| d.slot_length.is_some()))
    {
        report.warn_detail(
            "footprint.slotted_drill",
            format!(
                "footprint {} has a slotted drill, written exactly: its length and its axis turned with the pad, which a board places and drills as written",
                fp.name
            ),
            serde_json::json!({ "footprint": fp.name }),
        );
    }
    if refusals.is_empty() {
        return Some(fp);
    }
    report.truncate(mark);
    report.not_written(
        "footprint.not_written",
        format!(
            "footprint {} is not written: {}",
            fp.name,
            refusals.join("; ")
        ),
        serde_json::json!({ "footprint": fp.name, "reasons": refusals }),
    );
    None
}

/// Pad settings the library pad cannot hold, each a reason not to write the
/// footprint: a square hole (written round), copper offset from the hole,
/// a per-layer block that does not read, and, on a through-hole pad,
/// bottom or inner-layer copper of another size or shape than the top.
fn land_faults(p: &apcb::Pad, kind: PadKind, refusals: &mut Vec<String>) {
    let mut fault = |why: &str| refusals.push(format!("pad {}: {why}", p.name));
    let drilled = matches!(kind, PadKind::Tht | PadKind::NptHole);
    if drilled && p.hole_shape == apcb::HoleShape::Square {
        fault("a square hole, which a library pad holds only as round");
    }
    if let Some(code) = p.hole_shape_unknown {
        fault(&format!(
            "hole shape code {code}, which no file read so far shows"
        ));
    }
    if p.size_and_shape_unread {
        fault("its per-layer size and shape block does not read whole");
    }
    let same = |a: Pt, b: Pt| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
    let tht = kind == PadKind::Tht;
    if tht && (!same(p.size_bottom, p.size_top) || p.shape_codes[2] != p.shape_codes[0]) {
        fault("bottom copper of another size or shape than the top");
    }
    let Some(l) = &p.layers else {
        if tht && (!same(p.size_mid, p.size_top) || p.shape_codes[1] != p.shape_codes[0]) {
            fault("inner-layer copper of another size or shape than the top");
        }
        return;
    };
    if offset_from_hole(p, kind) {
        fault("copper offset from its hole, which a library pad does not hold");
    }
    if tht
        && (l.mid_sizes.iter().any(|s| !same(*s, p.size_top))
            || l.mid_shapes.iter().any(|s| *s != p.shape_codes[0]))
    {
        fault("inner-layer copper of another size or shape than the top");
    }
    if let Some(shapes) = &l.shapes {
        let differs = |i: usize| shapes[i] != shapes[0] || l.corner_radii[i] != l.corner_radii[0];
        if tht && (1..32).any(differs) {
            fault("a per-layer shape or corner of another kind than the top");
        }
        if kind == PadKind::Smd && p.common.layer == Layer::BOTTOM && shapes[31] == 9 && differs(31)
        {
            fault("a bottom corner radius other than the top one, which is the one read");
        }
    }
}

/// Pads whose layer or hole the library pad would turn into other copper:
/// a pad with no hole on any layer but top or bottom copper (an inner,
/// paste, mask or mechanical layer would become top copper), a drilled pad
/// on one layer only (it would get copper on both sides), and an unplated
/// hole whose copper is larger than the hole (the ring would be lost).
fn place_faults(p: &apcb::Pad, kind: PadKind, refusals: &mut Vec<String>) {
    let layer = p.common.layer;
    let drilled = matches!(kind, PadKind::Tht | PadKind::NptHole);
    if !drilled && layer != Layer::TOP && layer != Layer::BOTTOM {
        refusals.push(format!(
            "pad {} has no hole and lies on layer {}, not on top or bottom copper",
            p.name, layer.0
        ));
    }
    if drilled && layer != Layer::MULTI_LAYER {
        refusals.push(format!(
            "pad {} is drilled but lies on layer {} alone, not on every layer",
            p.name, layer.0
        ));
    }
    let (hx, hy) = hole_extent(p);
    let wider = |(s, _): &(Pt, bool)| s.x.abs() > hx + 1e-6 || s.y.abs() > hy + 1e-6;
    if kind == PadKind::NptHole && copper_layers(p).iter().any(wider) {
        refusals.push(format!(
            "pad {} is an unplated hole with copper larger than the hole, which a library pad does not hold",
            p.name
        ));
    }
}

/// The hole's extent along the pad's own x and y: a slot is as long as its
/// length along its axis and as wide as the drill across it.
fn hole_extent(p: &apcb::Pad) -> (f64, f64) {
    let slotted = p.hole_shape == apcb::HoleShape::Slot && p.slot_length > p.hole;
    let across = near_angle(p.hole_rotation, 90.0) || near_angle(p.hole_rotation, 270.0);
    match (slotted, across) {
        (false, _) => (p.hole, p.hole),
        (true, false) => (p.slot_length, p.hole),
        (true, true) => (p.hole, p.slot_length),
    }
}

/// Each copper layer of a pad as its size and whether its shape has
/// corners (a rectangle, an octagon, or a rounded rectangle under 100 %):
/// top, the main block's mid, bottom, then the per-layer block's mids.
fn copper_layers(p: &apcb::Pad) -> Vec<(Pt, bool)> {
    let cornered_code = |code: u8, radius: Option<u8>| match code {
        2 | 3 => true,
        9 => radius.is_none_or(|r| r < 100),
        _ => false,
    };
    let cornered = |s: APadShape, radius: Option<u8>| match s {
        APadShape::Round => false,
        APadShape::Rect | APadShape::Octagonal => true,
        APadShape::RoundedRect => radius.is_none_or(|r| r < 100),
    };
    let radii = p.layers.as_ref().map(|l| l.corner_radii.as_slice());
    let radius = |i: usize| radii.and_then(|r| r.get(i).copied());
    let mut out = vec![
        (p.size_top, cornered(p.shape_top, Some(p.corner_radius_pct))),
        (p.size_mid, cornered_code(p.shape_codes[1], None)),
        (p.size_bottom, cornered(p.shape_bottom, radius(31))),
    ];
    if let Some(l) = &p.layers {
        for (i, s) in l.mid_sizes.iter().enumerate() {
            let code = l.mid_shapes.get(i).copied().unwrap_or(1);
            let alt = l.shapes.as_ref().and_then(|a| a.get(i + 1).copied());
            let corners = match alt {
                Some(9) => cornered_code(9, radius(i + 1)),
                _ => cornered_code(code, None),
            };
            out.push((*s, corners));
        }
    }
    out
}

/// Whether an unplated hole's copper has corners that reach past the hole:
/// a layer whose shape has corners and whose corner point (half its width,
/// half its height) lies outside the hole, round or a slot with round
/// ends. The pad is written as the hole alone, so those corners are lost.
/// Octagons and rounded corners are judged by the same point, which can
/// over-report them.
fn unplated_corners_lost(p: &apcb::Pad) -> bool {
    if p.hole <= 0.0 || p.plated {
        return false;
    }
    let (hx, hy) = hole_extent(p);
    // The hole as a stadium: a radius and the half-lengths of the straight
    // part between its round ends (0 for a round hole).
    let r = hx.min(hy) / 2.0;
    let (ax, ay) = (hx / 2.0 - r, hy / 2.0 - r);
    copper_layers(p).iter().any(|(s, corners)| {
        let dx = (s.x.abs() / 2.0 - ax).max(0.0);
        let dy = (s.y.abs() / 2.0 - ay).max(0.0);
        *corners && dx.hypot(dy) > r + 1e-6
    })
}

/// How close (degrees) two stored angles must be to count as the same.
const ANGLE_TOL: f64 = 1e-9;

/// Whether the angle `a` is `target`, modulo a full turn, within
/// [`ANGLE_TOL`].
fn near_angle(a: f64, target: f64) -> bool {
    let d = (a - target).rem_euclid(360.0);
    d < ANGLE_TOL || 360.0 - d < ANGLE_TOL
}

/// Whether `pad`'s copper is offset from its hole on a layer it has copper
/// on (any offset at all: which half of the stored pairs is x is not
/// proven).
fn offset_from_hole(p: &apcb::Pad, kind: PadKind) -> bool {
    let Some(l) = &p.layers else {
        return false;
    };
    let used: Vec<usize> = match kind {
        PadKind::Tht | PadKind::NptHole => (0..32).collect(),
        _ if p.common.layer == Layer::BOTTOM => vec![31],
        _ => vec![0],
    };
    used.iter().any(|&i| l.offset(i) != (0.0, 0.0))
}

/// The most work (rough steps) the checks of one footprint may take.
const MAX_WORK: u128 = 200_000_000;

/// A rough count of the steps the checks of `f` take: the pairwise tests
/// of region and fill outlines with each other and with the pads, the
/// outline checks, and the via tests. Counted before any of them runs. The
/// courtyard is not in it: its loop search (cubic in its lines, courtyard
/// regions' and fills' edges included) is bounded by
/// [`MAX_COURTYARD_SEGMENTS`], past which its bounding box is used.
fn check_work(f: &apcb::Footprint) -> u128 {
    let p = &f.primitives;
    let corners: u128 = p
        .regions
        .iter()
        .map(|r| r.outline.len() as u128)
        .sum::<u128>()
        + 4 * p.fills.len() as u128;
    // A pad outline holds at most 36 corners.
    let pad_corners = 36 * p.pads.len() as u128;
    let vias = p.vias.len() as u128;
    corners * corners + corners * pad_corners + vias * 32 * (corners + pad_corners)
}

/// The detail of a footprint refused as too large to check. JSON numbers
/// hold at most a u64: a larger count is written as `u64::MAX`.
fn too_large_detail(name: &str, work: u128) -> serde_json::Value {
    serde_json::json!({
        "footprint": name,
        "reasons": ["too large to check"],
        "steps": u64::try_from(work).unwrap_or(u64::MAX),
    })
}

/// Courtyard lines (tracks, arc chords, and the edges of courtyard regions
/// and fills) past which the loop search is not run and the courtyard is
/// their bounding box, reported: the search grows with the cube of the
/// lines, so this keeps it near 1e8 steps.
const MAX_COURTYARD_SEGMENTS: usize = 500;

/// Records the footprint stream holds that are not read refuse it: data
/// after the stream's end marker, and any record type not read (it may be
/// copper). Bodies are read as 3D models elsewhere; vias are judged by
/// `footprint_areas::check_vias`.
fn unread_primitives(p: &apcb::Primitives, refusals: &mut Vec<String>) {
    let mut types: Vec<(u8, usize)> = p.skipped.iter().map(|(t, n)| (*t, *n)).collect();
    types.sort_unstable();
    for (ty, n) in types {
        match ty {
            12 => {}
            0 => refusals.push("data after the end of its primitive list is not read".into()),
            _ => refusals.push(format!("{n} record(s) of type {ty}, which is not read")),
        }
    }
}

/// The largest closed loop the segments form, ignoring strays such as a
/// centre cross drawn on the courtyard layer.
fn chain(segs: &[([f64; 2], [f64; 2])]) -> Option<Vec<[f64; 2]>> {
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
    let mut best: Option<(f64, Vec<[f64; 2]>)> = None;
    for first in 0..segs.len() {
        let mut used = vec![false; segs.len()];
        used[first] = true;
        let (start, mut at) = segs[first];
        let mut points = vec![start];
        let closed = loop {
            if near(at, start) {
                break true;
            }
            let Some(i) =
                (0..segs.len()).find(|&i| !used[i] && (near(segs[i].0, at) || near(segs[i].1, at)))
            else {
                break false;
            };
            used[i] = true;
            points.push(at);
            at = if near(segs[i].0, at) {
                segs[i].1
            } else {
                segs[i].0
            };
        };
        if closed && points.len() >= 3 {
            let area = shoelace(&points).abs();
            if best.as_ref().is_none_or(|(a, _)| area > *a) {
                best = Some((area, points));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn shoelace(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
        .sum::<f64>()
        / 2.0
}

fn bounding_box(segs: &[([f64; 2], [f64; 2])]) -> Vec<[f64; 2]> {
    let pts = segs.iter().flat_map(|(a, b)| [*a, *b]);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for [x, y] in pts {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn pad(p: &apcb::Pad, report: &mut Report, refusals: &mut Vec<String>) -> Pad {
    let drilled = p.hole > 0.0;
    let bottom = p.common.layer == Layer::BOTTOM;
    let kind = match (drilled, p.plated) {
        (true, true) => PadKind::Tht,
        (true, false) => PadKind::NptHole,
        _ => PadKind::Smd,
    };
    let (size, shape) = if bottom {
        (p.size_bottom, p.shape_bottom)
    } else {
        (p.size_top, p.shape_top)
    };
    let shape = match shape {
        APadShape::Round if (size.x - size.y).abs() < 1e-6 => PadShape::Round,
        APadShape::Round => PadShape::Oval,
        APadShape::Rect => PadShape::Rect,
        APadShape::RoundedRect => PadShape::RoundRect {
            radius_ratio: f64::from(p.corner_radius_pct.min(100)) / 200.0,
        },
        // A regular octagon as a custom outline (the board refuses chamfered
        // pads): each corner cut at 45 degrees by (1 - 1/sqrt(2)) / 2 of the
        // shorter side. The cut is the regular one, not read from the file
        // (no sample records it), so the shape is reported as approximated.
        APadShape::Octagonal => {
            report.warn(
                "footprint.pad_octagon_custom",
                "octagonal pad written as a custom outline with regular-octagon corner cuts",
            );
            let (hw, hh) = (mm(size.x) / 2.0, mm(size.y) / 2.0);
            let c = 0.292_893 * hw.min(hh) * 2.0;
            let r = |v: f64| (v * 1e5).round() / 1e5;
            PadShape::Custom(Polygon::new(
                [
                    [-hw + c, -hh],
                    [hw - c, -hh],
                    [hw, -hh + c],
                    [hw, hh - c],
                    [hw - c, hh],
                    [-hw + c, hh],
                    [-hw, hh - c],
                    [-hw, -hh + c],
                ]
                .map(|[x, y]| [r(x), r(y)])
                .to_vec(),
            ))
        }
    };
    // The named layer tokens of `LIBRARY_FORMAT.md` section 4.2, the sets
    // the footprint editor writes; any other spelling is unplaceable. A
    // surface pad whose own paste expansion removes its paste lists no
    // paste layer: the layers, not the paste flags, say where paste goes.
    let paste = kind == PadKind::Smd && !p.paste_removed(size);
    let mask = !p.mask_removed(size);
    let mut layers = match kind {
        PadKind::Tht => vec!["Top Layer", "Bottom Layer"],
        PadKind::NptHole => vec![],
        _ if bottom => vec!["Bottom Layer"],
        _ => vec!["Top Layer"],
    };
    if mask {
        match kind {
            PadKind::Tht | PadKind::NptHole => layers.extend(["Top Solder", "Bottom Solder"]),
            _ => layers.push(if bottom {
                "Bottom Solder"
            } else {
                "Top Solder"
            }),
        }
    }
    if paste {
        layers.push(if bottom { "Bottom Paste" } else { "Top Paste" });
    }
    // A pad that lists neither mask nor paste gets both when a board is
    // fabricated: a pad with neither cannot be written.
    if !mask && !paste {
        refusals.push(format!(
            "pad {} has no solder mask opening (its own expansion removes it) and no paste, which a library pad cannot say",
            p.name
        ));
    }
    for (mode, what) in [(p.paste_mode, "paste"), (p.mask_mode, "mask")] {
        if let Some(m) = mode.filter(|m| *m > 2) {
            refusals.push(format!(
                "pad {} has {what} mode byte {m}, which no file read so far shows",
                p.name
            ));
        }
    }
    // An opening the pad's own expansion takes away is said, pad by pad:
    // the reading of the mode bytes is only partly proven.
    for (gone, value, what, code) in [
        (
            kind == PadKind::Smd && !paste,
            p.paste_expansion,
            "paste",
            "footprint.pad_paste_removed",
        ),
        (
            !mask,
            p.mask_expansion,
            "solder mask",
            "footprint.pad_mask_removed",
        ),
    ] {
        if gone && let Some(e) = value {
            report.warn_detail(
                code,
                format!(
                    "pad {} has no {what} opening: its own {what} expansion is {} mm",
                    p.name,
                    mm(e)
                ),
                serde_json::json!({ "pad": p.name, "expansion_mm": mm(e) }),
            );
        }
    }
    land_faults(p, kind, refusals);
    place_faults(p, kind, refusals);
    let mut margin = |e: Option<f64>, what: &str, code: &'static str| {
        e.filter(|e| *e != 0.0).map(|e| {
            report.warn_detail(
                code,
                format!(
                    "pad {} has its own {what} expansion; it is kept in the library, but a board uses its own {what} rule",
                    p.name
                ),
                serde_json::json!({ "pad": p.name, "margin_mm": mm(e) }),
            );
            mm(e)
        })
    };
    let paste_margin = margin(
        p.paste_expansion.filter(|_| paste),
        "paste",
        "footprint.pad_paste_margin_board_rule",
    );
    let solder_mask_margin = margin(
        p.mask_expansion.filter(|_| mask),
        "solder mask",
        "footprint.pad_mask_margin_board_rule",
    );
    let slotted = drilled && p.hole_shape == apcb::HoleShape::Slot && p.slot_length > p.hole;
    let drill = drilled.then(|| Drill {
        diameter: mm(p.hole),
        slot_length: slotted.then(|| mm(p.slot_length)),
    });
    // The slot's axis turns from the pad's own x axis; the Y flip negates
    // the turn, as it does the pad's. Only quarter turns are taken: no file
    // read so far shows which way another angle runs.
    let turn = p.hole_rotation;
    if slotted && !(turn.is_finite() && (turn / 90.0 - (turn / 90.0).round()).abs() < ANGLE_TOL) {
        refusals.push(format!(
            "pad {} has a slot turned {turn} degrees; only quarter turns are proven",
            p.name
        ));
    }
    // Whether the slot turns with a turned pad is not proven either. A half
    // turn is the exception: a slot centred on its pad lies the same after
    // one, whichever way it turns (a slot off the pad's centre is refused
    // by `land_faults`, before this).
    let half_turn = near_angle(p.rotation, 180.0) && !offset_from_hole(p, kind);
    if slotted && !near_angle(p.rotation, 0.0) && !half_turn {
        refusals.push(format!(
            "pad {} has a slot and is turned {} degrees; whether the slot turns with the pad is not proven",
            p.name, p.rotation
        ));
    }
    let hole_rotation_deg = (slotted && turn.is_finite() && deg(-turn) != 0.0).then(|| deg(-turn));
    Pad {
        number: p.name.clone(),
        kind,
        shape,
        size: [mm(size.x), mm(size.y)],
        position: fxy(p.position),
        rotation: deg(-p.rotation),
        layers: layers.into_iter().map(LayerId::new).collect(),
        drill,
        hole_rotation_deg,
        corner_radius_pct: (p.shape_top == APadShape::RoundedRect)
            .then(|| f64::from(p.corner_radius_pct)),
        paste_margin,
        solder_mask_margin,
        // The paste flags keep their default (on): the layers above say
        // where paste goes, and a board refuses a pad with a flag off.
        thermal_relief: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_closes_a_rectangle_in_any_segment_order() {
        let segs = [
            ([0.0, 0.0], [1.0, 0.0]),
            ([1.0, 1.0], [0.0, 1.0]),
            ([1.0, 0.0], [1.0, 1.0]),
            ([0.0, 0.0], [0.0, 1.0]),
        ];
        let pts = chain(&segs).unwrap();
        assert_eq!(pts.len(), 4);
    }

    #[test]
    fn chain_ignores_a_centre_cross() {
        let segs = [
            ([0.0, 0.0], [2.0, 0.0]),
            ([0.9, 1.0], [1.1, 1.0]),
            ([2.0, 0.0], [2.0, 2.0]),
            ([1.0, 0.9], [1.0, 1.1]),
            ([2.0, 2.0], [0.0, 2.0]),
            ([0.0, 2.0], [0.0, 0.0]),
        ];
        assert_eq!(chain(&segs).unwrap().len(), 4);
    }

    #[test]
    fn a_step_count_past_u64_is_written_as_the_largest_u64() {
        let d = too_large_detail("X", u128::MAX);
        assert_eq!(d["steps"], u64::MAX);
        assert!(d.to_string().contains("18446744073709551615"));
        let d = too_large_detail("X", 300_000_000);
        assert_eq!(d["steps"], 300_000_000u64);
    }

    #[test]
    fn chain_rejects_an_open_outline() {
        assert!(chain(&[([0.0, 0.0], [1.0, 0.0]), ([1.0, 0.0], [1.0, 1.0])]).is_none());
    }
}
