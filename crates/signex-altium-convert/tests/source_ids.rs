//! A re-import of the same document gives the same ids for its footprints,
//! symbols and child sheets (and so its sheet instance paths); another
//! document key gives other ids.

use altium_format::pcb::PcbDoc;
use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::sch::SchOptions;
use uuid::Uuid;

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

fn footprint_ids(document: &str) -> Vec<Uuid> {
    let doc = PcbDoc::open(sample("simple.PcbDoc")).unwrap();
    let mut report = Report::default();
    let board = signex_altium_convert::pcb::convert_document(&doc, document, &mut report).unwrap();
    assert!(
        !report
            .items()
            .iter()
            .any(|i| i.code == "pcb.source_id_fallback")
    );
    board.footprints.iter().map(|f| f.uuid).collect()
}

fn sheet_ids(document: &str) -> (Vec<Uuid>, Vec<Uuid>) {
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    let opts = SchOptions {
        document: document.into(),
        ..Default::default()
    };
    let mut report = Report::default();
    let sheet = signex_altium_convert::sch::convert(&doc, &opts, &mut report);
    assert!(
        !report
            .items()
            .iter()
            .any(|i| i.code == "sch.source_id_fallback")
    );
    (
        sheet.symbols.iter().map(|s| s.uuid).collect(),
        sheet.child_sheets.iter().map(|c| c.uuid).collect(),
    )
}

#[test]
fn a_re_import_keeps_footprint_ids() {
    let first = footprint_ids("simple.PcbDoc");
    assert!(!first.is_empty());
    assert_eq!(first, footprint_ids("simple.PcbDoc"));
    assert_ne!(first, footprint_ids("other/simple.PcbDoc"));
}

#[test]
fn a_re_import_keeps_symbol_and_child_sheet_ids() {
    let (symbols, sheets) = sheet_ids("simple.SchDoc");
    assert!(!symbols.is_empty() && !sheets.is_empty());
    // Every symbol keeps its id: parts and power ports by their source id.
    let again = sheet_ids("simple.SchDoc");
    assert_eq!(symbols, again.0);
    assert_eq!(sheets, again.1, "the child sheet, so its instance path");
    // A project import keys the sheet by its project path; opened alone,
    // by its file name: the same document at the project root agrees.
    assert_eq!(symbols, sheet_ids("Simple.SchDoc").0);
    let moved = sheet_ids("sub/simple.SchDoc");
    assert!(symbols.iter().all(|s| !moved.0.contains(s)));
}

/// #89 review: power ports are keyed by their own source id, so deleting
/// or reordering one does not re-id the others.
#[test]
fn power_port_ids_survive_a_delete_and_a_reorder() {
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    let power: Vec<_> = doc.power_ports.iter().filter(|p| !p.cross_sheet).collect();
    assert!(power.len() >= 2, "the sample has power ports");
    assert!(power.iter().all(|p| !p.unique_id.trim().is_empty()));
    let ids_of = |doc: &SchDoc| -> Vec<(String, Uuid)> {
        let opts = SchOptions {
            document: "simple.SchDoc".into(),
            ..Default::default()
        };
        let sheet = signex_altium_convert::sch::convert(doc, &opts, &mut Report::default());
        // Power-port symbols follow the parts, in the ports' order.
        let ports = doc.power_ports.iter().filter(|p| !p.cross_sheet);
        let first = doc.components.len();
        ports
            .zip(&sheet.symbols[first..])
            .map(|(p, s)| (p.unique_id.clone(), s.uuid))
            .collect()
    };
    let all = ids_of(&doc);
    let index_of = |doc: &SchDoc, id: &str| doc.power_ports.iter().position(|p| p.unique_id == id);
    let check = |changed: &SchDoc| {
        // Precondition: at least one surviving placed port (a cross-sheet
        // one is no symbol) sits at another record index, so an
        // index-keyed id would have changed.
        let moved = (changed.power_ports.iter())
            .filter(|p| !p.cross_sheet)
            .any(|p| index_of(changed, &p.unique_id) != index_of(&doc, &p.unique_id));
        assert!(moved, "the change moves a port to another index");
        for (source, id) in ids_of(changed) {
            let before = all.iter().find(|(s, _)| *s == source).map(|(_, i)| *i);
            assert_eq!(before, Some(id), "{source}");
        }
    };
    // Reordered: every port moves.
    let mut reversed = doc.clone();
    reversed.power_ports.reverse();
    check(&reversed);
    // One deleted: the ports after it move up.
    let mut fewer = doc.clone();
    fewer.power_ports.remove(0);
    check(&fewer);
}
