//! #97: dimension records, built here byte by byte.

use super::*;

/// One record: kind byte, a zero byte, the length, the text and its NUL.
fn record(kind: u8, text: &[u8]) -> Vec<u8> {
    let mut payload = text.to_vec();
    payload.push(0);
    let mut out = vec![kind, 0];
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

const LINEAR: &[u8] = b"|SELECTION=FALSE|LAYER=MECHANICAL1|DIMENSIONLAYER=MECHANICAL1|OBJECTID=13|\
DIMENSIONKIND=1|TEXTX=100mil|TEXTY=200mil|ANGLE= 1.80000000000000E+0002|ARROWSIZE=60mil|\
TEXTHEIGHT=59.0551mil|TEXTPRECISION=2|TEXTDIMENSIONUNIT=Millimeters|TEXTFORMAT=10mm|\
REFERENCES_COUNT=2|REFERENCE0POINTX=0mil|REFERENCE0POINTY=0mil|REFERENCE0OBJECTID=-1|\
REFERENCE0OBJECTSTRING=NoObject|REFERENCE0PRIM=-1|REFERENCE0ANCHOR=-1|\
REFERENCE1POINTX=5334.65mil|REFERENCE1POINTY=0mil|REFERENCE1OBJECTID=4|REFERENCE1PRIM=3|\
REFERENCE1ANCHOR=2|TEXT1X=1141.7318mil|TEXT1Y=250mil|TEXT1ANGLE= 0.00000000000000E+0000|";

const RADIAL: &[u8] = b"|LAYER=MECHANICAL2|DIMENSIONLAYER=MECHANICAL2|DIMENSIONKIND=3|\
REFERENCES_COUNT=2|REFERENCE0POINTX=1000mil|REFERENCE0POINTY=1000mil|REFERENCE0OBJECTID=1|\
REFERENCE0OBJECTSTRING=Arc|REFERENCE0PRIM=0|REFERENCE0ANCHOR=1|\
REFERENCE1POINTX=1200mil|REFERENCE1POINTY=1000mil|REFERENCE1OBJECTID=-1|REFERENCE1PRIM=-1|";

/// A two-record stream, a linear one on Mechanical 1 and a radial one on
/// Mechanical 2 naming arc 0 (the Header stream's count is not read).
#[test]
fn a_two_record_stream_reads_both() {
    let data = [record(1, LINEAR), record(3, RADIAL)].concat();
    let dims = dimensions_read(Some(&data));
    assert_eq!(dims.len(), 2);
    let (l, r) = (&dims[0], &dims[1]);
    assert_eq!((l.kind, l.layer), (1, Layer::from_name("MECHANICAL1")));
    assert_eq!((r.kind, r.layer), (3, Layer::from_name("MECHANICAL2")));
    assert!(!l.layer_disagrees && !r.layer_disagrees);
    assert_eq!(l.angle, 180.0);
    assert_eq!(l.text_point, Some(Pt::new(100.0, 200.0)));
    assert_eq!(l.refs.len(), 2);
    assert_eq!(l.refs[0].object, RefObject::None);
    assert_eq!(l.refs[0].prim, None);
    assert_eq!(l.refs[1].point, Pt::new(5334.65, 0.0));
    assert_eq!(
        (l.refs[1].object.clone(), l.refs[1].prim, l.refs[1].anchor),
        (RefObject::Track, Some(3), 2)
    );
    assert_eq!(l.arrow_size, Some(60.0));
    assert_eq!(l.precision, Some(2));
    assert_eq!(l.texts.len(), 1);
    assert!((l.texts[0].at.x - 1141.7318).abs() < 1e-9);
    assert_eq!(
        (r.refs[0].object.clone(), r.refs[0].prim),
        (RefObject::Arc, Some(0))
    );
    assert!(dimensions_read(None).is_empty());
    assert!(dimensions_read(Some(&[])).is_empty());
}

/// Issue #83: a dimension on Mechanical 24, both ways the format may
/// store it; neither is a disagreement.
#[test]
fn mechanical_24_is_read_both_ways() {
    let mech24 = Layer::from_name("MECHANICAL24");
    for text in [
        &b"|LAYER=MECHANICAL16|DIMENSIONLAYER=MECHANICAL16|LAYER_V7=MECHANICAL24|DIMENSIONKIND=1|"
            [..],
        b"|LAYER=MECHANICAL24|DIMENSIONLAYER=MECHANICAL24|DIMENSIONKIND=1|",
        b"|LAYER=MECHANICAL16|V7_LAYER=MECHANICAL24|DIMENSIONKIND=1|",
    ] {
        let d = &dimensions_read(Some(&record(1, text)))[0];
        assert_eq!(d.layer, mech24, "{}", String::from_utf8_lossy(text));
        assert!(!d.layer_disagrees, "{}", String::from_utf8_lossy(text));
    }
}

/// Keys that name different layers: the first by the drawing's order
/// wins, and the disagreement is kept; an unknown token is no layer.
#[test]
fn layer_keys_that_disagree_or_do_not_parse() {
    let d = &dimensions_read(Some(&record(
        1,
        b"|LAYER=MECHANICAL1|DIMENSIONLAYER=MECHANICAL2|",
    )))[0];
    assert_eq!(d.layer, Layer::from_name("MECHANICAL2"));
    assert!(d.layer_disagrees);
    let d = &dimensions_read(Some(&record(1, b"|LAYER=NOSUCHLAYER|")))[0];
    assert_eq!(d.layer, None);
    assert_eq!(d.layer_token, "NOSUCHLAYER");
}

/// A suffix saved as `0xFF x8` with its UNIV list, and without it.
#[test]
fn a_suffix_reads_from_univ_then_the_plain_copy() {
    let with = b"|DIMENSIONKIND=3|TEXTSUFFIX=\xffx8|TEXTSUFFIXUNIV=32,120,56|TEXTPREFIX=R\xff|";
    let d = &dimensions_read(Some(&record(3, with)))[0];
    assert_eq!(d.suffix, " x8");
    assert_eq!(d.prefix, "R ");
    let without = b"|DIMENSIONKIND=3|TEXTSUFFIX=\xffx8|";
    assert_eq!(dimensions_read(Some(&record(3, without)))[0].suffix, " x8");
}

/// A sideband replaces its key only with as many units as the plain
/// value has bytes.
#[test]
fn a_sideband_of_another_length_is_ignored() {
    let short = b"|DIMENSIONKIND=1|TEXTPREFIX=ab|UNICODE__TEXTPREFIX=1,2,3|";
    assert_eq!(dimensions_read(Some(&record(1, short)))[0].prefix, "ab");
    let same = b"|DIMENSIONKIND=1|TEXTPREFIX=ab|UNICODE__TEXTPREFIX=937,8364|";
    assert_eq!(
        dimensions_read(Some(&record(1, same)))[0].prefix,
        "\u{3a9}\u{20ac}"
    );
}

/// A record whose length runs past the stream ends the walk; the records
/// before it are kept. A short tail is no record.
#[test]
fn a_length_past_the_end_stops_the_walk() {
    let mut cut = record(1, b"|DIMENSIONKIND=1|");
    cut.truncate(cut.len() - 3);
    let data = [record(1, LINEAR), cut].concat();
    assert_eq!(dimensions_read(Some(&data)).len(), 1);
    let tail = [record(1, LINEAR), vec![1, 0, 9]].concat();
    assert_eq!(dimensions_read(Some(&tail)).len(), 1);
    let huge = [record(1, LINEAR), vec![1, 0, 0xff, 0xff, 0xff, 0xff]].concat();
    assert_eq!(dimensions_read(Some(&huge)).len(), 1);
    // A record of no fields.
    let empty = [vec![1, 0], 0u32.to_le_bytes().to_vec()].concat();
    assert_eq!(dimensions_read(Some(&empty))[0].kind, 1);
}

/// An unknown kind id is kept, for the converter to report; the record
/// kind byte stands in when DIMENSIONKIND is absent, and loses to it.
#[test]
fn the_kind_comes_from_dimensionkind_then_the_byte() {
    assert_eq!(
        dimensions_read(Some(&record(42, b"|LAYER=MECHANICAL1|")))[0].kind,
        42
    );
    assert_eq!(
        dimensions_read(Some(&record(1, b"|DIMENSIONKIND=10|")))[0].kind,
        10
    );
    assert_eq!(
        dimensions_read(Some(&record(1, b"|DIMENSIONKIND=999|")))[0].kind,
        1
    );
}

/// Values that do not parse are absent; a value without `mil` is mils; a
/// repeated key keeps its first value.
#[test]
fn values_parse_or_are_absent() {
    let text = b"|DIMENSIONKIND=1|TEXTHEIGHT=60|ARROWSIZE=wide|TEXTPRECISION=2.9|LOCKED=TRUE|\
TEXTGAP=10mil|TEXTGAP=99mil|UNICODE=EXISTS|";
    let d = &dimensions_read(Some(&record(1, text)))[0];
    assert_eq!(d.text_height, Some(60.0));
    assert_eq!(d.arrow_size, None);
    assert_eq!(d.precision, Some(2));
    assert!(d.locked);
    assert_eq!(d.text_gap, Some(10.0));
}

/// A reference count is not trusted: the walk stops at the first index
/// with neither X nor Y, so a stream of records that claim 256 references
/// and hold none gives none, and a huge count gives none either.
#[test]
fn a_reference_count_alone_builds_no_references() {
    let one = record(1, b"|REFERENCES_COUNT=256|");
    let data = one.repeat(100_000);
    let dims = dimensions_read(Some(&data));
    assert_eq!(dims.len(), 100_000);
    assert_eq!(dims.iter().map(|d| d.refs.len()).sum::<usize>(), 0);
    let huge = record(1, b"|REFERENCES_COUNT=4000000000|LAYER=MECHANICAL1|");
    assert!(dimensions_read(Some(&huge))[0].refs.is_empty());
    // Two of three claimed: the walk stops at the third.
    let two = record(
        1,
        b"|REFERENCES_COUNT=3|REFERENCE0POINTX=1mil|REFERENCE0POINTY=2mil|\
REFERENCE1POINTX=3mil|REFERENCE1POINTY=4mil|",
    );
    assert_eq!(dimensions_read(Some(&two))[0].refs.len(), 2);
}

/// More records than the walk reads: the rest is marked, not silent.
#[test]
fn records_past_the_limit_are_marked() {
    let data = record(1, b"|DIMENSIONKIND=1|").repeat(MAX_RECORDS + 1);
    let (dims, storage) = dimensions_from(Ok(Some(data)));
    assert_eq!(dims.len(), MAX_RECORDS);
    assert!(storage.record_limit);
    assert!(storage.bytes_unread > 0);
    assert!(!storage.unread);
}

/// A stream that does not read keeps the board: no records, marked
/// unread with its error.
#[test]
fn a_stream_that_does_not_read_is_marked_unread() {
    let (dims, storage) = dimensions_from(Err(crate::error::Error::Malformed(
        "bad sector chain".into(),
    )));
    assert!(dims.is_empty());
    assert!(storage.unread);
    assert!(
        storage
            .error
            .as_deref()
            .is_some_and(|e| e.contains("bad sector chain"))
    );
    let (dims, storage) = dimensions_from(Ok(None));
    assert!(dims.is_empty());
    assert_eq!(storage, DimensionStorage::default());
}

/// A length past the end keeps the records before it and marks the bytes
/// it did not read; a whole stream marks none.
#[test]
fn a_cut_stream_keeps_its_records_and_marks_the_rest() {
    let mut cut = record(1, b"|DIMENSIONKIND=1|");
    cut.truncate(cut.len() - 3);
    let cut_len = cut.len();
    let data = [record(1, LINEAR), cut].concat();
    let (dims, storage) = dimensions_from(Ok(Some(data)));
    assert_eq!(dims.len(), 1);
    assert_eq!(storage.bytes_unread, cut_len);
    assert!(!storage.record_limit && !storage.unread);
    let whole = [record(1, LINEAR), record(3, RADIAL)].concat();
    assert_eq!(
        dimensions_from(Ok(Some(whole))).1,
        DimensionStorage::default()
    );
}

/// A reference with only one of X and Y is kept at its index, marked
/// missing; a text with only one is skipped and named.
#[test]
fn a_missing_coordinate_is_marked_not_zero() {
    let text = b"|REFERENCES_COUNT=2|REFERENCE0POINTX=10mil|\
REFERENCE1POINTX=30mil|REFERENCE1POINTY=40mil|TEXT1X=5mil|TEXT2X=6mil|TEXT2Y=7mil|";
    let d = &dimensions_read(Some(&record(1, text)))[0];
    assert_eq!(d.refs.len(), 2);
    assert_eq!(d.refs_point_missing, vec![0]);
    assert_eq!(d.refs[1].point, Pt::new(30.0, 40.0));
    assert_eq!(d.texts_unplaced, vec![1]);
    assert_eq!(d.texts.len(), 1);
    assert_eq!(d.texts[0].at, Pt::new(6.0, 7.0));
}

/// The Mechanical 16 exact-layer form holds only where an exact-layer key
/// wins: `DIMENSIONLAYER` on Mechanical 24 beside `LAYER` on Mechanical 16
/// is a disagreement.
#[test]
fn mechanical_16_is_the_exact_form_only_beside_an_exact_key() {
    let d = &dimensions_read(Some(&record(
        1,
        b"|LAYER=MECHANICAL16|DIMENSIONLAYER=MECHANICAL24|",
    )))[0];
    assert_eq!(d.layer, Layer::from_name("MECHANICAL24"));
    assert!(d.layer_disagrees);
}

/// The stroke font is kept for the converter.
#[test]
fn the_stroke_font_is_read() {
    let d = &dimensions_read(Some(&record(1, b"|FONT=SERIF|USETTFONTS=FALSE|")))[0];
    assert_eq!(d.font, "SERIF");
    assert!(!d.truetype);
}
