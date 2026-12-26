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
    let pads = pads(d);
    // No comma, or nothing but commas: the designator as it is.
    if pads.len() == 1 && pads[0] == *d {
        return vec![pin];
    }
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

/// The pins of library part `comp`: each pin `write` writes (`None` for a
/// display mode with no body), stacked once per pad ([`stack`]), with what
/// is reported.
pub(crate) fn library_pins(
    comp: &Component,
    mut write: impl FnMut(&APin, &mut Report) -> Option<SymbolPin>,
    report: &mut Report,
) -> Vec<SymbolPin> {
    let mut pins = Vec::new();
    let mut written: Vec<&APin> = Vec::new();
    for p in &comp.pins {
        if let Some(pin) = write(p, report) {
            pins.extend(stack(pin, p, None, &LIBRARY, report));
            written.push(p);
        }
    }
    report_duplicates(written, &LIBRARY, report);
    pins
}

/// Whether pins `a` and `b` can be one unit's pins in one display mode: a
/// unit of 0 or less is every unit, a mode of -1 every mode.
fn shared(a: &APin, b: &APin) -> bool {
    let (ua, ub) = (a.owner_part_id, b.owner_part_id);
    let (ma, mb) = (a.display_mode, b.display_mode);
    (ua <= 0 || ub <= 0 || ua == ub) && (ma == -1 || mb == -1 || ma == mb)
}

/// Report each pad number a split designator of `pins` gives that another
/// pin of a shared unit and display mode also has: two pins of one number.
pub(crate) fn report_duplicates<'a>(
    pins: impl IntoIterator<Item = &'a APin>,
    codes: &Codes,
    report: &mut Report,
) {
    let pins: Vec<&APin> = pins.into_iter().collect();
    let numbers: Vec<Vec<String>> = pins.iter().map(|p| pads(p.designator.trim())).collect();
    let mut said: BTreeSet<(i32, i32, &str)> = BTreeSet::new();
    for (i, p) in pins.iter().enumerate() {
        let d = &p.designator;
        if numbers[i].len() == 1 && numbers[i][0] == d.trim() {
            continue;
        }
        for number in &numbers[i] {
            let place = (p.owner_part_id, p.display_mode);
            let other = pins
                .iter()
                .enumerate()
                .any(|(j, q)| j != i && shared(p, q) && numbers[j].contains(number));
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

    fn pin(d: &str, unit: i32, mode: i32) -> APin {
        APin {
            designator: d.into(),
            owner_part_id: unit,
            display_mode: mode,
            ..Default::default()
        }
    }

    fn duplicates(pins: &[APin]) -> Vec<String> {
        let mut report = Report::default();
        report_duplicates(pins, &SHEET, &mut report);
        let items = report.items().iter();
        items
            .map(|i| i.detail["number"].as_str().unwrap().to_string())
            .collect()
    }

    /// Numbers compare trimmed; a pin of every unit (0) or every mode (-1)
    /// shares one with any.
    #[test]
    fn duplicates_compare_trimmed_and_across_shared_units_and_modes() {
        assert_eq!(duplicates(&[pin("1,10", 1, 0), pin(" 10 ", 1, 0)]), ["10"]);
        assert_eq!(duplicates(&[pin("1,10", 1, 0), pin("10", 0, 0)]), ["10"]);
        assert_eq!(duplicates(&[pin("1,10", 1, 0), pin("10", 1, -1)]), ["10"]);
        assert!(duplicates(&[pin("1,10", 1, 0), pin("10", 2, 0)]).is_empty());
        assert!(duplicates(&[pin("1,10", 1, 0), pin("10", 1, 1)]).is_empty());
    }

    /// A designator of nothing but commas stays as it is, unreported.
    #[test]
    fn a_comma_only_designator_is_not_split() {
        for d in [",", " , "] {
            assert_eq!(pads(d), [d]);
            let mut report = Report::default();
            let written = SymbolPin::new(d.to_string(), String::new());
            let stacked = stack(written, &pin(d, 1, 0), None, &LIBRARY, &mut report);
            assert_eq!(stacked.len(), 1, "{d:?}");
            assert!(report.items().is_empty(), "{d:?}");
        }
    }
}
