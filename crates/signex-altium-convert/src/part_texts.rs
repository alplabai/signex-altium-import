//! The visible parameters of a placed part, drawn on the sheet as shown
//! parameter texts (#105, Signex `Symbol::field_texts`). Each takes the
//! place, turn, size and justification the designator and the value take
//! (`sheet_text::field`). Hidden parameters stay fields only. What Signex
//! cannot hold is reported per parameter. Rules: `docs/CONVERSION.md`,
//! "Text on a sheet".

use std::collections::HashMap;

use altium_format::sch::{Component, Text};
use signex_types::schematic::{SymbolFieldText, TextProp};
use uuid::Uuid;

use crate::refs::Params;
use crate::report::Report;

/// The shown texts of `comp`'s visible parameters. `drawn` is the text the
/// value took, `fields` the part's fields as the converter keeps them, and
/// `field` places a source text as the designator's is placed.
pub(crate) fn shown_texts(
    comp: &Component,
    params: &Params,
    drawn: Option<&Text>,
    fields: &HashMap<String, String>,
    field: impl Fn(&Text) -> TextProp,
    report: &mut Report,
) -> Vec<SymbolFieldText> {
    let owner = comp.designator.as_ref().map_or("", |d| d.text.as_str());
    let mut out = Vec::new();
    for p in &comp.parameters {
        let text = params
            .find(&p.text.text, Some(comp))
            .unwrap_or(&p.text.text);
        let is_drawn = drawn.is_some_and(|d| std::ptr::eq(d, &p.text));
        if p.text.hidden || is_drawn || crate::part_value::is_blank(text) {
            continue;
        }
        let detail = serde_json::json!({ "owner": owner, "parameter": p.name });
        if !fields.contains_key(&p.name) {
            // `Value` and `Comment` are not fields: the value text shows
            // them, and a text that resolves to nothing keeps no field.
            report.warn_detail(
                "sch.parameter_not_drawn",
                "visible parameter not drawn: the part keeps no field of that name to show",
                detail,
            );
            continue;
        }
        if p.mirrored {
            report.warn_detail(
                "sch.parameter_mirror_not_carried",
                "visible parameter drawn unmirrored: a Signex parameter text has no mirror",
                detail,
            );
        }
        out.push(SymbolFieldText {
            uuid: Uuid::new_v4(),
            name: p.name.clone(),
            // No record of ours carries a name-shown flag: the value alone
            // is drawn (docs/CONVERSION.md).
            show_name: false,
            text: field(&p.text),
        });
    }
    out
}
