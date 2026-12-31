//! #169: a via record's solder mask settings and tent bits.

use std::collections::HashMap;

use super::*;
use crate::pcb::{Primitives, Via, parse_primitives};

/// Via record content of `len` zero bytes with byte 1 `flags`, mask mode
/// `mode` and top expansion `top` (1/10000 mil).
fn content(len: usize, flags: u8, mode: u8, top: i32) -> Vec<u8> {
    let mut b = vec![0u8; len];
    b[1] = flags;
    b[TOP_EXPANSION_AT..TOP_EXPANSION_AT + 4].copy_from_slice(&top.to_le_bytes());
    b[MODE_AT] = mode;
    b
}

/// `content` with a stack table of `rows` rows of `row` bytes.
fn with_stack(mut b: Vec<u8>, rows: u32, row: u32) -> Vec<u8> {
    b[STACK_COUNT_AT..STACK_COUNT_AT + 4].copy_from_slice(&rows.to_le_bytes());
    b[STACK_ROW_AT..STACK_ROW_AT + 4].copy_from_slice(&row.to_le_bytes());
    b
}

/// The whole via, read through the primitive stream.
fn parsed(content: &[u8]) -> Via {
    let mut data = vec![3u8];
    data.extend_from_slice(&(content.len() as u32).to_le_bytes());
    data.extend_from_slice(content);
    let mut out = Primitives::default();
    parse_primitives(&data, "Vias6", &HashMap::new(), &mut out).expect("parses");
    out.vias.into_iter().next().expect("one via")
}

/// The corpus via (spec "loz-old-man"): 330 bytes, a stack table of one
/// 9-byte row, Manual, 4 mil, follows-rule byte 1 at 329.
fn corpus_via(flags: u8) -> Vec<u8> {
    let mut b = with_stack(content(330, flags, 2, 40_000), 1, 9);
    b[329] = 1;
    // Byte 258 holds a stack row byte there, not the hole-edge flag.
    b[258] = 0x40;
    b
}

/// Corpus evidence: byte 1 = 0x2C is top tented, bottom open; 0x6C is
/// tented on both sides. Both are Manual with 4 mil on both sides.
#[test]
fn corpus_tent_bytes_read_per_side() {
    let open_bottom = parsed(&corpus_via(0x2C));
    assert!(open_bottom.common.tent_top && !open_bottom.common.tent_bottom);
    let both = parsed(&corpus_via(0x6C));
    assert!(both.common.tent_top && both.common.tent_bottom);
    for via in [open_bottom, both] {
        assert!(via.mask.is_own());
        assert_eq!(via.mask.top, Some(4.0));
        assert_eq!(via.mask.bottom_mils(), Some(4.0));
        assert!(!via.mask.from_hole_edge, "the shifted byte at 267 is 0");
        assert!(via.mask.follows_rule);
    }
}

/// Spec cases 3 and 4: each bit on its own; the other bits of byte 1
/// (test point 0x80, unlocked 0x04, polygon outline 0x02, selected 0x01,
/// 0x08) change no tenting (case 16, for what is read).
#[test]
fn each_tent_bit_is_one_side() {
    let bottom_only = parsed(&content(321, 0x40, 2, 0));
    assert!(!bottom_only.common.tent_top && bottom_only.common.tent_bottom);
    let neither = parsed(&content(321, 0x80 | 0x08 | 0x04 | 0x02 | 0x01, 2, 0));
    assert!(!neither.common.tent_top && !neither.common.tent_bottom);
    assert!(!neither.common.locked, "0x04 is unlocked");
    let top = parsed(&content(321, 0x20 | 0x9F, 2, 0));
    assert!(top.common.tent_top && !top.common.tent_bottom);
}

/// Spec cases 5 and 6: the bottom takes bytes 242..245 only when byte 241
/// is not 0; a negative value reads as such.
#[test]
fn the_bottom_expansion_is_separate_only_with_its_flag() {
    let mut b = content(321, 0, 2, 40_000);
    b[BOTTOM_EXPANSION_AT..BOTTOM_EXPANSION_AT + 4].copy_from_slice(&(-20_000i32).to_le_bytes());
    let copied = read(&b);
    assert_eq!((copied.bottom, copied.bottom_mils()), (None, Some(4.0)));
    b[SEPARATE_AT] = 1;
    let separate = read(&b);
    assert_eq!(
        (separate.bottom, separate.bottom_mils()),
        (Some(-2.0), Some(-2.0))
    );
}

/// Spec case 8: with a stack table of one 9-byte row the hole-edge byte
/// is at 267 and the follows-rule byte at 329; without one at 258 and 320.
/// The other bits of the hole-edge byte do not set the flag.
#[test]
fn a_stack_table_shifts_the_later_fields() {
    let mut shifted = with_stack(content(330, 0, 2, 0), 1, 9);
    (shifted[258], shifted[320]) = (0x01, 1);
    let read_shifted = read(&shifted);
    assert!(!read_shifted.from_hole_edge && !read_shifted.follows_rule);
    (shifted[267], shifted[329]) = (0x01 | 0xF0, 1);
    let read_shifted = read(&shifted);
    assert!(read_shifted.from_hole_edge && read_shifted.follows_rule);

    let mut plain = content(321, 0, 2, 0);
    plain[258] = 0xF0;
    assert!(!read(&plain).from_hole_edge, "only bit 0x01 is the flag");
    (plain[258], plain[320]) = (0x01, 1);
    let read_plain = read(&plain);
    assert!(read_plain.from_hole_edge && read_plain.follows_rule);

    // A count without a row length shifts nothing.
    let mut half = with_stack(content(321, 0, 2, 0), 1, 0);
    half[258] = 0x01;
    assert!(read(&half).from_hole_edge);
}

/// A thermal table inside the record moves the follows-rule byte past it;
/// one that would end past the record is not a table.
#[test]
fn a_thermal_table_moves_the_follows_rule_byte() {
    let mut b = content(340, 0, 1, 0);
    b[300..304].copy_from_slice(&2u32.to_le_bytes());
    b[304..308].copy_from_slice(&4u32.to_le_bytes());
    b[320] = 1;
    assert!(!read(&b).follows_rule, "the byte is after the 8-byte table");
    b[328] = 1;
    assert!(read(&b).follows_rule);
    // 2 rows of 8 bytes would end at 312 + 16 = 328, past 321 bytes.
    let mut past = content(321, 0, 1, 0);
    past[300..304].copy_from_slice(&2u32.to_le_bytes());
    past[304..308].copy_from_slice(&8u32.to_le_bytes());
    past[320] = 1;
    assert!(read(&past).follows_rule, "a table past the end is none");
}

/// Spec case 9 and short records: every field past the end reads 0, but a
/// record that ends before byte 58 saves no top expansion (none, not 0).
#[test]
fn a_short_record_reads_zero_past_its_end() {
    let short = read(&content(320, 0, 1, 0));
    assert!(!short.follows_rule);
    let mut tiny = vec![0u8; 60];
    tiny[1] = 0x20;
    let zero = ViaMask {
        top: Some(0.0),
        ..ViaMask::default()
    };
    assert_eq!(read(&tiny), zero);
    let unsaved = read(&[0u8; 57]);
    assert_eq!((unsaved.top, unsaved.bottom_mils()), (None, None));
    assert_eq!(unsaved, ViaMask::default());
    // A record that ends before the mode byte is still a via with its
    // tent bits.
    let mut header = vec![0u8; 31];
    header[1] = 0x60;
    let via = parsed(&header);
    assert!(via.common.tent_top && via.common.tent_bottom);
    assert_eq!(via.mask, ViaMask::default());
}
