//! A board component's designator, as the footprint and the rule scopes
//! both read it.

use altium_format::pcb::{self as apcb, PcbDoc};

/// The designator of component `c`, whose first designator text is
/// `text`: its `SOURCEDESIGNATOR`, else that text, else empty.
fn designator_of(c: &apcb::Component, text: Option<&str>) -> String {
    let non_empty = |s: &str| (!s.is_empty()).then(|| s.to_string());
    (non_empty(c.params.str("SOURCEDESIGNATOR")))
        .or_else(|| text.and_then(non_empty))
        .unwrap_or_default()
}

/// The designator of component `index` of `doc`.
pub(crate) fn designator(doc: &PcbDoc, index: u16) -> String {
    let Some(c) = doc.components.get(usize::from(index)) else {
        return String::new();
    };
    let text = (doc.primitives.texts.iter())
        .find(|t| t.common.component == Some(index) && t.is_designator)
        .map(|t| t.text.as_str());
    designator_of(c, text)
}

/// The designator of every component of `doc`, by index, reading the
/// texts once.
pub(crate) fn designators(doc: &PcbDoc) -> Vec<String> {
    let mut first: Vec<Option<&str>> = vec![None; doc.components.len()];
    for t in doc.primitives.texts.iter().filter(|t| t.is_designator) {
        let Some(c) = t.common.component else {
            continue;
        };
        let slot = first.get_mut(usize::from(c));
        if let Some(slot) = slot
            && slot.is_none()
        {
            *slot = Some(t.text.as_str());
        }
    }
    (doc.components.iter().zip(first))
        .map(|(c, text)| designator_of(c, text))
        .collect()
}
