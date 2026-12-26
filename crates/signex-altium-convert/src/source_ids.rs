//! Ids derived from the source's own ids: a re-import of the same
//! document gives the same Signex ids for its footprints, symbols and
//! child sheets. Each id is a v5 uuid of the document's key (its path in
//! the project, or its file name when it is opened alone) and the item's
//! source id; an item with no source id, or one already used in the
//! document, takes its record index instead, and the document reports how
//! many did once. Renaming or moving a document gives new ids.

use std::collections::HashSet;

use uuid::Uuid;

use crate::report::Report;

/// Namespace of the ids derived from source documents.
const NAMESPACE: Uuid = Uuid::from_u128(0x3f6a_c1d2_7b84_4e19_a5c0_5d2e_8b71_f4a9);

/// The key of a document: its path relative to the project, `/`-separated
/// and lower case (the source tool's file names are not case-sensitive),
/// or its file name for a document opened alone. Normalised lexically:
/// `a/./b`, `a//b` and `a/x/../b` are all `a/b`.
pub fn document_key(path: &str) -> String {
    let path = path.replace('\\', "/").to_lowercase();
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                // Above the project's own folder stays as written.
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    // An absolute path keeps its leading `/`: `/abs/x` is not `abs/x`.
    let root = if path.starts_with('/') { "/" } else { "" };
    format!("{root}{}", parts.join("/"))
}

/// The ids of one kind of item in one document: `footprint`, `free pad`,
/// `symbol`, `power port` or `sheet` (a child sheet).
pub struct SourceIds {
    document: Uuid,
    kind: &'static str,
    seen: HashSet<String>,
    fallbacks: usize,
}

impl SourceIds {
    pub fn new(document: &str, kind: &'static str) -> Self {
        let key = format!("document\n{}", document_key(document));
        Self {
            document: Uuid::new_v5(&NAMESPACE, key.as_bytes()),
            kind,
            seen: HashSet::new(),
            fallbacks: 0,
        }
    }

    /// The id of the item at record `index` whose source id is `source`
    /// (with `part`, the unit of a multi-unit part, so units stay apart).
    pub fn id(&mut self, source: &str, part: &str, index: usize) -> Uuid {
        let source = source.trim();
        let key = format!("{}\n{source}\n{part}", self.kind);
        if !source.is_empty() && self.seen.insert(key.clone()) {
            return Uuid::new_v5(&self.document, key.as_bytes());
        }
        self.fallbacks += 1;
        let key = format!("{}\n#{index}", self.kind);
        Uuid::new_v5(&self.document, key.as_bytes())
    }

    /// The id of an item the source gives no id to at all (a power port's
    /// symbol): its record index, not counted as a fallback.
    pub fn indexed(&self, index: usize) -> Uuid {
        let key = format!("{}\n@{index}", self.kind);
        Uuid::new_v5(&self.document, key.as_bytes())
    }

    /// One line, when any item had no source id of its own to key by.
    pub fn report(&self, code: &'static str, what: &str, report: &mut Report) {
        if self.fallbacks == 0 {
            return;
        }
        let n = self.fallbacks;
        report.warn_detail(
            code,
            format!(
                "{n} {what}(s) with no source id of their own, or one repeated, take their id from their place in the file; it changes if that order does"
            ),
            serde_json::json!({ "kind": self.kind, "count": n }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_key_is_normalised_lexically() {
        let want = "a/b.schdoc";
        for path in [
            "a/b.SchDoc",
            "./a/b.SchDoc",
            "a/./b.SchDoc",
            "a//b.SchDoc",
            "a/x/../b.SchDoc",
            "a\\b.SchDoc",
        ] {
            assert_eq!(document_key(path), want, "{path}");
        }
        assert_eq!(document_key("../shared/c.SchDoc"), "../shared/c.schdoc");
        assert_eq!(document_key("/abs/x.SchDoc"), "/abs/x.schdoc");
        assert_ne!(document_key("/abs/x.SchDoc"), document_key("abs/x.SchDoc"));
    }

    #[test]
    fn the_same_document_and_source_id_give_the_same_id() {
        let a = SourceIds::new("Sheets/Main.SchDoc", "symbol").id("ABCDEFGH", "1", 0);
        let b = SourceIds::new("sheets\\main.schdoc", "symbol").id("ABCDEFGH", "1", 5);
        assert_eq!(
            a, b,
            "key by path (any case or separator), not record index"
        );
        let other = SourceIds::new("Other.SchDoc", "symbol").id("ABCDEFGH", "1", 0);
        assert_ne!(a, other);
        let unit2 = SourceIds::new("Sheets/Main.SchDoc", "symbol").id("ABCDEFGH", "2", 0);
        assert_ne!(a, unit2);
    }

    #[test]
    fn empty_or_repeated_ids_fall_back_and_are_counted_once() {
        let mut ids = SourceIds::new("b.PcbDoc", "footprint");
        let first = ids.id("SAME", "", 0);
        let again = ids.id("SAME", "", 1);
        let empty = ids.id(" ", "", 2);
        assert_ne!(first, again);
        assert_ne!(again, empty);
        let mut report = Report::default();
        ids.report("pcb.source_id_fallback", "footprint", &mut report);
        let items = report.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail["count"], 2);
        // Stable too: the same order gives the same fallback ids.
        let mut twice = SourceIds::new("b.PcbDoc", "footprint");
        twice.id("SAME", "", 0);
        assert_eq!(twice.id("SAME", "", 1), again);
    }
}
