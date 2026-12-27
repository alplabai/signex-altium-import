//! One report line per footprint for three pad families that a part with
//! many pads repeats once per pad (#91): a paste opening the pad's own
//! expansion removes, and a pad's own solder mask or paste expansion a
//! library keeps but a board does not use. In a library the footprint is
//! the one converted; on a board, the placed footprint the pad is on. The
//! message names the footprint, the pads (up to eight) and the distinct
//! values; the detail lists every pad, and its `items` the pads the line
//! stands for, so the summary still counts every pad.

use serde_json::{Value, json};

use crate::board_paste::is_no_paste;
use crate::report::{Item, Report};
use crate::units::MM_PER_MIL;

/// The families merged, by code: (code, the value's detail key).
const FAMILIES: [(&str, &str); 4] = [
    ("footprint.pad_paste_removed", "expansion_mm"),
    ("pcb.pad_paste_removed", "expansion_mm"),
    ("footprint.pad_mask_margin_board_rule", "margin_mm"),
    ("footprint.pad_paste_margin_board_rule", "margin_mm"),
];

/// Pad names a message lists before "and N more".
const NAMED_PADS: usize = 8;

/// Merge the pad lines after the first `from` items of `report`; in a
/// library `footprint` names the footprint converted (a board's lines name
/// their placed footprint in their detail).
pub(crate) fn merge_pad_lines(report: &mut Report, from: usize, footprint: Option<&str>) {
    for (code, value_key) in FAMILIES {
        report.collapse(from, code, key_of, |group| {
            line(code, value_key, footprint, group)
        });
    }
    // The slot only keyed the merge: a board index is not for the reader.
    report.untag_since(from, "footprint_slot");
}

/// The group a pad line joins: by placed footprint and face; only the
/// pad's own expansion is merged (one saved from the board's rules, or the
/// board's paste rule, stays a line of its own).
fn key_of(item: &Item) -> Option<String> {
    let d = &item.detail;
    if d.get("from_rules").is_some() || d.get("from_paste_rule").is_some() {
        return None;
    }
    let text = |k: &str| match d.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    Some(format!(
        "{}\n{}\n{}",
        text("footprint_slot"),
        text("footprint"),
        text("face")
    ))
}

fn line(code: &str, value_key: &str, footprint: Option<&str>, group: &[Item]) -> (String, Value) {
    let pads: Vec<String> = group.iter().flat_map(|i| pads_of(&i.detail)).collect();
    let mut values: Vec<f64> = group
        .iter()
        .flat_map(|i| values_of(&i.detail, value_key))
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let first = &group[0].detail;
    let face = first.get("face").and_then(Value::as_str);
    let label = footprint.map(str::to_string).or_else(|| {
        first
            .get("footprint")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let mut detail = json!({ "pads": pads, "values_mm": values });
    if let Some(f) = face {
        detail["face"] = f.into();
    }
    if let Some(name) = &label {
        detail["footprint"] = name.as_str().into();
    }
    let prefix = label
        .map(|l| format!("footprint {l}: "))
        .unwrap_or_default();
    let one = pads.len() == 1;
    let (pad_word, has, its) = if one {
        ("pad", "has", "its")
    } else {
        ("pads", "have", "their")
    };
    let named = name_list(&pads);
    let subject = if named.is_empty() {
        pad_word.to_string()
    } else {
        format!("{pad_word} {named}")
    };
    let values = shown_text(&values);
    let message = match code {
        "footprint.pad_mask_margin_board_rule" => format!(
            "{prefix}{subject} {has} {its} own solder mask expansion ({values}); it is kept in the library, but a board uses its own solder mask rule"
        ),
        "footprint.pad_paste_margin_board_rule" => format!(
            "{prefix}{subject} {has} {its} own paste expansion ({values}); it is kept in the library, but a board uses its own paste rule"
        ),
        _ => {
            let on = face
                .map(|f| format!(" on {its} {f} face"))
                .unwrap_or_default();
            format!(
                "{prefix}{subject} {has} no paste opening{on}: {its} own paste expansion ({values}) removes it"
            )
        }
    };
    (message, detail)
}

/// The sorted `values` (mm) as a message shows them: the lengths as
/// [`shown_values`] gives them, then " mm"; the format's no-paste value
/// (#116) reads "no paste", with no length, first as it sorts first (the
/// detail keeps the exact values).
fn shown_text(values: &[f64]) -> String {
    let no_paste = |v: &f64| is_no_paste(v / MM_PER_MIL);
    let lengths: Vec<f64> = values.iter().copied().filter(|v| !no_paste(v)).collect();
    let mut parts = Vec::new();
    if values.iter().any(no_paste) {
        parts.push("no paste".to_string());
    }
    if !lengths.is_empty() {
        parts.push(format!("{} mm", shown_values(&lengths).join(", ")));
    }
    parts.join(", ")
}

/// The sorted `values` as a person reads them: to 0.1 µm, each once, and
/// no "-0" (the detail keeps the exact values).
fn shown_values(values: &[f64]) -> Vec<String> {
    let mut shown: Vec<String> = (values.iter())
        .map(|v| {
            let r = (v * 10_000.0).round() / 10_000.0;
            format!("{}", if r == 0.0 { 0.0 } else { r })
        })
        .collect();
    shown.dedup();
    shown
}

/// The first [`NAMED_PADS`] names, then "and N more".
fn name_list(pads: &[String]) -> String {
    let shown = pads[..pads.len().min(NAMED_PADS)].join(", ");
    match pads.len().checked_sub(NAMED_PADS) {
        Some(more) if more > 0 => format!("{shown} and {more} more"),
        _ => shown,
    }
}

/// The pad names an item stands for: a merged item's `pads`, else its
/// `pad`.
fn pads_of(d: &Value) -> Vec<String> {
    let name = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    match d.get("pads").and_then(Value::as_array) {
        Some(list) => list.iter().map(name).collect(),
        None => d.get("pad").map(name).into_iter().collect(),
    }
}

fn values_of(d: &Value, key: &str) -> Vec<f64> {
    match d.get("values_mm").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(Value::as_f64).collect(),
        None => d.get(key).and_then(Value::as_f64).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paste(report: &mut Report, pad: &str, mm: f64) {
        report.warn_detail(
            "footprint.pad_paste_removed",
            format!("pad {pad} has no paste opening: its own paste expansion is {mm} mm"),
            json!({ "pad": pad, "expansion_mm": mm }),
        );
    }

    #[test]
    fn a_footprint_s_pads_become_one_line_that_counts_each() {
        let mut r = Report::default();
        paste(&mut r, "1", -9.0);
        paste(&mut r, "2", -100.0);
        paste(&mut r, "3", -9.0);
        // A value saved from the board's rules stays its own line.
        r.warn_detail(
            "footprint.pad_paste_removed",
            "pad 4 saved",
            json!({ "pad": "4", "expansion_mm": -1.0, "from_rules": true }),
        );
        merge_pad_lines(&mut r, 0, Some("SOIC8"));
        assert_eq!(r.items().len(), 2);
        let merged = &r.items()[0];
        let want = "footprint SOIC8: pads 1, 2, 3 have no paste opening: their own paste expansion (-100, -9 mm) removes it";
        assert_eq!(merged.message, want);
        assert_eq!(merged.detail["pads"], json!(["1", "2", "3"]));
        assert_eq!(merged.detail["values_mm"], json!([-100.0, -9.0]));
        assert_eq!(merged.detail["footprint"], "SOIC8");
        assert_eq!(merged.detail["items"], 3);
        let summary: Vec<_> = r.entries().collect();
        assert!(summary.contains(&(want, 3)));
    }

    #[test]
    fn one_pad_is_singular_and_a_long_list_is_capped() {
        let mut r = Report::default();
        paste(&mut r, "1", -9.0);
        merge_pad_lines(&mut r, 0, Some("R1"));
        assert_eq!(
            r.items()[0].message,
            "footprint R1: pad 1 has no paste opening: its own paste expansion (-9 mm) removes it"
        );
        let mut r = Report::default();
        for n in 1..=11 {
            paste(&mut r, &n.to_string(), -9.0);
        }
        merge_pad_lines(&mut r, 0, Some("U1"));
        assert!(
            r.items()[0]
                .message
                .starts_with("footprint U1: pads 1, 2, 3, 4, 5, 6, 7, 8 and 3 more have"),
            "{}",
            r.items()[0].message
        );
        assert_eq!(r.items()[0].stands_for(), 11);
    }

    /// On a board each placed footprint is its own line, by its slot, even
    /// where two share a name.
    #[test]
    fn board_lines_stay_per_placed_footprint() {
        let mut r = Report::default();
        for (slot, name, pad) in [(0, "TPS180", "1"), (1, "TPS180", "1"), (0, "TPS180", "2")] {
            r.warn_detail(
                "pcb.pad_paste_removed",
                "x",
                json!({ "pad": pad, "expansion_mm": -1.0, "footprint": name, "footprint_slot": slot }),
            );
        }
        merge_pad_lines(&mut r, 0, None);
        let got: Vec<(String, usize)> = (r.items().iter())
            .map(|i| (i.message.clone(), i.stands_for()))
            .collect();
        assert_eq!(got[0].1, 2);
        assert!(
            got[0].0.starts_with("footprint TPS180: pads 1, 2 have"),
            "{got:?}"
        );
        assert_eq!(got[1].1, 1);
        // The slot only keyed the merge.
        assert!(
            r.items()
                .iter()
                .all(|i| i.detail.get("footprint_slot").is_none())
        );
    }

    /// #116: the format's no-paste value (-99999 mil, or -1000 mm) reads
    /// "no paste" with no length; a real negative expansion keeps its
    /// length, beside it when a footprint has both.
    #[test]
    fn the_no_paste_value_reads_no_paste() {
        let sentinel = -99999.0 * MM_PER_MIL;
        let mut r = Report::default();
        paste(&mut r, "1", sentinel);
        paste(&mut r, "2", -1000.0);
        merge_pad_lines(&mut r, 0, Some("J1"));
        assert_eq!(
            r.items()[0].message,
            "footprint J1: pads 1, 2 have no paste opening: their own paste expansion (no paste) removes it"
        );
        let mut r = Report::default();
        paste(&mut r, "1", sentinel);
        paste(&mut r, "2", -1.016);
        merge_pad_lines(&mut r, 0, Some("J2"));
        assert_eq!(
            r.items()[0].message,
            "footprint J2: pads 1, 2 have no paste opening: their own paste expansion (no paste, -1.016 mm) removes it"
        );
        assert_eq!(shown_text(&[-999.0]), "-999 mm");
    }

    #[test]
    fn values_show_once_and_never_as_minus_zero() {
        assert_eq!(shown_values(&[-9.00001, -9.0, -0.00001, 0.0]), ["-9", "0"]);
        // A line with no pad names has no double space.
        let mut r = Report::default();
        r.warn_detail(
            "footprint.pad_paste_removed",
            "x",
            json!({ "pads": [], "expansion_mm": -1.0 }),
        );
        merge_pad_lines(&mut r, 0, Some("U1"));
        assert_eq!(
            r.items()[0].message,
            "footprint U1: pads have no paste opening: their own paste expansion (-1 mm) removes it"
        );
    }

    #[test]
    fn own_mask_and_paste_margins_merge_per_family() {
        let mut r = Report::default();
        for (code, pad) in [
            ("footprint.pad_mask_margin_board_rule", "A1"),
            ("footprint.pad_paste_margin_board_rule", "A1"),
            ("footprint.pad_mask_margin_board_rule", "A2"),
        ] {
            r.warn_detail(
                code,
                format!("pad {pad}"),
                json!({ "pad": pad, "margin_mm": 0.05 }),
            );
        }
        merge_pad_lines(&mut r, 0, Some("QFN"));
        let codes: Vec<&str> = r.items().iter().map(|i| i.code).collect();
        assert_eq!(
            codes,
            [
                "footprint.pad_mask_margin_board_rule",
                "footprint.pad_paste_margin_board_rule"
            ]
        );
        assert_eq!(
            r.items()[0].message,
            "footprint QFN: pads A1, A2 have their own solder mask expansion (0.05 mm); it is kept in the library, but a board uses its own solder mask rule"
        );
        assert_eq!(r.items()[0].stands_for(), 2);
    }
}
