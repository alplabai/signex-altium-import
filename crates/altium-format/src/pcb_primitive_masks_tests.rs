use super::*;

fn record_bytes(text: &str) -> Vec<u8> {
    let body = [text.as_bytes(), &[0]].concat();
    let mut b = (body.len() as u32).to_le_bytes().to_vec();
    b.extend_from_slice(&body);
    b
}

fn read(texts: &[&str]) -> PrimitiveMasks {
    let data: Vec<u8> = texts.iter().flat_map(|t| record_bytes(t)).collect();
    primitive_masks(&data)
}

/// A mask record names its primitive kind and index and both modes; keys
/// are read in any case.
#[test]
fn a_mask_record_reads_its_primitive_and_modes() {
    let got = read(&[
        "|PRIMITIVEINDEX=3|PRIMITIVEOBJECTID=Region|TYPE=Mask|SOLDERMASKEXPANSIONMODE=Rule|PASTEMASKEXPANSIONMODE=Rule",
        "|type=Mask|primitiveobjectid=fill|primitiveindex=0|SolderMaskExpansionMode=Manual|SOLDERMASKEXPANSION_MANUAL=-2.5mil|PASTEMASKEXPANSIONMODE=None",
    ]);
    assert!(!got.cut_short);
    assert_eq!(
        got.records,
        vec![
            PrimitiveMask {
                primitive: MaskPrimitive::Region,
                index: Some(3),
                solder: MaskMode::Rule,
                paste: MaskMode::Rule,
            },
            PrimitiveMask {
                primitive: MaskPrimitive::Fill,
                index: Some(0),
                solder: MaskMode::Manual(Some(-2.5)),
                paste: MaskMode::None,
            },
        ]
    );
}

/// The mode text is matched exactly: another spelling, empty or missing
/// is no opening. A manual length that does not read is kept as such.
#[test]
fn modes_match_exactly_and_an_unread_length_is_kept_unread() {
    let got = read(&[
        "|TYPE=Mask|PRIMITIVEOBJECTID=Track|PRIMITIVEINDEX=7|SOLDERMASKEXPANSIONMODE=rule|PASTEMASKEXPANSIONMODE=",
        "|TYPE=Mask|PRIMITIVEOBJECTID=Arc|PRIMITIVEINDEX=x|SOLDERMASKEXPANSIONMODE=Manual|SOLDERMASKEXPANSION_MANUAL=4mm",
        "|TYPE=Mask|PRIMITIVEOBJECTID=Fill|PRIMITIVEINDEX=1|PASTEMASKEXPANSIONMODE=Manual|PASTEMASKEXPANSION_MANUAL=4",
    ]);
    let r = &got.records;
    assert_eq!((r[0].solder, r[0].paste), (MaskMode::None, MaskMode::None));
    assert!(!r[0].solder.opens());
    assert_eq!(r[1].primitive, MaskPrimitive::Arc);
    assert_eq!(r[1].index, None);
    assert_eq!(r[1].solder, MaskMode::Manual(None));
    assert!(r[1].solder.opens());
    assert_eq!(r[2].paste, MaskMode::Manual(Some(4.0)));
}

/// Records of another type are left out; a zero-length record is one with
/// no fields; a length past the end stops the walk, keeping what read.
#[test]
fn other_types_are_left_out_and_an_overrun_stops_the_walk() {
    let mut data = record_bytes("|TYPE=Other|PRIMITIVEOBJECTID=Region|PRIMITIVEINDEX=0");
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend(record_bytes(
        "|TYPE=Mask|PRIMITIVEOBJECTID=Polygon|PRIMITIVEINDEX=2|SOLDERMASKEXPANSIONMODE=Rule",
    ));
    data.extend_from_slice(&100u32.to_le_bytes());
    data.extend_from_slice(b"|TYPE=Mask");
    let got = primitive_masks(&data);
    assert!(got.cut_short);
    assert_eq!(got.records.len(), 1);
    assert_eq!(got.records[0].primitive, MaskPrimitive::Polygon);
    assert_eq!(primitive_masks(&[]), PrimitiveMasks::default());
}

/// Past the record limit the walk stops as for a stream cut short.
#[test]
fn records_past_the_limit_are_not_read() {
    let one = record_bytes("|TYPE=Mask|PRIMITIVEOBJECTID=Region|PRIMITIVEINDEX=0");
    let data = one.repeat(MAX_RECORDS + 1);
    let got = primitive_masks(&data);
    assert_eq!(got.records.len(), MAX_RECORDS);
    assert!(got.cut_short);
}
