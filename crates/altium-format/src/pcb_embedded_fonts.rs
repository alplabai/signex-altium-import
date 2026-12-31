//! The font files a board embeds (`EmbeddedFonts6`, #168): `Header` holds a
//! u32 record count, `Data` the records back to back. Each record is three
//! u32-length-prefixed UTF-16LE names (full name, family, style), the bold,
//! italic and charset bytes, a u32 compressed length and a zlib payload that
//! inflates to one TrueType or OpenType file. Layout: `docs/FORMAT_NOTES.md`,
//! "Embedded fonts".

use flate2::{Decompress, FlushDecompress, Status};

use crate::bin::Reader;
use crate::error::Result;

/// Largest compressed payload read, bytes; a longer one is refused.
pub const MAX_FONT_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;
/// Longest name field read, bytes (512 UTF-16 units).
pub const MAX_FONT_NAME_BYTES: usize = 1024;
/// Most records read from one board.
pub const MAX_EMBEDDED_FONTS: usize = 256;

/// The payload of one record.
#[derive(Debug, Clone, PartialEq)]
pub enum FontPayload {
    /// The zlib stream as stored.
    Stored(Vec<u8>),
    /// Longer than [`MAX_FONT_PAYLOAD_BYTES`]: skipped unread; its length.
    OverCap(u64),
}

/// One record of `EmbeddedFonts6/Data`.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedFont {
    /// Its place in the stream, from 0.
    pub index: usize,
    pub full_name: String,
    /// The family (face) name board strings name.
    pub family: String,
    /// `Regular`, `Bold`, or empty.
    pub style: String,
    pub bold: bool,
    pub italic: bool,
    /// The Windows charset byte.
    pub charset: u8,
    pub payload: FontPayload,
}

/// Where reading `Data` stopped before its end: this record and every one
/// after it are not read.
#[derive(Debug, Clone, PartialEq)]
pub struct FontsCutShort {
    pub index: usize,
    pub offset: usize,
    pub what: String,
}

/// The board's embedded fonts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EmbeddedFonts {
    pub fonts: Vec<EmbeddedFont>,
    /// The `Header` count; `None` without a readable header, when every
    /// record `Data` frames is read.
    pub header_count: Option<u32>,
    pub cut_short: Option<FontsCutShort>,
    /// Bytes left after the header's count of records, not read.
    pub past_count: usize,
    /// A stream that could not be read at all.
    pub error: Option<String>,
}

/// The fonts of streams `header` and `data`: none without `data`.
pub fn embedded_fonts_read(
    header: Result<Option<Vec<u8>>>,
    data: Result<Option<Vec<u8>>>,
) -> EmbeddedFonts {
    let mut out = EmbeddedFonts::default();
    match header {
        Ok(Some(h)) if h.len() >= 4 => {
            out.header_count = Some(u32::from_le_bytes([h[0], h[1], h[2], h[3]]));
        }
        Ok(_) => {}
        Err(e) => out.error = Some(e.to_string()),
    }
    let data = match data {
        Ok(Some(data)) => data,
        Ok(None) => return out,
        Err(e) => {
            out.error = Some(e.to_string());
            return out;
        }
    };
    let wanted = out
        .header_count
        .map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let mut r = Reader::new(&data, "EmbeddedFonts6/Data");
    while !r.is_empty() {
        let index = out.fonts.len();
        if index >= wanted {
            out.past_count = r.remaining();
            break;
        }
        let offset = r.pos();
        if index >= MAX_EMBEDDED_FONTS {
            out.cut_short = Some(FontsCutShort {
                index,
                offset,
                what: format!("more than {MAX_EMBEDDED_FONTS} records"),
            });
            break;
        }
        match record(&mut r, index) {
            Ok(font) => out.fonts.push(font),
            Err(what) => {
                out.cut_short = Some(FontsCutShort {
                    index,
                    offset,
                    what,
                });
                break;
            }
        }
    }
    out
}

fn record(r: &mut Reader, index: usize) -> std::result::Result<EmbeddedFont, String> {
    let full_name = name(r)?;
    let family = name(r)?;
    let style = name(r)?;
    let flags = r
        .take(3, "bold, italic, charset")
        .map_err(|e| e.to_string())?;
    let length = r.u32("compressed length").map_err(|e| e.to_string())?;
    let len = usize::try_from(length).unwrap_or(usize::MAX);
    if len > r.remaining() {
        return Err(format!(
            "the payload of {length} bytes runs past the stream's end ({} left)",
            r.remaining()
        ));
    }
    let payload = if len > MAX_FONT_PAYLOAD_BYTES {
        r.skip(len, "payload").map_err(|e| e.to_string())?;
        FontPayload::OverCap(u64::from(length))
    } else {
        FontPayload::Stored(r.take(len, "payload").map_err(|e| e.to_string())?.to_vec())
    };
    Ok(EmbeddedFont {
        index,
        full_name,
        family,
        style,
        bold: flags[0] != 0,
        italic: flags[1] != 0,
        charset: flags[2],
        payload,
    })
}

/// A u32-length-prefixed UTF-16LE name. A length below 3 is an empty name
/// with no bytes after it; the trailing NUL is dropped.
fn name(r: &mut Reader) -> std::result::Result<String, String> {
    let length = r.u32("name length").map_err(|e| e.to_string())?;
    if length < 3 {
        return Ok(String::new());
    }
    let len = usize::try_from(length).unwrap_or(usize::MAX);
    if len > MAX_FONT_NAME_BYTES {
        return Err(format!(
            "a name of {length} bytes is past {MAX_FONT_NAME_BYTES}"
        ));
    }
    let bytes = r.take(len, "name").map_err(|e| e.to_string())?;
    let units = bytes
        .chunks_exact(2)
        .map(|u| u16::from_le_bytes([u[0], u[1]]));
    let text: String = char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    Ok(text.trim_end_matches('\0').trim().to_string())
}

/// Why a payload gave no font file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontInflateProblem {
    /// Not a zlib stream, or one whose data or checksum is bad.
    NotZlib(String),
    /// The stream ends before the zlib end of stream.
    CutShort,
    /// It inflates past the cap the caller gave.
    TooLarge,
}

/// The file `payload` inflates to, whole: the zlib end of stream reached and
/// its checksum checked, at most `cap` bytes.
pub fn inflate_font(
    payload: &[u8],
    cap: usize,
) -> std::result::Result<Vec<u8>, FontInflateProblem> {
    let mut d = Decompress::new(true);
    let limit = cap.saturating_add(1);
    let mut out: Vec<u8> = Vec::with_capacity(payload.len().saturating_mul(2).min(limit));
    loop {
        if out.len() == out.capacity() {
            let more = out.len().max(64 * 1024).min(limit - out.len());
            out.reserve_exact(more);
        }
        let (in_before, out_before) = (d.total_in(), d.total_out());
        let consumed = usize::try_from(in_before).unwrap_or(payload.len());
        let rest = payload.get(consumed..).unwrap_or_default();
        // `Finish` would fail the stream for good the first time the output
        // buffer is too small; `None` lets it resume after the buffer grows.
        let status = d
            .decompress_vec(rest, &mut out, FlushDecompress::None)
            .map_err(|e| FontInflateProblem::NotZlib(e.to_string()))?;
        if out.len() > cap {
            return Err(FontInflateProblem::TooLarge);
        }
        if status == Status::StreamEnd {
            return Ok(out);
        }
        let stalled = d.total_in() == in_before && d.total_out() == out_before;
        if stalled && out.len() < out.capacity() {
            return Err(FontInflateProblem::CutShort);
        }
        if stalled && out.len() >= limit {
            return Err(FontInflateProblem::TooLarge);
        }
    }
}

/// The first `n` bytes `payload` inflates to (fewer when the file is
/// shorter), without inflating the rest: a cheap look at the file's magic
/// before the whole file is inflated.
pub fn inflate_font_prefix(
    payload: &[u8],
    n: usize,
) -> std::result::Result<Vec<u8>, FontInflateProblem> {
    let mut d = Decompress::new(true);
    let mut out: Vec<u8> = Vec::with_capacity(n);
    while out.len() < n {
        let (in_before, out_before) = (d.total_in(), d.total_out());
        let consumed = usize::try_from(in_before).unwrap_or(payload.len());
        let rest = payload.get(consumed..).unwrap_or_default();
        let status = d
            .decompress_vec(rest, &mut out, FlushDecompress::None)
            .map_err(|e| FontInflateProblem::NotZlib(e.to_string()))?;
        if status == Status::StreamEnd {
            break;
        }
        if d.total_in() == in_before && d.total_out() == out_before {
            return Err(FontInflateProblem::CutShort);
        }
    }
    out.truncate(n);
    Ok(out)
}

#[cfg(test)]
#[path = "pcb_embedded_fonts_tests.rs"]
mod tests;
