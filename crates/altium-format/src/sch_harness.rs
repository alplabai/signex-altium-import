//! Signal harness records of a `.SchDoc` (215 to 218). They live in the
//! `Additional` stream, whose records count their own indexes: an owner is in
//! that list when the child says `OwnerIndexAdditionalList=T`. Layout notes:
//! `docs/FORMAT_NOTES.md`, "Signal harnesses".

use std::collections::HashMap;

use crate::params::Params;
use crate::sch::{Pt, kind, loc, points};
use crate::sch_stream::Frame;

/// One entry of a harness connector.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HarnessEntry {
    pub name: String,
    /// Offset from the connector's top (or left) edge, in mils.
    pub distance: f64,
    /// The harness type of an entry that carries a harness itself.
    pub harness_type: Option<String>,
}

/// A harness connector (`RECORD=215`) with the entries and the type text it
/// owns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HarnessConnector {
    /// Top-left corner.
    pub location: Pt,
    pub size: Pt,
    /// The side the harness leaves at: 0 left, 1 right, 2 top, 3 bottom. The
    /// entries are on the opposite side.
    pub side: u8,
    /// Offset of the harness's point from the top (or left) edge, in mils.
    pub primary: f64,
    /// Empty when the connector has no type text.
    pub harness_type: String,
    /// In file order, which is not always top to bottom.
    pub entries: Vec<HarnessEntry>,
}

impl HarnessConnector {
    /// Where the harness wire attaches.
    pub fn tip(&self) -> Pt {
        self.on_side(self.side, self.primary)
    }

    /// Where a signal wire attaches to `entry`.
    pub fn entry_point(&self, entry: &HarnessEntry) -> Pt {
        self.on_side(self.side ^ 1, entry.distance)
    }

    fn on_side(&self, side: u8, distance: f64) -> Pt {
        side_point(self.location, self.size, side, distance)
    }
}

/// The harness objects of one sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Harnesses {
    pub connectors: Vec<HarnessConnector>,
    /// Signal harness lines (`RECORD=218`).
    pub wires: Vec<Vec<Pt>>,
}

impl Harnesses {
    pub fn is_empty(&self) -> bool {
        self.connectors.is_empty() && self.wires.is_empty()
    }
}

/// The point `distance` along a side (0 left, 1 right, 2 top, 3 bottom) of a
/// box whose top-left corner is `top_left`: down the left and right sides,
/// rightwards along the top and bottom.
pub fn side_point(top_left: Pt, size: Pt, side: u8, distance: f64) -> Pt {
    let Pt { x, y } = top_left;
    match side {
        1 => Pt::new(x + size.x, y - distance),
        2 => Pt::new(x + distance, y),
        3 => Pt::new(x + distance, y - size.y),
        _ => Pt::new(x, y - distance),
    }
}

/// `DistanceFromTop` of an entry, in mils: the whole part counts 100-mil
/// steps and `_Frac1` adds 1/10000 of a mil.
pub(crate) fn distance_from_top(p: &Params) -> f64 {
    let frac1 = p.i64("DistanceFromTop_Frac1").unwrap_or(0) as f64;
    p.sch_mils("DistanceFromTop") * 10.0 + frac1 / 10_000.0
}

/// `HarnessType` of a port or an entry.
pub(crate) fn harness_type(p: &Params) -> Option<String> {
    let t = p.str("HarnessType").trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub(crate) fn is_harness_record(rec: i64) -> bool {
    (kind::HARNESS_CONNECTOR..=kind::HARNESS_WIRE).contains(&rec)
}

/// A record's list (`true` for `Additional`) and its index there.
type Key = (bool, usize);

/// The harness records of both lists (each without its header frame). Records
/// of `additional` that are not lifted, and children without their connector,
/// are counted in `skipped`.
pub(crate) fn lift(
    main: &[Frame],
    additional: &[Frame],
    skipped: &mut HashMap<i64, usize>,
) -> Harnesses {
    let mut out = Harnesses::default();
    let mut slots: HashMap<Key, usize> = HashMap::new();
    // Children wait until every connector is known.
    let mut children: Vec<(i64, Option<Key>, &Params)> = Vec::new();
    for (in_additional, list) in [(false, main), (true, additional)] {
        for (index, frame) in list.iter().enumerate() {
            let Frame::Text(p) = frame else {
                if in_additional {
                    *skipped.entry(-1).or_default() += 1;
                }
                continue;
            };
            let rec = p.i64("RECORD").unwrap_or(-1);
            match rec {
                kind::HARNESS_CONNECTOR => {
                    slots.insert((in_additional, index), out.connectors.len());
                    out.connectors.push(HarnessConnector {
                        location: loc(p, "Location"),
                        size: Pt::new(p.sch_mils("XSize"), p.sch_mils("YSize")),
                        side: (p.i64("HarnessConnectorSide").unwrap_or(0) & 3) as u8,
                        primary: p.sch_mils("PrimaryConnectionPosition"),
                        ..Default::default()
                    });
                }
                kind::HARNESS_ENTRY | kind::HARNESS_TYPE => children.push((rec, owner(p), p)),
                kind::HARNESS_WIRE => {
                    let run = points(p);
                    if run.len() < 2 {
                        *skipped.entry(rec).or_default() += 1;
                    } else {
                        out.wires.push(run);
                    }
                }
                // Read by `sch_directives::blankets` (#78).
                kind::BLANKET => {}
                _ if in_additional => *skipped.entry(rec).or_default() += 1,
                _ => {}
            }
        }
    }
    for (rec, owner, p) in children {
        let Some(slot) = owner.and_then(|o| slots.get(&o).copied()) else {
            *skipped.entry(rec).or_default() += 1;
            continue;
        };
        let connector = &mut out.connectors[slot];
        if rec == kind::HARNESS_TYPE {
            if connector.harness_type.is_empty() {
                connector.harness_type = p.str("Text").trim().to_string();
            }
        } else {
            connector.entries.push(HarnessEntry {
                name: p.str("Name").trim().to_string(),
                distance: distance_from_top(p),
                harness_type: harness_type(p),
            });
        }
    }
    out
}

/// The owner of a child record. Index 0 is left out of the file, and only the
/// additional list can hold a connector there (record 0 of the main list is
/// the sheet).
fn owner(p: &Params) -> Option<Key> {
    let in_additional = p.bool("OwnerIndexAdditionalList");
    let index = match p.get("OwnerIndex") {
        Some(_) => p.i64("OwnerIndex")?,
        None if in_additional => 0,
        None => return None,
    };
    Some((in_additional, usize::try_from(index).ok()?))
}
