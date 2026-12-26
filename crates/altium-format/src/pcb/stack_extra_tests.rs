//! #86: drill pairs, vias on a placeholder byte, and the embedded stack
//! description.

use std::io::Write;

use super::*;
use crate::pcb::read_stack;

fn params(text: &str) -> Params {
    Params::parse(text.as_bytes())
}

const MID31: Layer = Layer(0x0100_0020);
const MID35: Layer = Layer(0x0100_0024);

#[test]
fn drill_pair_tokens_name_any_copper_layer() {
    assert_eq!(Layer::from_copper_token("top"), Some(Layer::TOP));
    assert_eq!(Layer::from_copper_token("BOTTOM"), Some(Layer::BOTTOM));
    assert_eq!(Layer::from_copper_token("MID30"), Some(Layer(31)));
    assert_eq!(Layer::from_copper_token("MID31"), Some(MID31));
    assert_eq!(Layer::from_copper_token("PLANE16"), Some(Layer(54)));
    assert_eq!(
        Layer::from_copper_token("PLANE17"),
        Some(Layer(0x0101_0011))
    );
    assert_eq!(Layer::from_copper_token("MID+3"), None);
    assert_eq!(Layer::from_copper_token("MECHANICAL1"), None);
}

#[test]
fn drill_pairs_are_read_by_index() {
    let got = drill_pairs(&params(
        "|LAYERPAIR1LOW=TOP|LAYERPAIR1HIGH=MID35|LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=BOTTOM|\
         LAYERPAIR2LOW=TOP|LAYERPAIR2HIGH=NOWHERE|LAYERPAIR0DRILLGUIDE=FALSE|",
    ));
    let spans: Vec<(u32, Layer, Layer)> = got.iter().map(|d| (d.index, d.low, d.high)).collect();
    assert_eq!(
        spans,
        [(0, Layer::TOP, Layer::BOTTOM), (1, Layer::TOP, MID35)]
    );
}

fn pair(index: u32, low: Layer, high: Layer) -> DrillPair {
    DrillPair { index, low, high }
}

/// Spec test 11.
#[test]
fn a_via_on_the_mid_placeholder_resolves_through_the_drill_pairs() {
    let both = [pair(0, Layer::TOP, MID31), pair(1, Layer::TOP, MID35)];
    assert!(matches!(
        resolve_via(Layer::TOP, Layer(31), &both),
        ViaSpan::Ambiguous(ref f) if f.len() == 2
    ));
    let one = [pair(0, Layer::TOP, MID31)];
    assert_eq!(
        resolve_via(Layer::TOP, Layer(31), &one),
        ViaSpan::Resolved(one[0])
    );
    // Either way round.
    assert_eq!(
        resolve_via(Layer(31), Layer::TOP, &one),
        ViaSpan::Resolved(one[0])
    );
    // The pair to Mid 30 itself fits the byte too.
    let mid30 = [pair(0, Layer::TOP, Layer(31)), pair(1, Layer::TOP, MID31)];
    assert!(matches!(
        resolve_via(Layer::TOP, Layer(31), &mid30),
        ViaSpan::Ambiguous(_)
    ));
    // No pair fits; a via with no placeholder end is its bytes.
    assert_eq!(resolve_via(Layer(2), Layer(31), &one), ViaSpan::Unmatched);
    assert_eq!(resolve_via(Layer::TOP, Layer::BOTTOM, &one), ViaSpan::Bytes);
}

#[test]
fn a_via_on_the_plane_placeholder_resolves_too() {
    let plane17 = Layer(0x0101_0011);
    let pairs = [pair(0, plane17, Layer::BOTTOM)];
    assert_eq!(
        resolve_via(Layer(54), Layer::BOTTOM, &pairs),
        ViaSpan::Resolved(pairs[0])
    );
}

/// Standard base64, for building test data.
fn encode(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn custom_data(xml: &str) -> String {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(xml.as_bytes()).unwrap();
    encode(&z.finish().unwrap())
}

const ROWS: &str = "|V9_MASTERSTACK_ID={M}|\
    V9_STACK_LAYER0_ID={AAAA-1}|V9_STACK_LAYER0_LAYERID=16777217|\
    V9_STACK_LAYER1_ID={BBBB-2}|V9_STACK_LAYER1_LAYERID=16842751|";

/// Spec test 12: a valid description adds no layer and changes no order;
/// a corrupt one is noted and changes nothing.
#[test]
fn the_embedded_description_is_checked_not_read_as_layers() {
    let plain = read_stack(&params(ROWS));
    let xml =
        "\u{feff}<Stack><Layer Id=\"aaaa-1\"/><Layer Id=\"BBBB-2\"/><Layer Id=\"cccc-3\"/></Stack>";
    let good = format!("{ROWS}V9_STACKCUSTOMDATA={}|", custom_data(xml));
    let s = read_stack(&params(&good));
    assert_eq!(s.rows, plain.rows);
    assert!(s.notes.is_empty(), "{:?}", s.notes);
    let corrupt = format!("{ROWS}V9_STACKCUSTOMDATA=!!not base64!!|");
    let s = read_stack(&params(&corrupt));
    assert_eq!(s.rows, plain.rows);
    assert!(
        s.notes.iter().any(|n| n.contains("base64")),
        "{:?}",
        s.notes
    );
    let not_zlib = format!("{ROWS}V9_STACKCUSTOMDATA={}|", encode(b"plain text"));
    assert!(
        read_stack(&params(&not_zlib))
            .notes
            .iter()
            .any(|n| n.contains("inflate"))
    );
    let other_order = "<Stack><Layer Id=\"bbbb-2\"/><Layer Id=\"aaaa-1\"/></Stack>";
    let swapped = format!("{ROWS}V9_STACKCUSTOMDATA={}|", custom_data(other_order));
    let s = read_stack(&params(&swapped));
    assert_eq!(s.rows, plain.rows);
    assert!(s.notes.iter().any(|n| n.contains("order")), "{:?}", s.notes);
}

#[test]
fn base64_reads_padded_and_unpadded_text() {
    assert_eq!(base64("aGk=").unwrap(), b"hi");
    assert_eq!(base64("aGk").unwrap(), b"hi");
    assert_eq!(base64("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
    assert!(base64("a").is_none());
}
