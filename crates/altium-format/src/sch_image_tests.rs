//! #92: image records and their Storage bytes.

use std::io::Write;

use super::*;

/// A minimal BMP a reader can draw: 1 x 1, 24 bpp.
fn bmp() -> Vec<u8> {
    let mut b = vec![0u8; 58];
    b[0..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&58u32.to_le_bytes());
    b[10..14].copy_from_slice(&54u32.to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());
    b[18..22].copy_from_slice(&1i32.to_le_bytes());
    b[22..26].copy_from_slice(&1i32.to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());
    b[28..30].copy_from_slice(&24u16.to_le_bytes());
    b
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-not-a-real-png-but-its-magic";

fn wrapper(class: &str, native: &[u8]) -> Vec<u8> {
    let mut p = bmp();
    p.push(class.len() as u8);
    p.extend(class.as_bytes());
    p.extend(native);
    p
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

/// A Storage stream of `rows` (name, payload).
fn storage(rows: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let header = format!("|HEADER=Icon storage|Weight={}\0", rows.len());
    let mut s = (header.len() as u32).to_le_bytes().to_vec();
    s.extend(header.as_bytes());
    for (name, payload) in rows {
        let z = zlib(payload);
        let mut row = vec![0xD0, name.len() as u8];
        row.extend(name.as_bytes());
        row.extend((z.len() as i32).to_le_bytes());
        row.extend(&z);
        s.extend((0x0100_0000u32 | row.len() as u32).to_le_bytes());
        s.extend(row);
    }
    s
}

fn image(text: &str) -> SchImage {
    SchImage::read(&Params::parse(text.as_bytes()))
}

#[test]
fn the_record_reads_its_corners_and_switches() {
    let i = image(
        "|RECORD=30|Location.X=620|Location.Y=40|Corner.X=710|Corner.Y=66|Corner.Y_Frac=10218|\
         KeepAspect=T|EmbedImage=T|FileName=C:\\a\\logo.png|UniqueID=EILFIYBF|IsSolid=T|Orientation=1|RotationAngle=12.5|",
    );
    assert_eq!(i.location, Pt::new(6200.0, 400.0));
    assert!((i.corner.y - 661.0218).abs() < 1e-9, "{:?}", i.corner);
    assert!(i.keep_aspect && i.embedded && i.border);
    assert_eq!(i.file_name, "C:\\a\\logo.png");
    assert_eq!((i.orientation, i.rotation), (1, 12.5));
    assert_eq!(i.unique_id, "EILFIYBF");
    // Absent switches are off; a linked image has no row to look up.
    let linked = image("|RECORD=30|FileName=x.png|");
    assert!(!linked.embedded && !linked.keep_aspect && !linked.border);
}

#[test]
fn a_wrapped_png_gives_its_native_bytes() {
    let mut images = vec![image("|EmbedImage=T|FileName=C:\\A\\Logo.png|")];
    attach(
        &mut images,
        Some(&storage(&[(
            "c:\\a\\logo.PNG",
            wrapper("TdxPNGImage", PNG),
        )])),
    );
    let p = images[0].picture.as_ref().expect("a picture");
    assert_eq!((p.kind, p.from_preview), (PictureKind::Png, false));
    assert_eq!(p.bytes, PNG);
    assert!(images[0].picture_note.is_none());
}

/// An unknown class, or bytes not of the class's kind: the BMP preview,
/// said.
#[test]
fn the_preview_stands_in_with_a_note() {
    // An unknown class, bytes not of the class's kind, and a metafile.
    let emf = [&[1u8, 0, 0, 0][..], &[0; 36], b" EMF"].concat();
    for payload in [
        wrapper("TFancyImage", PNG),
        wrapper("TJPEGImage", PNG),
        wrapper("TMetafile", &emf),
    ] {
        let mut images = vec![image("|EmbedImage=T|FileName=p.png|")];
        attach(&mut images, Some(&storage(&[("p.png", payload)])));
        let p = images[0].picture.as_ref().unwrap();
        assert_eq!((p.kind, p.from_preview), (PictureKind::Bmp, true));
        assert_eq!(p.bytes, bmp());
        assert!(images[0].picture_note.is_some());
    }
}

#[test]
fn a_bare_image_is_taken_by_its_magic() {
    let mut images = vec![image("|EmbedImage=T|FileName=p.png|")];
    attach(&mut images, Some(&storage(&[("p.png", PNG.to_vec())])));
    assert_eq!(images[0].picture.as_ref().unwrap().kind, PictureKind::Png);
}

/// A turned image uses its own row; with no unturned record of its name,
/// the bare-named row serves it.
#[test]
fn a_turned_image_finds_its_row() {
    let turned = "p.png|Orientation=90 Degrees";
    let rows = storage(&[
        ("p.png", wrapper("TdxPNGImage", PNG)),
        (turned, PNG.to_vec()),
    ]);
    let mut images = vec![image("|EmbedImage=T|FileName=p.png|Orientation=1|")];
    attach(&mut images, Some(&rows));
    assert!(!images[0].picture.as_ref().unwrap().from_preview);
    let only_bare = storage(&[("p.png", PNG.to_vec())]);
    let mut images = vec![image("|EmbedImage=T|FileName=p.png|Orientation=2|")];
    attach(&mut images, Some(&only_bare));
    assert!(images[0].picture.is_some());
}

/// No row, a damaged stream, or bytes that do not inflate: no picture,
/// and why; never a refused file.
#[test]
fn a_missing_or_damaged_row_gives_no_picture() {
    let mut images = vec![image("|EmbedImage=T|FileName=a.png|")];
    attach(&mut images, Some(&storage(&[("b.png", PNG.to_vec())])));
    assert!(images[0].picture.is_none());
    assert!(
        images[0]
            .picture_note
            .as_deref()
            .unwrap()
            .contains("no stored bytes")
    );
    let mut cut = storage(&[("a.png", PNG.to_vec())]);
    cut.truncate(cut.len() - 5);
    let mut images = vec![image("|EmbedImage=T|FileName=a.png|")];
    attach(&mut images, Some(&cut));
    assert!(images[0].picture.is_none());
    assert!(storage_rows(&[1, 2]).is_empty());
    // A linked image is not looked up at all.
    let mut linked = vec![image("|FileName=a.png|")];
    attach(&mut linked, Some(&storage(&[("a.png", PNG.to_vec())])));
    assert!(linked[0].picture.is_none() && linked[0].picture_note.is_none());
}

#[test]
fn a_payload_past_the_cap_is_not_read() {
    let big = vec![0u8; (MAX_IMAGE_PAYLOAD + 1) as usize];
    let rows = storage_rows(&storage(&[("big.png", big)]));
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.as_ref().unwrap_err().contains("16 MiB"));
}

/// The sample sheet's logo: a wrapped PNG of 2055 x 596 pixels.
#[test]
fn the_sample_sheet_s_logo_is_its_native_png() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/samples/simple.SchDoc");
    let doc = crate::sch::SchDoc::open(path).unwrap();
    assert_eq!(doc.images.len(), 1);
    let p = doc.images[0].picture.as_ref().expect("its picture");
    assert_eq!((p.kind, p.from_preview), (PictureKind::Png, false));
    assert_eq!(p.bytes.len(), 66_372);
    let w = u32::from_be_bytes(p.bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(p.bytes[20..24].try_into().unwrap());
    assert_eq!((w, h), (2055, 596));
}
