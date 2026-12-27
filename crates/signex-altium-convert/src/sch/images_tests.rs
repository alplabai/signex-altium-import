use std::sync::Arc;

use altium_format::sch::{Component, Pt, SchDoc, Text};
use altium_format::sch_image::{ImageOwner, Picture, SchImage as SourceImage, unwrap_payload};
use signex_types::schematic::{SchDrawing, SchematicSheet};

use super::*;

/// A 2 x 1, 24-bit BMP: red then blue.
fn bmp() -> Vec<u8> {
    let mut b = vec![0u8; 54];
    b[0..2].copy_from_slice(b"BM");
    b[10..14].copy_from_slice(&54u32.to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());
    b[18..22].copy_from_slice(&2i32.to_le_bytes());
    b[22..26].copy_from_slice(&1i32.to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());
    b[28..30].copy_from_slice(&24u16.to_le_bytes());
    b.extend([0, 0, 255, 255, 0, 0, 0, 0]);
    let len = b.len() as u32;
    b[2..6].copy_from_slice(&len.to_le_bytes());
    b
}

fn png() -> Vec<u8> {
    bmp_to_png(&bmp()).expect("a PNG")
}

/// A wrapper: the BMP preview, a class name, then the native bytes.
fn wrapper(class: &str, native: &[u8]) -> Vec<u8> {
    let mut p = bmp();
    p.push(class.len() as u8);
    p.extend(class.as_bytes());
    p.extend(native);
    p
}

/// The picture stored in row `row` as `payload`.
fn stored(row: usize, payload: Vec<u8>) -> Option<Picture> {
    Some(unwrap_payload(row, Arc::from(payload)).expect("a picture"))
}

/// An embedded sheet image of `picture`, 1000 x 500 mil, its corners
/// stored bottom-left then top-right.
fn image(name: &str, picture: Option<Picture>) -> SourceImage {
    SourceImage {
        location: Pt::new(1000.0, 1000.0),
        corner: Pt::new(2000.0, 1500.0),
        keep_aspect: true,
        embedded: true,
        file_name: format!("C:\\Logos\\{name}"),
        picture,
        ..SourceImage::default()
    }
}

fn run_doc(doc: &SchDoc, names: &mut ImageNames) -> (SchematicSheet, Vec<ImageAsset>, Report) {
    let frame = Frame { height: 8000.0 };
    let mut sheet = SchematicSheet::default();
    let mut report = Report::default();
    let assets = add_images(doc, &frame, &mut sheet, names, true, &mut report);
    (sheet, assets, report)
}

/// A caller that writes no image files: each image that would be placed
/// is reported once, by its source name, and nothing about placing it.
#[test]
fn not_placing_reports_the_source_name_only() {
    let emf = [&[1u8, 0, 0, 0][..], &[0; 36], b" EMF"].concat();
    let mut turned = image("Turned Logo.emf", stored(0, wrapper("TMetafile", &emf)));
    turned.orientation = 1;
    let mut linked = image("board.jpg", None);
    linked.embedded = false;
    let doc = SchDoc {
        images: vec![turned, linked],
        ..SchDoc::default()
    };
    let frame = Frame { height: 8000.0 };
    let mut sheet = SchematicSheet::default();
    let mut report = Report::default();
    let assets = add_images(
        &doc,
        &frame,
        &mut sheet,
        &mut ImageNames::default(),
        false,
        &mut report,
    );
    assert!(assets.is_empty() && placed(&sheet).is_empty());
    assert_eq!(codes(&report), ["sch.image_dropped", "sch.image_linked"]);
    assert_eq!(
        report.items()[0].message,
        "image Turned Logo.emf not imported: image files are not written by this caller"
    );
}

fn run(images: Vec<SourceImage>) -> (SchematicSheet, Vec<ImageAsset>, Report) {
    let doc = SchDoc {
        images,
        ..SchDoc::default()
    };
    run_doc(&doc, &mut ImageNames::default())
}

fn codes(report: &Report) -> Vec<&'static str> {
    report.items().iter().map(|i| i.code).collect()
}

fn placed(sheet: &SchematicSheet) -> Vec<&signex_types::schematic::SchImage> {
    (sheet.drawings.iter())
        .filter_map(|d| match d {
            SchDrawing::Image(i) => Some(i),
            _ => None,
        })
        .collect()
}

#[test]
fn an_embedded_png_is_placed_with_its_file() {
    let (sheet, assets, report) = run(vec![image("Logo Top.png", stored(0, png()))]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
    let facts = check_image(&png()).unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(
        assets[0].path,
        format!("assets/images/Logo-Top-{}.png", &facts.hash[..12])
    );
    assert_eq!(assets[0].bytes, png());
    let images = placed(&sheet);
    assert_eq!(images.len(), 1);
    let i = images[0];
    assert_eq!(i.file, assets[0].path);
    assert_eq!(i.hash, facts.hash);
    assert_eq!(i.source_px, Some([2, 1]));
    assert!(i.keep_aspect);
    // Top-left: x 1000 mil, y 8000 - 1500 mil; 1000 x 500 mil.
    assert!((i.position.x - 25.4).abs() < 1e-6, "{:?}", i.position);
    assert!((i.position.y - 165.1).abs() < 1e-6, "{:?}", i.position);
    assert!((i.width - 25.4).abs() < 1e-6 && (i.height - 12.7).abs() < 1e-6);
}

#[test]
fn corners_either_way_round_give_one_box() {
    let mut turned = image("a.png", stored(0, png()));
    std::mem::swap(&mut turned.location, &mut turned.corner);
    let (a, _, _) = run(vec![image("a.png", stored(0, png()))]);
    let (b, _, _) = run(vec![turned]);
    let (pa, pb) = (placed(&a)[0], placed(&b)[0]);
    assert_eq!(
        (pa.position, pa.width, pa.height),
        (pb.position, pb.width, pb.height)
    );
}

/// Many records naming one row: one file, one check.
#[test]
fn one_row_is_one_file() {
    let images = (0..50).map(|_| image("a.png", stored(3, png()))).collect();
    let (sheet, assets, _) = run(images);
    assert_eq!(placed(&sheet).len(), 50);
    assert_eq!(assets.len(), 1);
}

/// Two different pictures under one name never share a path, on one
/// sheet or across a project's sheets.
#[test]
fn different_pictures_never_share_a_path() {
    let other = bmp_to_png(&{
        let mut b = bmp();
        b[54] = 7;
        b
    })
    .unwrap();
    let (_, assets, _) = run(vec![
        image("a.png", stored(0, png())),
        image("a.png", stored(1, other.clone())),
    ]);
    assert_eq!(assets.len(), 2);
    assert_ne!(assets[0].path, assets[1].path);
    let mut names = ImageNames::default();
    let one = SchDoc {
        images: vec![image("a.png", stored(0, png()))],
        ..SchDoc::default()
    };
    let two = SchDoc {
        images: vec![image("a.png", stored(0, other))],
        ..SchDoc::default()
    };
    let (_, a, _) = run_doc(&one, &mut names);
    let (_, b, _) = run_doc(&two, &mut names);
    assert_ne!(a[0].path, b[0].path);
    // A forced collision on the short name gives the whole hash.
    let facts = check_image(&png()).unwrap();
    let mut names = ImageNames::default();
    names.hashes.insert(
        format!("assets/images/a-{}.png", &facts.hash[..12]),
        "other".into(),
    );
    assert_eq!(
        names.path("a.png", &facts),
        format!("assets/images/a-{}.png", facts.hash)
    );
}

#[test]
fn a_bmp_preview_becomes_a_png_and_is_reported() {
    let emf = [&[1u8, 0, 0, 0][..], &[0; 36], b" EMF"].concat();
    let (sheet, assets, report) = run(vec![image(
        "drawing.emf",
        stored(0, wrapper("TMetafile", &emf)),
    )]);
    assert_eq!(codes(&report), ["sch.image_preview"]);
    assert!(report.items()[0].message.contains("drawing.emf"));
    assert!(report.items()[0].message.contains("metafile"));
    assert!(assets[0].path.ends_with(".png"), "{}", assets[0].path);
    assert_eq!(placed(&sheet).len(), 1);
}

/// Native bytes that do not read fall back to the preview; a native
/// bitmap that does not read is not called a preview.
#[test]
fn native_bytes_that_fail_fall_back_to_the_preview() {
    let mut bad_png = png();
    bad_png.truncate(20);
    let (sheet, _, report) = run(vec![image(
        "a.png",
        stored(0, wrapper("TdxPNGImage", &bad_png)),
    )]);
    assert_eq!(codes(&report), ["sch.image_preview"]);
    assert!(
        report.items()[0]
            .message
            .contains("its PNG bytes do not read"),
        "{}",
        report.items()[0].message
    );
    assert_eq!(placed(&sheet).len(), 1);
    // An 8-bit native bitmap with no preview of its own: dropped, named as
    // the bitmap it is.
    let mut eight = bmp();
    eight[28..30].copy_from_slice(&8u16.to_le_bytes());
    let (sheet, _, report) = run(vec![image("b.bmp", stored(0, eight))]);
    assert_eq!(codes(&report), ["sch.image_dropped"]);
    let message = &report.items()[0].message;
    assert!(message.contains("its BMP bytes do not read"), "{message}");
    assert!(!message.contains("preview"), "{message}");
    assert!(placed(&sheet).is_empty());
}

#[test]
fn a_linked_image_is_reported_by_name_and_not_placed() {
    let mut i = image("board.jpg", None);
    i.embedded = false;
    let (sheet, assets, report) = run(vec![i]);
    assert_eq!(codes(&report), ["sch.image_linked"]);
    assert!(report.items()[0].message.contains("board.jpg"));
    assert_eq!(report.items()[0].detail["file"], "board.jpg");
    assert!(placed(&sheet).is_empty() && assets.is_empty());
}

#[test]
fn an_image_with_no_picture_says_why() {
    let mut i = image("gone.png", None);
    i.picture_note = Some("its stored bytes are damaged".into());
    let (sheet, _, report) = run(vec![i]);
    assert_eq!(codes(&report), ["sch.image_dropped"]);
    assert!(
        report.items()[0]
            .message
            .ends_with("its stored bytes are damaged"),
        "{}",
        report.items()[0].message
    );
    assert!(placed(&sheet).is_empty());
}

#[test]
fn a_picture_signex_does_not_place_is_dropped() {
    let emf = [&[1u8, 0, 0, 0][..], &[0; 36], b" EMF"].concat();
    let (sheet, _, report) = run(vec![image("x.emf", stored(0, emf))]);
    assert_eq!(codes(&report), ["sch.image_dropped"]);
    assert!(report.items()[0].message.contains("EMF"));
    assert!(placed(&sheet).is_empty());
}

#[test]
fn a_turned_image_is_placed_unturned_and_reported() {
    let mut quarter = image("q.png", stored(0, png()));
    quarter.orientation = 1;
    let mut free = image("f.png", stored(0, png()));
    free.rotation = 12.5;
    let mut full = image("n.png", stored(0, png()));
    full.orientation = 4;
    let (sheet, _, report) = run(vec![quarter, free, full]);
    assert_eq!(
        codes(&report),
        ["sch.image_rotation_dropped", "sch.image_rotation_dropped"]
    );
    assert_eq!(report.items()[1].detail["rotation"], 12.5);
    assert_eq!(placed(&sheet).len(), 3);
}

/// A border keeps its switch; a width or colour the source sets is said,
/// and a border at the smallest width in black, or none, says nothing.
#[test]
fn a_border_width_or_colour_is_reported() {
    let mut wide = image("w.png", stored(0, png()));
    (wide.border, wide.border_width) = (true, 3);
    let mut red = image("r.png", stored(0, png()));
    (red.border, red.border_color) = (true, 255);
    let mut plain = image("p.png", stored(0, png()));
    plain.border = true;
    let mut off = image("o.png", stored(0, png()));
    off.border_width = 2;
    let (sheet, _, report) = run(vec![wide, red, plain, off]);
    assert_eq!(
        codes(&report),
        ["sch.image_border_style", "sch.image_border_style"]
    );
    assert_eq!(report.items()[0].detail["width"], 3);
    assert_eq!(report.items()[1].detail["color"], 255);
    let borders: Vec<bool> = placed(&sheet).iter().map(|i| i.border).collect();
    assert_eq!(borders, [true, true, true, false]);
}

/// An image inside a part is dropped, naming the part; the template's
/// images are its artwork, left out like the rest of it.
#[test]
fn part_and_template_images_are_not_placed() {
    let mut in_part = image("p.png", stored(0, png()));
    in_part.owner = ImageOwner::Component(0);
    let mut in_template = image("t.png", stored(1, png()));
    in_template.owner = ImageOwner::Template;
    let part = Component {
        designator: Some(Text {
            text: "U7".into(),
            ..Text::default()
        }),
        ..Component::default()
    };
    let doc = SchDoc {
        components: vec![part],
        images: vec![in_part, in_template],
        ..SchDoc::default()
    };
    let (sheet, assets, report) = run_doc(&doc, &mut ImageNames::default());
    assert_eq!(codes(&report), ["sch.image_dropped"]);
    assert_eq!(
        report.items()[0].message,
        "image p.png not imported: inside part U7's symbol; a Signex symbol holds no images"
    );
    assert!(placed(&sheet).is_empty() && assets.is_empty());
}

#[test]
fn names_shown_and_paths_are_safe() {
    assert_eq!(shown_name("C:\\a\\b/Logo 1.png"), "Logo 1.png");
    assert_eq!(shown_name("  "), "(unnamed)");
    let facts = check_image(&png()).unwrap();
    let h = &facts.hash[..12];
    let mut names = ImageNames::default();
    assert_eq!(
        names.path("../x/ä b.png", &facts),
        format!("assets/images/b-{h}.png")
    );
    let long = format!("{}.png", "a".repeat(100));
    assert_eq!(
        names.path(&long, &facts),
        format!("assets/images/{}-{h}.png", "a".repeat(48))
    );
}
