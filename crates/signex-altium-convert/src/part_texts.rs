//! The visible parameters of a placed part, drawn on the sheet as shown
//! parameter texts (#105, Signex `Symbol::field_texts`). Each takes the
//! place, turn, size and justification the designator and the value take
//! (`sheet_text::field`). Hidden parameters stay fields only. A text is
//! drawn only where Signex would draw that parameter's own words; anything
//! else is reported per parameter. Rules: `docs/CONVERSION.md`, "Text on a
//! sheet".

use std::collections::{HashMap, HashSet};

use altium_format::sch::{Component, Text};
use signex_types::schematic::{SymbolFieldText, TextProp};
use uuid::Uuid;

use crate::refs::Params;
use crate::report::Report;

/// What the part shows for a built-in name: its value, footprint, datasheet
/// and designator, as the converter writes them on the Symbol. These are
/// the names Signex answers from the part itself, never from its fields
/// (`signex_types::part_fields::part_field_text`), compared in any case.
pub(crate) struct BuiltIn<'a> {
    pub value: &'a str,
    pub footprint: &'a str,
    pub datasheet: &'a str,
    pub designator: &'a str,
}

impl BuiltIn<'_> {
    /// The part's own text for `name` when it is a built-in name.
    fn text(&self, name: &str) -> Option<&str> {
        match name.to_ascii_lowercase().as_str() {
            "value" => Some(self.value),
            "footprint" => Some(self.footprint),
            "datasheet" => Some(self.datasheet),
            "designator" | "reference" => Some(self.designator),
            _ => None,
        }
    }
}

/// The field `name` names: the exact key first, else one in any ASCII case,
/// the first by byte order, so the answer never depends on the map's order.
fn field_of<'a>(
    fields: &'a HashMap<String, String>,
    name: &str,
) -> Option<(&'a String, &'a String)> {
    fields.get_key_value(name).or_else(|| {
        (fields.iter())
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .min_by(|a, b| a.0.cmp(b.0))
    })
}

/// Report a visible parameter that is not drawn, and why.
fn not_drawn(report: &mut Report, owner: &str, parameter: &str, why: &str) {
    report.warn_detail(
        "sch.parameter_not_drawn",
        format!("visible parameter not drawn: {why}"),
        serde_json::json!({ "owner": owner, "parameter": parameter }),
    );
}

/// What a part already holds before its parameter texts are drawn.
pub(crate) struct Kept<'a> {
    /// The text the value took.
    pub drawn: Option<&'a Text>,
    /// The part's fields as the converter keeps them.
    pub fields: &'a HashMap<String, String>,
    /// What the part itself shows.
    pub built_in: &'a BuiltIn<'a>,
}

/// The shown texts of `comp`'s visible parameters, past what `holds` keeps.
/// `field` places a source text as the designator's is placed, and `style`
/// reports what a drawn text's font loses (#106).
pub(crate) fn shown_texts(
    comp: &Component,
    params: &Params,
    holds: &Kept<'_>,
    field: impl Fn(&Text) -> TextProp,
    style: impl Fn(&Text, &str, &mut Report),
    report: &mut Report,
) -> Vec<SymbolFieldText> {
    let Kept {
        drawn,
        fields,
        built_in,
    } = *holds;
    let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
    let mut shown: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for p in &comp.parameters {
        let is_drawn = drawn.is_some_and(|d| std::ptr::eq(d, &p.text));
        if p.text.hidden || is_drawn {
            continue;
        }
        let Some(own) = params.find(&p.text.text, Some(comp)) else {
            not_drawn(report, owner, &p.name, "its reference resolves to nothing");
            continue;
        };
        if crate::part_value::is_blank(own) {
            continue;
        }
        // The field it shows, by its stored key. `Value` is never a field
        // (the value text shows it); `Comment` is one only when it differs
        // from the value.
        let Some((key, kept)) = field_of(fields, &p.name) else {
            let why = "the part keeps no field of that name to show";
            not_drawn(report, owner, &p.name, why);
            continue;
        };
        // Signex draws a built-in name from the part, not from the field.
        if built_in.text(key).is_some_and(|own| own != kept.as_str()) {
            let why = "Signex shows the part's own text for that name";
            not_drawn(report, owner, &p.name, why);
            continue;
        }
        if kept.as_str() != own {
            let why = "the part's field of that name holds other words";
            not_drawn(report, owner, &p.name, why);
            continue;
        }
        if !shown.insert(key.clone()) {
            let why = "Signex shows one text per parameter name";
            not_drawn(report, owner, &p.name, why);
            continue;
        }
        if p.mirrored {
            report.warn_detail(
                "sch.parameter_mirror_not_carried",
                "visible parameter drawn unmirrored: a Signex parameter text has no mirror",
                serde_json::json!({ "owner": owner, "parameter": p.name }),
            );
        }
        style(&p.text, &p.name, report);
        out.push(SymbolFieldText {
            // Sheet ids are fresh on each import, as for every sheet object.
            uuid: Uuid::new_v4(),
            name: key.clone(),
            // No record of ours carries a name-shown flag: the value alone
            // is drawn (docs/CONVERSION.md).
            show_name: false,
            text: field(&p.text),
        });
    }
    out
}
