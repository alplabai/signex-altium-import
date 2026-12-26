//! A board footprint's link to its schematic part (#94), from the board
//! component's saved part path (`SOURCEUNIQUEID`: the sheet-symbol ids
//! from the top sheet down, then the part's own id) and, failing that, its
//! saved designator. The schematic side is indexed from the project's
//! sheets with the same derived ids the sheets are written with
//! (`crate::sch::symbol_ids`, `crate::sch::child_sheet_ids`), so a link
//! names the symbols and the sheet occurrence as written.
//!
//! Matching, in three passes over the board: the whole path (case
//! ignored), then the part's own id alone when one part has it and no
//! footprint took it yet, then the designator likewise. A path naming
//! more than one part is not bound. A path through a repeated channel
//! (a segment with the channel number before the sheet-symbol id) is not
//! bound: Signex has no repeated sheets.

use std::collections::{HashMap, HashSet};

use altium_format::pcb::PcbDoc;
use altium_format::sch::SchDoc;
use serde_json::json;
use signex_types::pcb::{PcbBoard, SymbolLink};
use signex_types::schematic::InstancePath;
use uuid::Uuid;

use crate::report::Report;

/// The deepest sheet nesting indexed.
const MAX_DEPTH: usize = 32;

/// Footprint names a report line lists before "and N more".
const NAMED: usize = 8;

/// One schematic sheet of the project.
pub struct SheetSource<'a> {
    /// Its document key, as the sheet is converted with (`SchOptions::document`).
    pub document: String,
    /// Its file name, as a sheet symbol names it.
    pub file_name: String,
    pub doc: &'a SchDoc,
}

/// One placed part: a sheet occurrence and the symbols of its units.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    sheet: InstancePath,
    units: Vec<Uuid>,
}

/// The project's placed parts, by saved path, own id and designator.
#[derive(Debug, Default)]
pub struct PartIndex {
    parts: Vec<Part>,
    by_path: HashMap<String, Vec<usize>>,
    by_leaf: HashMap<String, Vec<usize>>,
    by_designator: HashMap<String, Vec<usize>>,
}

impl PartIndex {
    /// Index every part on every occurrence of `sheets`, walking down from
    /// each sheet no sheet symbol names.
    pub fn build(sheets: &[SheetSource]) -> Self {
        let by_file: HashMap<String, usize> = (sheets.iter().enumerate())
            .map(|(i, s)| (s.file_name.to_ascii_lowercase(), i))
            .collect();
        let children: HashSet<usize> = (sheets.iter())
            .flat_map(|s| &s.doc.sheet_symbols)
            .filter_map(|s| by_file.get(&crate::sch::base_name(&s.file_name).to_ascii_lowercase()))
            .copied()
            .collect();
        let mut index = Self::default();
        for root in (0..sheets.len()).filter(|i| !children.contains(i)) {
            let mut on_stack = vec![root];
            index.walk(
                sheets,
                &by_file,
                root,
                "",
                InstancePath::root(),
                &mut on_stack,
            );
        }
        index
    }

    fn walk(
        &mut self,
        sheets: &[SheetSource],
        by_file: &HashMap<String, usize>,
        at: usize,
        prefix: &str,
        sheet: InstancePath,
        on_stack: &mut Vec<usize>,
    ) {
        let source = &sheets[at];
        let doc = source.doc;
        let (symbols, _) = crate::sch::symbol_ids(doc, &source.document);
        // Units of one multi-unit part share a designator and library part.
        let mut multi: HashMap<(String, String), usize> = HashMap::new();
        for (c, uuid) in doc.components.iter().zip(symbols) {
            let designator = c.designator.as_ref().map(|d| d.text.trim().to_string());
            let designator = designator.filter(|d| !d.is_empty() && !d.contains('?'));
            let key = (designator.clone())
                .filter(|_| c.part_count > 1)
                .map(|d| (d, c.lib_reference.to_ascii_lowercase()));
            let slot = match key.as_ref().and_then(|k| multi.get(k)) {
                Some(&slot) => {
                    self.parts[slot].units.push(uuid);
                    slot
                }
                None => {
                    self.parts.push(Part {
                        sheet: sheet.clone(),
                        units: vec![uuid],
                    });
                    let slot = self.parts.len() - 1;
                    if let Some(k) = key {
                        multi.insert(k, slot);
                    }
                    if let Some(d) = &designator {
                        add(&mut self.by_designator, d.to_ascii_lowercase(), slot);
                    }
                    slot
                }
            };
            let own = c.unique_id.trim().to_ascii_lowercase();
            if !own.is_empty() {
                add(&mut self.by_path, format!("{prefix}\\{own}"), slot);
                add(&mut self.by_leaf, own, slot);
            }
        }
        if on_stack.len() >= MAX_DEPTH {
            return;
        }
        let (children, _) = crate::sch::child_sheet_ids(doc, &source.document);
        for (s, child) in doc.sheet_symbols.iter().zip(children) {
            let file = crate::sch::base_name(&s.file_name).to_ascii_lowercase();
            let Some(&next) = by_file.get(&file) else {
                continue;
            };
            let own = s.unique_id.trim().to_ascii_lowercase();
            if own.is_empty() || on_stack.contains(&next) {
                continue;
            }
            on_stack.push(next);
            let prefix = format!("{prefix}\\{own}");
            self.walk(sheets, by_file, next, &prefix, sheet.child(child), on_stack);
            on_stack.pop();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

fn add(map: &mut HashMap<String, Vec<usize>>, key: String, slot: usize) {
    let list = map.entry(key).or_default();
    if !list.contains(&slot) {
        list.push(slot);
    }
}

/// A board component's saved part path, normalised: `None` when it was
/// never synced (missing, empty or `$$$`).
fn saved_path(raw: &str) -> Option<Vec<String>> {
    let path = raw.trim().trim_start_matches('\\');
    if path.is_empty() || path == "$$$" {
        return None;
    }
    let segments: Vec<String> = (path.split('\\'))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    (!segments.is_empty()).then_some(segments)
}

/// How each footprint came out, for the report.
#[derive(Default)]
struct Outcome {
    by_leaf: Vec<String>,
    by_designator: Vec<String>,
    ambiguous: Vec<String>,
    channel: Vec<String>,
    missing: Vec<String>,
}

/// Set each footprint's `schematic_link` from `index` (#94). Slot `i` of
/// `board.footprints` is component `i` of `doc`, as `pcb::convert_document`
/// builds it. Nothing is done, or reported, for an empty index.
pub fn link_parts(doc: &PcbDoc, board: &mut PcbBoard, index: &PartIndex, report: &mut Report) {
    if index.is_empty() {
        return;
    }
    for (fp, link) in board.footprints.iter_mut().zip(links(doc, index, report)) {
        if link.is_some() {
            fp.schematic_link = link;
        }
    }
}

/// The link of each component of `doc`, by index, and the report lines.
fn links(doc: &PcbDoc, index: &PartIndex, report: &mut Report) -> Vec<Option<SymbolLink>> {
    let n = doc.components.len();
    let designators = crate::component_names::designators(doc);
    let label = |i: usize| {
        let d = designators[i].trim();
        if d.is_empty() {
            doc.components[i].pattern.clone()
        } else {
            d.to_string()
        }
    };
    let mut bound: Vec<Option<usize>> = vec![None; n];
    let mut taken: HashSet<usize> = HashSet::new();
    let mut out = Outcome::default();
    let paths: Vec<Option<Vec<String>>> = (0..n)
        .map(|i| saved_path(&doc.components[i].params.string("SOURCEUNIQUEID")))
        .collect();
    let mut open: Vec<usize> = Vec::new();
    // 1. The whole path.
    for i in 0..n {
        let Some(segments) = &paths[i] else {
            open.push(i);
            continue;
        };
        let through_channel = (segments[..segments.len() - 1].iter())
            .any(|s| s.starts_with(|c: char| c.is_ascii_digit()));
        if through_channel {
            out.channel.push(label(i));
            continue;
        }
        let key = format!("\\{}", segments.join("\\"));
        match index.by_path.get(&key).map(Vec::as_slice) {
            Some([one]) if !taken.contains(one) => {
                bound[i] = Some(*one);
                taken.insert(*one);
            }
            Some([_]) | Some([_, _, ..]) => out.ambiguous.push(label(i)),
            _ => open.push(i),
        }
    }
    // 2. The part's own id, then 3. the designator: one part, not taken.
    let mut by_leaf = Vec::new();
    let mut rest = Vec::new();
    for i in open {
        let leaf = paths[i].as_ref().and_then(|s| s.last());
        match leaf.and_then(|l| sole(&index.by_leaf, l, &taken)) {
            Some(slot) => {
                bound[i] = Some(slot);
                taken.insert(slot);
                by_leaf.push(i);
            }
            None => rest.push(i),
        }
    }
    for i in rest {
        let d = designators[i].trim().to_ascii_lowercase();
        let usable = !d.is_empty() && !d.contains('?');
        match usable
            .then(|| sole(&index.by_designator, &d, &taken))
            .flatten()
        {
            Some(slot) => {
                bound[i] = Some(slot);
                taken.insert(slot);
                out.by_designator.push(label(i));
            }
            None => out.missing.push(label(i)),
        }
    }
    out.by_leaf = by_leaf.into_iter().map(label).collect();
    out.report(report);
    (bound.into_iter())
        .map(|slot| {
            let part = &index.parts[slot?];
            Some(SymbolLink::new(
                part.sheet.clone(),
                part.units.iter().copied(),
            ))
        })
        .collect()
}

/// The one part `key` names that no footprint took yet.
fn sole(map: &HashMap<String, Vec<usize>>, key: &str, taken: &HashSet<usize>) -> Option<usize> {
    match map.get(key).map(Vec::as_slice) {
        Some([one]) if !taken.contains(one) => Some(*one),
        _ => None,
    }
}

impl Outcome {
    fn report(self, report: &mut Report) {
        let lines: [(&'static str, Vec<String>, &str); 5] = [
            (
                "pcb.part_link_by_leaf",
                self.by_leaf,
                "linked to their schematic part by its own id only: the sheet path saved on the board no longer matches",
            ),
            (
                "pcb.part_link_by_designator",
                self.by_designator,
                "linked to their schematic part by designator only",
            ),
            (
                "pcb.part_link_ambiguous",
                self.ambiguous,
                "not linked to a schematic part: their saved part path names more than one part, or one another footprint has",
            ),
            (
                "pcb.part_link_channel",
                self.channel,
                "not linked to a schematic part: they sit in a repeated channel, and Signex has no repeated sheets",
            ),
            (
                "pcb.part_link_missing",
                self.missing,
                "not linked to a schematic part: no part has their saved path, own id or designator",
            ),
        ];
        for (code, names, what) in lines {
            if names.is_empty() {
                continue;
            }
            let shown = names[..names.len().min(NAMED)].join(", ");
            let more = names.len().saturating_sub(NAMED);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            report.warn_detail(
                code,
                format!("{} footprint(s) {what} ({shown}{more})", names.len()),
                json!({ "footprints": names }),
            );
        }
    }
}

#[cfg(test)]
#[path = "part_links_tests.rs"]
mod tests;
