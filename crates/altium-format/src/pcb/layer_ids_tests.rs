//! Mechanical layers past 16 (#80): side ids, tokens, header rows and the
//! layer-kind table.

use super::*;
use crate::pcb::records::{arc, body, fill, polygon, region, track};

/// A body or region subrecord on byte 72: the 13-byte common part, 5
/// reserved bytes, the property block, then (for a region) an empty
/// outline.
fn property_record(props: &str, vertex_count: bool) -> Vec<u8> {
    let mut b = vec![0u8; 18];
    b[0] = 72;
    b.extend((props.len() as u32).to_le_bytes());
    b.extend(props.as_bytes());
    if vertex_count {
        b.extend(0u32.to_le_bytes());
    }
    b
}

#[test]
fn a_body_and_a_region_on_byte_72_read_their_v7_token() {
    let props = "|V7_LAYER=MECHANICAL24|";
    let b = body(&property_record(props, false), "b").unwrap();
    assert_eq!(b.common.layer, Layer::mechanical_n(24));
    let r = region(&property_record(&format!("{props}KIND=0|"), true), "r").unwrap();
    assert_eq!(r.common.layer, Layer::mechanical_n(24));
    // No token: byte 72 stays Mechanical 16.
    let plain = body(&property_record("|KIND=0|", false), "b").unwrap();
    assert_eq!(plain.common.layer, Layer(72));
}

/// A track main subrecord of `len` bytes (49 current, 45 older) on legacy
/// byte `byte`, with `side` at offset 41 when it fits.
fn track_bytes(byte: u8, side: u32, len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    b[0] = byte;
    b[41..45].copy_from_slice(&side.to_le_bytes());
    b
}

fn params(text: &str) -> Params {
    Params::parse(text.as_bytes())
}

#[test]
fn byte_72_with_the_mechanical_16_id_stays_mechanical_16() {
    let t = track(&track_bytes(72, MECH_SAVED_BASE + 16, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer(72));
    assert_eq!(t.common.layer.mechanical(), Some(16));
    assert_eq!(t.common.layer_id, 0x0102_0010);
}

#[test]
fn byte_72_with_a_17_up_id_lands_on_its_own_layer() {
    let t = track(&track_bytes(72, 0x0102_0018, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer::mechanical_n(24));
    assert_eq!(t.common.layer.mechanical(), Some(24));
    assert_ne!(t.common.layer, Layer(72));
    // Past what Signex holds: still its own number, never folded.
    let far = track(&track_bytes(72, 0x0102_0021, 49), "t").unwrap();
    assert_eq!(far.common.layer.mechanical(), Some(33));
}

#[test]
fn a_track_without_the_side_field_keeps_its_byte() {
    // The older 45-byte form has no side field, whatever sits at 41.
    let old = track(&track_bytes(72, 0x0102_0018, 45), "t").unwrap();
    assert_eq!(old.common.layer, Layer(72));
    assert_eq!(old.common.layer_id, 0);
    // A zero side field keeps the byte too.
    let zero = track(&track_bytes(72, 0, 49), "t").unwrap();
    assert_eq!(zero.common.layer, Layer(72));
}

#[test]
fn a_side_id_of_another_family_keeps_the_byte_and_is_kept() {
    let t = track(&track_bytes(33, 0x0103_0006, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer::TOP_OVERLAY);
    assert_eq!(t.common.layer_id, 0x0103_0006);
    assert!(is_known_saved_id(0x0103_0006));
    assert!(!is_known_saved_id(0x0700_0001));
}

/// The pad offset is Medium: a mechanical id there moves only an item on
/// the placeholder byte, never a copper pad.
#[test]
fn a_mechanical_id_moves_only_the_placeholder_byte() {
    let mut main = vec![0u8; 118];
    main[114..118].copy_from_slice(&0x0102_0018u32.to_le_bytes());
    let mut top = Common {
        layer: Layer::TOP,
        ..Default::default()
    };
    apply_side_id(&mut top, &main, 114, 118);
    assert_eq!(top.layer, Layer::TOP);
    assert_eq!(top.layer_id, 0x0102_0018);
    assert!(layer_id_disagrees(&top));
    let mut placeholder = Common {
        layer: Layer(MECH_PLACEHOLDER),
        ..Default::default()
    };
    apply_side_id(&mut placeholder, &main, 114, 118);
    assert_eq!(placeholder.layer, Layer::mechanical_n(24));
    assert!(!layer_id_disagrees(&placeholder));
    // Byte 72 with an id in 1..15 is no placeholder use: the byte stays.
    let mut low = Common {
        layer: Layer(72),
        ..Default::default()
    };
    main[114..118].copy_from_slice(&0x0102_0005u32.to_le_bytes());
    apply_side_id(&mut low, &main, 114, 118);
    assert_eq!(low.layer, Layer(72));
    assert!(layer_id_disagrees(&low));
}

#[test]
fn arcs_and_fills_read_their_side_fields() {
    let mut a = vec![0u8; 60];
    a[0] = 72;
    a[52..56].copy_from_slice(&0x0102_0019u32.to_le_bytes());
    assert_eq!(arc(&a, "a").unwrap().common.layer.mechanical(), Some(25));
    // Medium: a fill on Mechanical 17 and up is not seen in the samples.
    let mut f = vec![0u8; 50];
    f[0] = 72;
    f[42..46].copy_from_slice(&0x0102_0011u32.to_le_bytes());
    assert_eq!(fill(&f, "f").unwrap().common.layer.mechanical(), Some(17));
}

#[test]
fn a_text_side_field_needs_the_long_block() {
    let mut common = Common {
        layer: Layer(72),
        ..Default::default()
    };
    let mut b = vec![0u8; 229];
    b[226..229].copy_from_slice(&[0x1A, 0x00, 0x02]);
    apply_side_id(&mut common, &b, 226, 230);
    assert_eq!(common.layer, Layer(72), "229 bytes: no side field");
    let mut b = vec![0u8; 230];
    b[226..230].copy_from_slice(&0x0102_001Au32.to_le_bytes());
    apply_side_id(&mut common, &b, 226, 230);
    assert_eq!(common.layer.mechanical(), Some(26));
}

#[test]
fn a_v7_token_past_16_decides_the_layer() {
    let p = params("|LAYER=MECHANICAL16|V7_LAYER=MECHANICAL24|");
    assert_eq!(
        token_layer(&p, &["V7_LAYER"]),
        Some(Layer::mechanical_n(24))
    );
    // A token in 1..16 leaves the legacy layer.
    let p = params("|V7_LAYER=MECHANICAL5|");
    assert_eq!(token_layer(&p, &["V7_LAYER"]), None);
    // Medium: polygons carry `LAYER_V7` beside `LAYER=UNKNOWN`.
    let poly = polygon(&params("|LAYER=UNKNOWN|LAYER_V7=MECHANICAL24|"));
    assert_eq!(poly.layer, Layer::mechanical_n(24));
}

#[test]
fn a_layer_shows_its_byte_or_its_mechanical_number() {
    assert_eq!(Layer(35).to_string(), "35");
    assert_eq!(Layer::mechanical_n(24).to_string(), "Mechanical 24");
}

#[test]
fn the_text_name_parser_takes_any_mechanical_number() {
    assert_eq!(Layer::from_name("MECHANICAL16"), Some(Layer(72)));
    assert_eq!(
        Layer::from_name("Mechanical 24"),
        Some(Layer::mechanical_n(24))
    );
    assert_eq!(
        Layer::from_name("MECHANICAL33").and_then(Layer::mechanical),
        Some(33)
    );
    assert_eq!(Layer::mechanical_n(17).0, 0x0102_0011);
}

/// A header with more than sixteen `LAYERV7_` row groups: keyed by
/// `LAYERID`, not by index; unnamed rows past the sixteenth and reserved
/// numbers are left out; an unnamed row in the first sixteen gets its
/// default name.
#[test]
fn header_rows_past_sixteen_groups() {
    let mut text = String::from("|LAYER57NAME=Top Courtyard|LAYER57MECHENABLED=TRUE|");
    for i in 0..20u32 {
        let id = 0x0102_0011 + i;
        let name = match i {
            3 | 17 => String::new(),
            _ => format!("[{}] Layer", 17 + i),
        };
        text.push_str(&format!(
            "LAYERV7_{i}LAYERID={id}|LAYERV7_{i}NAME={name}|LAYERV7_{i}MECHENABLED=TRUE|"
        ));
    }
    // Index 20 names Mechanical 48 by its id; index 21 the route guide.
    text.push_str("LAYERV7_20LAYERID=16908336|LAYERV7_20NAME=Far|LAYERV7_20MECHKIND=AssemblyTop|");
    text.push_str("LAYERV7_21LAYERID=16941055|LAYERV7_21NAME=Route Guide|");
    let rows = mechanical_rows(&params(&text));
    assert_eq!(rows[&1].name, "Top Courtyard");
    assert!(rows[&1].enabled);
    assert_eq!(rows[&17].name, "[17] Layer");
    assert_eq!(
        rows[&20].name, "Mechanical 20",
        "unnamed in the first sixteen"
    );
    assert!(!rows.contains_key(&34), "unnamed past the sixteenth");
    assert_eq!(rows[&36].name, "[36] Layer");
    assert_eq!(rows[&48].name, "Far");
    assert_eq!(rows[&48].kind.as_deref(), Some("AssemblyTop"));
    assert!(!rows.contains_key(&32767), "reserved");
}

/// Low: the cache copy is read only when no `LAYERV7_` rows exist.
#[test]
fn the_cache_rows_stand_in_only_without_v7_rows() {
    let cache = "|V9_CACHE_LAYER7_LAYERID=16908312|V9_CACHE_LAYER7_NAME=Cached|";
    assert_eq!(mechanical_rows(&params(cache))[&24].name, "Cached");
    let both = format!("{cache}LAYERV7_0LAYERID=16908305|LAYERV7_0NAME=Own|");
    let rows = mechanical_rows(&params(&both));
    assert_eq!(rows[&17].name, "Own");
    assert!(!rows.contains_key(&24));
}

fn kind_stream(pairs: &[(u32, u32)]) -> Vec<u8> {
    let version: Vec<u8> = "1.0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut b = (version.len() as u32).to_le_bytes().to_vec();
    b.extend(version);
    b.extend(0u32.to_le_bytes());
    b.extend((pairs.len() as u32).to_le_bytes());
    for (layer, kind) in pairs {
        b.extend(layer.to_le_bytes());
        b.extend(kind.to_le_bytes());
    }
    b
}

#[test]
fn the_kind_table_keeps_ids_past_a_byte() {
    let data = kind_stream(&[
        (57, 11),
        (0x0400_0018, 1),
        (0x0400_0021, 12),
        (0x0400_000A, 2),
    ]);
    let kinds = layer_kinds(Some(&data));
    assert_eq!(kinds[&Layer(57)], LayerKind::CourtyardTop);
    assert_eq!(kinds[&Layer::mechanical_n(24)], LayerKind::AssemblyTop);
    assert_eq!(kinds[&Layer::mechanical_n(33)], LayerKind::CourtyardBottom);
    // The 0x04 form names only 17 and up.
    assert_eq!(kinds.len(), 3);
}

// ---- #82: copper layers past the byte ----------------------------------

#[test]
fn byte_31_with_the_mid_30_id_stays_mid_30() {
    let t = track(&track_bytes(31, 0x0100_001F, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer(31));
    assert_eq!(t.common.layer.mid(), Some(30));
    assert!(!layer_id_disagrees(&t.common));
}

#[test]
fn byte_31_with_a_mid_31_up_id_lands_on_its_own_layer() {
    let t = track(&track_bytes(31, 0x0100_0020, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer(0x0100_0020));
    assert_eq!(t.common.layer.mid_past_byte(), Some(31));
    assert_eq!(t.common.layer.mid(), None);
    assert!(t.common.layer.is_copper());
    assert_eq!(t.common.layer.to_string(), "Mid 31");
    // Bottom's special id on byte 31 is no mid layer: the byte stays.
    let b = track(&track_bytes(31, 0x0100_FFFF, 49), "t").unwrap();
    assert_eq!(b.common.layer, Layer(31));
    assert!(layer_id_disagrees(&b.common));
}

#[test]
fn byte_54_with_the_plane_16_id_stays_plane_16() {
    let t = track(&track_bytes(54, 0x0101_0010, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer(54));
    assert_eq!(t.common.layer.plane(), Some(16));
    assert!(!layer_id_disagrees(&t.common));
}

#[test]
fn byte_54_with_a_plane_17_up_id_lands_on_its_own_layer() {
    let t = track(&track_bytes(54, 0x0101_0011, 49), "t").unwrap();
    assert_eq!(t.common.layer, Layer(0x0101_0011));
    assert_eq!(t.common.layer.plane_past_byte(), Some(17));
    assert_eq!(t.common.layer.plane(), None);
    assert!(t.common.layer.is_copper());
    assert_eq!(t.common.layer.to_string(), "Plane 17");
}

/// A side id moves an item only into its placeholder's own family: a
/// plane id on the mid placeholder, a mid id on any other byte, keep the
/// byte and disagree.
#[test]
fn a_copper_id_moves_only_its_own_placeholder() {
    let plane_on_31 = track(&track_bytes(31, 0x0101_0011, 49), "t").unwrap();
    assert_eq!(plane_on_31.common.layer, Layer(31));
    assert!(layer_id_disagrees(&plane_on_31.common));
    let mid_on_top = track(&track_bytes(1, 0x0100_0020, 49), "t").unwrap();
    assert_eq!(mid_on_top.common.layer, Layer::TOP);
    assert!(layer_id_disagrees(&mid_on_top.common));
    let mid_on_72 = track(&track_bytes(72, 0x0100_0020, 49), "t").unwrap();
    assert_eq!(mid_on_72.common.layer, Layer(72));
    assert!(layer_id_disagrees(&mid_on_72.common));
    // Top's own id agrees.
    let top = track(&track_bytes(1, 0x0100_0001, 49), "t").unwrap();
    assert!(!layer_id_disagrees(&top.common));
}

/// Every layer with a saved id comes back from it: the byte's copper and
/// mechanical layers, and those past the byte.
#[test]
fn a_saved_id_round_trips_to_its_layer() {
    let bytes = (1..=32u32).chain(39..=54).chain(57..=72).map(Layer);
    let past = [
        Layer(0x0100_0020),
        Layer(0x0101_0011),
        Layer::mechanical_n(24),
    ];
    for l in bytes.chain(past) {
        let id = l
            .saved_id()
            .unwrap_or_else(|| panic!("{l:?} has a saved id"));
        assert_eq!(Layer::of_saved_id(id), Some(l), "{l:?} {id:#010x}");
    }
}
