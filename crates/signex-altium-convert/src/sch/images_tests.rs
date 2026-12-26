use altium_format::sch::Pt;
use altium_format::sch_image::{Picture, PictureKind, SchImage as SourceImage};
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

/// An embedded image of `picture`, 1000 x 500 mil, its corners stored
/// bottom-left then top-right.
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

fn own(bytes: Vec<u8>, kind: PictureKind) -> Option<Picture> {
    Some(Picture {
        bytes,
        kind,
        from_preview: false,
    })
}

fn run(images: &[SourceImage]) -> (SchematicSheet, Vec<ImageAsset>, Report) {
    let frame = Frame { height: 8000.0 };
    let mut sheet = SchematicSheet::default();
    let mut report = Report::default();
    let assets = add_images(images, &frame, &mut sheet, &mut report);
    (sheet, assets, report)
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
    let (sheet, assets, report) = run(&[image("Logo Top.png", own(png(), PictureKind::Png))]);
    assert!(report.items().is_empty(), "{:?}", codes(&report));
    let facts = signex_types::image_asset::check_image(&png()).unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(
        assets[0].path,
        format!("assets/images/Logo_Top-{}.png", &facts.hash[..12])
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
    let mut turned = image("a.png", own(png(), PictureKind::Png));
    std::mem::swap(&mut turned.location, &mut turned.corner);
    let (a, _, _) = run(&[image("a.png", own(png(), PictureKind::Png))]);
    let (b, _, _) = run(&[turned]);
    let (pa, pb) = (placed(&a)[0], placed(&b)[0]);
    assert_eq!(
        (pa.position, pa.width, pa.height),
        (pb.position, pb.width, pb.height)
    );
}

#[test]
fn one_picture_twice_is_one_file() {
    let (sheet, assets, _) = run(&[
        image("a.png", own(png(), PictureKind::Png)),
        image("a.png", own(png(), PictureKind::Png)),
    ]);
    assert_eq!(placed(&sheet).len(), 2);
    assert_eq!(assets.len(), 1);
}

#[test]
fn a_bmp_preview_becomes_a_png_and_is_reported() {
    let mut i = image(
        "drawing.emf",
        Some(Picture {
            bytes: bmp(),
            kind: PictureKind::Bmp,
            from_preview: true,
        }),
    );
    i.picture_note = Some("the image is a metafile; its preview is used".into());
    let (sheet, assets, report) = run(&[i]);
    assert_eq!(codes(&report), ["sch.image_preview"]);
    assert!(report.items()[0].message.contains("drawing.emf"));
    assert!(assets[0].path.ends_with(".png"), "{}", assets[0].path);
    assert_eq!(placed(&sheet).len(), 1);
}

#[test]
fn a_linked_image_is_reported_by_name_and_not_placed() {
    let mut i = image("board.jpg", None);
    i.embedded = false;
    let (sheet, assets, report) = run(&[i]);
    assert_eq!(codes(&report), ["sch.image_linked"]);
    assert!(report.items()[0].message.contains("board.jpg"));
    assert_eq!(report.items()[0].detail["file"], "board.jpg");
    assert!(placed(&sheet).is_empty() && assets.is_empty());
}

#[test]
fn an_image_with_no_picture_says_why() {
    let mut i = image("gone.png", None);
    i.picture_note = Some("the document stores no bytes for it".into());
    let (sheet, _, report) = run(&[i]);
    assert_eq!(codes(&report), ["sch.image_dropped"]);
    assert!(
        report.items()[0]
            .message
            .ends_with("the document stores no bytes for it"),
        "{}",
        report.items()[0].message
    );
    assert!(placed(&sheet).is_empty());
}

#[test]
fn a_picture_signex_does_not_place_is_dropped() {
    let (sheet, _, report) = run(&[image("x.emf", own(vec![1, 0, 0, 0], PictureKind::Emf))]);
    assert_eq!(codes(&report), ["sch.image_dropped"]);
    assert!(report.items()[0].message.contains("EMF"));
    assert!(placed(&sheet).is_empty());
}

#[test]
fn a_turned_image_is_placed_unturned_and_reported() {
    let mut quarter = image("q.png", own(png(), PictureKind::Png));
    quarter.orientation = 1;
    let mut free = image("f.png", own(png(), PictureKind::Png));
    free.rotation = 12.5;
    let mut full = image("n.png", own(png(), PictureKind::Png));
    full.orientation = 4;
    let (sheet, _, report) = run(&[quarter, free, full]);
    assert_eq!(
        codes(&report),
        ["sch.image_rotation_dropped", "sch.image_rotation_dropped"]
    );
    assert_eq!(report.items()[1].detail["rotation"], 12.5);
    assert_eq!(placed(&sheet).len(), 3);
}

#[test]
fn names_shown_and_stems_are_safe() {
    assert_eq!(shown_name("C:\\a\\b/Logo 1.png"), "Logo 1.png");
    assert_eq!(shown_name("  "), "(unnamed)");
    assert_eq!(file_stem("Logo 1.v2.png"), "Logo_1_v2");
    assert_eq!(file_stem(".png"), "image");
    assert_eq!(file_stem("ä.png"), "_");
}
