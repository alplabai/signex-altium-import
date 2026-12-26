//! #86: drill pairs, vias on a placeholder byte, and the embedded stack
//! description.

use std::io::Write;

use base64::Engine as _;

use super::*;
use crate::pcb::read_stack;

fn params(text: &str) -> Params {
    Params::parse(text.as_bytes())
}

const MID30: Layer = Layer(31);
const MID31: Layer = Layer(0x0100_0020);
const MID35: Layer = Layer(0x0100_0024);
const PLANE17: Layer = Layer(0x0101_0011);

#[test]
fn drill_pair_tokens_name_any_copper_layer() {
    assert_eq!(Layer::from_copper_token("top"), Some(Layer::TOP));
    assert_eq!(Layer::from_copper_token("BOTTOM"), Some(Layer::BOTTOM));
    assert_eq!(Layer::from_copper_token("MID30"), Some(MID30));
    assert_eq!(Layer::from_copper_token("MID31"), Some(MID31));
    assert_eq!(Layer::from_copper_token("PLANE16"), Some(Layer(54)));
    assert_eq!(Layer::from_copper_token("PLANE17"), Some(PLANE17));
    assert_eq!(Layer::from_copper_token("MID+3"), None);
    assert_eq!(Layer::from_copper_token("MID0"), None);
    assert_eq!(Layer::from_copper_token("MECHANICAL1"), None);
}

/// A number past its family's range names no layer: it would wrap, or
/// alias Bottom, a plane or another family.
#[test]
fn tokens_past_the_family_range_name_no_layer() {
    assert_eq!(Layer::from_copper_token("MID4294967295"), None);
    assert_eq!(
        Layer::from_copper_token("MID65534"),
        None,
        "would be Bottom"
    );
    assert_eq!(
        Layer::from_copper_token("MID65536"),
        None,
        "would be Plane 1"
    );
    assert_eq!(
        Layer::from_copper_token("MID65568"),
        None,
        "would be Plane 33"
    );
    assert_eq!(
        Layer::from_copper_token("MID65533").and_then(Layer::mid_past_byte),
        Some(65533)
    );
    assert_eq!(
        Layer::from_copper_token("PLANE65535").and_then(Layer::plane_past_byte),
        Some(65535)
    );
    assert_eq!(Layer::from_copper_token("PLANE65536"), None);
    assert_eq!(Layer::from_copper_token("PLANE4294967295"), None);
}

#[test]
fn drill_pairs_are_read_by_index() {
    let got = drill_pairs(&params(
        "|LAYERPAIR1LOW=TOP|LAYERPAIR1HIGH=MID35|LAYERPAIR0LOW=TOP|LAYERPAIR0HIGH=BOTTOM|\
         LAYERPAIR2LOW=TOP|LAYERPAIR2HIGH=NOWHERE|LAYERPAIR0DRILLGUIDE=FALSE|\
         LAYERPAIR01LOW=TOP|LAYERPAIR+3LOW=TOP|",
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

fn resolved(pair: DrillPair, span: (Layer, Layer)) -> ViaSpan {
    ViaSpan::Resolved { pair, span }
}

/// Spec test 11, on a stack without Mid 30.
#[test]
fn a_via_on_the_mid_placeholder_resolves_through_the_drill_pairs() {
    let stack = [Layer::TOP, MID31, MID35, Layer::BOTTOM];
    let both = [pair(0, Layer::TOP, MID31), pair(1, Layer::TOP, MID35)];
    assert!(matches!(
        resolve_via(Layer::TOP, MID30, &both, &stack),
        ViaSpan::Ambiguous(ref f) if f.len() == 2
    ));
    let one = [pair(0, Layer::TOP, MID31)];
    assert_eq!(
        resolve_via(Layer::TOP, MID30, &one, &stack),
        resolved(one[0], (Layer::TOP, MID31))
    );
    // Either way round, in the via's own order.
    assert_eq!(
        resolve_via(MID30, Layer::TOP, &one, &stack),
        resolved(one[0], (MID31, Layer::TOP))
    );
    // The pair to Mid 30 itself is the bytes' reading; with another pair
    // it is ambiguous.
    let mid30 = [pair(0, Layer::TOP, MID30), pair(1, Layer::TOP, MID31)];
    assert_eq!(
        resolve_via(Layer::TOP, MID30, &mid30, &stack),
        ViaSpan::Ambiguous(vec![mid30[1]])
    );
    // No pair fits; a via with no placeholder end is its bytes.
    assert_eq!(
        resolve_via(Layer(2), MID30, &one, &stack),
        ViaSpan::Unmatched
    );
    assert_eq!(
        resolve_via(Layer::TOP, Layer::BOTTOM, &one, &stack),
        ViaSpan::Bytes
    );
}

/// #86 7.11 review: Mid 30 in the stack makes the bytes a reading of their
/// own, so a 1..31 via with only TOP-MID31 defined is ambiguous, and keeps
/// its bytes, not moved onto Mid 31.
#[test]
fn mid_30_in_the_stack_keeps_a_via_from_moving() {
    let stack = [Layer::TOP, MID30, MID31, Layer::BOTTOM];
    let one = [pair(0, Layer::TOP, MID31)];
    assert_eq!(
        resolve_via(Layer::TOP, MID30, &one, &stack),
        ViaSpan::Ambiguous(vec![one[0]])
    );
    assert_eq!(resolve_via(Layer::TOP, MID30, &[], &stack), ViaSpan::Bytes);
}

/// The span follows the via's ends, both of them placeholders.
#[test]
fn a_via_between_two_placeholders_keeps_its_order() {
    let pairs = [pair(0, MID31, PLANE17)];
    assert_eq!(
        resolve_via(MID30, Layer(54), &pairs, &[]),
        resolved(pairs[0], (MID31, PLANE17))
    );
    assert_eq!(
        resolve_via(Layer(54), MID30, &pairs, &[]),
        resolved(pairs[0], (PLANE17, MID31))
    );
}

#[test]
fn a_via_on_the_plane_placeholder_resolves_too() {
    let pairs = [pair(0, PLANE17, Layer::BOTTOM)];
    assert_eq!(
        resolve_via(Layer(54), Layer::BOTTOM, &pairs, &[]),
        resolved(pairs[0], (PLANE17, Layer::BOTTOM))
    );
}

fn encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

fn custom_data(xml: &str) -> String {
    encode(&zlib(xml.as_bytes()))
}

const ROWS: &str = "|V9_MASTERSTACK_ID={M}|\
    V9_STACK_LAYER0_ID={AAAA-1}|V9_STACK_LAYER0_LAYERID=16777217|\
    V9_STACK_LAYER1_ID={BBBB-2}|V9_STACK_LAYER1_LAYERID=16842751|";

fn notes_with(data: &str) -> Vec<String> {
    read_stack(&params(&format!("{ROWS}V9_STACKCUSTOMDATA={data}|"))).notes
}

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
    // Bad padding is no base64 either.
    assert!(notes_with("aGk").iter().any(|n| n.contains("base64")));
    assert!(
        notes_with(&encode(b"plain text"))
            .iter()
            .any(|n| n.contains("inflate"))
    );
    let other_order = "<Stack><Layer Id=\"bbbb-2\"/><Layer Id=\"aaaa-1\"/></Stack>";
    assert!(
        notes_with(&custom_data(other_order))
            .iter()
            .any(|n| n.contains("order"))
    );
}

/// A GUID is matched as a whole token: `aaaa-1` is not inside `aaaa-10`.
#[test]
fn a_guid_inside_a_longer_one_does_not_match() {
    let xml = "<Stack><Layer Id=\"aaaa-10\"/><Layer Id=\"bbbb-2\"/></Stack>";
    assert!(
        notes_with(&custom_data(xml))
            .iter()
            .any(|n| n.contains("order"))
    );
}

/// A description that inflates past 16 MiB is said to, not misread.
#[test]
fn a_description_past_the_cap_is_not_read() {
    let big = vec![b' '; (MAX_CUSTOM_DATA + 1) as usize];
    let notes = notes_with(&encode(&zlib(&big)));
    assert!(
        notes.iter().any(|n| n.contains("larger than 16 MiB")),
        "{notes:?}"
    );
}

/// #86 7.11/7.12 review 2: a non-ASCII GUID whose first match sits inside
/// a longer token is rejected, and the search goes on past it without
/// cutting a character in two.
#[test]
fn a_non_ascii_guid_rejected_once_is_still_found() {
    let id = "\u{e9}1";
    let text = format!("x{id} <{id}>");
    let end = find_token(&text, id, 0).expect("the second, whole token");
    assert_eq!(&text[..end], format!("x{id} <{id}"));
    assert_eq!(find_token(&format!("x{id}"), id, 0), None);
}
