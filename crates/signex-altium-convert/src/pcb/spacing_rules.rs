//! The board's hole to hole, solder mask sliver, silk to silk, component
//! clearance and height rules (#155). Signex has no board setup field for
//! them, so each is a line of the project's DRC rule text: board-wide,
//! and a height rule also for one side of the board. Fields:
//! `docs/FORMAT_NOTES.md`, "Design rules"; mapping and limits:
//! `docs/CONVERSION.md`, "Spacing and height rules".

use altium_format::params::parse_length_mils;
use altium_format::pcb::PcbDoc;
use altium_format::pcb_rules::Rule;
use serde_json::{Value, json};

use super::pour_rules::{is_all, length, name, scope};
use super::rule_text::{self, flag, ident, rules_of};
use crate::units::mm;

/// Every name of the kinds read here, for the kinds not imported.
pub(crate) const READ_KINDS: [&str; 7] = [
    "HoleToHoleClearance",
    "MinimumSolderMaskSliver",
    "SilkToSilkClearance",
    "SilkToSolderMaskClearance",
    "ComponentClearance",
    "Height",
    "MaxMinHeight",
];

/// A hole to hole rule's gap with no `GAP`, mil.
const HOLE_GAP_DEFAULT_MILS: f64 = 10.0;

/// A kind of rule read here.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    HoleSpacing,
    Sliver,
    SilkSpacing,
    SilkMask,
    Courtyard,
    Height,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::HoleSpacing,
        Kind::Sliver,
        Kind::SilkSpacing,
        Kind::SilkMask,
        Kind::Courtyard,
        Kind::Height,
    ];

    fn names(self) -> &'static [&'static str] {
        match self {
            Kind::HoleSpacing => &["HoleToHoleClearance"],
            Kind::Sliver => &["MinimumSolderMaskSliver"],
            Kind::SilkSpacing => &["SilkToSilkClearance"],
            Kind::SilkMask => &["SilkToSolderMaskClearance"],
            Kind::Courtyard => &["ComponentClearance"],
            Kind::Height => &["Height", "MaxMinHeight"],
        }
    }

    fn rule_kind(self) -> &'static str {
        self.names()[0]
    }

    fn word(self) -> &'static str {
        match self {
            Kind::HoleSpacing => "hole to hole",
            Kind::Sliver => "solder mask sliver",
            Kind::SilkSpacing => "silk to silk",
            Kind::SilkMask => "silk to solder mask",
            Kind::Courtyard => "component clearance",
            Kind::Height => "height",
        }
    }

    /// The rule text's target, field and operator.
    fn limit(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Kind::HoleSpacing => ("hole", "spacing", ">="),
            Kind::Sliver => ("mask", "sliver", ">="),
            Kind::SilkSpacing => ("silk", "spacing", ">="),
            Kind::SilkMask => ("silk", "pad_clearance", ">="),
            Kind::Courtyard => ("courtyard", "spacing", ">="),
            Kind::Height => ("component", "height", "<="),
        }
    }

    /// The field holding the value (a component clearance rule's `GAP` is
    /// its horizontal gap).
    fn key(self) -> &'static str {
        match self {
            Kind::HoleSpacing | Kind::Courtyard => "GAP",
            Kind::Sliver => "MINSOLDERMASKWIDTH",
            Kind::SilkSpacing => "SILKTOSILKCLEARANCE",
            Kind::SilkMask => "MINSILKSCREENTOMASKGAP",
            Kind::Height => "MAXHEIGHT",
        }
    }

    /// Whether the rule covers pairs of objects (both scopes read).
    fn pairs(self) -> bool {
        !matches!(self, Kind::Sliver | Kind::Height)
    }
}

/// What a rule covers: the board, or one side of it (height rules).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cover {
    Board,
    Side(&'static str),
}

impl Cover {
    fn when(self) -> String {
        match self {
            Cover::Board => String::new(),
            Cover::Side(token) => format!(" when layer == {token}"),
        }
    }
}

/// What the board's spacing and height rules give.
#[derive(Default)]
pub(crate) struct Plan {
    /// Lines of the project's DRC rule text.
    pub(crate) lines: Vec<String>,
    pub(crate) notes: Vec<(&'static str, String, Value)>,
    ids: Vec<String>,
}

impl Plan {
    fn note(&mut self, code: &'static str, message: impl Into<String>, detail: Value) {
        self.notes.push((code, message.into(), detail));
    }

    /// What the rule covers, or `None` (said) for a scope not carried.
    fn cover(&mut self, kind: Kind, rule: &Rule) -> Option<Cover> {
        let first = scope(rule, 1);
        let cover = if is_all(&first) {
            Some(Cover::Board)
        } else if kind == Kind::Height {
            side(&first).map(Cover::Side)
        } else {
            None
        };
        let second_ok = !kind.pairs() || is_all(&scope(rule, 2));
        if let Some(cover) = cover
            && second_ok
        {
            return Some(cover);
        }
        let rname = name(rule);
        let why = if kind == Kind::Height {
            "Signex keeps a height rule for the whole board or one side only"
        } else {
            "Signex keeps this rule for the whole board only"
        };
        self.note(
            "pcb.rule_scoped",
            format!("{} rule {rname} is not carried: {why}", kind.word()),
            json!({ "rule": rname, "rule_kind": kind.rule_kind(), "scope1": first, "scope2": scope(rule, 2) }),
        );
        None
    }

    /// The rule's value in mm, or `None`: a value that does not read or
    /// is missing with no known default (said), or 0 or less (not
    /// checked; silk to silk keeps 0, which still finds overlapping silk).
    fn value(&mut self, kind: Kind, rule: &Rule, quiet: bool) -> Option<f64> {
        let rname = name(rule);
        let key = kind.key();
        let text = rule.params.get(key);
        let mils = match (text, kind) {
            (None, Kind::HoleSpacing) => Some(HOLE_GAP_DEFAULT_MILS),
            (None, _) => None,
            (Some(t), _) => parse_length_mils(t).filter(|v| v.is_finite()),
        };
        let Some(mils) = mils else {
            if !quiet {
                self.note(
                    "pcb.rule_value_unread",
                    format!(
                        "{} rule {rname}: its {key} does not read; it is not carried",
                        kind.word()
                    ),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "field": key }),
                );
            }
            return None;
        };
        if mils <= 0.0 && matches!(kind, Kind::SilkSpacing | Kind::SilkMask) {
            // Signex's silk to silk and silk to pad limits at 0 still find
            // silk that overlaps; with no line they check no silk at all.
            return Some(0.0);
        }
        if mils <= 0.0 {
            if !quiet {
                self.note(
                    "pcb.rule_not_checked",
                    format!("{} rule {rname} has a value of 0 or less, which checks nothing; no line is written", kind.word()),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "field": key }),
                );
            }
            return None;
        }
        Some(mm(mils))
    }

    /// What the rule holds that Signex does not check.
    fn unheld(&mut self, kind: Kind, rule: &Rule) {
        let rname = name(rule);
        match kind {
            Kind::HoleSpacing if flag(rule, "ALLOWSTACKEDMICROVIAS") == Some(true) => self.note(
                "pcb.hole_spacing_stacked",
                format!(
                    "hole to hole rule {rname} lets stacked microvias touch; Signex has no such exemption"
                ),
                json!({ "rule": rname }),
            ),
            Kind::Courtyard => self.note(
                "pcb.component_clearance_courtyard",
                format!(
                    "component clearance rule {rname} is checked between courtyards in Signex; its vertical gap and check mode are not carried"
                ),
                json!({ "rule": rname }),
            ),
            Kind::SilkMask => {
                let exposed = rule.params.get("CLEARANCETOEXPOSEDCOPPER").is_some();
                self.note(
                    "pcb.silk_mask_as_pad",
                    format!(
                        "silk to solder mask rule {rname} is checked in Signex from silk to pad copper, not to the mask opening"
                    ),
                    json!({ "rule": rname, "exposed_copper_unheld": exposed }),
                );
            }
            Kind::Height => {
                self.note(
                    "pcb.height_rule_bodies",
                    format!(
                        "height rule {rname} is checked in Signex against each part's 3D body from its library; a part with no 3D model is not measured"
                    ),
                    json!({ "rule": rname }),
                );
                let set: Vec<&str> = (["MINHEIGHT", "PREFHEIGHT"].into_iter())
                    .filter(|k| {
                        (rule.params.get(k)).and_then(parse_length_mils).is_some_and(|v| v > 0.0)
                    })
                    .collect();
                if !set.is_empty() {
                    self.note(
                        "pcb.height_rule_min",
                        format!(
                            "height rule {rname}: its smallest and preferred heights are not carried; Signex checks the largest only"
                        ),
                        json!({ "rule": rname, "fields": set }),
                    );
                }
            }
            _ => {}
        }
    }

    fn line(&mut self, kind: Kind, prefix: &str, rule: &str, cover: Cover, mm: f64) {
        let (target, field, op) = kind.limit();
        let suffix = match cover {
            Cover::Board => String::new(),
            Cover::Side(token) => token.to_ascii_lowercase(),
        };
        let id = ident(&mut self.ids, target, rule, &suffix);
        self.lines.push(format!(
            "{prefix}rule {id} on {target}{} require {field} {op} {}mm then error",
            cover.when(),
            length(mm)
        ));
    }

    /// A rule for one side that writes no line (a value of 0 or one that
    /// does not read) still applies to that side in the source, above the
    /// rules below it; Signex applies the board-wide line there instead.
    fn side_replaced(&mut self, kind: Kind, kept: &[(Cover, String)], written: &[bool]) {
        let board = (kept.iter().zip(written))
            .find(|((c, _), w)| *c == Cover::Board && **w)
            .map(|((_, r), _)| r.clone());
        let Some(board) = board else {
            return;
        };
        for ((cover, rule), _) in kept.iter().zip(written).filter(|(_, w)| !**w) {
            let Cover::Side(side) = *cover else {
                continue;
            };
            self.note(
                "pcb.rule_side_replaced",
                format!(
                    "{} rule {rule} writes no line, so on {side} Signex applies rule {board} instead",
                    kind.word()
                ),
                json!({ "rule": rule, "rule_kind": kind.rule_kind(), "side": side, "signex_rule": board }),
            );
        }
    }

    /// A rule written disabled: kept as written disabled where it is
    /// carried, a board-wide one too (no board setup field holds these).
    fn disabled(&mut self, kind: Kind, rule: &Rule) {
        let mut quiet = Plan::default();
        let Some(cover) = quiet.cover(kind, rule) else {
            return;
        };
        if let Some(value) = quiet.value(kind, rule, true) {
            self.line(kind, "disabled ", &name(rule), cover, value);
        }
    }
}

/// The copper side a height rule's scope names: `OnTop` / `OnTopLayer`
/// and `OnBottom` / `OnBottomLayer`.
fn side(text: &str) -> Option<&'static str> {
    match text.trim().to_ascii_lowercase().as_str() {
        "ontop" | "ontoplayer" => Some("TopCopper"),
        "onbottom" | "onbottomlayer" => Some("BottomCopper"),
        _ => None,
    }
}

/// The plan of `doc`'s spacing and height rules: per kind, by priority,
/// first match; a rule below one for the same objects never applies.
pub(crate) fn plan(doc: &PcbDoc) -> Plan {
    let mut plan = Plan::default();
    for kind in Kind::ALL {
        let mut kept: Vec<(Cover, String)> = Vec::new();
        let mut written: Vec<bool> = Vec::new();
        let rules = rule_text::ranked(&doc.rules.rules, kind.names(), |rule| {
            (plan.notes).push(rule_text::uncertain(kind.word(), kind.rule_kind(), rule));
        });
        for rule in rules {
            let Some(cover) = plan.cover(kind, rule) else {
                continue;
            };
            let rname = name(rule);
            let by = (kept.iter())
                .find(|(c, _)| *c == Cover::Board || *c == cover)
                .map(|(_, r)| r.clone());
            if let Some(by) = by {
                plan.note(
                    "pcb.rule_shadowed",
                    format!(
                        "{} rule {rname} ranks below rule {by}, which covers the same objects, so it never applies",
                        kind.word()
                    ),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "by": by }),
                );
                continue;
            }
            let value = plan.value(kind, rule, false);
            if let Some(value) = value {
                plan.line(kind, "", &rname, cover, value);
            }
            plan.unheld(kind, rule);
            kept.push((cover, rname));
            written.push(value.is_some());
        }
        plan.side_replaced(kind, &kept, &written);
        for rule in rules_of(&doc.rules.rules, kind.names(), false) {
            plan.disabled(kind, rule);
        }
    }
    plan
}

#[cfg(test)]
#[path = "spacing_rules_tests.rs"]
mod tests;
