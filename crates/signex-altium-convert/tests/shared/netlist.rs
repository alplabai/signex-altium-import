//! Signex's own project netlist of converted sheets, for tests that a
//! design's nets join across sheets as the source joins them (#119).

use std::collections::HashMap;

use signex_types::schematic::{
    LibPin, LibSymbol, Pin, PinDirection, PinShapeStyle, Point, SchematicSheet, Symbol,
};

/// A part `reference` with one pin `1` whose end is at `at`, on `sheet`.
pub fn one_pin_part(sheet: &mut SchematicSheet, reference: &str, at: Point) {
    let lib_id = format!("test:{reference}");
    let pin = Pin {
        direction: PinDirection::Passive,
        shape_style: PinShapeStyle::Plain,
        inside_mark: None,
        position: Point::new(0.0, 0.0),
        rotation: 0.0,
        length: 0.0,
        name: String::new(),
        number: "1".into(),
        visible: true,
        name_visible: true,
        number_visible: true,
    };
    let symbol = LibSymbol {
        id: lib_id.clone(),
        reference: String::new(),
        value: String::new(),
        footprint: String::new(),
        datasheet: String::new(),
        description: String::new(),
        keywords: String::new(),
        fp_filters: String::new(),
        in_bom: true,
        on_board: true,
        in_pos_files: true,
        duplicate_pin_numbers_are_jumpers: false,
        graphics: Vec::new(),
        pins: vec![LibPin {
            unit: 0,
            body_style: 1,
            pin,
        }],
        show_pin_numbers: true,
        show_pin_names: true,
        pin_name_offset: 0.0,
    };
    sheet.lib_symbols.insert(lib_id.clone(), symbol);
    sheet.symbols.push(Symbol {
        uuid: uuid::Uuid::new_v4(),
        lib_id,
        reference: reference.into(),
        position: at,
        ..Default::default()
    });
}

/// A flat project of `sheets` (each a root page) as Signex nets it.
pub fn project_netlist(sheets: Vec<(&str, SchematicSheet)>) -> signex_net::ProjectNetlist {
    use signex_net::{ProjectGraph, ProjectRoot, SheetKey, build_project_netlist};
    let roots: Vec<ProjectRoot> = sheets
        .iter()
        .map(|(key, _)| ProjectRoot {
            key: SheetKey::new(*key),
        })
        .collect();
    let sheets: HashMap<SheetKey, SchematicSheet> = sheets
        .into_iter()
        .map(|(key, sheet)| (SheetKey::new(key), sheet))
        .collect();
    let resolved: HashMap<SheetKey, HashMap<String, SheetKey>> =
        sheets.keys().map(|k| (k.clone(), HashMap::new())).collect();
    build_project_netlist(&ProjectGraph {
        sheets: &sheets,
        resolved: &resolved,
        roots: &roots,
    })
}

/// Whether pin 1 of parts `a` and `b` is on one net.
pub fn on_one_net(p: &signex_net::ProjectNetlist, a: &str, b: &str) -> bool {
    let has = |net: &signex_types::net::Net, reference: &str| {
        net.terminals
            .iter()
            .any(|t| t.reference == reference && t.pin == "1")
    };
    p.netlist.nets.iter().any(|net| has(net, a) && has(net, b))
}
