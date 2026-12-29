//! Schematic images (#92): the image record (`RECORD=30`) and the bytes of
//! an embedded one, from the document's `Storage` stream. Layout:
//! `docs/FORMAT_NOTES.md`, "Schematic images".

use std::collections::HashMap;
use std::io::Read;
use std::ops::Range;
use std::sync::Arc;

use crate::params::Params;
use crate::sch::{Pt, loc};

/// The most one Storage row may inflate to.
pub const MAX_IMAGE_PAYLOAD: u64 = 16 << 20;

/// The most the rows one document's images name may inflate to together.
pub const MAX_DOCUMENT_IMAGES: u64 = 64 << 20;

/// The most image rows read from one Storage stream.
const MAX_ROWS: usize = 4096;

/// What an image record belongs to, as its `OwnerIndex` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageOwner {
    /// No owner, or the sheet record: a sheet object.
    #[default]
    Sheet,
    /// The sheet template (title-block artwork).
    Template,
    /// The component at this slot of `SchDoc::components`.
    Component(usize),
    /// A library symbol, the one whose `Component::images` holds it (#108).
    Symbol,
}

/// One image record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SchImage {
    /// The two corners as stored (either may be the larger).
    pub location: Pt,
    pub corner: Pt,
    pub keep_aspect: bool,
    /// The bytes are in `Storage`; false: a linked file.
    pub embedded: bool,
    /// The original file path (the UTF-8 form when there is one); also the
    /// Storage row's key.
    pub file_name: String,
    /// The ANSI form of the path, when a UTF-8 form replaced it: rows are
    /// looked up by it first.
    pub file_name_ansi: Option<String>,
    /// A border is drawn (`IsSolid`).
    pub border: bool,
    /// The border's width step, 0 (smallest) to 3 (`LineWidth`), 0 when
    /// absent.
    pub border_width: i64,
    /// The border's colour as stored, `0x00BBGGRR` (`Color`), 0 (black)
    /// when absent.
    pub border_color: i64,
    /// Quarter turns, 0..3.
    pub orientation: i64,
    /// A free rotation angle in degrees, 0 when absent.
    pub rotation: f64,
    /// The part (unit) it is drawn in (`OwnerPartId`), -1 for every part.
    pub part: i32,
    /// The body style it is drawn in (`OwnerPartDisplayMode`).
    pub display_mode: i32,
    pub unique_id: String,
    pub owner: ImageOwner,
    /// The picture of an embedded image on the sheet, in a part or in a
    /// library symbol, once `Storage` is read; `None` for a linked image,
    /// the template's, or an embedded one with no usable row
    /// (`picture_note` says why).
    pub picture: Option<Picture>,
    pub picture_note: Option<String>,
}

impl SchImage {
    pub(crate) fn read(p: &Params, owner: ImageOwner) -> Self {
        Self {
            location: loc(p, "Location"),
            corner: loc(p, "Corner"),
            keep_aspect: p.bool("KeepAspect"),
            embedded: p.bool("EmbedImage"),
            file_name: p.string("FileName"),
            file_name_ansi: p.ansi_form("FileName").map(str::to_string),
            border: p.bool("IsSolid"),
            border_width: p.i64("LineWidth").unwrap_or(0),
            border_color: p.i64("Color").unwrap_or(0),
            orientation: p.i64("Orientation").unwrap_or(0),
            rotation: p.f64("RotationAngle").unwrap_or(0.0),
            part: p.i32_or("OwnerPartId", -1),
            display_mode: p.i32_or("OwnerPartDisplayMode", 0),
            unique_id: p.string("UniqueID"),
            owner,
            picture: None,
            picture_note: None,
        }
    }

    /// The names a row may carry, ANSI form first.
    fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.file_name_ansi.as_deref().into_iter().collect();
        if !names.contains(&self.file_name.as_str()) {
            names.push(&self.file_name);
        }
        names
    }

    /// A Storage key: the file name `name`, with the orientation past 0.
    fn key(&self, name: &str) -> String {
        match self.orientation {
            1..=3 => format!("{name}|Orientation={} Degrees", self.orientation * 90),
            _ => name.to_string(),
        }
    }
}

/// Why an image has no stored picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredError {
    /// No row has the image's name.
    Missing,
    /// The stream, or the image's row, does not read as rows.
    Damaged,
    /// The row's compressed bytes run past the row.
    CutShort,
    /// The row's bytes do not inflate.
    NoInflate,
    /// The row inflates past [`MAX_IMAGE_PAYLOAD`].
    PastCap,
    /// The document's images inflate past [`MAX_DOCUMENT_IMAGES`].
    PastBudget,
    /// The bytes are no image this reader knows.
    NotImage,
}

impl std::fmt::Display for StoredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "no stored bytes are found for it",
            Self::Damaged => "its stored bytes are damaged",
            Self::CutShort => "its stored bytes are cut short",
            Self::NoInflate => "its stored bytes do not inflate",
            Self::PastCap => "its stored bytes inflate past 16 MiB",
            Self::PastBudget => "the document's images inflate past 64 MiB together",
            Self::NotImage => "its bytes are no image this importer knows",
        })
    }
}

/// The stored picture of an embedded image: the inflated row, holding its
/// native image, a BMP preview, or both. One per row, shared by every
/// image naming it.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// The Storage row: two images with one row have one picture.
    pub row: usize,
    payload: Arc<[u8]>,
    native: Option<(PictureKind, Range<usize>)>,
    preview: Option<Range<usize>>,
    /// Why the native bytes are not taken, when there is a wrapper and
    /// they are not.
    pub note: Option<String>,
}

impl Picture {
    /// The native image, by its magic, when it is taken.
    pub fn native(&self) -> Option<(PictureKind, &[u8])> {
        let (kind, r) = self.native.as_ref()?;
        Some((*kind, &self.payload[r.clone()]))
    }

    /// The BMP preview a wrapper carries.
    pub fn preview(&self) -> Option<&[u8]> {
        Some(&self.payload[self.preview.clone()?])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureKind {
    Png,
    Jpeg,
    Gif,
    Svg,
    Bmp,
    Emf,
    Wmf,
    Webp,
}

impl PictureKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::Svg => "SVG",
            Self::Bmp => "BMP",
            Self::Emf => "EMF",
            Self::Wmf => "WMF",
            Self::Webp => "WebP",
        }
    }
}

/// What `bytes` are, by their magic; `None` when no known kind.
pub fn sniff(bytes: &[u8]) -> Option<PictureKind> {
    let starts = |m: &[u8]| bytes.starts_with(m);
    if starts(b"\x89PNG\r\n\x1a\n") {
        return Some(PictureKind::Png);
    }
    if starts(&[0xFF, 0xD8, 0xFF]) {
        return Some(PictureKind::Jpeg);
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return Some(PictureKind::Gif);
    }
    if starts(b"BM") {
        return Some(PictureKind::Bmp);
    }
    if starts(&[1, 0, 0, 0]) && bytes.get(40..44) == Some(b" EMF") {
        return Some(PictureKind::Emf);
    }
    if starts(&[0xD7, 0xCD, 0xC6, 0x9A]) {
        return Some(PictureKind::Wmf);
    }
    if starts(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(PictureKind::Webp);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    if head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg")) {
        return Some(PictureKind::Svg);
    }
    None
}

/// The kind a wrapper's class name implies.
fn class_kind(class: &str) -> Option<&'static [PictureKind]> {
    use PictureKind::*;
    Some(match class {
        "TBitmap" => &[Bmp],
        "TdxPNGImage" | "TdxPNGRotatableImage" => &[Png],
        "TJPEGImage" => &[Jpeg],
        "TGifImage" => &[Gif],
        "TSVGImage" => &[Svg],
        "TMetafile" => &[Emf, Wmf],
        _ => return None,
    })
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let bytes = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    u32_at(b, at).map(|v| v as i32)
}

/// The length of a sane BMP file at the start of `b`: its file-size
/// field, when the header is one a reader can draw.
fn bmp_len(b: &[u8]) -> Option<usize> {
    if !b.starts_with(b"BM") {
        return None;
    }
    let size = u32_at(b, 2)? as usize;
    let dib = u32_at(b, 14)?;
    let width = i32_at(b, 18)?;
    let height = i32_at(b, 22)?;
    let planes = u16::from_le_bytes(b.get(26..28)?.try_into().ok()?);
    let bpp = u16::from_le_bytes(b.get(28..30)?.try_into().ok()?);
    let ok = size >= 54
        && size <= b.len()
        && dib >= 40
        && width > 0
        && height != 0
        && planes == 1
        && [1, 4, 8, 16, 24, 32].contains(&bpp);
    ok.then_some(size)
}

/// The picture in the inflated payload of `row`: a wrapper (BMP preview,
/// class name, native bytes) keeps both, the native bytes only when the
/// class is known, not a metafile, and they are of its kind (else `note`
/// says why); a bare image is taken by its magic.
pub fn unwrap_payload(row: usize, payload: Arc<[u8]>) -> Result<Picture, StoredError> {
    let picture = |native, preview, note: Option<String>| Picture {
        row,
        payload: payload.clone(),
        native,
        preview,
        note,
    };
    let Some(preview_len) = bmp_len(&payload) else {
        let kind = sniff(&payload).ok_or(StoredError::NotImage)?;
        return Ok(picture(Some((kind, 0..payload.len())), None, None));
    };
    let rest = &payload[preview_len..];
    let Some((&class_len, rest)) = rest.split_first() else {
        // A bare BMP file.
        return Ok(picture(
            Some((PictureKind::Bmp, 0..preview_len)),
            None,
            None,
        ));
    };
    let preview = Some(0..preview_len);
    let class_len = usize::from(class_len);
    if rest.len() <= class_len {
        let note = "the image's class name runs to the end of its bytes";
        return Ok(picture(None, preview, Some(note.into())));
    }
    let class = String::from_utf8_lossy(&rest[..class_len]).into_owned();
    let native_at = preview_len + 1 + class_len;
    let Some(kinds) = class_kind(&class) else {
        let note = format!("the image's class {class} is not known");
        return Ok(picture(None, preview, Some(note)));
    };
    // A metafile draws as its preview: few readers draw EMF or WMF.
    if class == "TMetafile" {
        let note = "the image is a metafile; its preview is used";
        return Ok(picture(None, preview, Some(note.into())));
    }
    match sniff(&payload[native_at..]).filter(|k| kinds.contains(k)) {
        Some(kind) => Ok(picture(
            Some((kind, native_at..payload.len())),
            preview,
            None,
        )),
        None => {
            let note = format!("the image's {class} bytes are not of its kind");
            Ok(picture(None, preview, Some(note)))
        }
    }
}

/// One row of a Storage stream: its name and where its compressed bytes
/// are in the stream.
#[derive(Debug, Clone, PartialEq)]
pub struct StorageRow {
    pub name: String,
    pub data: Result<Range<usize>, StoredError>,
}

/// The rows of a `Storage` stream, read without inflating any: at most
/// [`MAX_ROWS`]. A damaged stream gives the rows read before the damage
/// and says so.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StorageIndex {
    pub rows: Vec<StorageRow>,
    pub damaged: bool,
}

/// Index the rows of the Storage stream `data`.
pub fn storage_rows(data: &[u8]) -> StorageIndex {
    let mut index = StorageIndex::default();
    let Some(head) = u32_at(data, 0) else {
        index.damaged = !data.is_empty();
        return index;
    };
    let head_len = (head & 0x00FF_FFFF) as usize;
    let Some(header) = data.get(4..4 + head_len) else {
        index.damaged = true;
        return index;
    };
    let header = Params::parse(header);
    let weight = header.i64("Weight").unwrap_or(0).clamp(0, MAX_ROWS as i64) as usize;
    let mut at = 4 + head_len;
    for _ in 0..weight {
        let Some(word) = u32_at(data, at) else {
            // Fewer rows than the header counts.
            index.damaged = true;
            break;
        };
        let body_at = at + 4;
        let low = (word & 0x00FF_FFFF) as usize;
        // A row of 16 MiB or more: the whole word is the length when it
        // matches the row's own lengths exactly.
        let whole = word as usize;
        let len = if whole != low && fits_whole(data, body_at, whole) {
            whole
        } else {
            low
        };
        let Some(row) = data.get(body_at..body_at.saturating_add(len)) else {
            index.damaged = true;
            break;
        };
        at = body_at + len;
        // Image rows are binary (top byte 0x01); a row in text mode
        // (0x00), or with another tag, is not one this reader knows.
        if word >> 24 == 0 || row.first() != Some(&0xD0) {
            index.damaged = true;
            continue;
        }
        match row_of(row, body_at) {
            Some(r) => index.rows.push(r),
            None => index.damaged = true,
        }
    }
    index
}

/// Whether a row of `len` bytes at `at` reads whole: tag, name, length
/// and data adding up to `len`.
fn fits_whole(data: &[u8], at: usize, len: usize) -> bool {
    let Some(&name_len) = data.get(at + 1) else {
        return false;
    };
    let c_at = at + 2 + usize::from(name_len);
    i32_at(data, c_at)
        .and_then(|c| usize::try_from(c).ok())
        .is_some_and(|c| usize::from(name_len) + c + 6 == len)
}

/// The row `row`, which starts at `offset` in the stream; `None` when its
/// name runs past it.
fn row_of(row: &[u8], offset: usize) -> Option<StorageRow> {
    let name_len = usize::from(*row.get(1)?);
    let name = crate::params::decode_ansi(row.get(2..2 + name_len)?);
    let c_at = 2 + name_len;
    let data = match i32_at(row, c_at).and_then(|c| usize::try_from(c).ok()) {
        Some(c) if c_at + 4 + c <= row.len() => Ok(offset + c_at + 4..offset + c_at + 4 + c),
        _ => Err(StoredError::CutShort),
    };
    Some(StorageRow { name, data })
}

/// Inflate `compressed`, to at most [`MAX_IMAGE_PAYLOAD`] and what is left
/// of `budget`, which it uses up.
fn inflate(compressed: &[u8], budget: &mut u64) -> Result<Arc<[u8]>, StoredError> {
    let limit = MAX_IMAGE_PAYLOAD.min(*budget);
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(compressed)
        .take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|_| StoredError::NoInflate)?;
    let len = out.len() as u64;
    if len > MAX_IMAGE_PAYLOAD {
        return Err(StoredError::PastCap);
    }
    if len > *budget {
        return Err(StoredError::PastBudget);
    }
    *budget -= len;
    Ok(out.into())
}

/// Give each embedded image of `images` but the template's its picture
/// from the `Storage` stream `data` (#92, #108). A row is found by the
/// image's key, ANSI name first (case ignored, the first row of a name
/// wins), or for a turned image with no unturned image of its name, by its
/// bare name. Each row is inflated once, within [`MAX_DOCUMENT_IMAGES`] in
/// all.
pub fn attach<'a>(images: impl IntoIterator<Item = &'a mut SchImage>, data: Option<&[u8]>) {
    let mut images: Vec<&mut SchImage> = images.into_iter().collect();
    let data = data.unwrap_or_default();
    let index = storage_rows(data);
    let find = |key: &str| (index.rows.iter()).position(|r| r.name.eq_ignore_ascii_case(key));
    let wanted = |i: &SchImage| i.embedded && i.owner != ImageOwner::Template;
    let unturned: Vec<String> = (images.iter())
        .filter(|i| wanted(i) && i.orientation == 0)
        .flat_map(|i| {
            i.names()
                .into_iter()
                .map(str::to_ascii_lowercase)
                .collect::<Vec<_>>()
        })
        .collect();
    let mut pictures: HashMap<usize, Result<Picture, StoredError>> = HashMap::new();
    let mut budget = MAX_DOCUMENT_IMAGES;
    for image in images.iter_mut().filter(|i| wanted(i)) {
        let names = image.names();
        let by_key = names.iter().find_map(|n| find(&image.key(n)));
        let bare = || {
            let alone = !names
                .iter()
                .any(|n| unturned.contains(&n.to_ascii_lowercase()));
            alone.then(|| names.iter().find_map(|n| find(n))).flatten()
        };
        let Some(row) = by_key.or_else(bare) else {
            let why = if index.damaged {
                StoredError::Damaged
            } else {
                StoredError::Missing
            };
            image.picture_note = Some(why.to_string());
            continue;
        };
        let got = pictures.entry(row).or_insert_with(|| {
            let range = index.rows[row].data.clone()?;
            let payload = inflate(&data[range], &mut budget)?;
            unwrap_payload(row, payload)
        });
        match got {
            Ok(picture) => image.picture = Some(picture.clone()),
            Err(why) => image.picture_note = Some(why.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "sch_image_tests.rs"]
mod tests;
