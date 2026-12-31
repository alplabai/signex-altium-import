//! `EmbeddedFonts6` records built by hand (#168): no font from a sample
//! board is used.

use std::io::Write;

use super::*;

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes).unwrap();
    z.finish().unwrap()
}

/// A name field: the UTF-16LE text with its NUL, or length 2 and no bytes
/// for an empty name.
fn name_field(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return 2u32.to_le_bytes().to_vec();
    }
    let mut units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    units.extend([0, 0]);
    let mut out = (units.len() as u32).to_le_bytes().to_vec();
    out.extend(units);
    out
}

fn record_with(names: [&str; 3], bold: u8, payload: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = names.iter().flat_map(|n| name_field(n)).collect();
    out.extend([bold, 0, 1]);
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn record(full: &str, family: &str, style: &str, file: &[u8]) -> Vec<u8> {
    record_with(
        [full, family, style],
        u8::from(style == "Bold"),
        &zlib(file),
    )
}

fn header(n: u32) -> Option<Vec<u8>> {
    Some(n.to_le_bytes().to_vec())
}

#[test]
fn records_follow_each_other_and_carry_their_names_flags_and_payload() {
    let regular = b"\x00\x01\x00\x00regular face bytes".to_vec();
    let bold = b"OTTO bold face bytes".to_vec();
    let mut data = record("Fire", "Fire", "Regular", &regular);
    data.extend(record("Fire Bold", "Fire", "Bold", &bold));
    data.extend(record("DIN Condensed Bold", "DIN Condensed", "", &regular));

    let read = embedded_fonts_read(Ok(header(3)), Ok(Some(data)));

    assert_eq!(read.header_count, Some(3));
    assert!(read.cut_short.is_none() && read.error.is_none());
    assert_eq!(read.past_count, 0);
    let names: Vec<_> = (read.fonts.iter())
        .map(|f| {
            (
                f.full_name.as_str(),
                f.family.as_str(),
                f.style.as_str(),
                f.bold,
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("Fire", "Fire", "Regular", false),
            ("Fire Bold", "Fire", "Bold", true),
            ("DIN Condensed Bold", "DIN Condensed", "", false),
        ]
    );
    assert_eq!(read.fonts[2].charset, 1);
    let FontPayload::Stored(payload) = &read.fonts[1].payload else {
        panic!("stored");
    };
    assert_eq!(inflate_font(payload, 1024).unwrap(), bold, "byte-exact");
}

#[test]
fn no_data_stream_is_no_fonts_and_no_header_reads_every_record() {
    assert_eq!(
        embedded_fonts_read(Ok(header(2)), Ok(None)).fonts,
        Vec::new()
    );
    let data = [
        record("A", "A", "", b"true a"),
        record("B", "B", "", b"true b"),
    ]
    .concat();
    let read = embedded_fonts_read(Ok(None), Ok(Some(data)));
    assert_eq!(read.header_count, None);
    assert_eq!(read.fonts.len(), 2);
}

#[test]
fn records_past_the_header_count_are_counted_not_read() {
    let first = record("A", "A", "", b"true a");
    let data = [first.clone(), record("B", "B", "", b"true b")].concat();
    let read = embedded_fonts_read(Ok(header(1)), Ok(Some(data.clone())));
    assert_eq!(read.fonts.len(), 1);
    assert_eq!(read.past_count, data.len() - first.len());
}

#[test]
fn a_truncated_record_stops_the_read_there_and_keeps_the_ones_before() {
    let whole = record("A", "A", "", b"true a");
    let cut_points = [3, 10, whole.len() - 1];
    for cut in cut_points {
        let mut data = whole.clone();
        data.extend(&whole[..cut]);
        let read = embedded_fonts_read(Ok(header(2)), Ok(Some(data)));
        assert_eq!(read.fonts.len(), 1, "cut at {cut}");
        let stop = read.cut_short.unwrap_or_else(|| panic!("cut at {cut}"));
        assert_eq!((stop.index, stop.offset), (1, whole.len()));
    }
}

#[test]
fn a_payload_length_past_the_stream_is_cut_short_not_read() {
    let mut data = record_with(["A", "A", ""], 0, b"");
    let at = data.len() - 4;
    data[at..].copy_from_slice(&u32::MAX.to_le_bytes());
    data.extend([0x78, 0x9c]);
    let read = embedded_fonts_read(Ok(header(1)), Ok(Some(data)));
    assert!(read.fonts.is_empty());
    assert!(
        read.cut_short
            .unwrap()
            .what
            .contains("past the stream's end")
    );
}

#[test]
fn a_name_over_the_cap_stops_the_read() {
    let mut data = ((MAX_FONT_NAME_BYTES + 2) as u32).to_le_bytes().to_vec();
    data.extend(vec![b'a'; MAX_FONT_NAME_BYTES + 2]);
    let read = embedded_fonts_read(Ok(header(1)), Ok(Some(data)));
    assert!(read.fonts.is_empty());
    assert!(read.cut_short.unwrap().what.contains("past"));
}

#[test]
fn a_payload_over_the_cap_is_refused_unread_and_the_next_record_read() {
    let mut data = record_with(
        ["Big", "Big", ""],
        0,
        &vec![0u8; MAX_FONT_PAYLOAD_BYTES + 1],
    );
    data.extend(record("A", "A", "", b"true a"));
    let read = embedded_fonts_read(Ok(header(2)), Ok(Some(data)));
    assert_eq!(read.fonts.len(), 2);
    assert_eq!(
        read.fonts[0].payload,
        FontPayload::OverCap(MAX_FONT_PAYLOAD_BYTES as u64 + 1)
    );
    assert!(matches!(read.fonts[1].payload, FontPayload::Stored(_)));
}

#[test]
fn a_bad_zlib_payload_a_cut_one_and_an_over_cap_one_give_no_file() {
    let good = zlib(&[7u8; 4096]);
    assert!(matches!(
        inflate_font(b"not zlib at all", 1 << 20),
        Err(FontInflateProblem::NotZlib(_))
    ));
    let mut bad_sum = good.clone();
    let last = bad_sum.len() - 1;
    bad_sum[last] ^= 0xff;
    assert!(matches!(
        inflate_font(&bad_sum, 1 << 20),
        Err(FontInflateProblem::NotZlib(_))
    ));
    assert_eq!(
        inflate_font(&good[..good.len() / 2], 1 << 20),
        Err(FontInflateProblem::CutShort)
    );
    assert_eq!(inflate_font(&good, 4095), Err(FontInflateProblem::TooLarge));
    assert_eq!(inflate_font(&good, 4096).unwrap(), vec![7u8; 4096]);
}

#[test]
fn a_large_file_inflates_whole_across_buffer_growth() {
    let file: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    assert_eq!(inflate_font(&zlib(&file), 1 << 20).unwrap(), file);
}

#[test]
fn records_past_the_cap_are_not_read() {
    let one = record_with(["", "", ""], 0, b"");
    let data = one.repeat(MAX_EMBEDDED_FONTS + 1);
    let read = embedded_fonts_read(Ok(None), Ok(Some(data)));
    assert_eq!(read.fonts.len(), MAX_EMBEDDED_FONTS);
    let stop = read.cut_short.expect("cut at the cap");
    assert_eq!(stop.index, MAX_EMBEDDED_FONTS);
    assert_eq!(stop.offset, one.len() * MAX_EMBEDDED_FONTS);
    assert!(stop.what.contains("more than"), "{}", stop.what);
}

#[test]
fn a_header_that_does_not_read_is_an_error_and_every_record_is_read() {
    let data = [
        record("A", "A", "", b"true a"),
        record("B", "B", "", b"true b"),
    ]
    .concat();
    let header = Err(crate::error::Error::Malformed("bad sector".into()));
    let read = embedded_fonts_read(header, Ok(Some(data)));
    assert_eq!(read.header_count, None);
    assert!(read.error.unwrap().contains("bad sector"));
    assert_eq!(read.fonts.len(), 2);
}

#[test]
fn a_prefix_inflates_only_the_first_bytes() {
    let file: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let payload = zlib(&file);
    assert_eq!(inflate_font_prefix(&payload, 4).unwrap(), file[..4]);
    assert_eq!(inflate_font_prefix(&zlib(b"ab"), 4).unwrap(), b"ab");
    assert!(matches!(
        inflate_font_prefix(b"not zlib", 4),
        Err(FontInflateProblem::NotZlib(_))
    ));
    assert_eq!(
        inflate_font_prefix(&payload[..2], 4),
        Err(FontInflateProblem::CutShort)
    );
}
