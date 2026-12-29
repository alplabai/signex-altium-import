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

/// One Storage row: its length word, then tag, name, length, bytes.
/// The name is stored in the ANSI code page, as the reader decodes it.
fn row(name: &str, compressed: &[u8]) -> Vec<u8> {
    let (ansi, _, _) = encoding_rs::WINDOWS_1252.encode(name);
    let mut row = vec![0xD0, ansi.len() as u8];
    row.extend(ansi.iter());
    row.extend((compressed.len() as i32).to_le_bytes());
    row.extend(compressed);
    let mut out = (0x0100_0000u32 | row.len() as u32).to_le_bytes().to_vec();
    out.extend(row);
    out
}

/// A Storage stream of raw rows, its header counting `weight`.
fn stream(weight: &str, rows: &[Vec<u8>]) -> Vec<u8> {
    let header = format!("|HEADER=Icon storage|Weight={weight}\0");
    let mut s = (header.len() as u32).to_le_bytes().to_vec();
    s.extend(header.as_bytes());
    for r in rows {
        s.extend(r);
    }
    s
}

/// A Storage stream of `rows` (name, payload).
fn storage(rows: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let raw: Vec<Vec<u8>> = rows.iter().map(|(n, p)| row(n, &zlib(p))).collect();
    stream(&rows.len().to_string(), &raw)
}

fn image(text: &str) -> SchImage {
    SchImage::read(&Params::parse(text.as_bytes()), ImageOwner::Sheet)
}

fn note(i: &SchImage) -> &str {
    i.picture_note.as_deref().unwrap_or_default()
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
    assert_eq!(i.file_name_ansi, None);
    assert_eq!((i.orientation, i.rotation), (1, 12.5));
    assert_eq!(i.unique_id, "EILFIYBF");
    // Absent switches are off; a linked image has no row to look up.
    let linked = image("|RECORD=30|FileName=x.png|");
    assert!(!linked.embedded && !linked.keep_aspect && !linked.border);
    assert_eq!((linked.border_width, linked.border_color), (0, 0));
}

#[test]
fn the_border_reads_its_width_and_colour() {
    let i = image("|RECORD=30|IsSolid=T|LineWidth=2|Color=255|FileName=x.png|");
    assert!(i.border);
    assert_eq!((i.border_width, i.border_color), (2, 255));
}

#[test]
fn a_wrapped_png_gives_its_native_bytes_and_keeps_the_preview() {
    let mut images = vec![image("|EmbedImage=T|FileName=C:\\A\\Logo.png|")];
    let rows = storage(&[("c:\\a\\logo.PNG", wrapper("TdxPNGImage", PNG))]);
    attach(&mut images, Some(&rows));
    let p = images[0].picture.as_ref().expect("a picture");
    assert_eq!(p.native(), Some((PictureKind::Png, PNG)));
    assert_eq!(p.preview(), Some(&bmp()[..]));
    assert!(p.note.is_none() && images[0].picture_note.is_none());
}

/// An unknown class, bytes not of the class's kind, a metafile, or a class
/// name that runs to the end: the preview only, and why.
#[test]
fn the_preview_stands_in_with_a_note() {
    let emf = [&[1u8, 0, 0, 0][..], &[0; 36], b" EMF"].concat();
    let mut to_end = bmp();
    to_end.push(40);
    to_end.extend(b"TdxPNG");
    for payload in [
        wrapper("TFancyImage", PNG),
        wrapper("TJPEGImage", PNG),
        wrapper("TMetafile", &emf),
        to_end,
    ] {
        let mut images = vec![image("|EmbedImage=T|FileName=p.png|")];
        attach(&mut images, Some(&storage(&[("p.png", payload)])));
        let p = images[0].picture.as_ref().unwrap();
        assert_eq!(p.native(), None);
        assert_eq!(p.preview(), Some(&bmp()[..]));
        assert!(p.note.is_some());
    }
}

#[test]
fn a_bare_image_is_taken_by_its_magic() {
    let mut images = vec![image("|EmbedImage=T|FileName=p.png|")];
    attach(&mut images, Some(&storage(&[("p.png", PNG.to_vec())])));
    let p = images[0].picture.as_ref().unwrap();
    assert_eq!(p.native(), Some((PictureKind::Png, PNG)));
    assert_eq!(p.preview(), None);
    let mut junk = vec![image("|EmbedImage=T|FileName=p.png|")];
    attach(&mut junk, Some(&storage(&[("p.png", b"junk".to_vec())])));
    assert_eq!(note(&junk[0]), StoredError::NotImage.to_string());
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
    assert_eq!(images[0].picture.as_ref().unwrap().row, 1);
    let only_bare = storage(&[("p.png", PNG.to_vec())]);
    let mut images = vec![image("|EmbedImage=T|FileName=p.png|Orientation=2|")];
    attach(&mut images, Some(&only_bare));
    assert!(images[0].picture.is_some());
}

/// A row is named by the path's ANSI form first, then its UTF-8 form.
#[test]
fn a_row_is_found_by_the_ansi_name_then_the_utf8_one() {
    let record = b"|EmbedImage=T|FileName=caf\xe9.png|%UTF8%FileName=caf\xc3\xa9.png|";
    let i = SchImage::read(&Params::parse(record), ImageOwner::Sheet);
    assert_eq!(i.file_name, "caf\u{e9}.png");
    assert_eq!(i.file_name_ansi.as_deref(), Some("caf\u{e9}.png"));
    let mut ansi = vec![i.clone()];
    ansi[0].file_name_ansi = Some("ansi.png".into());
    let rows = storage(&[
        ("caf\u{e9}.png", b"junk".to_vec()),
        ("ansi.png", PNG.to_vec()),
    ]);
    attach(&mut ansi, Some(&rows));
    assert_eq!(
        ansi[0].picture.as_ref().unwrap().row,
        1,
        "the ANSI name first"
    );
    let mut utf8 = vec![i];
    utf8[0].file_name_ansi = Some("other.png".into());
    attach(
        &mut utf8,
        Some(&storage(&[("caf\u{e9}.png", PNG.to_vec())])),
    );
    assert!(utf8[0].picture.is_some(), "then the UTF-8 one");
}

/// No row, a damaged stream, or bytes that do not inflate: no picture,
/// and why; never a refused file.
#[test]
fn a_missing_or_damaged_row_gives_no_picture() {
    let mut images = vec![image("|EmbedImage=T|FileName=a.png|")];
    attach(&mut images, Some(&storage(&[("b.png", PNG.to_vec())])));
    assert!(images[0].picture.is_none());
    assert_eq!(note(&images[0]), StoredError::Missing.to_string());
    let mut cut = storage(&[("a.png", PNG.to_vec())]);
    cut.truncate(cut.len() - 5);
    let mut images = vec![image("|EmbedImage=T|FileName=a.png|")];
    attach(&mut images, Some(&cut));
    assert_eq!(note(&images[0]), StoredError::Damaged.to_string());
    assert!(storage_rows(&[1, 2]).rows.is_empty());
    // Bytes that are no zlib stream.
    let mut images = vec![image("|EmbedImage=T|FileName=a.png|")];
    attach(
        &mut images,
        Some(&stream("1", &[row("a.png", b"not zlib")])),
    );
    assert_eq!(note(&images[0]), StoredError::NoInflate.to_string());
    // A linked image, or the template's, is not looked up at all.
    let mut others = vec![
        image("|FileName=a.png|"),
        image("|EmbedImage=T|FileName=a.png|"),
    ];
    others[1].owner = ImageOwner::Template;
    attach(&mut others, Some(&storage(&[("a.png", PNG.to_vec())])));
    assert!(
        others
            .iter()
            .all(|i| i.picture.is_none() && i.picture_note.is_none())
    );
}

/// #108: an image in a placed part or in a library symbol takes its
/// picture as a sheet image does, with its part and body style read.
#[test]
fn part_and_symbol_images_take_their_pictures() {
    let mut in_part = image("|EmbedImage=T|FileName=a.png|OwnerPartId=2|OwnerPartDisplayMode=1|");
    in_part.owner = ImageOwner::Component(0);
    let mut in_symbol = image("|EmbedImage=T|FileName=a.png|");
    in_symbol.owner = ImageOwner::Symbol;
    assert_eq!((in_part.part, in_part.display_mode), (2, 1));
    assert_eq!((in_symbol.part, in_symbol.display_mode), (-1, 0));
    let mut images = vec![in_part, in_symbol];
    attach(&mut images, Some(&storage(&[("a.png", PNG.to_vec())])));
    assert!(images.iter().all(|i| i.picture.is_some()));
}

/// Image rows are binary (top byte 0x01 in the length word); a row in
/// text mode (0x00), or with another tag, is not read.
#[test]
fn a_text_mode_or_foreign_row_is_not_read() {
    let mut text = row("a.png", &zlib(PNG));
    text[3] = 0;
    let mut foreign = row("a.png", &zlib(PNG));
    foreign[4] = 0xD1;
    for r in [text, foreign] {
        let index = storage_rows(&stream("1", &[r]));
        assert!(index.damaged && index.rows.is_empty());
    }
}

/// Lengths that lie: negative, huge, or past the row; a name past the row.
#[test]
fn row_lengths_that_lie_are_refused() {
    for c in [-1i32, i32::MIN, i32::MAX, 100] {
        let mut r = vec![0xD0, 5];
        r.extend(b"a.png");
        r.extend(c.to_le_bytes());
        r.extend(b"xyz");
        let mut raw = (0x0100_0000u32 | r.len() as u32).to_le_bytes().to_vec();
        raw.extend(r);
        let index = storage_rows(&stream("1", &[raw]));
        assert_eq!(index.rows[0].data, Err(StoredError::CutShort), "{c}");
        let mut images = vec![image("|EmbedImage=T|FileName=a.png|")];
        attach(
            &mut images,
            Some(&stream(
                "1",
                &[{
                    let mut r = vec![0xD0, 5];
                    r.extend(b"a.png");
                    r.extend(c.to_le_bytes());
                    let mut raw = (0x0100_0000u32 | r.len() as u32).to_le_bytes().to_vec();
                    raw.extend(r);
                    raw
                }],
            )),
        );
        assert_eq!(note(&images[0]), StoredError::CutShort.to_string());
    }
    // A name length past the row.
    let raw = [0x0100_0003u32.to_le_bytes().to_vec(), vec![0xD0, 200, b'a']].concat();
    let index = storage_rows(&stream("1", &[raw]));
    assert!(index.damaged && index.rows.is_empty());
}

/// Weight above the row count, negative, or past 4096.
#[test]
fn the_row_count_is_bounded() {
    let one = row("a.png", &zlib(PNG));
    let more = storage_rows(&stream("3", std::slice::from_ref(&one)));
    assert_eq!(more.rows.len(), 1);
    assert!(more.damaged, "fewer rows than counted");
    let none = storage_rows(&stream("-5", std::slice::from_ref(&one)));
    assert!(none.rows.is_empty() && !none.damaged);
    let rows: Vec<Vec<u8>> = (0..4100).map(|i| row(&format!("{i}.png"), b"")).collect();
    assert_eq!(storage_rows(&stream("99999", &rows)).rows.len(), 4096);
}

/// The whole length word is taken only when the row's own lengths add up.
#[test]
fn a_whole_length_word_is_checked_against_the_row() {
    // name 1 byte, 4 bytes of data: 1 + 4 + 6 = 11.
    let mut body = vec![0xD0, 1, b'a'];
    body.extend(4i32.to_le_bytes());
    body.extend([1, 2, 3, 4]);
    let mut data = vec![0u8; 8];
    data.extend(&body);
    assert!(fits_whole(&data, 8, 11));
    assert!(!fits_whole(&data, 8, 12));
    assert!(!fits_whole(&data, 8 + body.len(), 11));
}

#[test]
fn a_payload_past_the_cap_is_not_read() {
    let big = vec![0u8; (MAX_IMAGE_PAYLOAD + 1) as usize];
    let mut images = vec![image("|EmbedImage=T|FileName=big.png|")];
    attach(&mut images, Some(&storage(&[("big.png", big)])));
    assert_eq!(note(&images[0]), StoredError::PastCap.to_string());
}

/// Many records naming one row inflate it once; rows past the document's
/// budget are not read.
#[test]
fn one_row_is_inflated_once_and_the_document_has_a_budget() {
    let mut png = PNG.to_vec();
    png.resize(PNG.len() + (1 << 20), 0);
    let mut many: Vec<SchImage> = (0..1000)
        .map(|_| image("|EmbedImage=T|FileName=p.png|"))
        .collect();
    attach(&mut many, Some(&storage(&[("p.png", png)])));
    // 1000 inflations of 1 MiB would pass the 64 MiB budget: every image
    // having the picture shows the row was inflated once.
    assert!(
        (many.iter()).all(|i| i.picture.as_ref().is_some_and(|p| p.row == 0)),
        "{:?}",
        many.iter()
            .find(|i| i.picture.is_none())
            .map(|i| &i.picture_note)
    );
    // 5 rows of 15 MiB: the fifth passes 64 MiB.
    let mut big = PNG.to_vec();
    big.resize(PNG.len() + (15 << 20), 0);
    let names: Vec<String> = (0..5).map(|i| format!("{i}.png")).collect();
    let named: Vec<(&str, Vec<u8>)> = (names.iter()).map(|n| (n.as_str(), big.clone())).collect();
    let mut images: Vec<SchImage> = (0..5)
        .map(|i| image(&format!("|EmbedImage=T|FileName={i}.png|")))
        .collect();
    attach(&mut images, Some(&storage(&named)));
    assert!(images[..4].iter().all(|i| i.picture.is_some()));
    assert_eq!(note(&images[4]), StoredError::PastBudget.to_string());
}

/// The sample sheet's logo is the template's: not looked up as a sheet
/// image. Read as one, it is a wrapped PNG of 2055 x 596 pixels.
#[test]
fn the_sample_sheet_s_logo_is_template_artwork() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/samples/simple.SchDoc");
    let doc = crate::sch::SchDoc::open(&path).unwrap();
    assert_eq!(doc.images.len(), 1);
    assert_eq!(doc.images[0].owner, ImageOwner::Template);
    assert!(doc.images[0].picture.is_none());
    let mut c = crate::container::Container::open(&path).unwrap();
    let storage = c.stream("Storage").unwrap();
    let mut as_sheet = doc.images.clone();
    as_sheet[0].owner = ImageOwner::Sheet;
    attach(&mut as_sheet, Some(&storage));
    let (kind, bytes) = as_sheet[0].picture.as_ref().unwrap().native().unwrap();
    assert_eq!((kind, bytes.len()), (PictureKind::Png, 66_372));
    let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    assert_eq!((w, h), (2055, 596));
}
