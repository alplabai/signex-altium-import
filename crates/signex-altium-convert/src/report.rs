//! Conversion diagnostics: coded items, grouped by message for the legacy
//! single-file summary and kept per item for the library report.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Value, json};

use crate::codes;

/// What a diagnostic cost, in the library converter contract's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Nothing lost.
    Info,
    /// Written, with a documented approximation.
    Approximated,
    /// Written, but part of it was not.
    Dropped,
    /// The item was not written at all.
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Approximated => "approximated",
            Severity::Dropped => "dropped",
            Severity::Error => "error",
        }
    }
}

/// What a report item is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Symbol,
    Footprint,
    Part,
    Model,
    Row,
    Library,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Symbol => "symbol",
            ItemKind::Footprint => "footprint",
            ItemKind::Part => "part",
            ItemKind::Model => "model",
            ItemKind::Row => "row",
            ItemKind::Library => "library",
        }
    }

    /// The kind a code's `<area>` implies; board and sheet items count as
    /// `library` (they have no library-contract kind).
    fn of_code(code: &str) -> Self {
        match code.split('.').next() {
            Some("symbol") => ItemKind::Symbol,
            Some("footprint" | "pad") => ItemKind::Footprint,
            Some("part") => ItemKind::Part,
            Some("row") => ItemKind::Row,
            Some("model") => ItemKind::Model,
            _ => ItemKind::Library,
        }
    }
}

/// One thing a conversion could not carry over exactly.
#[derive(Debug, Clone)]
pub struct Item {
    pub kind: ItemKind,
    /// The item's name in the source (`<library>:<item>` where it has one);
    /// empty when the site does not know it.
    pub source: String,
    /// The Signex id written for it, `None` if not written.
    pub id: Option<String>,
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub detail: Value,
}

impl Item {
    /// The number of source items this line stands for: its detail
    /// `items` (a merged line, #91), else 1.
    pub fn stands_for(&self) -> usize {
        (self.detail.get("items"))
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(1)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "source": self.source,
            "id": self.id,
            "code": self.code,
            "severity": self.severity.as_str(),
            "message": self.message,
            "detail": self.detail,
        })
    }
}

/// Things a conversion could not carry over exactly. `entries` groups them
/// by message so a board with 4000 rotated pads reports one line, not 4000.
#[derive(Debug, Clone, Default)]
pub struct Report {
    items: Vec<Item>,
    scope: String,
    scope_id: Option<String>,
}

impl Report {
    /// Record an approximation or loss under a catalogued code
    /// (`docs/CONVERSION.md`, "Report codes").
    pub fn warn(&mut self, code: &'static str, message: impl Into<String>) {
        self.warn_detail(code, message, Value::Null);
    }

    /// As [`Report::warn`], with the code's specifics.
    pub fn warn_detail(&mut self, code: &'static str, message: impl Into<String>, detail: Value) {
        self.items.push(Item {
            kind: ItemKind::of_code(code),
            source: self.scope.clone(),
            id: self.scope_id.clone(),
            code,
            severity: codes::severity(code),
            message: message.into(),
            detail,
        });
    }

    /// Push a fully formed item (library-level errors, per-item reports).
    pub fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    /// Name the source item later warnings belong to (empty to clear).
    pub fn set_scope(&mut self, source: impl Into<String>) {
        self.scope = source.into();
        self.scope_id = None;
    }

    /// As [`Report::set_scope`], with the Signex id written for the item.
    pub fn set_scope_with_id(&mut self, source: impl Into<String>, id: impl ToString) {
        self.scope = source.into();
        self.scope_id = Some(id.to_string());
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// As [`Report::warn_detail`], for the scope's item that is not written:
    /// the item names no Signex id.
    pub fn not_written(&mut self, code: &'static str, message: impl Into<String>, detail: Value) {
        self.warn_detail(code, message, detail);
        if let Some(last) = self.items.last_mut() {
            last.id = None;
        }
    }

    /// Drop the items after the first `len` (those of an item that ends up
    /// not written, whose own refusal replaces them).
    pub fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
    }

    pub fn merge(&mut self, other: Report) {
        self.items.extend(other.items);
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// `(message, count)`, ordered by message.
    pub fn entries(&self) -> impl Iterator<Item = (&str, usize)> {
        self.grouped(|_| true).into_iter()
    }

    /// As [`Report::entries`], with each message's count split by the
    /// object kind its items name (detail `kind`, a string, such as
    /// `net label` or `sheet entry`; #136). The split is empty for a message
    /// none of whose items names a kind; items that name none are counted
    /// under `""` when others of the message do.
    pub fn entries_by_kind(&self) -> Vec<(&str, usize, BTreeMap<&str, usize>)> {
        let mut grouped: BTreeMap<&str, (usize, BTreeMap<&str, usize>)> = BTreeMap::new();
        for i in &self.items {
            let (total, kinds) = grouped.entry(i.message.as_str()).or_default();
            *total += i.stands_for();
            let kind = (i.detail.get("kind")).and_then(Value::as_str);
            *kinds.entry(kind.unwrap_or("")).or_default() += i.stands_for();
        }
        (grouped.into_iter())
            .map(|(message, (total, mut kinds))| {
                if kinds.keys().all(|k| k.is_empty()) {
                    kinds.clear();
                }
                (message, total, kinds)
            })
            .collect()
    }

    /// As [`Report::entries`], for the non-`info` items only.
    pub fn warnings(&self) -> Vec<(&str, usize)> {
        self.grouped(|i| i.severity > Severity::Info)
    }

    /// Messages with the number of source items each stands for: an item's
    /// detail `items` (one line for many pads, #91), else 1.
    fn grouped(&self, keep: impl Fn(&Item) -> bool) -> Vec<(&str, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for i in self.items.iter().filter(|i| keep(i)) {
            *counts.entry(i.message.as_str()).or_default() += i.stands_for();
        }
        counts.into_iter().collect()
    }

    /// Set detail `key` to `value` on every item after the first `from`
    /// (an item with no detail gets one).
    pub fn tag_since(&mut self, from: usize, key: &str, value: Value) {
        for item in self.items.iter_mut().skip(from) {
            if !item.detail.is_object() {
                item.detail = json!({});
            }
            item.detail[key] = value.clone();
        }
    }

    /// Give every item of `code` after the first `from` the source `source`
    /// and no id: a line that stands for several scoped items (#100).
    pub fn rescope_since(&mut self, from: usize, code: &str, source: &str) {
        for item in self.items.iter_mut().skip(from).filter(|i| i.code == code) {
            item.source = source.to_string();
            item.id = None;
        }
    }

    /// Remove detail `key` from every item after the first `from`.
    pub fn untag_since(&mut self, from: usize, key: &str) {
        for item in self.items.iter_mut().skip(from) {
            if let Some(map) = item.detail.as_object_mut() {
                map.remove(key);
            }
        }
    }

    /// Merge the items after the first `from` whose code is `code` and for
    /// which `key` gives a key into one item per key (#91), at the place of
    /// each group's first item; an item `key` gives `None` stays as it is.
    /// The merged item keeps the first's code, severity, source and id;
    /// `line` gives its message and detail from the group, and its detail's
    /// `items` is the number of source items the group stands for.
    pub fn collapse(
        &mut self,
        from: usize,
        code: &str,
        key: impl Fn(&Item) -> Option<String>,
        line: impl Fn(&[Item]) -> (String, Value),
    ) {
        let from = from.min(self.items.len());
        let tail: Vec<Item> = self.items.drain(from..).collect();
        let mut groups: Vec<(String, Vec<Item>)> = Vec::new();
        // Each kept item, or the group whose merged item goes there.
        let mut order: Vec<Result<Item, usize>> = Vec::new();
        for item in tail {
            let k = if item.code == code { key(&item) } else { None };
            let Some(k) = k else {
                order.push(Ok(item));
                continue;
            };
            match groups.iter().position(|(g, _)| *g == k) {
                Some(at) => groups[at].1.push(item),
                None => {
                    order.push(Err(groups.len()));
                    groups.push((k, vec![item]));
                }
            }
        }
        for slot in order {
            match slot {
                Ok(item) => self.items.push(item),
                Err(at) => {
                    let group = &groups[at].1;
                    let (message, mut detail) = line(group);
                    let n: usize = group.iter().map(Item::stands_for).sum();
                    if !detail.is_object() {
                        detail = serde_json::json!({});
                    }
                    detail["items"] = n.into();
                    self.items.push(Item {
                        message,
                        detail,
                        ..group[0].clone()
                    });
                }
            }
        }
    }

    /// The worst severity present, `None` for an empty report.
    pub fn worst(&self) -> Option<Severity> {
        self.items.iter().map(|i| i.severity).max()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (msg, n) in self.entries() {
            if n == 1 {
                writeln!(f, "  - {msg}")?;
            } else {
                writeln!(f, "  - {msg} (x{n})")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_message_like_before() {
        let mut r = Report::default();
        r.warn("pcb.copper_arc_flattened", "arc");
        r.warn("pcb.copper_arc_flattened", "arc");
        r.warn("pcb.pour_hatch_solid", "hatch");
        assert_eq!(
            r.entries().collect::<Vec<_>>(),
            vec![("arc", 2), ("hatch", 1)]
        );
        assert_eq!(format!("{r}"), "  - arc (x2)\n  - hatch\n");
    }

    /// #136: a message's count is split by the detail `kind` of its items,
    /// a merged line counting the items it stands for; items naming no kind
    /// go under "" beside named ones, and a message none of whose items
    /// names a kind (or names one that is not a string) has no split.
    #[test]
    fn a_message_is_split_by_the_kind_its_items_name() {
        let mut r = Report::default();
        let lost = "sch.text_style_not_carried";
        r.warn_detail(lost, "rotation", json!({ "kind": "net label" }));
        r.warn_detail(lost, "rotation", json!({ "kind": "net label" }));
        r.warn_detail(lost, "rotation", json!({ "kind": "port", "items": 3 }));
        r.warn(lost, "rotation");
        r.warn("pcb.pour_hatch_solid", "hatch");
        r.warn_detail("pcb.pour_hatch_solid", "numbered", json!({ "kind": 4 }));
        let split = r.entries_by_kind();
        let by_kind: BTreeMap<&str, usize> = [("", 1), ("net label", 2), ("port", 3)].into();
        let want: Vec<(&str, usize, BTreeMap<&str, usize>)> = vec![
            ("hatch", 1, BTreeMap::new()),
            ("numbered", 1, BTreeMap::new()),
            ("rotation", 6, by_kind),
        ];
        assert_eq!(split, want);
        let totals: Vec<_> = split.iter().map(|(m, n, _)| (*m, *n)).collect();
        assert_eq!(totals, r.entries().collect::<Vec<_>>());
    }

    /// #91: three pads merged into one line still count three in the
    /// summary; items of another code, and before `from`, stay as they
    /// were.
    #[test]
    fn a_merged_line_counts_the_items_it_stands_for() {
        let mut r = Report::default();
        r.warn("pcb.pour_hatch_solid", "before");
        let from = r.items().len();
        for pad in ["1", "2", "3"] {
            r.warn_detail(
                "pcb.pad_paste_removed",
                format!("pad {pad}"),
                json!({ "pad": pad }),
            );
        }
        r.warn("pcb.pour_hatch_solid", "between");
        r.collapse(
            from,
            "pcb.pad_paste_removed",
            |_| Some(String::new()),
            |g| (format!("{} pads", g.len()), json!({ "pads": g.len() })),
        );
        let codes: Vec<&str> = r.items().iter().map(|i| i.code).collect();
        assert_eq!(
            codes,
            [
                "pcb.pour_hatch_solid",
                "pcb.pad_paste_removed",
                "pcb.pour_hatch_solid"
            ]
        );
        assert_eq!(r.items()[1].detail["items"], 3);
        let entries: Vec<_> = r.entries().collect();
        assert_eq!(entries, [("3 pads", 3), ("before", 1), ("between", 1)]);
        assert_eq!(format!("{r}").lines().next(), Some("  - 3 pads (x3)"));
    }

    #[test]
    fn scope_and_kind_follow_the_code() {
        let mut r = Report::default();
        r.set_scope("Lib:R");
        r.warn("symbol.bezier_polygon", "b");
        let i = &r.items()[0];
        assert_eq!((i.kind, i.source.as_str()), (ItemKind::Symbol, "Lib:R"));
        assert_eq!(i.severity, Severity::Approximated);
    }

    #[test]
    fn info_is_not_a_warning() {
        let mut r = Report::default();
        r.warn("project.several_boards", "x");
        assert!(r.warnings().is_empty());
        assert_eq!(r.worst(), Some(Severity::Info));
    }

    /// #91: a tag lands on every item from `from` on, turning a detail
    /// that is no object into one, and leaves earlier items alone.
    #[test]
    fn a_tag_lands_only_on_items_from_the_mark_on() {
        let mut r = Report::default();
        r.warn_detail("pcb.pour_hatch_solid", "before", json!({ "a": 1 }));
        let from = r.items().len();
        r.warn_detail("pcb.pour_hatch_solid", "object", json!({ "a": 2 }));
        r.warn("pcb.pour_hatch_solid", "no detail");
        r.tag_since(from, "fp", json!("U1"));
        assert_eq!(r.items()[0].detail, json!({ "a": 1 }));
        assert_eq!(r.items()[1].detail, json!({ "a": 2, "fp": "U1" }));
        assert_eq!(r.items()[2].detail, json!({ "fp": "U1" }));
    }

    /// #91: untagging removes only that key, only from `from` on, and
    /// leaves a detail that is no object as it is.
    #[test]
    fn an_untag_removes_only_its_key_from_the_mark_on() {
        let mut r = Report::default();
        r.warn_detail("pcb.pour_hatch_solid", "before", json!({ "fp": "U0" }));
        let from = r.items().len();
        r.warn_detail(
            "pcb.pour_hatch_solid",
            "both",
            json!({ "fp": "U1", "a": 2 }),
        );
        r.warn_detail("pcb.pour_hatch_solid", "not an object", json!(7));
        r.untag_since(from, "fp");
        assert_eq!(r.items()[0].detail, json!({ "fp": "U0" }));
        assert_eq!(r.items()[1].detail, json!({ "a": 2 }));
        assert_eq!(r.items()[2].detail, json!(7));
    }
}
