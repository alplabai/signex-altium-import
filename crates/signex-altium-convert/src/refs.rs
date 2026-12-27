//! Parameter references: a text `=Name` or `="Name With Spaces"` stands for
//! the parameter of that name, case ignored.

use std::borrow::Cow;
use std::collections::HashMap;

use altium_format::sch::{Component, SchDoc, Shape, Text};

use crate::report::Report;
use crate::sch::SchOptions;

/// References followed before a chain counts as circular.
const MAX_HOPS: usize = 8;

/// The parameter name `text` refers to, `None` for literal text.
pub(crate) fn name_of(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('=')?.trim();
    let name = rest
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .unwrap_or(rest)
        .trim();
    // `=== Heading ===` is a heading, not a reference.
    (!name.is_empty() && !name.starts_with('=')).then_some(name)
}

/// `text` with its reference followed, through parameters that are references
/// themselves. `None` when a name is missing or the chain does not end.
fn follow<'a>(text: &'a str, find: impl Fn(&str) -> Option<&'a str>) -> Option<&'a str> {
    let mut text = text;
    for _ in 0..=MAX_HOPS {
        match name_of(text) {
            Some(name) => text = find(name)?,
            None => return Some(text),
        }
    }
    None
}

/// Whether `text` is a reference whose chain ends on the name `Value`, case
/// ignored, and nothing answers it: the source's "no value yet" Comment.
fn value_unset<'a>(text: &'a str, find: impl Fn(&str) -> Option<&'a str>) -> bool {
    let mut text = text;
    for _ in 0..=MAX_HOPS {
        let Some(name) = name_of(text) else {
            return false;
        };
        match find(name) {
            Some(next) => text = next,
            None => return name.eq_ignore_ascii_case("Value"),
        }
    }
    false
}

/// Report a Comment that is the "no value yet" marker; `noun` names what
/// has no Value.
fn report_value_unset(code: &'static str, noun: &str, owner: &str, report: &mut Report) {
    report.warn_detail(
        code,
        format!("Comment is =Value and the {noun} has no Value; its value is left empty"),
        serde_json::json!({ "owner": owner }),
    );
}

/// Owners a merged "no value yet" line names before "and N more".
const NAMED_OWNERS: usize = 8;

/// Merge the "no value yet" lines of `code` after the first `from` items
/// into one per file (#100), naming the owners; `noun` / `nouns` name
/// what has no Value. The units of one multi-unit part (the same detail
/// `part`) are named and counted once. The detail lists every owner (`owners`;
/// `owner` too for one), each line's `sources` and `ids` where the site
/// scoped them (a library's symbols), and `items` counts the lines.
pub(crate) fn merge_value_unset(
    report: &mut Report,
    from: usize,
    code: &'static str,
    noun: &str,
    nouns: &str,
) {
    report.collapse(
        from,
        code,
        |_| Some(String::new()),
        |group| {
            // Lines of one multi-unit part (the same detail `part`) are one
            // owner; every other line is an owner of its own, so two `U?`
            // parts, or two parts that share a designator by mistake, stay
            // two.
            let mut owners: Vec<String> = Vec::new();
            let mut parts_seen: Vec<&serde_json::Value> = Vec::new();
            for i in group {
                if let Some(part) = i.detail.get("part") {
                    if parts_seen.contains(&part) {
                        continue;
                    }
                    parts_seen.push(part);
                }
                owners.push(match i.detail["owner"].as_str().map(str::trim) {
                    Some(o) if !o.is_empty() => o.to_string(),
                    _ => "(unnamed)".to_string(),
                });
            }
            let sources: Vec<&str> = (group.iter())
                .map(|i| i.source.as_str())
                .filter(|s| !s.is_empty())
                .collect();
            let ids: Vec<&str> = group.iter().filter_map(|i| i.id.as_deref()).collect();
            let shown = owners[..owners.len().min(NAMED_OWNERS)].join(", ");
            let more = owners.len().saturating_sub(NAMED_OWNERS);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            let message = if let [one] = owners.as_slice() {
                format!(
                    "1 {noun} has no value yet (Comment is =Value and the {noun} has no Value; its value is left empty): {one}"
                )
            } else {
                format!(
                    "{} {nouns} have no value yet (Comment is =Value and no Value parameter; their values are left empty): {shown}{more}",
                    owners.len()
                )
            };
            let mut detail = serde_json::json!({ "owners": owners });
            if let [one] = owners.as_slice() {
                detail["owner"] = one.as_str().into();
            }
            if !sources.is_empty() {
                detail["sources"] = serde_json::json!(sources);
            }
            if !ids.is_empty() {
                detail["ids"] = serde_json::json!(ids);
            }
            (message, detail)
        },
    );
}

/// Whether the Comment `text` of a library component is the "no value yet"
/// marker; if so, it is reported under `symbol.comment_value_unset`.
pub(crate) fn comment_unset_in_library(text: &str, comp: &Component, report: &mut Report) -> bool {
    let unset = value_unset(text, |name| own(comp, name));
    if unset {
        let owner = &comp.lib_reference;
        report_value_unset("symbol.comment_value_unset", "symbol", owner, report);
    }
    unset
}

fn report_unresolved(code: &'static str, text: &str, owner: &str, report: &mut Report) {
    report.warn_detail(
        code,
        format!("parameter reference {text} not resolved; kept as text"),
        serde_json::json!({ "reference": text, "owner": owner }),
    );
}

/// A component's own parameters, by name.
fn own<'a>(comp: &'a Component, name: &str) -> Option<&'a str> {
    comp.parameters
        .iter()
        .find(|p| p.name.trim().eq_ignore_ascii_case(name))
        .map(|p| p.text.text.as_str())
}

/// A component's own parameter, else its description for the name
/// `Description` (#100: the format's built-in after the parameters).
fn own_or_description<'a>(comp: &'a Component, name: &str) -> Option<&'a str> {
    own(comp, name).or_else(|| {
        let d = comp.description.trim();
        (name.eq_ignore_ascii_case("Description") && !d.is_empty()).then_some(d)
    })
}

/// `text` of a library component, resolved against its own parameters. An
/// unresolved reference is reported under `code` and stays as it is.
pub(crate) fn resolve_in_library(
    text: &str,
    comp: &Component,
    code: &'static str,
    report: &mut Report,
) -> String {
    match follow(text, |name| own_or_description(comp, name)) {
        Some(found) => found.to_string(),
        None => {
            report_unresolved(code, text, &comp.lib_reference, report);
            text.to_string()
        }
    }
}

/// Sheet parameters over project parameters.
pub(crate) struct Params {
    map: HashMap<String, String>,
}

impl Params {
    pub(crate) fn new(doc: &SchDoc, opts: &SchOptions) -> Self {
        let mut map = HashMap::new();
        for (k, v) in &opts.project_parameters {
            map.insert(k.trim().to_ascii_lowercase(), v.clone());
        }
        for p in &doc.parameters {
            let v = p.text.text.trim();
            if !v.is_empty() && v != "*" {
                map.insert(p.name.trim().to_ascii_lowercase(), v.to_string());
            }
        }
        Self { map }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.map.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    /// What `name` names for `comp` (#100): its own parameter, then its
    /// description for `Description`, then these. For the part's value
    /// (`value`), a component's `Value` is only its own: a sheet or project
    /// `Value` does not answer it, as the format's compiled value does not.
    /// The component's other texts (fields, drawn labels) still read them.
    fn lookup<'a>(
        &'a self,
        comp: Option<&'a Component>,
        name: &str,
        value: bool,
    ) -> Option<&'a str> {
        if let Some(c) = comp {
            if let Some(found) = own_or_description(c, name) {
                return Some(found);
            }
            if value && name.eq_ignore_ascii_case("Value") {
                return None;
            }
        }
        self.get(name)
    }

    /// `text` resolved for `comp` as [`Params::lookup`] says for a text it
    /// shows; `None` for a reference nothing answers.
    pub(crate) fn find<'a>(
        &'a self,
        text: &'a str,
        comp: Option<&'a Component>,
    ) -> Option<&'a str> {
        follow(text, |name| self.lookup(comp, name, false))
    }

    /// As [`Params::find`], for what decides the part's value (its `Value`
    /// and `Comment`): `Value` is the component's own only.
    pub(crate) fn find_value<'a>(&'a self, text: &'a str, comp: &'a Component) -> Option<&'a str> {
        follow(text, |name| self.lookup(Some(comp), name, true))
    }

    /// Whether the Comment `text` of `comp` is the "no value yet" marker,
    /// looked up as [`Params::find_value`] does.
    pub(crate) fn comment_unset(&self, text: &str, comp: &Component) -> bool {
        value_unset(text, |name| self.lookup(Some(comp), name, true))
    }

    /// Report the Comment of `comp` as the "no value yet" marker.
    pub(crate) fn report_comment_unset(comp: &Component, report: &mut Report) {
        let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
        report_value_unset("sch.comment_value_unset", "part", owner, report);
        // A unit of a multi-unit part names the part (the crate's one-part
        // rule, `part_value::key`), so its units merge into one owner.
        if let Some((designator, library)) = crate::part_value::key(comp) {
            report.tag_since(
                report.items().len() - 1,
                "part",
                serde_json::json!([designator, library]),
            );
        }
    }

    /// As [`Params::find`]; an unresolved reference is reported and stays as
    /// it is.
    pub(crate) fn resolve(
        &self,
        text: &str,
        comp: Option<&Component>,
        report: &mut Report,
    ) -> String {
        match self.find(text, comp) {
            Some(found) => found.to_string(),
            None => {
                let owner = comp
                    .and_then(|c| c.designator.as_ref())
                    .map_or("", |d| d.text.as_str());
                report_unresolved("sch.reference_unresolved", text, owner, report);
                text.to_string()
            }
        }
    }
}

/// `shape` with the text it shows passed through `resolve`.
pub(crate) fn resolve_shape<'a>(
    shape: &'a Shape,
    mut resolve: impl FnMut(&str) -> String,
) -> Cow<'a, Shape> {
    match shape {
        Shape::Label(t) if name_of(&t.text).is_some() => Cow::Owned(Shape::Label(Text {
            text: resolve(&t.text),
            ..t.clone()
        })),
        Shape::TextFrame {
            a,
            b,
            text,
            filled,
            font_id,
        } if name_of(text).is_some() => Cow::Owned(Shape::TextFrame {
            a: *a,
            b: *b,
            text: resolve(text),
            filled: *filled,
            font_id: *font_id,
        }),
        _ => Cow::Borrowed(shape),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_quoted_names() {
        assert_eq!(name_of("=Value"), Some("Value"));
        assert_eq!(name_of("= Value "), Some("Value"));
        assert_eq!(name_of("=\"Part Number\""), Some("Part Number"));
        assert_eq!(name_of("10k"), None);
        assert_eq!(name_of("="), None);
        assert_eq!(name_of("=\"\""), None);
        assert_eq!(name_of("== Notes =="), None);
    }

    #[test]
    fn a_chain_is_followed_and_a_circle_is_not() {
        let find = |name: &str| match name {
            "A" => Some("=\"B C\""),
            "B C" => Some("end"),
            "Loop" => Some("=Loop"),
            _ => None,
        };
        assert_eq!(follow("=A", find), Some("end"));
        assert_eq!(follow("=Loop", find), None);
        assert_eq!(follow("=Missing", find), None);
        assert_eq!(follow("literal", find), Some("literal"));
    }

    #[test]
    fn a_chain_to_a_missing_value_is_the_no_value_marker() {
        let find = |name: &str| match name {
            "Alias" => Some("=Value"),
            "Loop" => Some("=Loop"),
            _ => None,
        };
        for text in ["=Value", "=value", "= Value ", "=\"Value\"", "=Alias"] {
            assert!(value_unset(text, find), "{text}");
        }
        for text in ["=Valu", "=Loop", "Value", "4k7"] {
            assert!(!value_unset(text, find), "{text}");
        }
        assert!(!value_unset("=Value", |_| Some("")));
    }
}
