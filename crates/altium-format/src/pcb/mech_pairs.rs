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
        let Ok(k) = index.parse::<u32>() else {
            continue;
        };
        let entry = sides.entry(k).or_default();
        if side == 0 {
            entry.0 = Some(value);
        } else {
            entry.1 = Some(value);
        }
    }
    let mut out = MechPairs::default();
    let number = |token: &str| Layer::from_name(token).and_then(Layer::mechanical);
    for (k, (l1, l2)) in sides {
        let (Some(l1), Some(l2)) = (l1, l2) else {
            out.unread
                .push((k, "one of its two layers is missing".into()));
            continue;
        };
        match (number(l1), number(l2)) {
            (Some(a), Some(b)) => out.pairs.push((a, b)),
            _ => out.unread.push((
                k,
                format!(
                    "\"{}\" / \"{}\" is not two mechanical layers",
                    l1.trim(),
                    l2.trim()
                ),
            )),
        }
    }
    out
}

#[cfg(test)]
#[path = "mech_pairs_tests.rs"]
mod tests;
