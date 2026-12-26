//! Grouped pin numbers (#30). A source pin may list several pad numbers in
//! its designator, `1,10`: the board gives the pin's net to each pad. A
//! Signex pin has one number, but pins stacked at one point are terminals
//! of one net, so the pin is written once per pad: the first as the source
//! shows it, the others hidden. Rules: `docs/CONVERSION.md`, "Grouped pin
//! numbers".

use std::collections::BTreeSet;

use altium_format::sch::{Component, Pin as APin};
use signex_library::primitive::symbol::SymbolPin;
use signex_types::schematic::LibPin;

use crate::report::Report;

/// The pad numbers designator `d` names: split at every comma, each part
/// trimmed, empty parts and repeats left out. Without a comma, `d` itself.
pub(crate) fn pads(d: &str) -> Vec<String> {
    if !d.contains(',') {
        return vec![d.to_string()];
    }
    let mut out: Vec<String> = Vec::new();
    for part in d.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if !out.iter().any(|o| o == part) {
            out.push(part.to_string());
        }
    }
    if out.is_empty() {
        out.push(d.to_string());
    }
    out
}

/// A written pin that takes a pad number and can be hidden.
pub(crate) trait StackedPin: Clone {
    fn set_number(&mut self, number: String);
    fn hide(&mut self);
}

impl StackedPin for LibPin {
    fn set_number(&mut self, number: String) {
        self.pin.number = number;
    }
    fn hide(&mut self) {
        self.pin.visible = false;
    }
}

impl StackedPin for SymbolPin {
    fn set_number(&mut self, number: String) {
        self.number = number;
    }
    fn hide(&mut self) {
        self.hidden = true;
    }
}

/// The codes of one place: a sheet's (`sch.`) or a library's (`symbol.`).
pub(crate) struct Codes {
    pub(crate) split: &'static str,
    pub(crate) duplicate: &'static str,
}

pub(crate) const SHEET: Codes = Codes {
    split: "sch.pin_numbers_split",
    duplicate: "sch.pin_number_duplicate",
};

pub(crate) const LIBRARY: Codes = Codes {
    split: "symbol.pin_numbers_split",
    duplicate: "symbol.pin_number_duplicate",
};

/// `pin`, written from `source`, once per pad its designator names: the
/// first keeps its visibility, the others are hidden. A designator with a
/// comma is reported; `owner` is the part's designator on a sheet.
pub(crate) fn stack<P: StackedPin>(
    pin: P,
    source: &APin,
    owner: Option<&str>,
    codes: &Codes,
    report: &mut Report,
) -> Vec<P> {
    let d = &source.designator;
    if !d.contains(',') {
        return vec![pin];
    }
    let pads = pads(d);
    let of = owner.map(|o| format!(" of {o}")).unwrap_or_default();
    let message = match &pads[..] {
        [one] => format!("pin {d}{of} written as pin {one}"),
        [first, ..] => format!(
            "pin {d}{of} written as pins {} at one point; the drawn number shows {first}",
            pads.join(" and ")
        ),
        [] => unreachable!("pads gives at least one"),
    };
    let mut detail = serde_json::json!({ "pin": d, "pads": pads });
    if let Some(o) = owner {
        detail["designator"] = o.into();
    }
    report.warn_detail(codes.split, message, detail);
    let stacked = pads.into_iter().enumerate().map(|(i, number)| {
        let mut p = pin.clone();
        p.set_number(number);
        if i > 0 {
            p.hide();
        }
        p
    });
    stacked.collect()
}

/// The pins of placed part `comp` in its display mode, each written by
/// `write` and stacked once per pad ([`stack`]), with what is reported.
pub(crate) fn sheet_pins(
    comp: &Component,
    write: impl Fn(&APin) -> LibPin,
    report: &mut Report,
) -> Vec<LibPin> {
    let owner = comp.designator.as_ref().map(|d| d.text.as_str());
    let in_mode = |p: &&APin| p.display_mode == comp.display_mode;
    let shown: Vec<&APin> = comp.pins.iter().filter(in_mode).collect();
    let mut pins = Vec::new();
    for p in &shown {
        pins.extend(stack(write(p), p, owner, &SHEET, report));
    }
    report_duplicates(shown, &SHEET, report);
    pins
}

/// Report each pad number a split designator of `pins` gives that another
/// pin of the same unit and display mode also has: two pins of one number.
pub(crate) fn report_duplicates<'a>(
    pins: impl IntoIterator<Item = &'a APin>,
    codes: &Codes,
    report: &mut Report,
) {
    let pins: Vec<&APin> = pins.into_iter().collect();
    let numbers: Vec<Vec<String>> = pins.iter().map(|p| pads(&p.designator)).collect();
    let mut said: BTreeSet<(i32, i32, &str)> = BTreeSet::new();
    for (i, p) in pins.iter().enumerate() {
        if !p.designator.contains(',') {
            continue;
        }
        let d = &p.designator;
        for number in &numbers[i] {
            let place = (p.owner_part_id, p.display_mode);
            let other = (pins.iter().enumerate()).any(|(j, q)| {
                j != i && (q.owner_part_id, q.display_mode) == place && numbers[j].contains(number)
            });
            if other && said.insert((place.0, place.1, number.as_str())) {
                report.warn_detail(
                    codes.duplicate,
                    format!("pin number {number} is on two pins once {d} is split"),
                    serde_json::json!({ "pin": p.designator, "number": number }),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_designator_splits_at_commas() {
        let cases: [(&str, &[&str]); 7] = [
            ("1,10", &["1", "10"]),
            ("A6, B6", &["A6", "B6"]),
            ("1,7,33,SCREW", &["1", "7", "33", "SCREW"]),
            ("5,", &["5"]),
            (",5", &["5"]),
            ("2,2,3", &["2", "3"]),
            ("A4B9", &["A4B9"]),
        ];
        for (d, want) in cases {
            assert_eq!(pads(d), want, "{d}");
        }
    }
}
