//! `SchDoc` -> `SchematicSheet`.
//!
//! Frames: Altium sheets are mils, Y up, origin bottom-left. Signex sheets
//! are mm, Y down, origin top-left, so `world(p) = (mm(x), mm(H - y))`
//! with `H` the Altium sheet height. Library symbols stay Y up, in mm.

use std::collections::HashMap;

use altium_format::sch::{
    Component, Electrical, Pin as APin, PinSymbols, Port, PowerPort, Pt, SchDoc, Shape,
    SheetSymbol, Text,
};
use signex_types::schematic::{
    Bus, BusEntry, ChildSheet, FillType, Graphic, HAlign, Junction, Label, LabelType, LibGraphic,
    LibPin, LibSymbol, NoErcDirective, Pin, PinDirection, PinShapeStyle, Point, SchDrawing,
    SchematicSheet, SheetPin, Symbol, TextNote, TextProp, VAlign, Wire,
};
use uuid::Uuid;

use crate::overline;
use crate::part_texts;
use crate::part_value::{PartValue, keep_source_value};
pub use crate::part_value::{PartValues, part_values};
use crate::pin_numbers;
use crate::port_end::Contacts;
use crate::refs::{Params, resolve_shape};
use crate::report::Report;
use crate::sheet_text;
use crate::source_ids::SourceIds;
use crate::units::{MM_PER_PT, deg, mm};

mod blankets;
mod diff_pairs;
mod directives;
mod graphics;
pub(crate) mod images;
mod notes;
mod sheets;

use graphics::lib_graphic;
pub use images::{ImageAsset, ImageNames};
pub(crate) use sheets::child_sheet_name;
pub use sheets::{base_name, snx_sheet_name};
use sheets::{child_sheet, sheet_shape};

/// How Altium ports map onto Signex labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortScope {
    /// Ports link to sheet entries on the parent sheet.
    #[default]
    Hierarchical,
    /// Ports connect across every sheet of the project (flat designs).
    Global,
}

#[derive(Debug, Clone, Default)]
pub struct SchOptions {
    pub port_scope: PortScope,
    /// Child-sheet renames, keyed by lower-case Altium file name without
    /// its folder (`foo.schdoc` -> `Foo.snxsch`).
    pub sheet_files: HashMap<String, String>,
    /// Project-level parameters, used to resolve `=Name` special strings.
    pub project_parameters: Vec<(String, String)>,
    /// Harness entries written with another name, from
    /// [`crate::harness::entry_names`]. Empty for a sheet converted alone.
    pub harness_entry_names: HashMap<String, String>,
    /// The value of each part with several units, from [`part_values`].
    /// `None` for a sheet converted alone.
    pub part_values: Option<PartValues>,
    /// The sheet's name, for the report.
    pub sheet_name: String,
    /// The document's key, which symbol and child sheet ids derive from:
    /// its path in the project, or its file name when it is converted
    /// alone (`crate::source_ids::document_key`). Empty: keyed by the
    /// source ids alone.
    pub document: String,
}

/// The sheet of `doc` for a caller that writes no image files: its images
/// are left out, each reported as not imported (`sch.image_dropped`). A
/// caller that writes them uses [`convert_with_images`].
pub fn convert(doc: &SchDoc, opts: &SchOptions, report: &mut Report) -> SchematicSheet {
    convert_sheet(doc, opts, &mut ImageNames::default(), false, report).0
}

/// The sheet of `doc` and the image files it refers to (#92), each to be
/// written at its `path` under the project root. `names` holds the paths
/// given out for the project so far, so two pictures never share one.
pub fn convert_with_images(
    doc: &SchDoc,
    opts: &SchOptions,
    names: &mut ImageNames,
    report: &mut Report,
) -> (SchematicSheet, Vec<ImageAsset>) {
    convert_sheet(doc, opts, names, true, report)
}

/// The size Signex draws a sheet symbol's texts at, which hold no size of
/// their own: a source font of another size is reported as lost (#106).
const FIXED: Option<f64> = Some(signex_types::schematic::SCHEMATIC_TEXT_MM);

/// The sheet of `doc`; images placed (and their files returned) when
/// `place_images`.
fn convert_sheet(
    doc: &SchDoc,
    opts: &SchOptions,
    names: &mut ImageNames,
    place_images: bool,
    report: &mut Report,
) -> (SchematicSheet, Vec<ImageAsset>) {
    let from = report.items().len();
    let size = doc.setup.size();
    let frame = Frame { height: size.y };
    let mut sheet = SchematicSheet {
        uuid: Uuid::new_v4(),
        version: 1,
        generator: crate::GENERATOR.into(),
        generator_version: env!("CARGO_PKG_VERSION").into(),
        paper_size: paper_name(size).into(),
        ..Default::default()
    };
    let params = Params::new(doc, opts);
    sheet.title_block = title_block(&params);
    // With no `SystemFont`, or one the table lacks, font 1 stands for the
    // default font when families are compared; said once per sheet (#106).
    if !doc.setup.fonts.is_empty() && !doc.setup.names_default_font() {
        let (assumed, message) = match doc.setup.font(1) {
            Some(f) => (
                f.family.as_str(),
                "the sheet names no default font: font 1 is taken as the default",
            ),
            None => (
                "",
                "the sheet names no default font and has no font 1: no font family is carried",
            ),
        };
        report.warn_detail(
            "sch.default_font_assumed",
            message,
            serde_json::json!({ "system_font": doc.setup.system_font, "font": assumed }),
        );
    }

    let parts = match &opts.part_values {
        Some(values) => values.clone(),
        None => part_values([doc], opts),
    };
    let mut libs = LibTable::default();
    // Symbol ids derive from each part's source id and unit, so a
    // re-import keeps them (`crate::source_ids`).
    let (symbol_uuids, ids) = symbol_ids(doc, &opts.document);
    // The document's pictures, for its parts' symbols and its sheet (#108).
    let mut pictures = images::Pictures::new(names, place_images);
    for (slot, (comp, uuid)) in doc.components.iter().zip(symbol_uuids).enumerate() {
        let place = Placement::of(comp);
        let designator = comp.designator.as_ref().map(|d| d.text.trim());
        let shown = designator.filter(|d| !d.is_empty()).unwrap_or("(unnamed)");
        let drawn = images::part_pictures(doc, slot, &place, shown, &mut pictures, report);
        let part = Part {
            comp,
            pictures: drawn,
        };
        let mut symbol = component(part, &frame, &doc.setup, &params, &parts, &mut libs, report);
        symbol.uuid = uuid;
        sheet.symbols.push(symbol);
    }
    ids.report("sch.source_id_fallback", "symbol", report);
    let mut power_ids = crate::source_ids::SourceIds::new(&opts.document, "power port");
    for (i, pp) in doc
        .power_ports
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.cross_sheet)
    {
        let mut symbol = power_port(pp, &frame, &mut libs);
        symbol.uuid = power_ids.id(&pp.unique_id, "", i);
        // The net name's family, style and size follow the port's font
        // (#106, #129).
        if let Some(text) = symbol.val_text.as_mut() {
            text.font_family = sheet_text::family(&doc.setup, pp.font_id);
            text.style = sheet_text::style(&doc.setup, pp.font_id);
            text.font_size = doc.setup.font_size(pp.font_id) * MM_PER_PT;
        }
        if pp.show_net_name {
            let what = ("power port", pp.text.as_str());
            let holds = sheet_text::Holds::Style;
            sheet_text::report_style(&doc.setup, pp.font_id, holds, what, report);
        }
        sheet.symbols.push(symbol);
    }
    power_ids.report("sch.source_id_fallback", "power port", report);
    sheet.lib_symbols = libs.symbols.into_iter().collect();

    for run in &doc.wires {
        for seg in run.windows(2) {
            sheet.wires.push(Wire {
                uuid: Uuid::new_v4(),
                start: frame.world(seg[0]),
                end: frame.world(seg[1]),
                ..Default::default()
            });
        }
    }
    for run in &doc.buses {
        for seg in run.windows(2) {
            sheet.buses.push(Bus {
                color: None,
                stroke_width: 0.0,
                uuid: Uuid::new_v4(),
                start: frame.world(seg[0]),
                end: frame.world(seg[1]),
            });
        }
    }
    for (a, b) in &doc.bus_entries {
        let (wa, wb) = (frame.world(*a), frame.world(*b));
        sheet.bus_entries.push(BusEntry {
            uuid: Uuid::new_v4(),
            position: wa,
            size: (wb.x - wa.x, wb.y - wa.y),
        });
    }
    for j in &doc.junctions {
        sheet.junctions.push(junction(frame.world(*j)));
    }
    let added = crate::wire_joins::add(doc, &frame, &mut sheet, report);
    for nl in &doc.net_labels {
        sheet
            .labels
            .push(label(nl, LabelType::Net, "", &frame, &doc.setup));
        let what = ("net label", nl.text.as_str());
        let holds = sheet_text::Holds::Style;
        sheet_text::report_style(&doc.setup, nl.font_id, holds, what, report);
    }
    for pp in doc.power_ports.iter().filter(|p| p.cross_sheet) {
        let (rotation, justify) = sheet_text::flag(pp.orientation);
        let what = ("off-sheet connector", pp.text.as_str());
        let holds = sheet_text::Holds::Style;
        sheet_text::report_style(&doc.setup, pp.font_id, holds, what, report);
        sheet.labels.push(Label {
            font_family: sheet_text::family(&doc.setup, pp.font_id),
            style: sheet_text::style(&doc.setup, pp.font_id),
            locked: false,
            uuid: Uuid::new_v4(),
            text: overline::name(&pp.text),
            position: frame.world(pp.location),
            rotation,
            label_type: LabelType::Global,
            shape: "passive".into(),
            font_size: doc.setup.font_size(pp.font_id) * MM_PER_PT,
            justify,
            justify_v: VAlign::Bottom,
            unknown_columns: Default::default(),
        });
    }
    let contacts = Contacts::new(doc);
    let mut port_labels = Vec::new();
    for port in &doc.ports {
        let mut label = port_label(port, opts.port_scope, &contacts, &frame);
        label.font_family = sheet_text::family(&doc.setup, port.font_id);
        label.style = sheet_text::style(&doc.setup, port.font_id);
        label.font_size = doc.setup.font_size(port.font_id) * MM_PER_PT;
        let what = ("port", port.name.as_str());
        let holds = sheet_text::Holds::Style;
        sheet_text::report_style(&doc.setup, port.font_id, holds, what, report);
        crate::port_end::report_miss(port, &contacts, &frame, report);
        port_labels.push(label.uuid);
        sheet.labels.push(label);
    }
    overline::report(doc, report);
    for p in &doc.no_ercs {
        sheet
            .no_erc_directives
            .push(NoErcDirective::new(Uuid::new_v4(), frame.world(*p)));
    }
    // Child sheet ids too, so the instance paths through them are kept.
    let (child_uuids, sheet_ids) = child_sheet_ids(doc, &opts.document);
    for (s, uuid) in doc.sheet_symbols.iter().zip(child_uuids) {
        let mut child = child_sheet(s, &frame, opts);
        child.uuid = uuid;
        sheet.child_sheets.push(child);
        // A sheet symbol's texts hold no font in Signex (#106).
        let style = |font_id: i64, what: (&str, &str), report: &mut Report| {
            let nothing = sheet_text::Holds::Nothing;
            sheet_text::report_style_fixed(&doc.setup, font_id, nothing, FIXED, what, report);
        };
        style(s.name_font_id, ("sheet name", s.name.as_str()), report);
        style(
            s.file_name_font_id,
            ("sheet file name", s.file_name.as_str()),
            report,
        );
        for e in &s.entries {
            style(e.font_id, ("sheet entry", e.name.as_str()), report);
        }
    }
    sheet_ids.report("sch.source_id_fallback", "child sheet", report);
    let on_harness =
        crate::harness::convert(doc, opts, &frame, &port_labels, &added, &mut sheet, report);
    crate::contacts::bridge(&mut sheet, &on_harness);
    for shape in &doc.shapes {
        sheet_shape(shape, &frame, &doc.setup, &params, &mut sheet, report);
    }
    // Notes, blankets and parameter sets (#78).
    notes::add_notes(&doc.notes, &doc.setup, &frame, &mut sheet, report);
    directives::add_directives(doc, &frame, &mut sheet.directives, report);
    // Images and the files they refer to (#92).
    images::place_sheet_images(doc, &frame, &mut sheet, &mut pictures, report);
    let assets = pictures.into_assets();
    for (kind, n) in &doc.skipped {
        for _ in 0..*n {
            report.warn_detail(
                "sch.record_dropped",
                format!("schematic record type {kind} not imported"),
                serde_json::json!({ "record": kind }),
            );
        }
    }
    // Parameters whose owner keeps none (#78), by the owner's type.
    for (owner, n) in &doc.unowned_parameters {
        let detail = serde_json::json!({ "record": 41, "owner_record": owner });
        let message = format!("parameter of a record of type {owner} not imported");
        for _ in 0..*n {
            report.warn_detail("sch.record_dropped", message.clone(), detail.clone());
        }
    }
    // One "no value yet" line for the sheet, naming its parts (#100).
    crate::refs::merge_value_unset(report, from, "sch.comment_value_unset", "part", "parts");
    (sheet, assets)
}

pub(crate) fn junction(position: Point) -> Junction {
    Junction {
        unknown: Default::default(),
        uuid: Uuid::new_v4(),
        position,
        diameter: 0.0,
        minted: false,
        unknown_columns: Default::default(),
    }
}

/// The symbol id of each component of `doc`, by index, from its source id
/// and unit (`crate::source_ids`); the ids keep the count of fallbacks.
/// Board links (#94) take the same ids from here.
pub(crate) fn symbol_ids(doc: &SchDoc, document: &str) -> (Vec<Uuid>, SourceIds) {
    let mut ids = SourceIds::new(document, "symbol");
    let uuids = (doc.components.iter().enumerate())
        .map(|(i, c)| ids.id(&c.unique_id, &c.current_part_id.to_string(), i))
        .collect();
    (uuids, ids)
}

/// The child sheet id of each sheet symbol of `doc`, by index.
pub(crate) fn child_sheet_ids(doc: &SchDoc, document: &str) -> (Vec<Uuid>, SourceIds) {
    let mut ids = SourceIds::new(document, "sheet");
    let uuids = (doc.sheet_symbols.iter().enumerate())
        .map(|(i, s)| ids.id(&s.unique_id, "", i))
        .collect();
    (uuids, ids)
}

/// Altium sheet -> Signex sheet coordinates.
pub(crate) struct Frame {
    pub(crate) height: f64,
}

impl Frame {
    pub(crate) fn world(&self, p: Pt) -> Point {
        Point::new(mm(p.x), mm(self.height - p.y))
    }
}

/// Nearest Signex paper name for an Altium drawing size (mils).
fn paper_name(size: Pt) -> &'static str {
    let (w, h) = (size.x.max(size.y) * 0.0254, size.x.min(size.y) * 0.0254);
    const SIZES: &[(&str, f64, f64)] = &[
        ("A5", 210.0, 148.0),
        ("A4", 297.0, 210.0),
        ("Letter", 279.4, 215.9),
        ("Legal", 355.6, 215.9),
        ("A3", 420.0, 297.0),
        ("Tabloid", 431.8, 279.4),
        ("A2", 594.0, 420.0),
        ("A1", 841.0, 594.0),
        ("A0", 1189.0, 841.0),
    ];
    SIZES
        .iter()
        .find(|(_, pw, ph)| *pw >= w - 1.0 && *ph >= h - 1.0)
        .map_or("A0", |(n, _, _)| *n)
}

fn title_block(params: &Params) -> HashMap<String, String> {
    let mut tb = HashMap::new();
    for (signex, altium) in [
        ("title", "title"),
        ("rev", "revision"),
        ("date", "date"),
        ("company", "companyname"),
        ("comment1", "documentnumber"),
        ("comment2", "author"),
    ] {
        // A reference nothing answers leaves its field empty.
        if let Some(v) = params.get(altium).and_then(|v| params.find(v, None)) {
            tb.insert(signex.to_string(), v.to_string());
        }
    }
    tb
}

// ---------------------------------------------------------------------------
// Components
// ---------------------------------------------------------------------------

/// Library symbols, deduplicated by library reference and geometry.
#[derive(Default)]
struct LibTable {
    symbols: HashMap<String, LibSymbol>,
    /// Fingerprint of each registered symbol's geometry.
    shapes: HashMap<String, String>,
}

impl LibTable {
    /// Register `sym` under `base`, reusing an identical entry or adding
    /// a numbered variant when the same reference has different geometry.
    fn intern(&mut self, base: &str, mut sym: LibSymbol) -> String {
        let print = fingerprint(&sym);
        for n in 1.. {
            let id = if n == 1 {
                base.to_string()
            } else {
                format!("{base}~{n}")
            };
            match self.shapes.get(&id) {
                Some(existing) if *existing == print => return id,
                Some(_) => continue,
                None => {
                    sym.id = id.clone();
                    self.shapes.insert(id.clone(), print);
                    self.symbols.insert(id.clone(), sym);
                    return id;
                }
            }
        }
        unreachable!("1.. is unbounded")
    }
}

fn fingerprint(sym: &LibSymbol) -> String {
    format!("{:?}{:?}", sym.graphics, sym.pins)
}

/// Inverse of a placement: Altium absolute -> symbol-local (both mils, Y up).
///
/// The placement is taken as `abs = origin + R(orientation) * M(local)`
/// with `M` the X mirror. Converting back through Signex's matching
/// transform (see [`placement`]) lands every point exactly where it was,
/// whichever order Altium composes the two in.
struct Placement {
    origin: Pt,
    quarter_turns: u8,
    mirrored: bool,
}

impl Placement {
    /// The placement of a placed part.
    fn of(comp: &Component) -> Self {
        Self {
            origin: comp.location,
            quarter_turns: comp.orientation,
            mirrored: comp.mirrored,
        }
    }

    fn local(&self, p: Pt) -> Pt {
        let (dx, dy) = (p.x - self.origin.x, p.y - self.origin.y);
        // R(-theta) for quarter turns.
        let (x, y) = match self.quarter_turns & 3 {
            0 => (dx, dy),
            1 => (dy, -dx),
            2 => (-dx, -dy),
            _ => (-dy, dx),
        };
        if self.mirrored {
            Pt::new(-x, y)
        } else {
            Pt::new(x, y)
        }
    }

    /// A direction (quarter turns, CCW) in local terms.
    fn local_turns(&self, abs_turns: u8) -> u8 {
        let r = (4 + (abs_turns & 3) - (self.quarter_turns & 3)) & 3;
        // Mirroring X maps angle a to 180 - a.
        if self.mirrored { (6 - r) & 3 } else { r }
    }
}

/// Signex `(rotation, mirror_x, mirror_y)` reproducing an Altium placement.
pub(crate) fn placement(orientation: u8, mirrored: bool) -> (f64, bool, bool) {
    let theta = f64::from(orientation & 3) * 90.0;
    if mirrored {
        (deg(-theta), false, true)
    } else {
        (theta, false, false)
    }
}

fn lib_pt(p: Pt) -> Point {
    Point::new(mm(p.x), mm(p.y))
}

/// A placed part and the pictures of its images, as graphics of its
/// symbol (#108).
struct Part<'a> {
    comp: &'a Component,
    pictures: Vec<LibGraphic>,
}

fn component(
    part: Part<'_>,
    frame: &Frame,
    setup: &altium_format::sch::SheetSetup,
    params: &Params,
    parts: &PartValues,
    libs: &mut LibTable,
    report: &mut Report,
) -> Symbol {
    let Part { comp, pictures } = part;
    let place = Placement::of(comp);
    let in_mode = |mode: i32| mode == comp.display_mode;
    let unit_of = |part: i32| u32::try_from(part).ok().filter(|&p| p > 0).unwrap_or(0);

    let mut graphics = Vec::new();
    for (part, mode, shape) in &comp.shapes {
        if !in_mode(*mode) {
            continue;
        }
        let shape = resolve_shape(shape, |t| params.resolve(t, Some(comp), report));
        for g in lib_graphic(&shape, &place, setup, report) {
            graphics.push(LibGraphic {
                unit: unit_of(*part),
                body_style: 1,
                graphic: g,
                authored_fill: None,
            });
        }
    }
    graphics.extend(pictures);
    let write = |p: &APin| LibPin {
        unit: unit_of(p.owner_part_id),
        body_style: 1,
        pin: lib_pin(p, &place),
    };
    let pins = pin_numbers::sheet_pins(comp, write, report);

    let designator = comp
        .designator
        .as_ref()
        .map(|d| d.text.clone())
        .unwrap_or_default();
    let PartValue {
        value,
        text: value_source,
        comment,
        replaced,
    } = PartValue::of(comp, params, parts, report);
    let footprint = comp.footprint().unwrap_or_default().to_string();

    let lib = LibSymbol {
        id: String::new(),
        reference: designator_prefix(&designator),
        value: value.clone(),
        footprint: footprint.clone(),
        datasheet: String::new(),
        description: comp.description.clone(),
        keywords: String::new(),
        fp_filters: String::new(),
        in_bom: true,
        on_board: true,
        in_pos_files: true,
        duplicate_pin_numbers_are_jumpers: false,
        graphics,
        pins,
        show_pin_numbers: true,
        show_pin_names: true,
        pin_name_offset: 0.0,
    };
    let base = format!("import:{}", comp.lib_reference);
    let bodies = libs.symbols.len();
    let lib_id = libs.intern(&base, lib);
    if libs.symbols.len() > bodies {
        report_body_styles(comp, params, setup, report);
    }

    let mut fields = HashMap::new();
    let mut datasheet = String::new();
    for p in &comp.parameters {
        let name = p.name.as_str();
        if ["Comment", "Value"]
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let text = params.resolve(&p.text.text, Some(comp), report);
        if text.is_empty() || text == "*" {
            continue;
        }
        if ["Datasheet", "HelpURL", "ComponentLink1URL"]
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
            && datasheet.is_empty()
        {
            datasheet = text.clone();
        }
        fields.insert(name.to_string(), text);
    }
    if !comp.design_item_id.is_empty() {
        fields.insert("DesignItemId".into(), comp.design_item_id.clone());
    }
    if let Some(c) = comment.as_ref().filter(|c| **c != value) {
        fields.insert("Comment".into(), c.clone());
    }

    if let Some(hidden) = replaced {
        keep_source_value(&mut fields, hidden);
    }

    let turn = placement(comp.orientation, comp.mirrored);
    let (rotation, mirror_x, mirror_y) = turn;
    let field = |t: &Text| sheet_text::field(t, turn, frame, setup);
    // What a shown part text's font loses in Signex, per text (#106).
    let style = |t: &Text, kind: &str, words: &str, report: &mut Report| {
        if !t.hidden {
            let holds = sheet_text::Holds::StyleAndTurn;
            sheet_text::report_style(setup, t.font_id, holds, (kind, words), report);
        }
    };
    if let Some(d) = comp.designator.as_ref() {
        style(d, "designator", &designator, report);
    }
    if let Some(v) = value_source {
        style(v, "value", &value, report);
    }
    let built_in = part_texts::BuiltIn {
        value: &value,
        footprint: &footprint,
        datasheet: &datasheet,
        designator: &designator,
    };
    let kept = part_texts::Kept {
        drawn: value_source,
        fields: &fields,
        built_in: &built_in,
    };
    let field_texts = part_texts::shown_texts(
        comp,
        params,
        &kept,
        field,
        |t, name, report| style(t, "parameter", name, report),
        report,
    );
    Symbol {
        uuid: Uuid::new_v4(),
        lib_id,
        reference: designator,
        value,
        footprint,
        datasheet,
        position: frame.world(comp.location),
        rotation,
        mirror_x,
        mirror_y,
        unit: u32::try_from(comp.current_part_id)
            .ok()
            .filter(|&u| u > 0)
            .unwrap_or(1),
        ref_text: comp.designator.as_ref().map(field),
        val_text: value_source.map(field),
        fields_user_placed: true,
        fields,
        field_texts,
        ..Default::default()
    }
}

/// What the texts of a new library body lose of their fonts: a body text
/// holds bold and italic, not the family (#106). Said once per body, not
/// per unit or placement.
fn report_body_styles(
    comp: &Component,
    params: &Params,
    setup: &altium_format::sch::SheetSetup,
    report: &mut Report,
) {
    let holds = sheet_text::Holds::BoldItalic;
    for (_, mode, shape) in &comp.shapes {
        if *mode != comp.display_mode {
            continue;
        }
        // The words the body shows, as `component` resolves them; a
        // reference that does not resolve was reported there already.
        let shape = resolve_shape(shape, |t| {
            params.find(t, Some(comp)).unwrap_or(t).to_string()
        });
        let (font_id, what) = match &*shape {
            Shape::Label(t) if t.hidden => continue,
            Shape::Label(t) => (t.font_id, ("symbol text", t.text.as_str())),
            Shape::TextFrame { font_id, text, .. } => {
                (*font_id, ("symbol text frame", text.as_str()))
            }
            _ => continue,
        };
        sheet_text::report_style(setup, font_id, holds, what, report);
    }
}

/// "R?" / "U12" / "IC3A" -> "R" / "U" / "IC".
fn designator_prefix(designator: &str) -> String {
    let prefix: String = designator
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '#' || *c == '_')
        .collect();
    if prefix.is_empty() {
        "U".into()
    } else {
        prefix
    }
}

fn lib_pin(p: &APin, place: &Placement) -> Pin {
    // Altium: location is the body end, rotation points at the hot end.
    // Signex: position is the hot end, rotation points at the body.
    let hot = place.local(p.hot_end());
    let turns = place.local_turns(p.rotation);
    Pin {
        direction: direction(p.electrical),
        shape_style: pin_shape(p.symbols),
        inside_mark: None,
        position: lib_pt(hot),
        rotation: f64::from((turns + 2) & 3) * 90.0,
        length: mm(p.length),
        name: overline::name(&p.name),
        number: p.designator.clone(),
        visible: !p.hidden,
        name_visible: p.show_name,
        number_visible: p.show_designator,
    }
}

fn direction(e: Electrical) -> PinDirection {
    match e {
        Electrical::Input => PinDirection::Input,
        Electrical::InputOutput => PinDirection::Bidirectional,
        Electrical::Output => PinDirection::Output,
        Electrical::OpenCollector => PinDirection::OpenDrainLow,
        Electrical::Passive => PinDirection::Passive,
        Electrical::HiZ => PinDirection::ThreeStatable,
        Electrical::OpenEmitter => PinDirection::OpenDrainHigh,
        Electrical::Power => PinDirection::PowerInput,
    }
}

fn pin_shape(s: PinSymbols) -> PinShapeStyle {
    let clock = s.inner_edge == PinSymbols::CLOCK;
    let dot = s.outer_edge == PinSymbols::DOT;
    match (clock, dot) {
        (true, true) => PinShapeStyle::InvertedClockBubble,
        (true, false) => PinShapeStyle::ClockTriangle,
        (false, true) => PinShapeStyle::InvertedBubble,
        (false, false) => PinShapeStyle::Plain,
    }
}

// ---------------------------------------------------------------------------
// Power ports, ports, labels, sheets
// ---------------------------------------------------------------------------

/// Altium power-port style -> Signex built-in power symbol, plus the
/// orientation (quarter turns) that symbol is drawn at unrotated.
fn power_style(style: i64) -> (&'static str, u8) {
    match style {
        0 => ("power:circle", 1),
        1 => ("power:arrow", 1),
        3 => ("power:wave", 1),
        4 => ("power:GND", 3),
        5 => ("power:GNDREF", 3),
        6 => ("power:Earth", 3),
        _ => ("power:bar", 1),
    }
}

fn power_port(pp: &PowerPort, frame: &Frame, libs: &mut LibTable) -> Symbol {
    let (lib_id, natural) = power_style(pp.style);
    libs.symbols
        .entry(lib_id.to_string())
        .or_insert_with(|| LibSymbol {
            id: lib_id.to_string(),
            reference: "#PWR".into(),
            value: String::new(),
            footprint: String::new(),
            datasheet: String::new(),
            description: String::new(),
            keywords: String::new(),
            fp_filters: String::new(),
            in_bom: false,
            on_board: false,
            in_pos_files: false,
            duplicate_pin_numbers_are_jumpers: false,
            graphics: Vec::new(),
            pins: vec![LibPin {
                unit: 0,
                body_style: 1,
                pin: Pin {
                    direction: PinDirection::PowerInput,
                    shape_style: PinShapeStyle::Plain,
                    inside_mark: None,
                    position: Point::ZERO,
                    rotation: 0.0,
                    length: 0.0,
                    name: String::new(),
                    number: "1".into(),
                    visible: false,
                    name_visible: false,
                    number_visible: false,
                },
            }],
            show_pin_numbers: false,
            show_pin_names: false,
            pin_name_offset: 0.0,
        });
    let rotation = f64::from((4 + pp.orientation - natural) & 3) * 90.0;
    let position = frame.world(pp.location);
    Symbol {
        uuid: Uuid::new_v4(),
        lib_id: lib_id.into(),
        reference: "#PWR?".into(),
        value: overline::name(&pp.text),
        position,
        rotation,
        is_power: true,
        in_bom: false,
        val_text: Some(TextProp {
            font_family: None,
            style: Default::default(),
            position: Point::new(position.x, position.y - 2.54),
            rotation: 0.0,
            font_size: signex_types::schematic::SCHEMATIC_TEXT_MM,
            justify_h: HAlign::Center,
            justify_v: VAlign::Center,
            hidden: !pp.show_net_name,
        }),
        fields_autoplaced: true,
        ..Default::default()
    }
}

fn io_direction(io: u8) -> &'static str {
    match io {
        1 => "output",
        2 => "input",
        3 => "bidirectional",
        _ => "passive",
    }
}

fn port_label(port: &Port, scope: PortScope, contacts: &Contacts, frame: &Frame) -> Label {
    let (position, turns) = contacts.end_of(port);
    let (rotation, justify) = sheet_text::flag(turns);
    Label {
        font_family: None,
        style: Default::default(),
        locked: false,
        uuid: Uuid::new_v4(),
        text: overline::name(&port.name),
        position: frame.world(position),
        rotation,
        label_type: match scope {
            PortScope::Hierarchical => LabelType::Hierarchical,
            PortScope::Global => LabelType::Global,
        },
        shape: io_direction(port.io_type).into(),
        font_size: signex_types::schematic::SCHEMATIC_TEXT_MM,
        justify,
        justify_v: VAlign::Bottom,
        unknown_columns: Default::default(),
    }
}

fn label(
    t: &Text,
    label_type: LabelType,
    shape: &str,
    frame: &Frame,
    setup: &altium_format::sch::SheetSetup,
) -> Label {
    let (rotation, h, v) = sheet_text::free(t);
    Label {
        font_family: sheet_text::family(setup, t.font_id),
        style: sheet_text::style(setup, t.font_id),
        locked: false,
        uuid: Uuid::new_v4(),
        text: overline::name(&t.text),
        position: frame.world(t.location),
        rotation,
        label_type,
        shape: shape.into(),
        font_size: setup.font_size(t.font_id) * MM_PER_PT,
        justify: h,
        justify_v: v,
        unknown_columns: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use signex_types::schematic::SymbolTransform;

    /// Every placement round-trips: local -> Signex world == Altium world.
    #[test]
    fn placement_round_trips_through_symbol_transform() {
        let frame = Frame { height: 8000.0 };
        let origin = Pt::new(1000.0, 2000.0);
        let probe = Pt::new(1300.0, 1900.0);
        for turns in 0..4u8 {
            for mirrored in [false, true] {
                let place = Placement {
                    origin,
                    quarter_turns: turns,
                    mirrored,
                };
                let local = place.local(probe);
                let (rotation, mirror_x, mirror_y) = placement(turns, mirrored);
                let t = SymbolTransform {
                    origin: frame.world(origin),
                    rotation_deg: rotation,
                    mirror_x,
                    mirror_y,
                };
                let got = t.apply(lib_pt(local));
                let want = frame.world(probe);
                assert!(
                    (got.x - want.x).abs() < 1e-6 && (got.y - want.y).abs() < 1e-6,
                    "turns={turns} mirrored={mirrored}: {got:?} != {want:?}"
                );
            }
        }
    }

    #[test]
    fn local_turns_follow_points() {
        // A direction maps like the vector it names.
        let origin = Pt::new(0.0, 0.0);
        for turns in 0..4u8 {
            for mirrored in [false, true] {
                let place = Placement {
                    origin,
                    quarter_turns: turns,
                    mirrored,
                };
                for d in 0..4u8 {
                    let (dx, dy) = altium_format::sch::quarter_turn_dir(d);
                    let v = place.local(Pt::new(dx, dy));
                    let (ex, ey) = altium_format::sch::quarter_turn_dir(place.local_turns(d));
                    assert!(
                        (v.x - ex).abs() < 1e-9 && (v.y - ey).abs() < 1e-9,
                        "turns={turns} mirrored={mirrored} d={d}"
                    );
                }
            }
        }
    }

    #[test]
    fn designator_prefixes() {
        assert_eq!(designator_prefix("R?"), "R");
        assert_eq!(designator_prefix("IC12"), "IC");
        assert_eq!(designator_prefix("?"), "U");
    }

    #[test]
    fn paper_names() {
        assert_eq!(paper_name(Pt::new(11500.0, 7600.0)), "A4");
        assert_eq!(paper_name(Pt::new(15500.0, 11100.0)), "A3");
        assert_eq!(paper_name(Pt::new(42000.0, 32000.0)), "A0");
    }
}
