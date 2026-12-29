//! Solder mask and paste expansion on a board: each pad's own values and
//! the board's value rule. A pad's own value is one its mode byte marks as
//! the pad's (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"); the
//! rule is the enabled whole-board design rule of each kind with the
//! highest priority ("Design rules"). The mapping is in
//! `docs/CONVERSION.md`, "PCB".

use std::borrow::Cow;

use altium_format::pcb::{self as apcb, PcbDoc};
use altium_format::pcb_rules::{PASTE_MASK_EXPANSION, Rule, SOLDER_MASK_EXPANSION};
use altium_format::sch::Pt;
use signex_types::pcb::Pad;
use signex_types::pcb_layer::CopperLayer;
use signex_types::pcb_pad_mask::{MaskExpansionRule, MaskKind, MaskValue, PadMask};

use crate::board_bottom_mask::{
    report_drilled_bottom, report_rule_bottom_unheld, take_bottom_values,
};
use crate::board_drawn::{DrawnFaces, drilled_slot_held};
use crate::board_hole_mask::report_board_held_face;
use crate::board_paste::{
    PasteSizing, closes_any, report_paste_cache_differs, report_paste_rule_unused, take_no_paste,
};
use crate::board_scoped_rules::{
    chosen_tenting, report_chosen_fields, take_paste_sizing, take_scoped, tenting_unknown,
};
use crate::board_tenting::{DRILLED_KEEPS_OPEN, report_tenting_lost, tented_on};
use crate::board_tenting::{report_rule_tenting_unused, take_pad_tenting, take_rule_tenting};
use crate::pad_openings::{BOARD_CODES, Openings, Saved, decide, report_removed};
use crate::report::Report;
use crate::rule_scope::{Choice, board_facts};
use crate::units::{MM_PER_MIL, mm};

const RULES_UNREAD: &str = "the board's design rules do not read whole (the stream does not read, or ends in a record that does not); the rules not read are not imported";

/// A pad's own expansions. A value of its own becomes a length in mm; a
/// pad that follows the rule (or whose mode is not proven) sets none, so
/// the board's rule applies.
pub(crate) fn pad_mask(pad: &apcb::Pad) -> PadMask {
    PadMask {
        solder: pad.mask_expansion.and_then(length),
        paste: pad.paste_expansion.and_then(length),
    }
}

/// An expansion in mils as a value that can be stored, or none.
pub(crate) fn length(mils: f64) -> Option<MaskValue> {
    Some(MaskValue::Length { mm: mm(mils) }).filter(|v| v.is_valid())
}

/// Report pad by pad a paste or mask mode byte above 2, which no file read
/// so far shows; it is read as following the board's rule. A byte of 0 is
/// read as following the rule, as 1 is (assumed, `docs/FORMAT_NOTES.md`),
/// and says nothing here; where the rule cache is taken, such a pad has no
/// saved value and is counted ([`with_rule_cache`]).
pub(crate) fn report_modes(doc: &PcbDoc, report: &mut Report) {
    for p in &doc.primitives.pads {
        for (mode, what) in [(p.paste_mode, "paste"), (p.mask_mode, "mask")] {
            if let Some(m) = mode.filter(|m| *m > 2) {
                report.warn_detail(
                    "pcb.pad_mode_unknown",
                    format!(
                        "pad {} has {what} mode byte {m}, which no file read so far shows; read as following the board's rule",
                        p.name
                    ),
                    serde_json::json!({ "pad": p.name, "mode": what, "byte": m }),
                );
            }
        }
    }
}

/// `report_drilled_mask_drawn` with nothing drawn.
#[cfg(test)]
pub(crate) fn report_drilled_mask(src: &apcb::Pad, out: &Pad, saved: Saved, report: &mut Report) {
    report_drilled_mask_drawn(src, out, saved, DrawnFaces::default(), report);
}

/// Report each face of drilled pad `src` on which its own expansion takes
/// the solder mask opening of `out`, the pad it became, away. The pad
/// lists no mask layer: fabrication opens mask on both faces, each grown
/// by the value on that face's copper ([`Pad::size_on`]). Each face is
/// judged on the one value the board pad keeps; a separate bottom value is
/// reported apart (`board_bottom_mask::report_drilled_bottom`, #44). A face
/// whose solder mask a custom mask shape replaced (`drawn`, #45) is left
/// out: `board_drawn` reports it.
pub(crate) fn report_drilled_mask_drawn(
    src: &apcb::Pad,
    out: &Pad,
    saved: Saved,
    drawn: DrawnFaces,
    report: &mut Report,
) {
    let faces = drilled_faces(src, out).into_iter().zip([false, true]);
    for (DrilledFace { face, open, tented }, bottom) in faces {
        if drawn.owns_mask(bottom) {
            // Held closed: the Gerber covers it, the netlist still marks
            // it open.
            if drilled_slot_held(&drawn, open.mask) {
                report_netlist_open(src, face, report);
            }
            continue;
        }
        report_removed(src, open, false, Some(face), saved, &BOARD_CODES, report);
        // A mask measured from the hole, said from the file's values (#47).
        if let Some(values) = saved.from_hole {
            let held_face = (face, bottom, tented, open.mask);
            report_board_held_face(src, out, held_face, values, report);
        }
        if !open.mask {
            report_netlist_open(src, face, report);
        } else if tented {
            report_tenting_lost(src, face, DRILLED_KEEPS_OPEN, report);
        }
    }
    // What a separate bottom value would have done there (#44).
    if !drawn.owns_mask(true) {
        report_drilled_bottom(src, out, report);
    }
}

/// One face of a drilled pad as the board's mask judgement sees it.
pub(crate) struct DrilledFace {
    pub(crate) face: &'static str,
    /// The openings its own value leaves on that face's copper.
    pub(crate) open: Openings,
    /// Tented there: an opening kept is one the board cannot close.
    pub(crate) tented: bool,
}

/// The top and bottom faces of drilled pad `src`, which became `out`, each
/// judged on its own copper ([`Pad::size_on`]).
pub(crate) fn drilled_faces(src: &apcb::Pad, out: &Pad) -> [DrilledFace; 2] {
    [("top", CopperLayer::Top), ("bottom", CopperLayer::Bottom)].map(|(face, layer)| {
        let copper = out.size_on(layer);
        DrilledFace {
            face,
            open: decide(
                src,
                Pt::new(copper.x / MM_PER_MIL, copper.y / MM_PER_MIL),
                false,
            ),
            tented: tented_on(src, matches!(layer, CopperLayer::Bottom)),
        }
    })
}

/// Report a pad that lists no solder mask layer on `face` and opens no
/// mask there: the mask Gerber covers it, but the IPC-356 netlist still
/// marks it open (signex #4298).
pub(crate) fn report_netlist_open(p: &apcb::Pad, face: &str, report: &mut Report) {
    report.warn_detail(
        "pcb.pad_netlist_mask_open",
        format!(
            "pad {}: the solder mask Gerber covers it on the {face} face, but the IPC-356 netlist still marks it open there (signex #4298)",
            p.name
        ),
        serde_json::json!({ "pad": p.name, "face": face }),
    );
}

/// The board's rules of one kind as the conversion reads them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct KindRule {
    /// The board's value: its whole-board rule's.
    pub(crate) value: MaskValue,
    /// The board has an enabled whole-board rule of this kind; without
    /// one `value` is 0.
    pub(crate) ruled: bool,
    /// Narrower rules, or rules whose ENABLED or PRIORITY does not read,
    /// may rank above the board-wide one: each pad's rule is chosen by
    /// scope (`board_scoped_rules`, #50).
    pub(crate) scoped: bool,
    /// The rules do not read: the rules stream does not read whole, or the
    /// board-wide rule's value does not read.
    pub(crate) unread: bool,
    /// The tenting the board-wide rule saved for the top and the bottom
    /// face (`Rule::tenting`, #41); none without such a rule.
    pub(crate) tenting: [Option<bool>; 2],
    /// How the board-wide paste rule sizes openings (#43); by its
    /// expansion for the solder mask and without such a rule.
    pub(crate) sizing: PasteSizing,
    /// The board-wide solder mask rule keeps a separate bottom value that
    /// differs from its top one (#44); pads do not apply the bottom value
    /// (copper openings do, through `bottom`).
    pub(crate) bottom_differs: bool,
    /// The board-wide solder mask rule's separate bottom value, when it
    /// keeps one that reads (`Rule::bottom_expansion_mils`); the bottom
    /// copies `value` otherwise. Only copper openings (#132) apply it.
    pub(crate) bottom: Option<MaskValue>,
}

impl KindRule {
    /// Why pads that saved a value from the rules take it, if they do.
    pub(crate) fn cache_reason(&self) -> Option<&'static str> {
        if self.unread {
            Some("unread")
        } else if self.scoped {
            Some("scoped")
        } else {
            None
        }
    }
}

/// The board's solder mask and paste rules.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BoardRules {
    pub(crate) solder: KindRule,
    pub(crate) paste: KindRule,
}

impl BoardRules {
    /// The board's value rule.
    pub(crate) fn value(&self) -> MaskExpansionRule {
        MaskExpansionRule {
            solder: self.solder.value,
            paste: self.paste.value,
        }
    }
}

/// The board's rules, each kind from its whole-board rule, and a report of
/// every rule it cannot carry.
pub(crate) fn mask_rule(doc: &PcbDoc, report: &mut Report) -> BoardRules {
    if doc.rules.unread {
        report.warn_detail(
            "pcb.rules_unread",
            RULES_UNREAD,
            serde_json::json!({ "error": doc.rules.error }),
        );
    }
    // The classes the scopes read (#55).
    crate::rule_scope::report_classes(doc, report);
    let rules = &doc.rules.rules;
    let mut read = BoardRules {
        solder: board_rule(
            rules,
            SOLDER_MASK_EXPANSION,
            kind_name(MaskKind::Solder),
            report,
        ),
        paste: board_rule(
            rules,
            PASTE_MASK_EXPANSION,
            kind_name(MaskKind::Paste),
            report,
        ),
    };
    read.solder.unread |= doc.rules.unread;
    read.paste.unread |= doc.rules.unread;
    read
}

/// The name of a kind in the report details.
pub(crate) fn kind_name(kind: MaskKind) -> &'static str {
    match kind {
        MaskKind::Solder => "solder_mask",
        MaskKind::Paste => "paste",
    }
}

/// The value of the enabled whole-board rule of `kind` with the highest
/// priority, or none, and whether narrower rules apply. `name` says which
/// in the report. A narrower rule below that one in priority never applies
/// (the board-wide rule covers every object first), so only those above it
/// are reported.
fn board_rule(rules: &[Rule], kind: &str, name: &'static str, report: &mut Report) -> KindRule {
    let of_kind: Vec<&Rule> = rules.iter().filter(|r| r.is_kind(kind)).collect();
    // Read as the per-pad choice reads them (`Rule::enabled_value`,
    // `Rule::priority_value`); a disabled rule is left out.
    let live: Vec<&Rule> = (of_kind.iter().copied())
        .filter(|r| r.enabled_value() != Some(false))
        .collect();
    // The first of the lowest priority, in saved order.
    let winner_at = (live.iter().enumerate())
        .filter(|(_, r)| r.enabled() && r.priority_value().is_some() && r.is_board_wide())
        .min_by_key(|(_, r)| r.priority())
        .map(|(at, _)| at);
    let winner = winner_at.map(|at| &live[at]);
    // Narrower rules above the board-wide one, and rules whose ENABLED or
    // PRIORITY does not read (they may rank first), are chosen pad by pad
    // (#50, `board_scoped_rules`); other objects take the board's value.
    // Ties keep saved order, as the per-pad choice sorts (`RuleChoice`):
    // a rule saved before the winner at its priority ranks first.
    fn may_rank_first(r: &Rule, at: usize, top: Option<(i64, usize)>) -> bool {
        let uncertain = r.enabled_value().is_none() || r.priority_value().is_none();
        let above = top.is_none_or(|(w, wat)| {
            (r.priority_value()).is_none_or(|p| p < w || (p == w && at < wat))
        });
        (uncertain || !r.is_board_wide()) && above
    }
    let top = winner_at.map(|at| (live[at].priority(), at));
    let scoped = (live.iter().enumerate())
        .filter(|(at, r)| may_rank_first(r, *at, top))
        .count();
    if scoped > 0 {
        let what = name.replace('_', " ");
        report.warn_detail(
            "pcb.mask_rule_narrower",
            format!(
                "{scoped} {what} expansion rule(s) cover only part of the board; each pad that follows the rules takes the one that covers it (pcb.rule_scope_chosen, pcb.mask_rule_scoped), other objects take the board's value"
            ),
            serde_json::json!({ "rule": name, "count": scoped }),
        );
    }
    let value = board_value(winner.copied(), !of_kind.is_empty(), name, report);
    KindRule {
        value: value.unwrap_or(MaskValue::ZERO),
        ruled: winner.is_some(),
        scoped: scoped > 0,
        unread: value.is_none(),
        tenting: winner.map(|r| r.tenting()).unwrap_or_default(),
        sizing: (winner.filter(|_| kind == PASTE_MASK_EXPANSION))
            .map(|r| PasteSizing::of(r))
            .unwrap_or_default(),
        bottom_differs: (winner.filter(|_| kind == SOLDER_MASK_EXPANSION)).is_some_and(|r| {
            r.bottom_expansion_mils()
                .is_some_and(|b| r.expansion_mils() != Some(b))
        }),
        bottom: (winner.filter(|_| kind == SOLDER_MASK_EXPANSION))
            .and_then(|r| r.bottom_expansion_mils())
            .and_then(length),
    }
}

/// The value of the board-wide rule `winner`, or zero when there is none;
/// `has_kind` says the board has rules of its kind, so none is reported.
/// `None` when the rule's value does not read (reported).
fn board_value(
    winner: Option<&Rule>,
    has_kind: bool,
    name: &'static str,
    report: &mut Report,
) -> Option<MaskValue> {
    let what = name.replace('_', " ");
    let Some(rule) = winner else {
        if has_kind {
            report.warn_detail(
                "pcb.mask_rule_none",
                format!(
                    "the board has {what} expansion rules but no enabled board-wide one; 0 is used"
                ),
                serde_json::json!({ "rule": name }),
            );
        }
        return Some(MaskValue::ZERO);
    };
    if rule.tents() {
        report.warn_detail(
            "pcb.mask_rule_tenting",
            format!(
                "the board-wide {what} rule tents (covers with mask) the objects it applies to; pads that follow the rule take its tenting where it is the rule that covers them (pcb.rule_tenting_unused says when that is not known, pcb.pad_tenting_lost where a pad cannot hold it), other objects keep their openings"
            ),
            serde_json::json!({ "rule": name }),
        );
    }
    let unread = rule.tenting_unread();
    if !unread.is_empty() {
        report.warn_detail(
            "pcb.mask_rule_tenting_unread",
            format!(
                "the board-wide {what} rule's tenting field {} does not read as true or false; pads that follow the rule keep their own tenting on the faces it would set",
                unread.join(", ")
            ),
            serde_json::json!({ "rule": name, "fields": unread }),
        );
    }
    // The paste rule's own fields (#43); a solder mask rule has none.
    if rule.is_kind(PASTE_MASK_EXPANSION) {
        let unread = rule.paste_unread();
        if !unread.is_empty() {
            report.warn_detail(
                "pcb.paste_rule_field_unread",
                format!(
                    "the board-wide {what} rule's field {} does not read; it is read as not set (paste used, sized by the expansion)",
                    unread.join(", ")
                ),
                serde_json::json!({ "rule": name, "fields": unread }),
            );
        }
        match PasteSizing::of(rule) {
            // No paste: each following pad is closed on its own
            // (`board_paste`); the board's value is no expansion, so the
            // no-paste value never becomes the board's.
            PasteSizing::NoPaste => return Some(MaskValue::ZERO),
            // A percent rule needs no expansion: none saved is none, not
            // one that does not read.
            PasteSizing::Percent(_) if rule.params.str("EXPANSION").trim().is_empty() => {
                return Some(MaskValue::ZERO);
            }
            _ => {}
        }
    }
    let value = rule.expansion_mils().and_then(length);
    if value.is_none() {
        report.warn_detail(
            "pcb.mask_rule_unread",
            format!(
                "the board-wide {what} expansion rule has no value that reads; the board's rule is no expansion, and pads that saved the value the rules gave them take that saved value (pcb.rule_cache_used)"
            ),
            serde_json::json!({ "rule": name, "expansion": rule.params.str("EXPANSION") }),
        );
    }
    value
}

/// How far a pad's saved value may sit from the board's and still be the
/// same: two rounding steps of [`mm`], as a value set in mm is saved in
/// whole 1/10000 mil.
const SAME_MM: f64 = 2e-5;

/// How many pad names a `pcb.rule_cache_differs` detail lists.
pub(crate) const FIRST_PADS: usize = 5;

/// A board's pads with the rule cache applied, and which expansions of
/// each pad came from it.
pub(crate) struct CachedPads<'a> {
    pub(crate) doc: Cow<'a, PcbDoc>,
    saved: Vec<Saved>,
    /// The pads the board's no-paste rule closed (#43).
    pub(crate) no_paste: Vec<bool>,
    /// On a board with narrower rules, the rule that covers each pad that
    /// follows them, solder mask then paste (#50); empty otherwise.
    pub(crate) chosen: [Vec<Option<Choice>>; 2],
    /// On a board with narrower paste rules, how each following pad's
    /// paste is sized (#50); empty otherwise.
    pub(crate) paste_sizing: Vec<Option<PasteSizing>>,
}

impl CachedPads<'_> {
    /// Which expansions of pad `i` are the value it saved from the rules.
    pub(crate) fn saved(&self, i: usize) -> Saved {
        self.saved.get(i).copied().unwrap_or_default()
    }

    /// Whether the board's no-paste rule took pad `i`'s paste away.
    pub(crate) fn no_paste(&self, i: usize) -> bool {
        self.no_paste.get(i).copied().unwrap_or_default()
    }

    /// How pad `i`'s paste is sized: by the rule that covers it on a board
    /// with narrower paste rules, else by the board-wide rule's `board`.
    pub(crate) fn paste_sizing(&self, i: usize, board: PasteSizing) -> PasteSizing {
        self.paste_sizing.get(i).copied().flatten().unwrap_or(board)
    }

    /// Size the per-pad tables for `count` pads.
    pub(crate) fn resize(&mut self, count: usize) {
        let (saved, closed) = (self.saved.len(), self.no_paste.len());
        self.saved.resize(count.max(saved), Saved::default());
        self.no_paste.resize(count.max(closed), false);
    }

    /// Mark pad `i`'s value of `kind` as the one the rules give it.
    pub(crate) fn mark_from_rules(&mut self, i: usize, kind: MaskKind) {
        match kind {
            MaskKind::Solder => self.saved[i].mask = true,
            MaskKind::Paste => self.saved[i].paste = true,
        }
    }
}

/// The pads as the board converts them, with the rule cache applied
/// (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion"). Where narrower
/// rules of a kind cover some objects, or the rules do not read, a pad
/// whose mode byte is 1 takes the value the rules gave it at the last save
/// as its own, reported once per kind; pads following the rule with no
/// such value keep the board's, counted once per kind. Elsewhere the
/// board's value stands, and pads whose saved value differs from it are
/// reported once per kind.
pub(crate) fn with_rule_cache<'a>(
    doc: &'a PcbDoc,
    rules: &BoardRules,
    report: &mut Report,
) -> CachedPads<'a> {
    let mut out = CachedPads {
        doc: Cow::Borrowed(doc),
        saved: Vec::new(),
        no_paste: Vec::new(),
        chosen: [Vec::new(), Vec::new()],
        paste_sizing: Vec::new(),
    };
    // What each pad is, as the narrower rules' scopes ask it (#50).
    let scoped = |r: &KindRule| r.cache_reason() == Some("scoped");
    let facts = if scoped(&rules.solder) || scoped(&rules.paste) {
        board_facts(doc)
    } else {
        Vec::new()
    };
    for (kind, rule) in [
        (MaskKind::Solder, rules.solder),
        (MaskKind::Paste, rules.paste),
    ] {
        match rule.cache_reason() {
            // Narrower rules: each pad takes the rule that covers it (#50).
            Some("scoped") => take_scoped(&mut out, kind, rule.value, &facts, report),
            Some(why) => take_rule_cache(&mut out, kind, rule.value, why, &|_| true, report),
            // A rule that sizes otherwise than by its expansion gives no
            // value to compare a saved one with (#43).
            None if rule.sizing != PasteSizing::Expansion => {}
            None => {
                let pads = &doc.primitives.pads;
                report_cache_differs(pads, kind, &|_| Some(rule.value), false, report);
            }
        }
    }
    // The board-wide paste rule's no-paste sizing, where that rule is the
    // one that applies; else reported (#43).
    let sizing = rules.paste.sizing;
    match rules.paste.cache_reason() {
        None => {
            // What the pads saved from the rules, checked against what the
            // rule gives them now.
            report_paste_cache_differs(&doc.primitives.pads, sizing, report);
            if closes_any(&out.doc.primitives.pads, sizing) {
                out.no_paste = take_no_paste(&mut out.doc.to_mut().primitives.pads, sizing);
            }
        }
        // Narrower rules: each pad sized by the rule that covers it (#50).
        Some("scoped") => {
            let unknown = take_paste_sizing(&mut out);
            report_paste_rule_unused(doc, "scoped", &|i| unknown[i], report);
        }
        Some(why) => report_paste_rule_unused(doc, why, &|_| true, report),
    }
    take_tenting(&mut out, rules, report);
    // What of the narrower rules that cover pads they cannot take (#50).
    report_chosen_fields(&out, report);
    // A mask measured from the hole edge, held as an own value (#47).
    let count = out.doc.primitives.pads.len();
    for (i, values) in crate::board_hole_mask::take_hole_masks(&mut out.doc, report) {
        out.saved.resize(count, Saved::default());
        out.saved[i].from_hole = Some(values);
    }
    // A surface pad on the bottom takes its separate bottom value (#44).
    take_bottom_values(&mut out.doc);
    if rules.solder.bottom_differs {
        report_rule_bottom_unheld(doc, rules.solder.cache_reason(), report);
    }
    out
}

/// Give the pads that follow the solder mask rule its tenting. The
/// board-wide rule's applies where it is the one that covers the pads (the
/// rule is known when only its value does not read, so it applies then);
/// with narrower rules, each pad takes the tenting of the rule that covers
/// it (#50). A pad whose rule is not known, or every pad when the rules do
/// not read, keeps its own bits (reported).
fn take_tenting(out: &mut CachedPads<'_>, rules: &BoardRules, report: &mut Report) {
    let board = rules.solder.tenting;
    if out.doc.rules.unread {
        report_rule_tenting_unused(&out.doc, board, "unread", &|_| true, report);
    } else if rules.solder.scoped {
        let read: &CachedPads<'_> = out;
        let unknown = |i: usize| tenting_unknown(read, i);
        report_rule_tenting_unused(&read.doc, board, "scoped", &unknown, report);
        let tenting: Vec<[Option<bool>; 2]> = (0..read.doc.primitives.pads.len())
            .map(|i| chosen_tenting(read, i))
            .collect();
        take_pad_tenting(&mut out.doc, &tenting);
    } else {
        take_rule_tenting(&mut out.doc, board);
    }
}

/// Give each pad that saved a value of `kind` from the board's rules other
/// than the board's `value` that saved value as its own; a pad that saved
/// the board's value stays on the rule. Pads that follow the rule with no
/// saved value that reads (mode 0, or mode 1 without one) keep the
/// board's value, which may not be theirs, and are counted. A drilled
/// pad's paste is never judged, so it is left out for paste. Only the pads
/// `only` names are taken. Reported with `why` (`scoped` or `unread`).
pub(crate) fn take_rule_cache(
    out: &mut CachedPads<'_>,
    kind: MaskKind,
    value: MaskValue,
    why: &str,
    only: &dyn Fn(usize) -> bool,
    report: &mut Report,
) {
    let pads = &out.doc.primitives.pads;
    let count = pads.len();
    let mut cached = Vec::new();
    let mut missing = 0;
    for (i, p) in pads.iter().enumerate() {
        if !only(i) || (matches!(kind, MaskKind::Paste) && p.hole > 0.0) {
            continue;
        }
        match rule_cache(p, kind).and_then(length) {
            Some(v) if same(v, value) => {}
            Some(_) => cached.push(i),
            None if follows_rule(p, kind) => missing += 1,
            None => {}
        }
    }
    if !cached.is_empty() {
        out.saved.resize(count, Saved::default());
        let pads = &mut out.doc.to_mut().primitives.pads;
        for &i in &cached {
            let saved = rule_cache(&pads[i], kind);
            *own_expansion(&mut pads[i], kind) = saved;
            match kind {
                MaskKind::Solder => out.saved[i].mask = true,
                MaskKind::Paste => out.saved[i].paste = true,
            }
        }
    }
    report_rule_cache(kind, why, cached.len(), missing, report);
}

/// Report once for `kind` how many pads took their saved value (`used`)
/// and how many follow the rule with none to take (`missing`), and `why`.
fn report_rule_cache(kind: MaskKind, why: &str, used: usize, missing: usize, report: &mut Report) {
    let name = kind_name(kind);
    let what = name.replace('_', " ");
    let because = if why == "unread" {
        format!("the board's {what} rules do not read")
    } else {
        format!("the narrower {what} rules are not imported")
    };
    if used > 0 {
        report.warn_detail(
            "pcb.rule_cache_used",
            format!(
                "{used} pad(s) take the {what} expansion they saved from the board's rules as their own, as {because}"
            ),
            serde_json::json!({ "rule": name, "pads": used, "why": why }),
        );
    }
    if missing > 0 {
        report.warn_detail(
            "pcb.rule_cache_missing",
            format!(
                "{missing} pad(s) follow the board's {what} rule with no value saved from it that reads (mode 0, or mode 1 without one); they take the board's value, which may not be theirs, as {because}"
            ),
            serde_json::json!({ "rule": name, "pads": missing, "why": why }),
        );
    }
}

/// Report once the pads whose saved value of `kind` differs from the
/// board's `value`, which they keep.
/// Report once the pads whose saved value of `kind` differs from the value
/// `expected` gives them (none: not judged), which they keep: the board's
/// value, or with narrower rules (`of_rule`) the covering rule's (#50).
pub(crate) fn report_cache_differs(
    pads: &[apcb::Pad],
    kind: MaskKind,
    expected: &dyn Fn(usize) -> Option<MaskValue>,
    of_rule: bool,
    report: &mut Report,
) {
    let differ: Vec<&str> = (pads.iter().enumerate())
        .filter(|(i, p)| {
            let saved = rule_cache(p, kind).and_then(length);
            saved.zip(expected(*i)).is_some_and(|(s, e)| !same(s, e))
        })
        .map(|(_, p)| p.name.as_str())
        .collect();
    if differ.is_empty() {
        return;
    }
    let name = kind_name(kind);
    let what = name.replace('_', " ");
    let (against, used) = if of_rule {
        ("the value of the rule that covers them", "the rule's value")
    } else {
        ("the board's value", "the board's value")
    };
    let first = &differ[..differ.len().min(FIRST_PADS)];
    report.warn_detail(
        "pcb.rule_cache_differs",
        format!(
            "{} pad(s) saved a {what} expansion from the board's rules that differs from {against} (first: {}); {used} is used",
            differ.len(),
            first.join(", ")
        ),
        serde_json::json!({ "rule": name, "pads": differ.len(), "first": first }),
    );
}

/// The value in mils pad `p` saved from the board's rules for `kind`
/// (mode byte 1), when it reads as a value that can be stored.
pub(crate) fn rule_cache(p: &apcb::Pad, kind: MaskKind) -> Option<f64> {
    let saved = match kind {
        MaskKind::Solder => p.mask_rule_cache,
        MaskKind::Paste => p.paste_rule_cache,
    };
    saved.filter(|e| length(*e).is_some())
}

/// Whether pad `p`'s mode byte for `kind` says it follows the board's
/// rule: 1, or 0 (`docs/FORMAT_NOTES.md`, "Pad mask and paste expansion").
/// Narrower than `pad_openings::takes_rule`: a pad counted as having no
/// saved value must hold a known rule mode, not a missing or unknown one.
pub(crate) fn follows_rule(p: &apcb::Pad, kind: MaskKind) -> bool {
    let mode = match kind {
        MaskKind::Solder => p.mask_mode,
        MaskKind::Paste => p.paste_mode,
    };
    matches!(mode, Some(0 | 1))
}

/// Pad `p`'s own expansion of `kind`, in mils.
pub(crate) fn own_expansion(p: &mut apcb::Pad, kind: MaskKind) -> &mut Option<f64> {
    match kind {
        MaskKind::Solder => &mut p.mask_expansion,
        MaskKind::Paste => &mut p.paste_expansion,
    }
}

/// Whether two values are the same to the file's resolution.
pub(crate) fn same(a: MaskValue, b: MaskValue) -> bool {
    match (a, b) {
        (MaskValue::Length { mm: a }, MaskValue::Length { mm: b }) => (a - b).abs() <= SAME_MM,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altium_format::Params;
    use altium_format::pcb_rules::Rules;

    fn rule(text: &str) -> Rule {
        Rule {
            number: 0,
            params: Params::parse(text.as_bytes()),
        }
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.items().iter().map(|i| i.code).collect()
    }

    fn board(rules: Vec<Rule>, unread: bool) -> PcbDoc {
        PcbDoc {
            rules: Rules {
                rules,
                unread,
                error: None,
            },
            ..Default::default()
        }
    }

    const WIDE: &str = "|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|ENABLED=TRUE";

    #[test]
    fn the_whole_board_rules_become_the_value_rule() {
        let doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=4mil|ISTENTINGTOP=FALSE"
                )),
                rule(&format!(
                    "|RULEKIND=PasteMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=-2mil"
                )),
            ],
            false,
        );
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report).value();
        assert_eq!(got.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(got.paste, MaskValue::Length { mm: -0.0508 });
        assert!(report.is_empty(), "{:?}", codes(&report));
    }

    #[test]
    fn a_narrower_rule_is_reported_and_the_highest_whole_board_one_wins() {
        let rules = vec![
            // First in the stream but lower in priority: taking the first
            // board-wide rule would give 2 mil.
            rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=3|EXPANSION=2mil"
            )),
            rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=2|EXPANSION=4mil"
            )),
            // Above the winner: it would apply to vias, so it is a loss.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=1|EXPANSION=0mil|ISTENTINGTOP=TRUE",
            ),
            // Below the winner: the board-wide rule covers its objects first.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=InNet('GND')|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=4|EXPANSION=1mil",
            ),
            // A disabled rule applies to nothing: no loss.
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsPad|SCOPE2EXPRESSION=All\
                 |ENABLED=FALSE|PRIORITY=0|EXPANSION=9mil",
            ),
        ];
        let doc = board(rules, false);
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report).value();
        assert_eq!(got.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(got.paste, MaskValue::ZERO);
        let item = &report.items()[0];
        assert_eq!(item.code, "pcb.mask_rule_narrower");
        assert_eq!(item.detail["count"], 1);
        assert_eq!(item.detail["rule"], "solder_mask");
        assert_eq!(codes(&report), ["pcb.mask_rule_narrower"]);
    }

    #[test]
    fn rules_of_a_kind_with_no_enabled_board_wide_one_are_reported_as_none() {
        let rules = vec![
            rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsVia|SCOPE2EXPRESSION=All\
                 |ENABLED=TRUE|PRIORITY=2|EXPANSION=1mil",
            ),
            rule(
                "|RULEKIND=PasteMaskExpansion|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All\
                 |ENABLED=FALSE|PRIORITY=1|EXPANSION=-2mil",
            ),
        ];
        let doc = board(rules, false);
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report).value();
        assert_eq!(got.solder, MaskValue::ZERO);
        assert_eq!(got.paste, MaskValue::ZERO);
        assert_eq!(
            codes(&report),
            [
                "pcb.mask_rule_narrower",
                "pcb.mask_rule_none",
                "pcb.mask_rule_none"
            ]
        );
        let items = report.items();
        assert_eq!(items[0].detail["count"], 1);
        assert_eq!(items[1].detail["rule"], "solder_mask");
        assert_eq!(items[2].detail["rule"], "paste");
        assert!(
            items[1..]
                .iter()
                .all(|i| !i.message.contains("board-wide rule")),
            "{items:?}"
        );
        // No rule of a kind at all says nothing.
        let mut quiet = Report::default();
        mask_rule(&board(Vec::new(), false), &mut quiet);
        assert!(quiet.is_empty(), "{:?}", codes(&quiet));
    }

    #[test]
    fn a_tenting_or_unreadable_rule_is_reported() {
        let doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=4mil|ISTENTINGTOP=TRUE"
                )),
                rule(&format!(
                    "|RULEKIND=PasteMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=wide"
                )),
            ],
            true,
        );
        let mut report = Report::default();
        let got = mask_rule(&doc, &mut report).value();
        assert_eq!(got.solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(got.paste, MaskValue::ZERO);
        assert_eq!(
            codes(&report),
            [
                "pcb.rules_unread",
                "pcb.mask_rule_tenting",
                "pcb.mask_rule_unread"
            ]
        );
    }

    #[test]
    fn only_a_value_of_the_pad_own_is_carried() {
        let pad = apcb::Pad {
            mask_expansion: Some(2.0),
            paste_expansion: None,
            ..Default::default()
        };
        assert_eq!(
            pad_mask(&pad),
            PadMask {
                solder: Some(MaskValue::Length { mm: 0.0508 }),
                paste: None,
            }
        );
        assert!(pad_mask(&apcb::Pad::default()).is_rule());
    }

    /// Mode byte 0 is read as following the rule, as 1 is (assumed,
    /// `docs/FORMAT_NOTES.md`), and nothing is reported pad by pad.
    #[test]
    fn pads_with_mode_zero_follow_the_rule_unreported() {
        let mut doc = PcbDoc::default();
        for (paste, mask) in [(Some(0), Some(1)), (Some(1), Some(0)), (Some(0), Some(0))] {
            doc.primitives.pads.push(apcb::Pad {
                paste_mode: paste,
                mask_mode: mask,
                ..Default::default()
            });
        }
        let mut report = Report::default();
        report_modes(&doc, &mut report);
        assert!(report.is_empty(), "{:?}", codes(&report));
        assert!(doc.primitives.pads.iter().all(|p| pad_mask(p).is_rule()));
    }

    fn cached_pad(name: &str, mask_mode: u8, mask_cache: Option<f64>) -> apcb::Pad {
        apcb::Pad {
            name: name.into(),
            mask_mode: Some(mask_mode),
            paste_mode: Some(0),
            mask_rule_cache: mask_cache,
            ..Default::default()
        }
    }

    /// Narrower mask rules cover some pads: the pads that saved a value
    /// from the rules other than the board's (mode 1) take it as their
    /// own, reported once with the count. Pad "4" saved the board's own
    /// 4 mil, so it stays on the rule (no own value, not counted): the
    /// result is the same, and the pad keeps following the board's rule.
    /// Pad "3" (mode 0) has no saved value to take; it takes the board's
    /// value and is counted apart.
    #[test]
    fn on_a_scoped_board_saved_pads_take_their_cached_value() {
        let mut doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=2|EXPANSION=4mil"
                )),
                // A scope no pad fact answers (#50): the rule that covers
                // each pad is not known, so the saved values are taken.
                rule(
                    "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=IsTestpoint\
                     |SCOPE2EXPRESSION=All|ENABLED=TRUE|PRIORITY=1|EXPANSION=1mil",
                ),
            ],
            false,
        );
        doc.primitives.pads = vec![
            cached_pad("1", 1, Some(1.0)),
            cached_pad("2", 1, Some(1.0)),
            cached_pad("3", 0, None),
            cached_pad("4", 1, Some(4.0)),
        ];
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert!(rules.solder.scoped && !rules.paste.scoped);
        let out = with_rule_cache(&doc, &rules, &mut report);
        let own: Vec<Option<MaskValue>> = out
            .doc
            .primitives
            .pads
            .iter()
            .map(|p| pad_mask(p).solder)
            .collect();
        let one = Some(MaskValue::Length { mm: 0.0254 });
        assert_eq!(own, [one, one, None, None]);
        assert!(
            out.doc
                .primitives
                .pads
                .iter()
                .all(|p| pad_mask(p).paste.is_none())
        );
        let saved: Vec<Saved> = (0..4).map(|i| out.saved(i)).collect();
        let mask = Saved {
            mask: true,
            paste: false,
            ..Default::default()
        };
        assert_eq!(saved, [mask, mask, Saved::default(), Saved::default()]);
        assert_eq!(rules.value().solder, MaskValue::Length { mm: 0.1016 });
        assert_eq!(
            codes(&report),
            [
                "pcb.mask_rule_narrower",
                "pcb.rule_scope_skipped",
                "pcb.mask_rule_scoped",
                "pcb.rule_cache_used",
                "pcb.rule_cache_missing"
            ]
        );
        let used = &report.items()[3];
        assert_eq!(used.detail["rule"], "solder_mask");
        assert_eq!(used.detail["pads"], 2);
        assert_eq!(used.detail["why"], "scoped");
        let missing = &report.items()[4];
        assert_eq!(missing.detail["rule"], "solder_mask");
        assert_eq!(missing.detail["pads"], 1);
        assert_eq!(missing.detail["why"], "scoped");
        assert!(
            report.items()[2].message.contains("saved value"),
            "{}",
            report.items()[2].message
        );
    }

    /// With no narrower rule, a saved value that differs from the board's
    /// is reported once, with the count and the first pads; the board's
    /// value stands. A saved value equal to it to the file's resolution,
    /// and a pad in mode 0, say nothing.
    #[test]
    fn a_differing_cache_keeps_the_board_value_and_is_reported() {
        let mut doc = board(
            vec![rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=0.1mm"
            ))],
            false,
        );
        let mut pads: Vec<apcb::Pad> = (1..=7)
            .map(|n| cached_pad(&n.to_string(), 1, Some(2.0)))
            .collect();
        // 0.1 mm saved in whole 1/10000 mil.
        pads.push(cached_pad("same", 1, Some(3.937)));
        pads.push(cached_pad("zero", 0, None));
        doc.primitives.pads = pads;
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        let out = with_rule_cache(&doc, &rules, &mut report);
        assert!(matches!(out.doc, Cow::Borrowed(_)));
        assert!(
            out.doc
                .primitives
                .pads
                .iter()
                .all(|p| pad_mask(p).is_rule())
        );
        assert_eq!(out.saved(0), Saved::default());
        assert_eq!(codes(&report), ["pcb.rule_cache_differs"]);
        let item = &report.items()[0];
        assert_eq!(item.detail["rule"], "solder_mask");
        assert_eq!(item.detail["pads"], 7);
        assert_eq!(
            item.detail["first"],
            serde_json::json!(["1", "2", "3", "4", "5"])
        );
        assert!(
            item.message.contains("first: 1, 2, 3, 4, 5"),
            "{}",
            item.message
        );
    }

    /// When the rules do not read, a saved value is the only evidence of
    /// the rule: pads in mode 1 take it, reported as used, not as
    /// differing. The whole stream unread covers both kinds; a value that
    /// does not read covers its own kind only.
    #[test]
    fn when_the_rules_do_not_read_saved_pads_take_their_cached_value() {
        let mut pad = cached_pad("1", 1, Some(2.0));
        pad.paste_mode = Some(1);
        pad.paste_rule_cache = Some(-1.0);
        let pads = vec![pad, cached_pad("2", 0, None)];
        let two = Some(MaskValue::Length { mm: 0.0508 });
        let minus_one = Some(MaskValue::Length { mm: -0.0254 });

        // The stream ends in a record that does not read; the board-wide
        // mask rule before it read.
        let mut doc = board(
            vec![rule(&format!(
                "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=4mil"
            ))],
            true,
        );
        doc.primitives.pads = pads.clone();
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert!(rules.solder.unread && rules.paste.unread);
        let out = with_rule_cache(&doc, &rules, &mut report);
        let own = pad_mask(&out.doc.primitives.pads[0]);
        assert_eq!((own.solder, own.paste), (two, minus_one));
        assert!(pad_mask(&out.doc.primitives.pads[1]).is_rule());
        assert_eq!(
            out.saved(0),
            Saved {
                mask: true,
                paste: true,
                ..Default::default()
            }
        );
        // Pad "2" (mode 0 for both) has no saved value to take: counted
        // for each kind.
        assert_eq!(
            codes(&report),
            [
                "pcb.rules_unread",
                "pcb.rule_cache_used",
                "pcb.rule_cache_missing",
                "pcb.rule_cache_used",
                "pcb.rule_cache_missing",
                "pcb.paste_rule_unused",
                "pcb.rule_tenting_unused"
            ]
        );
        assert!(
            report.items()[1..5]
                .iter()
                .all(|i| i.detail["why"] == "unread" && i.detail["pads"] == 1)
        );
        // Both pads follow the paste rule, whose sizing is not known (#43),
        // and the mask rule, whose tenting is not known (#41).
        for item in &report.items()[5..7] {
            assert_eq!(item.detail["why"], "unread");
            assert_eq!(item.detail["count"], 2);
        }

        // Only the paste rule's value does not read: the mask rule stands,
        // and the pad's differing saved mask value is reported.
        let mut doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=SolderMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=4mil"
                )),
                rule(&format!(
                    "|RULEKIND=PasteMaskExpansion{WIDE}|PRIORITY=1|EXPANSION=wide"
                )),
            ],
            false,
        );
        doc.primitives.pads = pads;
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert!(!rules.solder.unread && rules.paste.unread);
        assert_eq!(rules.value().paste, MaskValue::ZERO);
        let out = with_rule_cache(&doc, &rules, &mut report);
        let own = pad_mask(&out.doc.primitives.pads[0]);
        assert_eq!((own.solder, own.paste), (None, minus_one));
        assert_eq!(
            codes(&report),
            [
                "pcb.mask_rule_unread",
                "pcb.rule_cache_differs",
                "pcb.rule_cache_used",
                "pcb.rule_cache_missing"
            ]
        );
        let used = &report.items()[2];
        assert_eq!(used.detail["rule"], "paste");
        assert_eq!(used.detail["why"], "unread");
        assert!(used.message.contains("do not read"), "{}", used.message);
    }

    /// Under a narrower paste rule with no pad that can take a saved
    /// value, the pads left on the board's value are still reported: a
    /// mode 1 pad whose saved value does not read and one with none are
    /// counted. A drilled pad's paste is never judged, so it is neither
    /// taken nor counted, and a pad of its own value (mode 2) is not
    /// counted.
    #[test]
    fn on_a_scoped_board_pads_with_no_saved_value_are_counted_alone() {
        let mut doc = board(
            vec![
                rule(&format!(
                    "|RULEKIND=PasteMaskExpansion{WIDE}|PRIORITY=2|EXPANSION=0mil"
                )),
                // A scope no pad fact answers (#50): the rule is not known.
                rule(
                    "|RULEKIND=PasteMaskExpansion|SCOPE1EXPRESSION=IsTestpoint\
                     |SCOPE2EXPRESSION=All|ENABLED=TRUE|PRIORITY=1|EXPANSION=-2mil",
                ),
            ],
            false,
        );
        let paste_pad = |name: &str, mode: u8, cache: Option<f64>, hole: f64| apcb::Pad {
            name: name.into(),
            paste_mode: Some(mode),
            paste_rule_cache: cache,
            hole,
            ..Default::default()
        };
        let mut own = paste_pad("own", 2, None, 0.0);
        own.paste_expansion = Some(-1.0);
        doc.primitives.pads = vec![
            paste_pad("unread", 1, Some(f64::NAN), 0.0),
            paste_pad("none", 1, None, 0.0),
            paste_pad("drilled", 1, Some(-2.0), 10.0),
            paste_pad("drilled0", 0, None, 10.0),
            own,
        ];
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert!(rules.paste.scoped);
        let out = with_rule_cache(&doc, &rules, &mut report);
        assert!(matches!(out.doc, Cow::Borrowed(_)));
        assert_eq!(out.saved(2), Saved::default());
        assert_eq!(pad_mask(&out.doc.primitives.pads[2]).paste, None);
        assert_eq!(
            codes(&report),
            [
                "pcb.mask_rule_narrower",
                "pcb.rule_scope_skipped",
                "pcb.mask_rule_scoped",
                "pcb.rule_cache_missing"
            ]
        );
        let missing = &report.items()[3];
        assert_eq!(missing.detail["rule"], "paste");
        assert_eq!(missing.detail["pads"], 2);
        assert_eq!(missing.detail["why"], "scoped");
        assert!(
            missing
                .message
                .starts_with("2 pad(s) follow the board's paste rule"),
            "{}",
            missing.message
        );
    }

    /// A mask rule's second scope does not narrow it: SCOPE1 `All` is
    /// board-wide, nothing is scoped.
    #[test]
    fn a_rule_with_scope1_all_and_a_narrow_scope2_is_board_wide() {
        let doc = board(
            vec![rule(
                "|RULEKIND=SolderMaskExpansion|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=IsPad\
                 |ENABLED=TRUE|PRIORITY=1|EXPANSION=4mil",
            )],
            false,
        );
        let mut report = Report::default();
        let rules = mask_rule(&doc, &mut report);
        assert_eq!(rules.solder.value, MaskValue::Length { mm: 0.1016 });
        assert!(!rules.solder.scoped);
        assert!(report.is_empty(), "{:?}", codes(&report));
    }

    #[test]
    fn a_mode_byte_above_2_is_reported_pad_by_pad() {
        let doc = PcbDoc {
            primitives: apcb::Primitives {
                pads: vec![
                    apcb::Pad {
                        name: "3".into(),
                        paste_mode: Some(1),
                        mask_mode: Some(7),
                        mask_expansion: None,
                        ..Default::default()
                    },
                    apcb::Pad {
                        name: "4".into(),
                        paste_mode: Some(3),
                        mask_mode: Some(2),
                        mask_expansion: Some(1.0),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut report = Report::default();
        report_modes(&doc, &mut report);
        assert_eq!(
            codes(&report),
            ["pcb.pad_mode_unknown", "pcb.pad_mode_unknown"]
        );
        let items = report.items();
        assert_eq!(items[0].detail["pad"], "3");
        assert_eq!(items[0].detail["mode"], "mask");
        assert_eq!(items[0].detail["byte"], 7);
        assert_eq!(items[1].detail["pad"], "4");
        assert_eq!(items[1].detail["mode"], "paste");
        assert!(
            items[0].message.contains("which no file read so far shows"),
            "{}",
            items[0].message
        );
        // Such a pad sets no value of its own: it follows the board's rule.
        assert_eq!(pad_mask(&doc.primitives.pads[0]).solder, None);
    }
}
