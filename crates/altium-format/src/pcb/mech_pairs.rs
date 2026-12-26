//! Mechanical layer pairs (#84): two mechanical layers that swap when a
//! footprint flips to the bottom side. The header names each pair as
//! `MECHPAIR<k>L1` / `MECHPAIR<k>L2`, each a text layer token
//! (`MECHANICAL<n>`, any n); pairs mix ranges freely. Layout:
//! `docs/FORMAT_NOTES.md`, "Mechanical layer pairs".

use std::collections::BTreeMap;

use super::Layer;
use crate::params::Params;

/// The header's mechanical layer pairs, as read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MechPairs {
    /// Each pair's two mechanical numbers, by ascending `k`.
    pub pairs: Vec<(u16, u16)>,
    /// Each pair that could not be read, by ascending `k`: its index and
    /// why (a side missing, or a token that names no mechanical layer).
    pub unread: Vec<(u32, String)>,
}

impl MechPairs {
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty() && self.unread.is_empty()
    }
}

/// Read every `MECHPAIR<k>L1` / `L2` the header holds, for any `k`.
pub fn mechanical_pairs(p: &Params) -> MechPairs {
    // k -> (L1 token, L2 token)
    let mut sides: BTreeMap<u32, (Option<&str>, Option<&str>)> = BTreeMap::new();
    for (key, value) in p.iter() {
        let upper = key.to_ascii_uppercase();
        let Some(rest) = upper.strip_prefix("MECHPAIR") else {
            continue;
        };
        let (index, side) = match (rest.strip_suffix("L1"), rest.strip_suffix("L2")) {
            (Some(k), _) => (k, 0),
            (_, Some(k)) => (k, 1),
            _ => continue,
        };
        // Digits only, no sign and no leading zero, so that `01` and `1`
        // are not one pair.
        let digits = !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit());
        if !digits || (index.len() > 1 && index.starts_with('0')) {
            continue;
        }
        let Ok(k) = index.parse::<u32>() else {
            continue;
        };
        // A repeated key keeps its first value, as `Params::get` does.
        let entry = sides.entry(k).or_default();
        let slot = if side == 0 {
            &mut entry.0
        } else {
            &mut entry.1
        };
        slot.get_or_insert(value);
    }
    let mut out = MechPairs::default();
    let number = |token: &str| Layer::from_name(token).and_then(Layer::mechanical);
    for (k, (l1, l2)) in sides {
        let (Some(l1), Some(l2)) = (l1, l2) else {
            out.unread
                .push((k, "one of its two layers is missing".into()));
            continue;
        };
        let (Some(a), Some(b)) = (number(l1), number(l2)) else {
            out.unread.push((
                k,
                format!(
                    "\"{}\" / \"{}\" is not two mechanical layers",
                    l1.trim(),
                    l2.trim()
                ),
            ));
            continue;
        };
        if let Some(why) = conflict(&out.pairs, a, b) {
            out.unread.push((k, why));
            continue;
        }
        out.pairs.push((a, b));
    }
    out
}

/// Why pair `a`-`b` can not join `pairs` (read so far, by ascending k):
/// a layer paired with itself, a repeat of a pair (either way round), or
/// a layer already in another pair. The first pair by k wins, so each
/// layer is in at most one pair.
fn conflict(pairs: &[(u16, u16)], a: u16, b: u16) -> Option<String> {
    if a == b {
        return Some(format!("Mechanical {a} is paired with itself"));
    }
    if pairs.iter().any(|&p| p == (a, b) || p == (b, a)) {
        return Some(format!(
            "it repeats the pair Mechanical {a} - Mechanical {b}"
        ));
    }
    let taken = [a, b]
        .into_iter()
        .find(|n| pairs.iter().any(|&(x, y)| x == *n || y == *n))?;
    Some(format!("Mechanical {taken} is already in another pair"))
}

#[cfg(test)]
#[path = "mech_pairs_tests.rs"]
mod tests;
