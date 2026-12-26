//! A BMP preview as a PNG (#92): Signex places PNG, JPEG, GIF and SVG, not
//! BMP, so the preview an image record falls back to is re-encoded. Only
//! uncompressed 24- and 32-bit BMPs are read; anything else is refused and
//! the image reported.

use std::io::Write;

/// The largest edge read, in pixels.
const MAX_SIDE: u32 = 16_384;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

/// The PNG of `bmp`; `Err` says why it is not read.
pub fn bmp_to_png(bmp: &[u8]) -> Result<Vec<u8>, String> {
    // Said of the bitmap, whether it is a preview or the image itself.
    let bad = || "it is no uncompressed 24- or 32-bit bitmap".to_string();
    if !bmp.starts_with(b"BM") {
        return Err(bad());
    }
    let data_at = u32_at(bmp, 10).ok_or_else(bad)? as usize;
    let width = u32_at(bmp, 18).ok_or_else(bad)? as i32;
    let height = u32_at(bmp, 22).ok_or_else(bad)? as i32;
    let bpp = u16_at(bmp, 28).ok_or_else(bad)?;
    let compression = u32_at(bmp, 30).ok_or_else(bad)?;
    if width <= 0 || height == 0 || !matches!(bpp, 24 | 32) || compression != 0 {
        return Err(bad());
    }
    let (w, h) = (width as u32, height.unsigned_abs());
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err("it is larger than this importer reads".into());
    }
    let px = usize::from(bpp / 8);
    let stride = (w as usize * px).div_ceil(4) * 4;
    let need = stride
        .checked_mul(h as usize)
        .and_then(|n| n.checked_add(data_at))
        .ok_or_else(bad)?;
    if bmp.len() < need {
        return Err(bad());
    }
    // Rows top to bottom, each a filter byte (none) then RGB.
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for y in 0..h as usize {
        let src_row = if height > 0 { h as usize - 1 - y } else { y };
        let row = &bmp[data_at + src_row * stride..][..w as usize * px];
        raw.push(0);
        for p in row.chunks(px) {
            // BGR(A): a 32-bit BI_RGB fourth byte is reserved, so opaque.
            raw.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&raw).map_err(|e| e.to_string())?;
    let idat = z.finish().map_err(|e| e.to_string())?;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    // 8-bit RGB, deflate, adaptive filters, no interlace.
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &idat);
    chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend((data.len() as u32).to_be_bytes());
    png.extend(kind);
    png.extend(data);
    let mut crc_input = kind.to_vec();
    crc_input.extend(data);
    png.extend(crc32(&crc_input).to_be_bytes());
}

/// The CRC-32 a PNG chunk carries (IEEE, reflected).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    /// A 2 x 1, 24-bit BMP: red then blue.
    pub(crate) fn bmp() -> Vec<u8> {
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

    #[test]
    fn a_24_bit_bmp_becomes_a_png_of_its_pixels() {
        let png = bmp_to_png(&bmp()).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 2);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 1);
        // The IDAT holds one row: filter 0, red, blue.
        let idat_len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        assert_eq!(&png[37..41], b"IDAT");
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&png[41..41 + idat_len])
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, [0, 255, 0, 0, 0, 0, 255]);
    }

    #[test]
    fn the_crc_is_the_png_one() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn other_bmps_are_refused() {
        let mut eight = bmp();
        eight[28..30].copy_from_slice(&8u16.to_le_bytes());
        assert!(bmp_to_png(&eight).is_err());
        let mut short = bmp();
        short.truncate(56);
        assert!(bmp_to_png(&short).is_err());
    }

    /// Headers that lie: each is refused, none panics or allocates big.
    #[test]
    fn hostile_headers_are_refused() {
        let with = |at: usize, bytes: &[u8]| {
            let mut b = bmp();
            b[at..at + bytes.len()].copy_from_slice(bytes);
            b
        };
        let cases = [
            ("width past 16384", with(18, &16_385i32.to_le_bytes())),
            ("height past 16384", with(22, &16_385i32.to_le_bytes())),
            ("height i32::MIN", with(22, &i32::MIN.to_le_bytes())),
            ("zero width", with(18, &0i32.to_le_bytes())),
            ("negative width", with(18, &(-2i32).to_le_bytes())),
            ("compressed", with(30, &1u32.to_le_bytes())),
            ("pixels past the end", with(10, &1_000u32.to_le_bytes())),
            ("pixel offset u32::MAX", with(10, &u32::MAX.to_le_bytes())),
            ("wide but short", with(18, &16_384i32.to_le_bytes())),
        ];
        for (what, b) in cases {
            assert!(bmp_to_png(&b).is_err(), "{what}");
        }
        assert!(bmp_to_png(b"BM").is_err());
    }

    /// A top-down bitmap (negative height) keeps its row order; 32 bpp
    /// drops the fourth byte.
    #[test]
    fn top_down_and_32_bit_bitmaps_are_read() {
        let mut b = vec![0u8; 54];
        b[0..2].copy_from_slice(b"BM");
        b[10..14].copy_from_slice(&54u32.to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&1i32.to_le_bytes());
        b[22..26].copy_from_slice(&(-2i32).to_le_bytes());
        b[26..28].copy_from_slice(&1u16.to_le_bytes());
        b[28..30].copy_from_slice(&32u16.to_le_bytes());
        // Top row red, bottom row blue (BGRA).
        b.extend([0, 0, 255, 9, 255, 0, 0, 9]);
        let png = bmp_to_png(&b).unwrap();
        let idat_len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&png[41..41 + idat_len])
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, [0, 255, 0, 0, 0, 0, 0, 255]);
    }
}
