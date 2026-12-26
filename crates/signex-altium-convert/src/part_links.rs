//! A board footprint's link to its schematic part (#94), from the board
//! component's saved part path (`SOURCEUNIQUEID`: the sheet-symbol ids
//! from the top sheet down, then the part's own id) and, failing that, its
//! saved designator (`SOURCEDESIGNATOR`). The schematic side is indexed
//! from the project's sheets with the same derived ids the sheets are
//! written with (`crate::sch::symbol_ids`, `crate::sch::child_sheet_ids`),
//! so a link names the symbols and the sheet occurrence as written.
//!
//! Matching, in three passes over the board: the whole path (case
//! ignored), then the part's own id alone, then the saved designator. In
//! each pass a part claimed by two footprints, or one bound in an earlier
//! pass, binds none of them; a key naming several parts binds none. A
//! repeated sheet is indexed once per Signex channel, its saved segment
//! the channel value right before the sheet symbol's id; a repeat whose
//! channels Signex cannot tell apart is not bound. Rules and report lines:
//! `docs/CONVERSION.md`, "Link to the schematic part".

use std::collections::{HashMap, HashSet};

use altium_format::pcb::PcbDoc;
use altium_format::sch::{SchDoc, SheetSymbol};
use serde_json::json;
use signex_types::pcb::{PcbBoard, SymbolLink};
use signex_types::schematic::{ChannelOccurrence, ChannelRepeat, InstancePath};
use uuid::Uuid;

use crate::report::Report;

/// The deepest sheet nesting indexed.
const MAX_DEPTH: usize = 32;

/// The most sheet occurrences indexed; past it the index is incomplete.
pub const MAX_OCCURRENCES: usize = 100_000;

/// The most parts indexed; past it the index is incomplete.
pub const MAX_PARTS: usize = 1_000_000;

/// How far an index is built.
#[derive(Debug, Clone, Copy)]
struct Limits {
    occurrences: usize,
    parts: usize,
}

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

/// One placed part: a sheet occurrence and the symbols of its units. A
/// part on an occurrence with no whole path (through a sheet symbol with
/// no id, or a refused repeat) is indexed so its own id and designator
/// count, but is never bound.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    sheet: InstancePath,
    units: Vec<Uuid>,
    bindable: bool,
}

/// The project's placed parts, by saved path, own id and designator.
#[derive(Debug, Default)]
pub struct PartIndex {
    parts: Vec<Part>,
    by_path: HashMap<String, Vec<usize>>,
    by_leaf: HashMap<String, Vec<usize>>,
    by_designator: HashMap<String, Vec<usize>>,
    occurrences: usize,
    /// Occurrences were left out (a cap, the depth limit, a cycle): an
    /// own id or designator may not be unique, so only whole paths bind.
    incomplete: bool,
    /// Repeats whose channels Signex cannot tell apart, by the saved path
    /// of the sheet that places them: a board path through one is
    /// `pcb.part_link_channel`, not broken.
    refused: HashMap<String, Vec<RefusedRepeat>>,
}

/// A sheet symbol whose channels are not indexed one by one.
#[derive(Debug)]
struct RefusedRepeat {
    /// Its own id, lower case.
    id: String,
    /// The source format reads it as a repeat (its saved segment is a
    /// channel value and the id); else only Signex does (the id alone).
    channel: bool,
}

impl RefusedRepeat {
    /// Whether saved segment `segment` (lower case) runs through it.
    fn holds(&self, segment: &str) -> bool {
        if !self.channel {
            return segment == self.id;
        }
        (segment.strip_suffix(self.id.as_str()))
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    }
}

/// How a sheet symbol places its child sheet.
enum Placement {
    /// Once, its saved segment its own id.
    Plain,
    /// Once per channel, each linked on its own.
    Channels(Vec<ChannelOccurrence>),
    /// Repeated, but the channels cannot be told apart in Signex.
    Refused { channel: bool },
}

/// The walk over the sheets, with each sheet's ids made once.
struct Walk<'s, 'a> {
    sheets: &'s [SheetSource<'a>],
    by_file: HashMap<String, usize>,
    /// Per sheet: its symbol ids and its child-sheet ids, by index.
    ids: Vec<(Vec<Uuid>, Vec<Uuid>)>,
    /// The project's `NewIndexingOfSheetSymbols`.
    new_indexing: bool,
    /// Per child document (lower-case file name) and upper-case sheet
    /// name or repeat name: how many of the project's sheet symbols place
    /// it under that name.
    names: HashMap<(String, String), usize>,
    limits: Limits,
    index: PartIndex,
}

impl PartIndex {
    /// Index every part on every occurrence of `sheets`, walking down from
    /// each sheet no sheet symbol names. Sheets are told apart by lower-case
    /// file name, a later one of a name winning, as the sheets' own child
    /// links are; a sheet whose name a symbol names is never a root.
    /// `new_indexing` is the project's `NewIndexingOfSheetSymbols`: how
    /// saved paths number a repeated sheet's channels.
    pub fn build(sheets: &[SheetSource], new_indexing: bool) -> Self {
        let limits = Limits {
            occurrences: MAX_OCCURRENCES,
            parts: MAX_PARTS,
        };
        Self::build_within(sheets, new_indexing, limits)
    }

    fn build_within(sheets: &[SheetSource], new_indexing: bool, limits: Limits) -> Self {
        let lower = |s: &str| s.to_ascii_lowercase();
        let by_file: HashMap<String, usize> = (sheets.iter().enumerate())
            .map(|(i, s)| (lower(&s.file_name), i))
            .collect();
        let children: HashSet<String> = (sheets.iter())
            .flat_map(|s| &s.doc.sheet_symbols)
            .map(|s| lower(crate::sch::base_name(&s.file_name)))
            .collect();
        let ids = (sheets.iter())
            .map(|s| {
                let symbols = crate::sch::symbol_ids(s.doc, &s.document).0;
                (symbols, crate::sch::child_sheet_ids(s.doc, &s.document).0)
            })
            .collect();
        let mut names: HashMap<(String, String), usize> = HashMap::new();
        for s in sheets.iter().flat_map(|s| &s.doc.sheet_symbols) {
            let name = match source_repeat(&s.name) {
                Some(repeat) => repeat.name,
                None => s.name.trim().to_uppercase(),
            };
            let file = lower(crate::sch::base_name(&s.file_name));
            *names.entry((file, name)).or_default() += 1;
        }
        let mut walk = Walk {
            sheets,
            by_file,
            ids,
            new_indexing,
            names,
            limits,
            index: Self::default(),
        };
        for (root, sheet) in sheets.iter().enumerate() {
            if !children.contains(&lower(&sheet.file_name)) {
                walk.walk(root, Some(""), InstancePath::root(), &mut vec![root]);
            }
        }
        walk.index
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

impl Walk<'_, '_> {
    /// Index the occurrence of sheet `at` at `sheet`, then its children.
    /// `prefix` is its saved path, `None` where it has no whole one.
    fn walk(
        &mut self,
        at: usize,
        prefix: Option<&str>,
        sheet: InstancePath,
        stack: &mut Vec<usize>,
    ) {
        let doc = self.sheets[at].doc;
        let parts_after = self.index.parts.len() + doc.components.len();
        if self.index.occurrences >= self.limits.occurrences || parts_after > self.limits.parts {
            self.index.incomplete = true;
            return;
        }
        self.index.occurrences += 1;
        self.index.add_parts(doc, &self.ids[at].0, prefix, &sheet);
        for (j, s) in doc.sheet_symbols.iter().enumerate() {
            let Some(&child) = self.ids[at].1.get(j) else {
                continue;
            };
            let file = crate::sch::base_name(&s.file_name).to_ascii_lowercase();
            let Some(&next) = self.by_file.get(&file) else {
                continue;
            };
            if stack.contains(&next) || stack.len() >= MAX_DEPTH {
                self.index.incomplete = true;
                continue;
            }
            let own = s.unique_id.trim().to_ascii_lowercase();
            // The saved path of the sheet placing it, where it has one.
            let base = prefix.filter(|_| !own.is_empty());
            stack.push(next);
            match self.placement(s, &file) {
                Placement::Plain => {
                    let next_prefix = base.map(|p| format!("{p}\\{own}"));
                    self.walk(next, next_prefix.as_deref(), sheet.child(child), stack);
                }
                Placement::Channels(channels) => {
                    for c in channels {
                        let value = if self.new_indexing { c.number } else { c.index };
                        let next_prefix = base.map(|p| format!("{p}\\{value}{own}"));
                        let step = channel_uuid(child, c.number);
                        self.walk(next, next_prefix.as_deref(), sheet.child(step), stack);
                    }
                }
                Placement::Refused { channel } => {
                    if let Some(p) = base {
                        let refused = self.index.refused.entry(p.to_string()).or_default();
                        refused.push(RefusedRepeat {
                            id: own.clone(),
                            channel,
                        });
                    }
                    self.walk(next, None, sheet.child(child), stack);
                }
            }
            stack.pop();
        }
    }

    /// How `s`, placing the child document `file` (lower case), places it.
    /// Channels are linked one by one only when the source format and
    /// Signex both read the repeat and no other symbol places `file` under
    /// its repeat name (those share one channel counter).
    fn placement(&self, s: &SheetSymbol, file: &str) -> Placement {
        let signex = ChannelRepeat::parse(&crate::sch::child_sheet_name(s));
        match (source_repeat(&s.name), signex) {
            (None, None) => Placement::Plain,
            (Some(source), Some(signex)) => {
                let key = (file.to_string(), source.name);
                if self.names.get(&key).copied().unwrap_or(0) > 1 {
                    Placement::Refused { channel: true }
                } else {
                    Placement::Channels(signex.occurrences())
                }
            }
            (Some(_), None) => Placement::Refused { channel: true },
            (None, Some(_)) => Placement::Refused { channel: false },
        }
    }
}

/// A sheet name the source format reads as a repeat.
struct SourceRepeat {
    /// The repeat name, trimmed and upper case.
    name: String,
}

/// The source format's repeat rule: the text before the first `(` is
/// `repeat` (case ignored, trimmed); the text up to the next `)` is
/// exactly three comma-separated parts, name, from and to, from and to
/// 32-bit decimals with `0 <= from <= to`. Else the sheet is plain.
fn source_repeat(name: &str) -> Option<SourceRepeat> {
    let (keyword, rest) = name.split_once('(')?;
    if !keyword.trim().eq_ignore_ascii_case("repeat") {
        return None;
    }
    let (inner, _) = rest.split_once(')')?;
    let mut parts = inner.split(',');
    let (name, from, to) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let from: i32 = from.trim().parse().ok()?;
    let to: i32 = to.trim().parse().ok()?;
    (from >= 0 && to >= from).then(|| SourceRepeat {
        name: name.trim().to_uppercase(),
    })
}

/// The placement uuid of channel `number` of the child sheet `sheet_symbol`.
/// It must equal `signex_net::channel_uuid` (Signex's project walk, where a
/// channel's uuid replaces the sheet symbol's step in the occurrence path):
/// two 64-bit FNV-1a passes over the symbol's 16 uuid bytes, `number` as 4
/// little-endian bytes and `signex-channel`, from two seeds, made a
/// version-8 uuid. That crate is not a dependency here.
fn channel_uuid(sheet_symbol: Uuid, number: u32) -> Uuid {
    const SEEDS: [u64; 2] = [0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4];
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let number_bytes = number.to_le_bytes();
    let mut bytes = [0u8; 16];
    for (half, seed) in SEEDS.iter().enumerate() {
        let mut h = *seed;
        let input = (sheet_symbol.as_bytes().iter())
            .chain(number_bytes.iter())
            .chain(b"signex-channel".iter());
        for b in input {
            h ^= u64::from(*b);
            h = h.wrapping_mul(PRIME);
        }
        bytes[half * 8..half * 8 + 8].copy_from_slice(&h.to_be_bytes());
    }
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

impl PartIndex {
    fn add_parts(
        &mut self,
        doc: &SchDoc,
        symbols: &[Uuid],
        prefix: Option<&str>,
        sheet: &InstancePath,
    ) {
        // Units of one multi-unit part share a designator and library part.
        let mut multi: HashMap<(String, String), usize> = HashMap::new();
        for (c, &uuid) in doc.components.iter().zip(symbols) {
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
                        bindable: prefix.is_some(),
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
            if own.is_empty() {
                continue;
            }
            if let Some(p) = prefix {
                add(&mut self.by_path, format!("{p}\\{own}"), slot);
            }
            add(&mut self.by_leaf, own, slot);
        }
    }

    /// Whether saved path `segments` runs through a refused repeat: one of
    /// its sheet segments, after a prefix the walk gave a sheet, is that
    /// repeat's. Only the first levels the walk reaches are tried.
    fn through_refused(&self, segments: &[String]) -> bool {
        if self.refused.is_empty() {
            return false;
        }
        let sheets = &segments[..segments.len() - 1];
        let mut prefix = String::new();
        for segment in sheets.iter().take(MAX_DEPTH + 1) {
            if let Some(refused) = self.refused.get(&prefix)
                && refused.iter().any(|r| r.holds(segment))
            {
                return true;
            }
            prefix.push('\\');
            prefix.push_str(segment);
        }
        false
    }

    /// What `key` names in `map`.
    fn claim(&self, map: &HashMap<String, Vec<usize>>, key: &str) -> Claim {
        match map.get(key).map(Vec::as_slice) {
            None | Some([]) => Claim::Nothing,
            Some([one]) if self.parts[*one].bindable => Claim::Part(*one),
            Some(_) => Claim::Several,
        }
    }
}

/// Add `slot` under `key`, skipping it when it is the last entry already.
/// A repeat further back means another slot sits in between, so the key
/// names several parts either way and the claim is the same.
fn add(map: &mut HashMap<String, Vec<usize>>, key: String, slot: usize) {
    let list = map.entry(key).or_default();
    if list.last() != Some(&slot) {
        list.push(slot);
    }
}

/// What a key names: one part that may be bound, several (or one that may
/// not), or none.
enum Claim {
    Part(usize),
    Several,
    Nothing,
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

/// How the footprints came out, by index, for the report.
#[derive(Default)]
struct Outcome {
    by_leaf: Vec<usize>,
    by_designator: Vec<usize>,
    broken: Vec<usize>,
    ambiguous: Vec<usize>,
    channel: Vec<usize>,
    never_synced: Vec<usize>,
    unmatched: Vec<usize>,
    incomplete: Vec<usize>,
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

/// Bind the claims of one pass: a part claimed once, and not bound or
/// contested before, is bound; every claimant of a part claimed twice, or
/// bound or contested before, is ambiguous. A part bound or contested
/// here is taken for the later passes too. The footprints bound come back.
fn settle(
    claims: Vec<(usize, usize)>,
    bound: &mut [Option<usize>],
    taken: &mut HashSet<usize>,
    ambiguous: &mut Vec<usize>,
) -> Vec<usize> {
    let mut count: HashMap<usize, usize> = HashMap::new();
    for (_, slot) in &claims {
        *count.entry(*slot).or_default() += 1;
    }
    let mut won = Vec::new();
    for (i, slot) in claims {
        if count[&slot] > 1 || taken.contains(&slot) {
            ambiguous.push(i);
        } else {
            bound[i] = Some(slot);
            won.push(i);
        }
    }
    // A contested part stays refused: a later, weaker claim is a guess.
    taken.extend(
        count
            .into_iter()
            .filter(|&(_, n)| n > 1)
            .map(|(slot, _)| slot),
    );
    taken.extend(won.iter().filter_map(|&i| bound[i]));
    won
}

/// The link of each component of `doc`, by index, and the report lines.
fn links(doc: &PcbDoc, index: &PartIndex, report: &mut Report) -> Vec<Option<SymbolLink>> {
    let n = doc.components.len();
    let mut bound: Vec<Option<usize>> = vec![None; n];
    let mut taken: HashSet<usize> = HashSet::new();
    let mut out = Outcome::default();
    let paths: Vec<Option<Vec<String>>> = (doc.components.iter())
        .map(|c| saved_path(&c.params.string("SOURCEUNIQUEID")))
        .collect();
    // 1. The whole path.
    let (mut claims, mut open) = (Vec::new(), Vec::new());
    for (i, path) in paths.iter().enumerate() {
        let Some(segments) = path else {
            open.push(i);
            continue;
        };
        match index.claim(&index.by_path, &format!("\\{}", segments.join("\\"))) {
            Claim::Part(slot) => claims.push((i, slot)),
            Claim::Several => out.ambiguous.push(i),
            Claim::Nothing if index.through_refused(segments) => out.channel.push(i),
            Claim::Nothing => {
                out.broken.push(i);
                open.push(i);
            }
        }
    }
    settle(claims, &mut bound, &mut taken, &mut out.ambiguous);
    // Past the index's limits an own id or designator may not be unique.
    if index.incomplete {
        for i in open {
            let sd = doc.components[i].params.string("SOURCEDESIGNATOR");
            if paths[i].is_none() && sd.trim().is_empty() {
                out.never_synced.push(i);
            } else {
                out.incomplete.push(i);
            }
        }
    } else {
        // 2. The part's own id.
        let (mut claims, mut rest) = (Vec::new(), Vec::new());
        for i in open {
            let leaf = paths[i].as_ref().and_then(|s| s.last());
            match leaf.map_or(Claim::Nothing, |l| index.claim(&index.by_leaf, l)) {
                Claim::Part(slot) => claims.push((i, slot)),
                Claim::Several => out.ambiguous.push(i),
                Claim::Nothing => rest.push(i),
            }
        }
        out.by_leaf = settle(claims, &mut bound, &mut taken, &mut out.ambiguous);
        // 3. The saved designator only: the board's own text is no key.
        let mut claims = Vec::new();
        for i in rest {
            let sd = doc.components[i].params.string("SOURCEDESIGNATOR");
            let sd = sd.trim().to_ascii_lowercase();
            if sd.is_empty() {
                match paths[i] {
                    None => out.never_synced.push(i),
                    Some(_) => out.unmatched.push(i),
                }
                continue;
            }
            let claim = if sd.contains('?') {
                Claim::Nothing
            } else {
                index.claim(&index.by_designator, &sd)
            };
            match claim {
                Claim::Part(slot) => claims.push((i, slot)),
                Claim::Several => out.ambiguous.push(i),
                Claim::Nothing => out.unmatched.push(i),
            }
        }
        out.by_designator = settle(claims, &mut bound, &mut taken, &mut out.ambiguous);
    }
    out.report(doc, report);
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

impl Outcome {
    fn report(self, doc: &PcbDoc, report: &mut Report) {
        let designators = crate::component_names::designators(doc);
        // Named by designator, else footprint name; only to say which.
        let label = |i: usize| {
            let d = designators[i].trim();
            if d.is_empty() {
                doc.components[i].pattern.clone()
            } else {
                d.to_string()
            }
        };
        let lines: [(&'static str, Vec<usize>, &str); 8] = [
            (
                "pcb.part_link_by_leaf",
                self.by_leaf,
                "linked to their schematic part by its own id only: the sheet path saved on the board no longer matches",
            ),
            (
                "pcb.part_link_by_designator",
                self.by_designator,
                "linked to their schematic part by their saved designator only",
            ),
            (
                "pcb.part_link_path_broken",
                self.broken,
                "have a saved part path that names no part on the project's sheets: the part was deleted or moved, or the sheets are not those the board was synced with",
            ),
            (
                "pcb.part_link_ambiguous",
                self.ambiguous,
                "not linked to a schematic part: their saved path, own id or designator names more than one part, or a part another footprint claims",
            ),
            (
                "pcb.part_link_channel",
                self.channel,
                "not linked to a schematic part: they sit in a repeated channel Signex cannot tell apart (a repeat form only one side reads as a repeat, or two repeats of one name placing one sheet)",
            ),
            (
                "pcb.part_link_missing",
                self.never_synced,
                "not linked to a schematic part: they were never synced (no saved part path or designator)",
            ),
            (
                "pcb.part_link_missing",
                self.unmatched,
                "not linked to a schematic part: no part has their saved path, own id or designator",
            ),
            (
                "pcb.part_link_missing",
                self.incomplete,
                "not linked to a schematic part: the project's sheets place too many sheet occurrences, or nest too deep, to match by own id or designator",
            ),
        ];
        for (code, slots, what) in lines {
            if slots.is_empty() {
                continue;
            }
            let names: Vec<String> = slots.into_iter().map(label).collect();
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
