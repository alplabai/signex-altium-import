//! Whether a footprint copper region that joins pads of different numbers
//! joins pads of one net in every use. A database library has the rows that
//! use each footprint: the pads count as one net only when, in every row
//! that uses the footprint, the symbol pins landing on them are one
//! electrical point (one pin, or pins stacked at one end in one unit). Any
//! other row, or no row at all, leaves the copper unproven, and the
//! footprint is not written. Rules:
//! `docs/CONVERSION.md`, "Pads joined by copper".

use std::collections::HashMap;

use altium_format::sch::Component;

/// A symbol pin as the join check needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct PinEnd {
    /// The pin's number: with no pin map, pin `n` lands on pad `n`.
    pub number: String,
    pub name: String,
    /// Unit (owner part) and body style (display mode) it belongs to.
    pub unit: i32,
    pub mode: i32,
    /// Its electrical end, in hundredths of a mil.
    pub end: (i64, i64),
}

impl PinEnd {
    /// The pins of a schematic component. A grouped designator (`1,10`,
    /// #30) gives one entry per pad it names, all at the pin's end, and one
    /// for the whole text, which lands only on a pad of that very name.
    pub fn of(c: &Component) -> Vec<PinEnd> {
        let mut out = Vec::new();
        for p in &c.pins {
            let end = p.hot_end();
            let whole = p.designator.trim().to_string();
            let mut numbers = crate::pin_numbers::pads(&whole);
            if !numbers.contains(&whole) {
                numbers.push(whole);
            }
            out.extend(numbers.into_iter().map(|number| PinEnd {
                number,
                name: p.name.clone(),
                unit: p.owner_part_id,
                mode: p.display_mode,
                end: (
                    (end.x * 100.0).round() as i64,
                    (end.y * 100.0).round() as i64,
                ),
            }));
        }
        out
    }
}

/// One row that uses a footprint: its symbol's pins, `None` when the row's
/// symbol could not be read (that row proves nothing).
#[derive(Debug, Clone)]
struct Use {
    pins: Option<Vec<PinEnd>>,
}

/// The rows that use each footprint, by (PCB library, footprint name), both
/// lower case.
#[derive(Debug, Clone, Default)]
pub struct PadJoins {
    uses: HashMap<(String, String), Vec<Use>>,
}

/// Why the pads a region joins are one net: the pin they land on and the
/// number of rows that use the footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinProof {
    pub pin: String,
    pub rows: usize,
}

impl PadJoins {
    /// Record a row that uses `footprint` (PCB library source name,
    /// footprint name) with the symbol pins `pins`.
    pub fn add_use(&mut self, footprint: (&str, &str), pins: Option<Vec<PinEnd>>) {
        let key = (footprint.0.to_lowercase(), footprint.1.to_lowercase());
        self.uses.entry(key).or_default().push(Use { pins });
    }

    /// The proof that `pads` of `footprint` in `library` are one net in
    /// every row that uses it; `None` when a row does not show it or no row
    /// uses the footprint.
    pub fn prove(&self, library: &str, footprint: &str, pads: &[String]) -> Option<JoinProof> {
        let key = (library.to_lowercase(), footprint.to_lowercase());
        let uses = self.uses.get(&key).filter(|u| !u.is_empty())?;
        let mut names: Vec<String> = Vec::new();
        for u in uses {
            let name = one_point(u.pins.as_ref()?, pads)?;
            if !names.contains(&name) {
                names.push(name);
            }
        }
        Some(JoinProof {
            pin: names.join(", "),
            rows: uses.len(),
        })
    }
}

/// The pin name, when every pad of `pads` has a pin landing on it and, in
/// each body style, all those pins end at one point of one unit.
fn one_point(pins: &[PinEnd], pads: &[String]) -> Option<String> {
    let landing: Vec<&PinEnd> = pins
        .iter()
        .filter(|p| pads.iter().any(|pad| pad.trim() == p.number))
        .collect();
    let mut modes: Vec<i32> = landing.iter().map(|p| p.mode).filter(|&m| m >= 0).collect();
    modes.sort_unstable();
    modes.dedup();
    if modes.is_empty() {
        // Every landing pin belongs to every body style.
        modes.push(-1);
    }
    for mode in modes {
        // A pin of no particular mode (-1) belongs to every mode.
        let here: Vec<&&PinEnd> = landing
            .iter()
            .filter(|p| p.mode < 0 || p.mode == mode)
            .collect();
        if !pads
            .iter()
            .all(|pad| here.iter().any(|p| p.number == pad.trim()))
        {
            return None;
        }
        let first = here.first()?;
        if here
            .iter()
            .any(|p| (p.unit, p.end) != (first.unit, first.end))
        {
            return None;
        }
    }
    let mut names: Vec<&str> = landing.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    Some(names.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(number: &str, name: &str, end: (i64, i64)) -> PinEnd {
        PinEnd {
            number: number.into(),
            name: name.into(),
            unit: 1,
            mode: 0,
            end,
        }
    }

    fn pads(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn stacked_pins_on_every_pad_prove_one_net() {
        let stacked: Vec<PinEnd> = ["5", "6", "7", "8"]
            .iter()
            .map(|n| pin(n, "D", (100, 0)))
            .collect();
        let mut joins = PadJoins::default();
        joins.add_use(("Lib", "SO-8"), Some(stacked.clone()));
        joins.add_use(("lib", "so-8"), Some(stacked));
        let proof = joins
            .prove("LIB", "SO-8", &pads(&["5", "6", "7", "8"]))
            .unwrap();
        assert_eq!(proof.pin, "D");
        assert_eq!(proof.rows, 2);
    }

    #[test]
    fn one_row_with_separate_pins_keeps_it_unproven() {
        let stacked: Vec<PinEnd> = ["1", "2"].iter().map(|n| pin(n, "A", (0, 0))).collect();
        let apart = vec![pin("1", "A", (0, 0)), pin("2", "B", (0, 100))];
        let mut joins = PadJoins::default();
        joins.add_use(("L", "J"), Some(stacked));
        joins.add_use(("L", "J"), Some(apart));
        assert_eq!(joins.prove("L", "J", &pads(&["1", "2"])), None);
    }

    #[test]
    fn a_pad_with_no_pin_or_no_row_or_an_unread_symbol_proves_nothing() {
        let mut joins = PadJoins::default();
        joins.add_use(("L", "QFN"), Some(vec![pin("11", "EXP", (0, 0))]));
        assert_eq!(joins.prove("L", "QFN", &pads(&["11", "12"])), None);
        assert_eq!(joins.prove("L", "Other", &pads(&["1", "2"])), None);
        joins.add_use(("L", "U"), None);
        assert_eq!(joins.prove("L", "U", &pads(&["1", "2"])), None);
    }

    /// #30: a `1,10` pin lands on pads 1 and 10 at one end, so copper that
    /// joins them is proven; its whole text stays for a pad of that name.
    #[test]
    fn a_grouped_pin_proves_its_pads_one_net() {
        let c = Component {
            pins: vec![altium_format::sch::Pin {
                designator: "1, 10".into(),
                name: "GND".into(),
                length: 100.0,
                owner_part_id: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        let ends = PinEnd::of(&c);
        let numbers: Vec<&str> = ends.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["1", "10", "1, 10"]);
        let mut joins = PadJoins::default();
        joins.add_use(("L", "J"), Some(ends));
        let proof = joins.prove("L", "J", &pads(&["1", "10"])).unwrap();
        assert_eq!(proof.pin, "GND");
    }
}
