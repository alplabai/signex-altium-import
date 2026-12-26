//! The value of a placed part, and the text that shows it. Signex draws one
//! text beside the designator, the value, so the source's visible one of
//! `Value` and `Comment` decides. Rules: `docs/CONVERSION.md`, "Text on a
//! sheet".

use std::collections::{HashMap, HashSet};

use altium_format::sch::{Component, Parameter, SchDoc, Text};

use crate::refs::Params;
use crate::report::Report;
use crate::sch::SchOptions;

pub(crate) struct PartValue<'a> {
    pub value: String,
    /// The source text the value is drawn in place of.
    pub text: Option<&'a Text>,
    /// The resolved `Comment`.
    pub comment: Option<String>,
    /// The unit's own `Value` when the part has another value.
    pub replaced: Option<String>,
}

/// The value of one part, the same for all its units.
#[derive(Debug, Clone)]
struct Choice {
    value: String,
    from_comment: bool,
}

/// A part on the sheets: its designator and library reference.
type PartKey = (String, String);

/// The value of each part that has several units on the sheets.
#[derive(Debug, Clone, Default)]
pub struct PartValues(HashMap<PartKey, Choice>);

pub(crate) fn key(comp: &Component) -> Option<PartKey> {
    let designator = comp.designator.as_ref()?.text.trim();
    // `U?` is a part that has no number yet, not one part.
    let one = comp.part_count > 1 && !designator.is_empty() && !designator.contains('?');
    one.then(|| (designator.to_string(), comp.lib_reference.clone()))
}

/// The values of the parts of `docs` with several units, so that each unit
/// gets the same one. `opts` gives the project's parameters.
pub fn part_values<'a>(
    docs: impl IntoIterator<Item = &'a SchDoc>,
    opts: &SchOptions,
) -> PartValues {
    let mut units: HashMap<PartKey, Vec<(i32, Seen)>> = HashMap::new();
    for doc in docs {
        let params = Params::new(doc, opts);
        for comp in &doc.components {
            if let Some(key) = key(comp) {
                let unit = (comp.current_part_id, Seen::of(comp, &params));
                units.entry(key).or_default().push(unit);
            }
        }
    }
    let choices = units.into_iter().filter_map(|(key, mut units)| {
        // Two of one unit are two parts with one designator.
        let ids: HashSet<i32> = units.iter().map(|(id, _)| *id).collect();
        if units.len() < 2 || ids.len() != units.len() {
            return None;
        }
        units.sort_by_key(|(id, _)| *id);
        let units: Vec<Seen> = units.into_iter().map(|(_, seen)| seen).collect();
        Some((key, choose(&units)))
    });
    PartValues(choices.collect())
}

fn find<'a>(comp: &'a Component, name: &str) -> Option<&'a Parameter> {
    comp.parameters
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
}

fn is_blank(text: &str) -> bool {
    text.is_empty() || text == "*"
}

/// The two texts of one unit, resolved.
struct Seen {
    value: Option<String>,
    comment: Option<String>,
    value_shown: bool,
    comment_shown: bool,
    /// Whether `comment` is not a reference that nothing answers.
    comment_resolved: bool,
}

impl Seen {
    fn of(comp: &Component, params: &Params) -> Self {
        let read = |name: &str| {
            let p = find(comp, name)?;
            // The part's value: its `Value` is its own only (#100).
            let found = params.find_value(&p.text.text, comp);
            let text = found.unwrap_or(&p.text.text).to_string();
            let shown = !p.text.hidden && !is_blank(&text);
            Some((text, shown, found.is_some()))
        };
        // A Comment of `=Value` that nothing answers counts as blank.
        let unset_text = |p: &Parameter| params.comment_unset(&p.text.text, comp);
        let unset = find(comp, "Comment").is_some_and(unset_text);
        let (value, comment) = (read("Value"), read("Comment").filter(|_| !unset));
        Self {
            value_shown: value.as_ref().is_some_and(|v| v.1),
            comment_shown: comment.as_ref().is_some_and(|c| c.1),
            comment_resolved: comment.as_ref().is_some_and(|c| c.2),
            value: value.map(|v| v.0),
            comment: comment.map(|c| c.0),
        }
    }

    /// Its `Value`, unless that says nothing.
    fn own(&self) -> Option<&String> {
        self.value.as_ref().filter(|v| !is_blank(v))
    }
}

/// The value of a part with these units: what a visible `Value` says, else a
/// visible `Comment`, else a hidden `Value`, else a hidden `Comment`.
fn choose(units: &[Seen]) -> Choice {
    let has_value = units.iter().any(|u| u.own().is_some());
    let mut comments = units.iter().filter(|u| u.comment_shown);
    // A `Comment` that names no parameter is no value to replace one with.
    let comment = comments.find(|u| u.comment_resolved || !has_value);
    if let Some(u) = comment
        && !units.iter().any(|u| u.value_shown)
    {
        return Choice {
            value: u.comment.clone().unwrap_or_default(),
            from_comment: true,
        };
    }
    let shown = units.iter().filter(|u| u.value_shown);
    let mut values = shown.filter_map(|u| u.own());
    let value = values
        .next()
        .or_else(|| units.iter().find_map(|u| u.own()))
        .or_else(|| units.iter().find_map(|u| u.value.as_ref()))
        .or_else(|| units.iter().find_map(|u| u.comment.as_ref()));
    Choice {
        value: value.cloned().unwrap_or_default(),
        from_comment: false,
    }
}

impl<'a> PartValue<'a> {
    pub(crate) fn of(
        comp: &'a Component,
        params: &Params,
        parts: &PartValues,
        report: &mut Report,
    ) -> Self {
        let (value, comment) = (find(comp, "Value"), find(comp, "Comment"));
        if let Some(p) = value {
            // For the report of a reference that nothing answers.
            params.resolve(&p.text.text, Some(comp), report);
        }
        if let Some(p) = comment {
            if params.comment_unset(&p.text.text, comp) {
                Params::report_comment_unset(comp, report);
            } else {
                params.resolve(&p.text.text, Some(comp), report);
            }
        }
        let seen = Seen::of(comp, params);
        let part = key(comp).and_then(|key| parts.0.get(&key).cloned());
        let Choice {
            value: chosen,
            from_comment,
        } = part.unwrap_or_else(|| choose(std::slice::from_ref(&seen)));
        let text = if from_comment {
            comment.or(value)
        } else {
            value.or(comment)
        };
        let replaced = seen.own().filter(|v| **v != chosen).cloned();
        if let Some(old) = &replaced {
            let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
            let (code, message) = if from_comment {
                (
                    "sch.value_from_comment",
                    "visible Comment differs from the hidden Value; the part's value is the Comment, the hidden one is in field SourceValue",
                )
            } else {
                (
                    "sch.unit_value_replaced",
                    "a unit's Value differs from the other units'; all have the part's value, the unit's own is in field SourceValue",
                )
            };
            report.warn_detail(
                code,
                message,
                serde_json::json!({ "owner": owner, "value": chosen, "hidden": old }),
            );
        }
        let text = text.map(|p| &p.text);
        // The value is drawn in place of the unit's own visible `Comment`.
        let covers_comment = seen.comment_shown
            && comment.is_some_and(|c| text.is_some_and(|t| std::ptr::eq(t, &c.text)));
        // Or the unit, taken alone, would have its `Comment` for a value.
        let alone = choose(std::slice::from_ref(&seen)).value;
        let is_value = !is_blank(&alone)
            && seen.comment.as_ref() == Some(&alone)
            && seen.own() != Some(&alone);
        let own = seen.comment.as_ref().filter(|c| **c != chosen);
        if let Some(own) = own.filter(|_| covers_comment || is_value) {
            let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
            report.warn_detail(
                "sch.unit_value_replaced",
                "a unit's Comment, its value without the other units, differs from the part's value; the unit's own is in field Comment",
                serde_json::json!({ "owner": owner, "value": chosen, "comment": own }),
            );
        }
        Self {
            value: chosen,
            text,
            comment: seen.comment,
            replaced,
        }
    }
}

/// Keep `value` in the field `SourceValue`, or in the first free
/// `SourceValue_2`, `SourceValue_3` when the part has a field of that name.
pub(crate) fn keep_source_value(fields: &mut HashMap<String, String>, value: String) {
    let mut name = "SourceValue".to_string();
    for number in 2.. {
        let mut same = fields
            .iter()
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case(&name));
        match same.next() {
            None => break,
            Some((_, v)) if *v == value => return,
            Some(_) => name = format!("SourceValue_{number}"),
        }
    }
    fields.insert(name, value);
}

/// Signex draws no field but the designator and the value. Report the other
/// texts the source shows on the part; `drawn` is the one the value took.
pub(crate) fn report_undrawn(
    comp: &Component,
    params: &Params,
    drawn: Option<&Text>,
    report: &mut Report,
) {
    for p in &comp.parameters {
        let text = params
            .find(&p.text.text, Some(comp))
            .unwrap_or(&p.text.text);
        let is_drawn = drawn.is_some_and(|d| std::ptr::eq(d, &p.text));
        if p.text.hidden || is_drawn || is_blank(text) {
            continue;
        }
        let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
        report.warn_detail(
            "sch.parameter_not_drawn",
            "visible parameter kept as a field, not drawn: Signex shows only the designator and the value of a part",
            serde_json::json!({ "owner": owner, "parameter": p.name }),
        );
    }
}
