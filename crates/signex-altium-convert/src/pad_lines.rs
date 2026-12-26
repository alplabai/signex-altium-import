//! One report line per footprint (in a library) or per board for three
//! pad families that a part with many pads repeats once per pad (#91):
//! a paste opening the pad's own expansion removes, and a pad's own solder
//! mask or paste expansion a library keeps but a board does not use. The
//! line's detail lists the pads and the distinct values, and its `items`
//! the pads it stands for, so the summary still counts every pad.

use serde_json::{Value, json};

use crate::report::{Item, Report};

/// The families merged, by code: (code, the value's detail key).
const FAMILIES: [(&str, &str); 4] = [
    ("footprint.pad_paste_removed", "expansion_mm"),
    ("pcb.pad_paste_removed", "expansion_mm"),
    ("footprint.pad_mask_margin_board_rule", "margin_mm"),
    ("footprint.pad_paste_margin_board_rule", "margin_mm"),
];

/// Merge the pad lines after the first `from` items of `report`; on a
/// library footprint `footprint` names it in the detail.
pub(crate) fn merge_pad_lines(report: &mut Report, from: usize, footprint: Option<&str>) {
    for (code, value_key) in FAMILIES {
        report.collapse(from, code, key_of, |group| {
            line(code, value_key, footprint, group)
        });
    }
}

/// The group a pad line joins: by face for a removed paste opening; only
/// the pad's own expansion is merged (one saved from the board's rules,
/// or the board's paste rule, stays a line of its own).
fn key_of(item: &Item) -> Option<String> {
    let d = &item.detail;
    if d.get("from_rules").is_some() || d.get("from_paste_rule").is_some() {
        return None;
    }
    Some(
        d.get("face")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    )
}

fn line(code: &str, value_key: &str, footprint: Option<&str>, group: &[Item]) -> (String, Value) {
    let n: usize = group.iter().map(Item::stands_for).sum();
    let pads: Vec<Value> = group.iter().flat_map(|i| pads_of(&i.detail)).collect();
    let mut values: Vec<f64> = group
        .iter()
        .flat_map(|i| values_of(&i.detail, value_key))
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let face = group[0].detail.get("face").and_then(Value::as_str);
    let mut detail = json!({ "pads": pads, "values_mm": values });
    if let Some(f) = face {
        detail["face"] = f.into();
    }
    if let Some(name) = footprint {
        detail["footprint"] = name.into();
    }
    let message = match code {
        "footprint.pad_mask_margin_board_rule" => format!(
            "{n} pad(s) have their own solder mask expansion; it is kept in the library, but a board uses its own solder mask rule"
        ),
        "footprint.pad_paste_margin_board_rule" => format!(
            "{n} pad(s) have their own paste expansion; it is kept in the library, but a board uses its own paste rule"
        ),
        _ => {
            let on = face
                .map(|f| format!(" on their {f} face"))
                .unwrap_or_default();
            format!("{n} pad(s) have no paste opening{on}: their own paste expansion removes it")
        }
    };
    (message, detail)
}

/// The pad names an item stands for: a merged item's `pads`, else its
/// `pad`.
fn pads_of(d: &Value) -> Vec<Value> {
    match d.get("pads").and_then(Value::as_array) {
        Some(list) => list.clone(),
        None => d.get("pad").cloned().into_iter().collect(),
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
        assert_eq!(
            merged.message,
            "3 pad(s) have no paste opening: their own paste expansion removes it"
        );
        assert_eq!(merged.detail["pads"], json!(["1", "2", "3"]));
        assert_eq!(merged.detail["values_mm"], json!([-100.0, -9.0]));
        assert_eq!(merged.detail["footprint"], "SOIC8");
        assert_eq!(merged.detail["items"], 3);
        let summary: Vec<_> = r.entries().collect();
        assert!(summary.contains(&(
            "3 pad(s) have no paste opening: their own paste expansion removes it",
            3
        )));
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
        merge_pad_lines(&mut r, 0, None);
        let codes: Vec<&str> = r.items().iter().map(|i| i.code).collect();
        assert_eq!(
            codes,
            [
                "footprint.pad_mask_margin_board_rule",
                "footprint.pad_paste_margin_board_rule"
            ]
        );
        assert_eq!(r.items()[0].detail["pads"], json!(["A1", "A2"]));
        assert_eq!(r.items()[0].detail["values_mm"], json!([0.05]));
        assert_eq!(r.items()[0].stands_for(), 2);
    }

    /// A drilled pad's faces are judged apart: one line per face.
    #[test]
    fn faces_stay_apart() {
        let mut r = Report::default();
        for face in ["top", "bottom", "top"] {
            r.warn_detail(
                "pcb.pad_paste_removed",
                "x",
                json!({ "pad": "1", "expansion_mm": -1.0, "face": face }),
            );
        }
        merge_pad_lines(&mut r, 0, None);
        let faces: Vec<(&str, usize)> = (r.items().iter())
            .map(|i| (i.detail["face"].as_str().unwrap(), i.stands_for()))
            .collect();
        assert_eq!(faces, [("top", 2), ("bottom", 1)]);
    }
}
