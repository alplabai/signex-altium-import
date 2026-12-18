//! The value of a placed part, and the text that shows it. Signex draws one
//! text beside the designator, the value, so the source's visible one of
//! `Value` and `Comment` decides. Rules: `docs/CONVERSION.md`, "Text on a
//! sheet".

use altium_format::sch::{Component, Parameter, Text};

use crate::refs::Params;
use crate::report::Report;

pub(crate) struct PartValue<'a> {
    pub value: String,
    /// The source text the value is drawn in place of.
    pub text: Option<&'a Text>,
    /// The resolved `Comment`.
    pub comment: Option<String>,
    /// A hidden `Value` that the visible `Comment` replaced.
    pub replaced: Option<String>,
}

fn find<'a>(comp: &'a Component, name: &str) -> Option<&'a Parameter> {
    comp.parameters
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
}

fn is_blank(text: &str) -> bool {
    text.is_empty() || text == "*"
}

impl<'a> PartValue<'a> {
    pub(crate) fn of(comp: &'a Component, params: &Params, report: &mut Report) -> Self {
        let value = find(comp, "Value");
        let comment = find(comp, "Comment");
        let mut resolve =
            |p: Option<&Parameter>| p.map(|p| params.resolve(&p.text.text, Some(comp), report));
        let (v, c) = (resolve(value), resolve(comment));
        let shown = |p: Option<&Parameter>, text: &Option<String>| {
            p.is_some_and(|p| !p.text.hidden) && text.as_deref().is_some_and(|t| !is_blank(t))
        };
        // A `Comment` that names no parameter is no value to replace one with.
        let resolved = comment.is_some_and(|p| params.find(&p.text.text, Some(comp)).is_some());
        let old = v.as_deref().filter(|v| !is_blank(v));
        let comment_wins = shown(comment, &c) && !shown(value, &v) && (resolved || old.is_none());
        if !comment_wins {
            return Self {
                value: v.or_else(|| c.clone()).unwrap_or_default(),
                text: value.or(comment).map(|p| &p.text),
                comment: c,
                replaced: None,
            };
        }
        let replaced = old.filter(|old| Some(*old) != c.as_deref());
        if let (Some(old), Some(new)) = (replaced, &c) {
            let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
            report.warn_detail(
                "sch.value_from_comment",
                "visible Comment differs from the hidden Value; the part's value is the Comment, the hidden one is in field SourceValue",
                serde_json::json!({ "owner": owner, "value": new, "hidden": old }),
            );
        }
        Self {
            value: c.clone().unwrap_or_default(),
            text: comment.map(|p| &p.text),
            replaced: replaced.map(str::to_string),
            comment: c,
        }
    }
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
