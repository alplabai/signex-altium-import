//! A board component's designator, as the footprint and the rule scopes
//! both read it.

use altium_format::pcb::{self as apcb, PcbDoc};

/// The designator of component `index` of `doc`: its `SOURCEDESIGNATOR`,
/// else its designator text, else empty.
pub(crate) fn designator(doc: &PcbDoc, index: u16) -> String {
    let non_empty = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let Some(c) = doc.components.get(usize::from(index)) else {
        return String::new();
    };
    non_empty(c.params.str("SOURCEDESIGNATOR"))
        .or_else(|| {
            (doc.primitives.texts.iter())
                .filter(|t: &&apcb::Text| t.common.component == Some(index))
                .find(|t| t.is_designator)
                .and_then(|t| non_empty(t.text.as_str()))
        })
        .unwrap_or_default()
}
