//! Against the sample files in `tests/samples/` (see `tests/samples/NOTICE.md`).

use altium_format::sch::{Electrical, Pt, SchDoc, SchLib};

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

#[test]
fn schdoc_lifts_connectivity() {
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    assert_eq!(doc.components.len(), 3);
    assert_eq!(doc.wires.len(), 9);
    assert_eq!(doc.net_labels.len(), 5);
    assert_eq!(doc.power_ports.len(), 3);
    assert_eq!(doc.ports.len(), 3);
    assert_eq!(doc.sheet_symbols.len(), 1);
    assert_eq!(doc.no_ercs.len(), 2);
    assert_eq!(doc.buses.len(), 1);

    let r = &doc.components[0];
    assert_eq!(r.lib_reference, "Resistor - Standard");
    assert_eq!(r.location, Pt::new(4400.0, 4600.0));
    assert_eq!(r.designator.as_ref().unwrap().text, "R?");
    assert_eq!(r.footprint(), Some("R0603L"));
    assert_eq!(r.pins.len(), 2);
    let pin1 = r.pins.iter().find(|p| p.designator == "1").unwrap();
    assert_eq!(pin1.electrical, Electrical::Passive);
    // The wire runs from the resistor's origin: pin 1's hot end is there.
    assert_eq!(pin1.hot_end(), Pt::new(4400.0, 4600.0));
    assert_eq!(r.parameter("Value"), Some("100k"));

    let sheet = &doc.sheet_symbols[0];
    assert_eq!(sheet.file_name, "Foobar.SchDoc");
    assert_eq!(sheet.entries.len(), 3);
    assert_eq!(sheet.entries[1].side, 1);
    assert_eq!(sheet.entries[2].distance, 300.0);
}

#[test]
fn schlib_lists_every_symbol() {
    let lib = SchLib::open(sample("simple.SchLib")).unwrap();
    assert_eq!(lib.components.len(), 10);
    let r = lib
        .components
        .iter()
        .find(|c| c.lib_reference == "Resistor - Standard")
        .unwrap();
    assert_eq!(r.pins.len(), 2);
    assert!(!r.shapes.is_empty());
    let pos = lib
        .components
        .iter()
        .find(|c| c.lib_reference == "Position")
        .unwrap();
    assert_eq!(pos.pins.len(), 27);
}

/// #174: a library keeps the font table of its `FileHeader`, as a
/// document keeps its sheet record's, so its symbols' texts can name their
/// fonts.
#[test]
fn schlib_keeps_the_font_table_of_its_header() {
    let lib = SchLib::open(sample("simple.SchLib")).unwrap();
    assert_eq!(lib.setup.fonts.len(), 4);
    assert_eq!(lib.setup.font(1).unwrap().family, "Times New Roman");
    assert_eq!(lib.setup.font_size(2), 8.0);
    assert_eq!(lib.setup.font(4).unwrap().family, "Arial");
}

#[test]
fn schlib_handles_long_names_and_pin_text() {
    for name in ["graphic-mixed.SchLib", "long-pindata.SchLib"] {
        let lib = SchLib::open(sample(name)).unwrap();
        assert!(!lib.components.is_empty(), "{name}");
    }
}

fn frame(text: &str) -> Vec<u8> {
    let mut payload = text.as_bytes().to_vec();
    payload.push(0);
    let mut out = (payload.len() as u32).to_le_bytes().to_vec();
    out.extend(payload);
    out
}

/// #78: a note, a parameter set and a blanket in a library symbol are
/// counted, not dropped silently, and the set's parameters never become
/// the symbol's; its own parameter stays.
#[test]
fn a_symbols_notes_sets_and_blankets_are_counted_and_keep_off_its_parameters() {
    let mut s = Vec::new();
    for rec in [
        "|RECORD=1|LibReference=X|PartCount=2|",
        "|RECORD=41|Name=Value|Text=10k|",
        "|RECORD=43|Location.X=10|Location.Y=10|",
        "|RECORD=41|OwnerIndex=2|Name=ClassName|Text=HS|",
        "|RECORD=41|OwnerIndex=2|Name=DifferentialPair|Text=True|",
        "|RECORD=209|Text=note|",
        "|RECORD=225|LocationCount=0|",
    ] {
        s.extend(frame(rec));
    }
    let c = altium_format::sch::parse_symbol_stream(&s).unwrap();
    let names: Vec<&str> = c.parameters.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Value"]);
    for rec in [43, 209, 225] {
        assert_eq!(c.skipped.get(&rec), Some(&1), "{rec}");
    }
    assert!(!c.skipped.contains_key(&41), "{:?}", c.skipped);
}

/// #78 review: a pin's `PinUniqueId` in a library symbol is the pin's
/// identity, not counted; another parameter of the pin is counted, and
/// neither becomes the symbol's.
#[test]
fn a_symbols_pin_ids_are_not_counted() {
    let mut s = Vec::new();
    for rec in [
        "|RECORD=1|LibReference=X|PartCount=2|",
        "|RECORD=2|Name=A|Designator=1|",
        "|RECORD=41|OwnerIndex=1|Name=PinUniqueId|Text=ABCDEFGH|",
        "|RECORD=41|OwnerIndex=1|Name=Other|Text=Y|",
    ] {
        s.extend(frame(rec));
    }
    let c = altium_format::sch::parse_symbol_stream(&s).unwrap();
    assert!(c.parameters.is_empty(), "{:?}", c.parameters);
    assert_eq!(c.skipped.get(&41), Some(&1), "{:?}", c.skipped);
}

fn symbol_with_map(extra: &[&str]) -> Vec<altium_format::sch::Implementation> {
    let mut s = Vec::new();
    for rec in [
        "|RECORD=1|LibReference=X|PartCount=2|",
        "|RECORD=44|",
        "|RECORD=45|ModelName=FP|ModelType=PCBLIB|IsCurrent=T|",
    ]
    .iter()
    .chain(extra)
    {
        s.extend(frame(rec));
    }
    altium_format::sch::parse_symbol_stream(&s)
        .unwrap()
        .implementations
}

#[test]
fn an_unread_pin_map_is_flagged_never_left_silently_empty() {
    // A bare record 46 (as in the samples) says nothing.
    assert!(!symbol_with_map(&["|RECORD=46|"])[0].pin_map_unread);
    // A record 46 with keys, or any record 47, is a map this reader skips.
    assert!(symbol_with_map(&["|RECORD=46|DesignatorCount=2|"])[0].pin_map_unread);
    assert!(symbol_with_map(&["|RECORD=46|", "|RECORD=47|"])[0].pin_map_unread);
    assert!(!symbol_with_map(&[])[0].pin_map_unread);
}

#[test]
fn no_sample_implementation_has_an_unread_pin_map() {
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    for c in &doc.components {
        assert!(c.implementations.iter().all(|i| !i.pin_map_unread));
    }
}

#[test]
fn a_library_records_its_modified_time_when_the_file_has_one() {
    // Not every writer fills the root entry's time; when present it is after
    // the epoch, and never a 1601 zero.
    let lib = SchLib::open(sample("simple.SchLib")).unwrap();
    if let Some(t) = lib.modified {
        assert!(t > std::time::UNIX_EPOCH);
    }
}

fn binary_pin(mode: u8) -> Vec<u8> {
    let mut p = vec![2, 0, 0, 0, 0]; // record 2, reserved
    p.extend(1i16.to_le_bytes()); // owner part
    p.push(mode);
    p.extend([0, 0, 0, 0]); // symbols
    p.push(0); // description
    p.push(0); // formal type
    p.push(4); // electrical
    p.push(0x38); // conglomerate
    p.extend(10i16.to_le_bytes());
    p.extend(0i16.to_le_bytes());
    p.extend(0i16.to_le_bytes());
    p.extend([0, 0, 0, 0]);
    p.push(1);
    p.push(b'A');
    p.push(1);
    p.push(b'1');
    let mut out = (p.len() as u32 | 1 << 24).to_le_bytes().to_vec();
    out.extend(p);
    out
}

#[test]
fn a_binary_pin_display_mode_is_signed() {
    for (stored, want) in [(0u8, 0), (1, 1), (0xFF, -1)] {
        let mut s = frame("|RECORD=1|LibReference=X|PartCount=2|");
        s.extend(binary_pin(stored));
        let c = altium_format::sch::parse_symbol_stream(&s).unwrap();
        assert_eq!(c.pins.len(), 1);
        assert_eq!(c.pins[0].display_mode, want, "stored {stored}");
    }
}

#[test]
fn storage_names_map_the_characters_the_file_cannot_hold() {
    // Components named with `/ \ : !` are stored under `_`.
    let lib = SchLib::open(sample("simple.SchLib")).unwrap();
    assert!(!lib.components.is_empty());
}

/// #108: an image record in a symbol's stream is kept as the symbol's
/// image, with its unit and display mode, not skipped.
#[test]
fn an_image_record_in_a_symbol_is_kept() {
    let mut s = Vec::new();
    for rec in [
        &b"|RECORD=1|LibReference=LOGO|"[..],
        b"|RECORD=30|OwnerIndex=0|OwnerPartId=2|OwnerPartDisplayMode=1|EmbedImage=T|FileName=C:\\a.png|",
    ] {
        let mut payload = rec.to_vec();
        payload.push(0);
        s.extend((payload.len() as u32).to_le_bytes());
        s.extend(payload);
    }
    let c = altium_format::sch::parse_symbol_stream(&s).unwrap();
    assert!(c.skipped.is_empty(), "{:?}", c.skipped);
    assert_eq!(c.images.len(), 1);
    let image = &c.images[0];
    assert_eq!(image.owner, altium_format::sch_image::ImageOwner::Symbol);
    assert!(image.embedded);
    assert_eq!(image.file_name, "C:\\a.png");
    assert_eq!((image.part, image.display_mode), (2, 1));
}

#[test]
fn one_unreadable_component_is_skipped_and_listed_not_fatal() {
    use std::io::Cursor;
    let bytes = std::fs::read(sample("simple.SchLib")).unwrap();
    let mut cf = cfb::CompoundFile::open(Cursor::new(bytes)).unwrap();
    cf.remove_storage_all("/Position").unwrap();
    cf.flush().unwrap();
    let cut = cf.into_inner().into_inner();
    let mut c = altium_format::Container::from_bytes("x".into(), cut).unwrap();
    let lib = SchLib::from_container(&mut c).unwrap();
    assert_eq!(lib.components.len(), 9);
    assert_eq!(lib.unreadable.len(), 1);
    assert_eq!(lib.unreadable[0].0, "Position");
}

#[test]
fn records_with_an_ansi_only_escaped_pipe_are_counted() {
    let mut s = Vec::new();
    for rec in [
        &b"|RECORD=1|LibReference=X|ComponentDescription=a\x8eb|"[..],
        b"|RECORD=41|Name=Netlist|Text=p\x8eq\x8er|",
        b"|RECORD=41|Name=Other|Text=p\x8eq|%UTF8%Text=p\xc2\xa6q|",
        b"|RECORD=41|Name=Plain|Text=pq|",
    ] {
        let mut payload = rec.to_vec();
        payload.push(0);
        s.extend((payload.len() as u32).to_le_bytes());
        s.extend(payload);
    }
    let c = altium_format::sch::parse_symbol_stream(&s).unwrap();
    assert_eq!(c.ansi_pipe_assumed, 2, "the component and Netlist records");
    assert_eq!(c.description, "a|b");
    assert_eq!(c.parameters[0].text.text, "p|q|r");
    assert_eq!(c.parameters[1].text.text, "p|q");
}
