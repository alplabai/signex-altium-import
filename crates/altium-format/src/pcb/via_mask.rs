//! A via's solder mask settings beyond its tent bits (#169): the mask
//! mode, the top and separate bottom expansions, whether the expansion is
//! measured from the hole edge, and whether its tenting follows the rule.
//! The tent bits are the first flag byte's 0x20 (top) and 0x40 (bottom),
//! read by every record's header (`Common::tent_top`, `tent_bottom`).
//! Layout: `docs/FORMAT_NOTES.md`, "Via mask and tenting".

/// The mask mode byte of a via on its own mask settings (`Manual`); 0 and
/// 1 follow the rule.
pub const VIA_MODE_OWN: u8 = 2;

/// A via's solder mask settings as its record saves them. Every field
/// but the top expansion reads 0 (or false) where the record ends before
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViaMask {
    /// Byte 66: 2 is the via's own settings, 0 and 1 follow the rule; any
    /// other value is not known.
    pub mode: u8,
    /// Bytes 54..57: the top expansion in mils; in rule mode the value
    /// the rules gave it at the last save. `None` where the record ends
    /// before byte 58: no value is saved.
    pub top: Option<f64>,
    /// Bytes 242..245 when byte 241 is not 0: a separate bottom expansion
    /// in mils; the bottom copies [`ViaMask::top`] otherwise.
    pub bottom: Option<f64>,
    /// Bit 0x01 of the byte after the stack table: the expansion is
    /// measured from the hole edge, not the via's copper.
    pub from_hole_edge: bool,
    /// The byte after the thermal table: nonzero makes a rule-mode via
    /// that no rule covers open on both sides; 0 leaves it its own bits.
    pub follows_rule: bool,
}

impl ViaMask {
    /// Whether the via is on its own mask settings.
    pub fn is_own(&self) -> bool {
        self.mode == VIA_MODE_OWN
    }

    /// The bottom expansion in mils: the separate one, else the top one.
    pub fn bottom_mils(&self) -> Option<f64> {
        self.bottom.or(self.top)
    }
}

const TOP_EXPANSION_AT: usize = 54;
const MODE_AT: usize = 66;
const SEPARATE_AT: usize = 241;
const BOTTOM_EXPANSION_AT: usize = 242;
const STACK_COUNT_AT: usize = 246;
const STACK_ROW_AT: usize = 250;
/// A record longer than this holds a stack table count and row length.
const STACK_TABLE_PAST: usize = 254;
/// A record this long or longer holds the hole-edge byte.
const HOLE_EDGE_FROM_LEN: usize = 246;
const HOLE_EDGE_AT: usize = 258;
const TAIL_AT: usize = 299;
const DRILL_PAIR_AT: usize = 312;
const FOLLOWS_RULE_PAST_TAIL: usize = 21;

/// Byte `at` of `b`, 0 past its end.
fn byte(b: &[u8], at: usize) -> u8 {
    b.get(at).copied().unwrap_or(0)
}

/// The four bytes at `at`, zero-filled past the end of `b`.
fn word(b: &[u8], at: usize) -> [u8; 4] {
    std::array::from_fn(|k| at.checked_add(k).map_or(0, |i| byte(b, i)))
}

fn mils(b: &[u8], at: usize) -> f64 {
    f64::from(i32::from_le_bytes(word(b, at))) / 10_000.0
}

fn count(b: &[u8], at: usize) -> usize {
    usize::try_from(u32::from_le_bytes(word(b, at))).unwrap_or(usize::MAX)
}

/// The shift a stack table puts on every later fixed field: count times
/// row length, read only from a record longer than 254 bytes with both
/// positive.
fn stack_shift(b: &[u8]) -> usize {
    if b.len() <= STACK_TABLE_PAST {
        return 0;
    }
    let (rows, row) = (count(b, STACK_COUNT_AT), count(b, STACK_ROW_AT));
    if rows == 0 || row == 0 {
        return 0;
    }
    rows.saturating_mul(row)
}

/// The thermal table's length after the tail start `tail`: count times
/// row length when both are positive and the table ends inside the
/// record, else 0. `shift` is the stack table's.
fn thermal_len(b: &[u8], tail: usize, shift: usize) -> usize {
    let (rows, row) = (
        count(b, tail.saturating_add(1)),
        count(b, tail.saturating_add(5)),
    );
    if rows == 0 || row == 0 {
        return 0;
    }
    let len = rows.saturating_mul(row);
    let end = DRILL_PAIR_AT.saturating_add(shift).saturating_add(len);
    if end < b.len() { len } else { 0 }
}

/// The mask settings of the via record content `b` (the bytes after the
/// type and length).
pub(crate) fn read(b: &[u8]) -> ViaMask {
    let shift = stack_shift(b);
    let hole_edge = HOLE_EDGE_AT.saturating_add(shift);
    let tail = TAIL_AT.saturating_add(shift);
    let follows_at =
        (tail.saturating_add(FOLLOWS_RULE_PAST_TAIL)).saturating_add(thermal_len(b, tail, shift));
    ViaMask {
        mode: byte(b, MODE_AT),
        top: (b.len() >= TOP_EXPANSION_AT + 4).then(|| mils(b, TOP_EXPANSION_AT)),
        bottom: (byte(b, SEPARATE_AT) != 0).then(|| mils(b, BOTTOM_EXPANSION_AT)),
        from_hole_edge: b.len() >= HOLE_EDGE_FROM_LEN && byte(b, hole_edge) & 0x01 != 0,
        follows_rule: byte(b, follows_at) != 0,
    }
}

#[cfg(test)]
#[path = "via_mask_tests.rs"]
mod tests;
