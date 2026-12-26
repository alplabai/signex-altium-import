//! Schematic images (#92): the image record (`RECORD=30`) and the bytes of
//! an embedded one, from the document's `Storage` stream. Layout:
//! `docs/FORMAT_NOTES.md`, "Schematic images".

use std::io::Read;

use crate::params::Params;
use crate::sch::{Pt, loc};

/// The most a Storage row may inflate to.
pub const MAX_IMAGE_PAYLOAD: u64 = 16 << 20;

/// The most image rows read from one Storage stream.
const MAX_ROWS: usize = 4096;

/// One image record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SchImage {
    /// The two corners as stored (either may be the larger).
    pub location: Pt,
    pub corner: Pt,
    pub keep_aspect: bool,
    /// The bytes are in `Storage`; false: a linked file.
    pub embedded: bool,
    /// The original file path (the UTF-8 sidecar when there is one); also
    /// the Storage row's key.
    pub file_name: String,
    /// A border is drawn (`IsSolid`).
    pub border: bool,
    /// Quarter turns, 0..3.
    pub orientation: i64,
    /// A free rotation angle in degrees, 0 when absent.
    pub rotation: f64,
    pub unique_id: String,
    /// The picture of an embedded image, once `Storage` is read; `None`
    /// for a linked image, or an embedded one with no row or no usable
    /// bytes (`picture_note` says why).
    pub picture: Option<Picture>,
    pub picture_note: Option<String>,
}

impl SchImage {
    pub(crate) fn read(p: &Params) -> Self {
        Self {
            location: loc(p, "Location"),
            corner: loc(p, "Corner"),
            keep_aspect: p.bool("KeepAspect"),
            embedded: p.bool("EmbedImage"),
            file_name: p.string("FileName"),
            border: p.bool("IsSolid"),
            orientation: p.i64("Orientation").unwrap_or(0),
            rotation: p.f64("RotationAngle").unwrap_or(0.0),
            unique_id: p.string("UniqueID"),
            picture: None,
            picture_note: None,
        }
    }

    /// The Storage key: the file name, with its orientation past 0.
    fn key(&self) -> String {
        match self.orientation {
            1..=3 => format!(
                "{}|Orientation={} Degrees",
                self.file_name,
                self.orientation * 90
            ),
            _ => self.file_name.clone(),
        }
    }
}

/// The bytes of an image file found for an embedded image.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    /// What the bytes are, by their magic.
    pub kind: PictureKind,
    /// The bytes are the BMP preview the row carries beside the native
    /// image, not the native image itself.
    pub from_preview: bool,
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

/// The picture in an inflated payload: a wrapper (BMP preview, class
/// name, native bytes) gives the native bytes when the class is known and
/// they are of its kind, else the preview (said in the note); a bare
/// image is taken by its magic.
pub fn unwrap_payload(payload: &[u8]) -> Result<(Picture, Option<String>), String> {
    let Some(preview_len) = bmp_len(payload) else {
        return match sniff(payload) {
            Some(kind) => Ok((
                Picture {
                    bytes: payload.to_vec(),
                    kind,
                    from_preview: false,
                },
                None,
            )),
            None => Err("its bytes are no image this importer knows".into()),
        };
    };
    let preview = || Picture {
        bytes: payload[..preview_len].to_vec(),
        kind: PictureKind::Bmp,
        from_preview: true,
    };
    let rest = &payload[preview_len..];
    let Some((&class_len, rest)) = rest.split_first() else {
        // A bare BMP file.
        return Ok((
            Picture {
                from_preview: false,
                ..preview()
            },
            None,
        ));
    };
    let class_len = usize::from(class_len);
    if rest.len() <= class_len {
        return Ok((
            preview(),
            Some("the image's class name runs to the end of its bytes".into()),
        ));
    }
    let class = String::from_utf8_lossy(&rest[..class_len]).into_owned();
    let native = &rest[class_len..];
    let Some(kinds) = class_kind(&class) else {
        return Ok((
            preview(),
            Some(format!("the image's class {class} is not known")),
        ));
    };
    // A metafile draws as its preview: few readers draw EMF or WMF.
    if class == "TMetafile" {
        return Ok((
            preview(),
            Some("the image is a metafile; its preview is used".into()),
        ));
    }
    match sniff(native).filter(|k| kinds.contains(k)) {
        Some(kind) => Ok((
            Picture {
                bytes: native.to_vec(),
                kind,
                from_preview: false,
            },
            None,
        )),
        None => Ok((
            preview(),
            Some(format!("the image's {class} bytes are not of its kind")),
        )),
    }
}

/// The rows of a `Storage` stream: (name, inflated payload or why not),
/// at most [`MAX_ROWS`], each inflated to at most [`MAX_IMAGE_PAYLOAD`].
/// A damaged stream gives the rows read before the damage.
pub fn storage_rows(data: &[u8]) -> Vec<(String, Result<Vec<u8>, String>)> {
    let mut rows = Vec::new();
    let Some(head) = u32_at(data, 0) else {
        return rows;
    };
    let head_len = (head & 0x00FF_FFFF) as usize;
    let Some(header) = data.get(4..4 + head_len) else {
        return rows;
    };
    let header = Params::parse(header);
    let weight = header.i64("Weight").unwrap_or(0).clamp(0, MAX_ROWS as i64) as usize;
    let mut at = 4 + head_len;
    for _ in 0..weight {
        let Some(word) = u32_at(data, at) else {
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
            break;
        };
        at = body_at + len;
        if word >> 24 == 0 || row.first() != Some(&0xD0) {
            continue;
        }
        if let Some(parsed) = row_of(row) {
            rows.push(parsed);
        }
    }
    rows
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

fn row_of(row: &[u8]) -> Option<(String, Result<Vec<u8>, String>)> {
    let name_len = usize::from(*row.get(1)?);
    let name = crate::params::decode_ansi(row.get(2..2 + name_len)?);
    let c_at = 2 + name_len;
    let c = usize::try_from(i32_at(row, c_at)?).ok()?;
    let Some(compressed) = row.get(c_at + 4..c_at + 4 + c) else {
        return Some((name, Err("its stored bytes are cut short".into())));
    };
    let mut out = Vec::new();
    let read = flate2::read::ZlibDecoder::new(compressed)
        .take(MAX_IMAGE_PAYLOAD + 1)
        .read_to_end(&mut out);
    let payload = match read {
        Err(_) => Err("its stored bytes do not inflate".into()),
        Ok(_) if out.len() as u64 > MAX_IMAGE_PAYLOAD => {
            Err("its stored bytes inflate past 16 MiB".into())
        }
        Ok(_) => Ok(out),
    };
    Some((name, payload))
}

/// Give each embedded image of `images` its picture from the `Storage`
/// stream `data` (#92): the row named by its key (case ignored, the first
/// of a name wins), or for a turned image with no unturned record of its
/// name, the row named by its bare file name.
pub fn attach(images: &mut [SchImage], data: Option<&[u8]>) {
    let rows = data.map(storage_rows).unwrap_or_default();
    let find = |key: &str| {
        rows.iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, p)| p)
    };
    let unturned: Vec<String> = (images.iter())
        .filter(|i| i.orientation == 0)
        .map(|i| i.file_name.to_ascii_lowercase())
        .collect();
    for image in images.iter_mut().filter(|i| i.embedded) {
        let bare = || {
            let alone = !unturned.contains(&image.file_name.to_ascii_lowercase());
            alone.then(|| find(&image.file_name)).flatten()
        };
        let row = find(&image.key()).or_else(bare);
        match row {
            None => image.picture_note = Some("no stored bytes are found for it".into()),
            Some(Err(why)) => image.picture_note = Some(why.clone()),
            Some(Ok(payload)) => match unwrap_payload(payload) {
                Ok((picture, note)) => {
                    image.picture = Some(picture);
                    image.picture_note = note;
                }
                Err(why) => image.picture_note = Some(why),
            },
        }
    }
}

#[cfg(test)]
#[path = "sch_image_tests.rs"]
mod tests;
