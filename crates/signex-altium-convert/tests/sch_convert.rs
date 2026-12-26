use altium_format::sch::SchDoc;
use signex_altium_convert::Report;
use signex_altium_convert::sch::{ImageNames, SchOptions, convert, convert_with_images};
use signex_types::format::SnxSchematic;
use signex_types::schematic::{LabelType, Point, SymbolTransform};

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/samples")
        .join(name)
}

fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4
}

#[test]
fn the_sample_sheet_needs_no_added_junction() {
    // Every T on it has the source's junction (#28).
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    let mut report = Report::default();
    let _sheet = convert(&doc, &SchOptions::default(), &mut report);
    let items = report.items().iter();
    let added = items.filter(|i| i.code == "sch.junction_added");
    assert_eq!(added.count(), 0);
}

fn image_codes(report: &Report) -> Vec<&'static str> {
    (report.items().iter())
        .map(|i| i.code)
        .filter(|c| c.contains("image"))
        .collect()
}

/// The sample's logo (#92) is the template's artwork: not imported, as
/// the rest of the title block is not, and not reported.
#[test]
fn the_sample_logo_is_template_artwork() {
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    let mut report = Report::default();
    let mut names = ImageNames::default();
    let (sheet, assets) =
        convert_with_images(&doc, &SchOptions::default(), &mut names, &mut report);
    assert!(
        image_codes(&report).is_empty(),
        "{:?}",
        image_codes(&report)
    );
    assert!(assets.is_empty());
    assert_eq!(images_of(&sheet), 0);
}

fn images_of(sheet: &signex_types::schematic::SchematicSheet) -> usize {
    (sheet.drawings.iter())
        .filter(|d| matches!(d, signex_types::schematic::SchDrawing::Image(_)))
        .count()
}

/// The sample's logo read as a sheet image: one embedded PNG, placed with
/// its own file and nothing reported; `convert` leaves it out and says so.
#[test]
fn a_sheet_logo_is_placed_with_its_file() {
    let path = sample("simple.SchDoc");
    let mut doc = SchDoc::open(&path).unwrap();
    let storage = altium_format::Container::open(&path)
        .unwrap()
        .stream("Storage")
        .unwrap();
    doc.images[0].owner = altium_format::sch_image::ImageOwner::Sheet;
    altium_format::sch_image::attach(&mut doc.images, Some(&storage));
    let mut report = Report::default();
    let mut names = ImageNames::default();
    let (sheet, assets) =
        convert_with_images(&doc, &SchOptions::default(), &mut names, &mut report);
    assert!(
        image_codes(&report).is_empty(),
        "{:?}",
        image_codes(&report)
    );
    assert_eq!(assets.len(), 1);
    let hash = "56afb2229688b7d60b6ee19624e8d3690e2fa26b2d18fbb6f47c052ab4d3b8a4";
    assert_eq!(
        assets[0].path,
        "assets/images/ICS-logo-2019_FINAL-VERSION_05032019-Full-56afb2229688.png"
    );
    assert_eq!(assets[0].bytes.len(), 66_372);
    let images: Vec<_> = (sheet.drawings.iter())
        .filter_map(|d| match d {
            signex_types::schematic::SchDrawing::Image(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].hash, hash);
    assert_eq!(images[0].file, assets[0].path);
    assert_eq!(images[0].source_px, Some([2055, 596]));
    // The sheet also survives the writer with its image.
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    let back = SnxSchematic::parse(&text).unwrap().sheet;
    assert!(
        back.drawings
            .iter()
            .any(|d| matches!(d, signex_types::schematic::SchDrawing::Image(i) if i.hash == hash))
    );
    // A caller that writes no image files gets none, and is told.
    let mut report = Report::default();
    let sheet = convert(&doc, &SchOptions::default(), &mut report);
    assert_eq!(images_of(&sheet), 0);
    assert_eq!(image_codes(&report), ["sch.image_dropped"]);
    assert!(report.items().iter().any(|i| {
        i.message
            .ends_with("image files are not written by this caller")
    }));
}

#[test]
fn converted_sheet_round_trips_and_keeps_connectivity() {
    let doc = SchDoc::open(sample("simple.SchDoc")).unwrap();
    let mut report = Report::default();
    let sheet = convert(&doc, &SchOptions::default(), &mut report);

    // Survives the native writer and parser.
    let text = SnxSchematic::new(sheet).write_string().unwrap();
    // The output names no source tool: neutral generator and lib_id prefix.
    assert!(text.contains("generator = \"signex-import\""), "{text}");
    assert!(!text.to_ascii_lowercase().contains("altium:"), "{text}");
    assert!(!text.contains("signex-altium"), "{text}");
    let sheet = SnxSchematic::parse(&text).unwrap().sheet;

    assert_eq!(sheet.paper_size, "A4");
    assert_eq!(sheet.symbols.iter().filter(|s| !s.is_power).count(), 3);
    // VCC and GND; IN2 is an off-sheet connector, so a global label.
    assert_eq!(sheet.symbols.iter().filter(|s| s.is_power).count(), 2);
    assert!(
        sheet
            .labels
            .iter()
            .any(|l| l.label_type == LabelType::Global && l.text == "IN2")
    );
    // The power ports sit straight on U?.3 / U?.5; Signex needs a wire there.
    let bridges: Vec<_> = sheet
        .wires
        .iter()
        .filter(|w| close(w.start, w.end))
        .collect();
    assert_eq!(bridges.len(), 2);
    for b in &bridges {
        assert!(
            sheet
                .symbols
                .iter()
                .any(|s| s.is_power && close(s.position, b.start))
        );
    }
    assert_eq!(sheet.child_sheets.len(), 1);
    assert_eq!(sheet.child_sheets[0].filename, "Foobar.snxsch");
    assert_eq!(sheet.child_sheets[0].pins.len(), 3);
    assert_eq!(
        sheet
            .labels
            .iter()
            .filter(|l| l.label_type == LabelType::Net)
            .count(),
        5
    );
    assert_eq!(
        sheet
            .labels
            .iter()
            .filter(|l| l.label_type == LabelType::Hierarchical)
            .count(),
        3
    );

    // Every Altium wire end that touched a pin still touches that pin.
    let ends: Vec<Point> = sheet
        .wires
        .iter()
        .filter(|w| !close(w.start, w.end))
        .flat_map(|w| [w.start, w.end])
        .collect();
    let mut touching = 0;
    for sym in sheet.symbols.iter().filter(|s| !s.is_power) {
        let lib = sheet.body_of(sym).expect("symbol body");
        let t = SymbolTransform::from_symbol(sym);
        for lp in lib
            .pins
            .iter()
            .filter(|p| p.unit == 0 || p.unit == sym.unit)
        {
            if ends.iter().any(|e| close(*e, t.apply(lp.pin.position))) {
                touching += 1;
            }
        }
    }
    let altium_touching = doc
        .components
        .iter()
        .flat_map(|c| {
            c.pins
                .iter()
                .filter(move |p| p.owner_part_id <= 0 || p.owner_part_id == c.current_part_id)
        })
        .filter(|p| {
            let h = p.hot_end();
            doc.wires.iter().any(|w| {
                [w.first(), w.last()]
                    .into_iter()
                    .flatten()
                    .any(|e| (e.x - h.x).abs() < 0.01 && (e.y - h.y).abs() < 0.01)
            })
        })
        .count();
    assert!(altium_touching >= 4);
    assert_eq!(touching, altium_touching);

    let r = sheet.symbols.iter().find(|s| s.reference == "R?").unwrap();
    assert_eq!(r.footprint, "R0603L");
    assert_eq!(r.value, "100k");
    // Designator text was placed by the user in Altium; keep it.
    assert!(r.ref_text.is_some());
}
