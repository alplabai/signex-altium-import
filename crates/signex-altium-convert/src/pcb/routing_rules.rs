//! The board's width, routing via and hole size rules (#155). A
//! board-wide rule sets the board setup's values where the setup has a
//! field for them, and is also written as a board-wide line of the
//! project's DRC rule text: Signex checks only limits a written rule sets,
//! not the setup's minimums. Each rule for a net or a net class becomes a
//! line too. Fields: `docs/FORMAT_NOTES.md`, "Design rules"; mapping and
//! limits: `docs/CONVERSION.md`, "Width, via and hole rules".

use std::collections::BTreeMap;

use altium_format::params::parse_length_mils;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::Rule;
use serde_json::{Value, json};
use signex_types::net_class::NetClass;
use signex_types::pcb::{
    PCB_DEFAULT_TRACE_WIDTH_MM, PCB_DEFAULT_VIA_DIAMETER_MM, PCB_DEFAULT_VIA_DRILL_MM,
    PCB_TRACK_MIN_MM, PCB_VIA_MIN_DIAMETER_MM, PCB_VIA_MIN_DRILL_MM, PcbBoard, PcbSetup,
};

use super::LayerNames;
use super::clearance_rules::{Names, Shape, Side, same_mm, side};
use super::pour_rules::{length, name, scope};
use super::rule_text::{self, flag, ident, rules_of};
use crate::report::Report;
use crate::units::mm;

/// Every name of the kinds read here, for the kinds not imported.
pub(crate) const READ_KINDS: [&str; 6] = [
    "Width",
    "MaxMinWidth",
    "RoutingVias",
    "RoutingViaStyle",
    "HoleSize",
    "MaxMinHoleSize",
];

/// A width rule's limits with no `MINLIMIT` or `MAXLIMIT`, mil.
const WIDTH_DEFAULT_MILS: f64 = 10.0;
/// A hole size rule's absolute limits with no `MINLIMIT` / `MAXLIMIT`, mil.
const HOLE_MIN_DEFAULT_MILS: f64 = 1.0;
const HOLE_MAX_DEFAULT_MILS: f64 = 100.0;

/// A kind of rule read here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Width,
    Vias,
    Holes,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Width, Kind::Vias, Kind::Holes];

    /// The kind's names in the rules: its own and its other name.
    fn names(self) -> &'static [&'static str] {
        match self {
            Kind::Width => &READ_KINDS[0..2],
            Kind::Vias => &READ_KINDS[2..4],
            Kind::Holes => &READ_KINDS[4..6],
        }
    }

    /// The rule language's target.
    fn target(self) -> &'static str {
        match self {
            Kind::Width => "track",
            Kind::Vias => "via",
            Kind::Holes => "hole",
        }
    }

    /// The kind as the report says it.
    pub(super) fn word(self) -> &'static str {
        match self {
            Kind::Width => "width",
            Kind::Vias => "routing via",
            Kind::Holes => "hole size",
        }
    }

    pub(super) fn rule_kind(self) -> &'static str {
        self.names()[0]
    }
}

/// One limit as the rule text writes it: the field, at most or at least,
/// and the value, mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Limit {
    pub(super) field: &'static str,
    pub(super) at_most: bool,
    pub(super) mm: f64,
}

impl Limit {
    /// `field >= v` (or `<=`) from `mils`; `None` for a bound of 0, which
    /// writes no limit (see [`Read::zeros`]).
    fn of(field: &'static str, at_most: bool, mils: f64) -> Option<Self> {
        (mils > 0.0).then(|| Limit {
            field,
            at_most,
            mm: mm(mils),
        })
    }

    pub(super) fn text(&self) -> String {
        let op = if self.at_most { "<=" } else { ">=" };
        format!("{} {op} {}mm", self.field, length(self.mm))
    }
}

fn limits_text(limits: &[Limit]) -> String {
    limits
        .iter()
        .map(Limit::text)
        .collect::<Vec<_>>()
        .join(" and ")
}

fn same_limits(a: &[Limit], b: &[Limit]) -> bool {
    a.len() == b.len()
        && (a.iter().zip(b))
            .all(|(x, y)| x.field == y.field && x.at_most == y.at_most && same_mm(x.mm, y.mm))
}

/// A preferred value: what the board setup, or a net class, keeps for
/// new copper.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Preferred {
    TraceWidth,
    ViaDiameter,
    ViaDrill,
}

/// What one rule holds, read.
#[derive(Debug, Default)]
pub(super) struct Read {
    pub(super) limits: Vec<Limit>,
    /// Width only: the limits on a copper layer of the board where they
    /// differ from the rule's own, by layer token.
    pub(super) layers: Vec<(String, Vec<Limit>)>,
    preferred: Vec<(Preferred, f64)>,
    /// A hole size rule in percent: Signex has no such limit, so nothing
    /// of it is written.
    pub(super) percent: bool,
    /// A hole size rule whose `ABSOLUTEVALUES` does not read: whether it
    /// checks in percent or absolute is not known, so nothing is written.
    pub(super) mode_unread: bool,
    /// The limits written as 0, read as no limit: by layer token (`None`
    /// for the rule's own), field and whether a maximum.
    zeros: Vec<(Option<String>, &'static str, bool)>,
}

/// The fields of the limits a rule writes as 0.
type Zeros = Vec<(&'static str, bool)>;

impl Read {
    /// Whether the source checks this rule's nets in a way Signex holds
    /// no limit for (in percent, or in a mode that does not read).
    pub(super) fn held_apart(&self) -> bool {
        self.percent || self.mode_unread
    }

    fn limit(&self, field: &str, at_most: bool) -> Option<f64> {
        (self.limits.iter())
            .find(|l| l.field == field && l.at_most == at_most)
            .map(|l| l.mm)
    }

    fn preferred(&self, which: Preferred) -> Option<f64> {
        (self.preferred.iter())
            .find(|(p, _)| *p == which)
            .map(|(_, v)| *v)
    }

    /// The limits on layer `token`: its own where it has them, else the
    /// rule's.
    pub(super) fn on(&self, token: Option<&str>) -> &[Limit] {
        (self.layers.iter())
            .find(|(t, _)| Some(t.as_str()) == token)
            .map_or(&self.limits, |(_, l)| l)
    }

    /// Whether limit `key` on layer `token` is written as 0: known to be
    /// no limit, where an absent one is not known.
    pub(super) fn written_zero(&self, token: Option<&str>, key: (&str, bool)) -> bool {
        let own = (self.layers.iter()).any(|(t, _)| Some(t.as_str()) == token);
        let on = if own { token } else { None };
        (self.zeros.iter()).any(|(t, f, m)| t.as_deref() == on && (*f, *m) == key)
    }

    fn zero(&mut self, token: Option<&str>, zeros: Zeros) {
        let token = token.map(str::to_string);
        (self.zeros).extend(zeros.into_iter().map(|(f, m)| (token.clone(), f, m)));
    }
}

/// A rule kept, highest priority first: its scope, name and what it holds.
pub(super) struct Kept {
    pub(super) shape: Shape,
    pub(super) rule: String,
    pub(super) read: Read,
}

/// A net class's preferred values from the rules for it, mm.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct ClassValues {
    pub(super) trace_width: Option<f64>,
    pub(super) via_diameter: Option<f64>,
    pub(super) via_drill: Option<f64>,
}

/// What the board's width, via and hole rules give.
#[derive(Default)]
pub(crate) struct Plan {
    /// Board setup values from the board-wide rules, mm.
    track_min_width: Option<f64>,
    trace_width: Option<f64>,
    via_min_diameter: Option<f64>,
    via_diameter: Option<f64>,
    via_min_drill: Option<f64>,
    via_drill: Option<f64>,
    /// Lines of the project's DRC rule text.
    pub(crate) lines: Vec<String>,
    /// Preferred values of the net classes, by folded class name.
    pub(super) classes: BTreeMap<String, ClassValues>,
    notes: Vec<(&'static str, String, Value)>,
    ids: Vec<String>,
}

/// The context one rule is read in, for what is said about it.
struct Ctx<'a> {
    kind: Kind,
    rule: &'a Rule,
    name: String,
}

impl Plan {
    pub(super) fn note(&mut self, code: &'static str, message: impl Into<String>, detail: Value) {
        self.notes.push((code, message.into(), detail));
    }

    /// Whether a board-wide minimum went to the setup, which Signex does
    /// not check.
    fn sets_setup_minimum(&self) -> bool {
        [
            self.track_min_width,
            self.via_min_diameter,
            self.via_min_drill,
        ]
        .iter()
        .any(Option::is_some)
    }

    /// A length field in mils: `Ok(None)` when absent, `Err` (said) when
    /// it does not read.
    fn length(&mut self, ctx: &Ctx, key: &str) -> Result<Option<f64>, ()> {
        let Some(text) = ctx.rule.params.get(key) else {
            return Ok(None);
        };
        match parse_length_mils(text).filter(|v| v.is_finite() && *v >= 0.0) {
            Some(v) => Ok(Some(v)),
            None => {
                self.note(
                    "pcb.rule_value_unread",
                    format!(
                        "{} rule {}: its {key} does not read; it is not carried",
                        ctx.kind.word(),
                        ctx.name
                    ),
                    json!({ "rule": ctx.name, "rule_kind": ctx.kind.rule_kind(), "field": key }),
                );
                Err(())
            }
        }
    }

    /// A length field with a default when absent; `None` when it does not
    /// read.
    fn length_or(&mut self, ctx: &Ctx, key: &str, default: f64) -> Option<f64> {
        self.length(ctx, key).ok().map(|v| v.unwrap_or(default))
    }

    fn read(&mut self, ctx: &Ctx, layers: Option<&LayerNames>) -> Read {
        match ctx.kind {
            Kind::Width => self.read_width(ctx, layers),
            Kind::Vias => self.read_vias(ctx),
            Kind::Holes => self.read_holes(ctx),
        }
    }

    /// A minimum and a maximum of `field` (mils) as limits, with those
    /// written as 0; both left out, and said, when the minimum is above
    /// the maximum, which the rule text refuses.
    fn bounds(
        &mut self,
        ctx: &Ctx,
        field: &'static str,
        min: Option<f64>,
        max: Option<f64>,
        on: Option<&str>,
    ) -> (Vec<Limit>, Zeros) {
        let zeros = [(min, false), (max, true)]
            .into_iter()
            .filter(|(v, _)| *v == Some(0.0))
            .map(|(_, at_most)| (field, at_most))
            .collect();
        let min = min.and_then(|v| Limit::of(field, false, v));
        let max = max.and_then(|v| Limit::of(field, true, v));
        if let (Some(lo), Some(hi)) = (min, max)
            && lo.mm > hi.mm
            && !same_mm(lo.mm, hi.mm)
        {
            self.note(
                "pcb.rule_min_above_max",
                format!(
                    "{} rule {}: its minimum is above its maximum{}, which no object meets; neither is carried",
                    ctx.kind.word(),
                    ctx.name,
                    on.map_or(String::new(), |t| format!(" on {t}"))
                ),
                json!({ "rule": ctx.name, "rule_kind": ctx.kind.rule_kind(), "min_mm": lo.mm, "max_mm": hi.mm, "layer": on }),
            );
            return (Vec::new(), Vec::new());
        }
        (min.into_iter().chain(max).collect(), zeros)
    }

    fn read_width(&mut self, ctx: &Ctx, layers: Option<&LayerNames>) -> Read {
        let min = self.length_or(ctx, "MINLIMIT", WIDTH_DEFAULT_MILS);
        let max = self.length_or(ctx, "MAXLIMIT", WIDTH_DEFAULT_MILS);
        let preferred = self.length(ctx, "PREFEREDWIDTH").ok().flatten();
        let (limits, zeros) = self.bounds(ctx, "width", min, max, None);
        let mut read = Read {
            preferred: (preferred.filter(|v| *v > 0.0).into_iter())
                .map(|v| (Preferred::TraceWidth, mm(v)))
                .collect(),
            limits,
            ..Read::default()
        };
        read.zero(None, zeros);
        let mut own_preferred = false;
        for (layer, keys) in layer_keys(ctx.rule) {
            let Some(token) = layers.and_then(|l| l.copper_of(layer)) else {
                // A layer the board's stack does not have.
                continue;
            };
            let token = token.to_string();
            let lmin = self.layer_length(ctx, keys.min, min);
            let lmax = self.layer_length(ctx, keys.max, max);
            let (on_layer, zeros) = self.bounds(ctx, "width", lmin, lmax, Some(token.as_str()));
            if !same_limits(&on_layer, &read.limits) {
                read.zero(Some(token.as_str()), zeros);
                read.layers.push((token, on_layer));
            }
            if let Some(p) = keys.preferred
                && parse_length_mils(p) != preferred
            {
                own_preferred = true;
            }
        }
        if own_preferred {
            self.note(
                "pcb.rule_preferred_unheld",
                format!(
                    "width rule {}: its preferred width on some layers is not carried; Signex keeps one preferred width",
                    ctx.name
                ),
                json!({ "rule": ctx.name, "rule_kind": ctx.kind.rule_kind(), "field": "_PREFWIDTH" }),
            );
        }
        if flag(ctx.rule, "IMPEDANCEPROFILEDRIVEN") == Some(true) {
            self.note(
                "pcb.rule_impedance",
                format!(
                    "width rule {}: widths from an impedance profile are not carried; its written widths are kept",
                    ctx.name
                ),
                json!({ "rule": ctx.name }),
            );
        }
        read
    }

    /// A layer's own value (the key's text), else the rule's own.
    fn layer_length(
        &mut self,
        ctx: &Ctx,
        text: Option<(&str, &str)>,
        own: Option<f64>,
    ) -> Option<f64> {
        match text {
            None => own,
            Some((key, _)) => self.length(ctx, key).ok().flatten(),
        }
    }

    fn read_vias(&mut self, ctx: &Ctx) -> Read {
        let mut read = Read::default();
        let mins = [("MINWIDTH", "diameter"), ("MINHOLEWIDTH", "drill")];
        for (key, field) in mins {
            if let Ok(Some(v)) = self.length(ctx, key) {
                read.limits.extend(Limit::of(field, false, v));
                if v == 0.0 {
                    read.zero(None, vec![(field, false)]);
                }
            }
        }
        let preferred = [
            ("WIDTH", Preferred::ViaDiameter),
            ("HOLEWIDTH", Preferred::ViaDrill),
        ];
        for (key, which) in preferred {
            if let Ok(Some(v)) = self.length(ctx, key)
                && v > 0.0
            {
                read.preferred.push((which, mm(v)));
            }
        }
        let maxes: Vec<&str> = (["MAXWIDTH", "MAXHOLEWIDTH"].into_iter())
            .filter(|k| matches!(self.length(ctx, k), Ok(Some(v)) if v > 0.0))
            .collect();
        if !maxes.is_empty() {
            self.note(
                "pcb.via_rule_max",
                format!(
                    "routing via rule {}: its largest via size is not carried; Signex has no such limit",
                    ctx.name
                ),
                json!({ "rule": ctx.name, "fields": maxes }),
            );
        }
        read
    }

    fn read_holes(&mut self, ctx: &Ctx) -> Read {
        let absolute = flag(ctx.rule, "ABSOLUTEVALUES");
        if absolute.is_none() && ctx.rule.params.get("ABSOLUTEVALUES").is_some() {
            // Absolute or in percent is not known: nothing is carried.
            self.note(
                "pcb.rule_value_unread",
                format!(
                    "hole size rule {}: its ABSOLUTEVALUES does not read; it is not carried",
                    ctx.name
                ),
                json!({ "rule": ctx.name, "rule_kind": ctx.kind.rule_kind(), "field": "ABSOLUTEVALUES" }),
            );
            return Read {
                mode_unread: true,
                ..Read::default()
            };
        }
        if absolute == Some(false) {
            self.note(
                "pcb.hole_rule_percent",
                format!(
                    "hole size rule {}: limits in percent of the land are not carried; Signex has no such limit",
                    ctx.name
                ),
                json!({ "rule": ctx.name }),
            );
            return Read {
                percent: true,
                ..Read::default()
            };
        }
        let min = self.length_or(ctx, "MINLIMIT", HOLE_MIN_DEFAULT_MILS);
        let max = self.length_or(ctx, "MAXLIMIT", HOLE_MAX_DEFAULT_MILS);
        let (limits, zeros) = self.bounds(ctx, "diameter", min, max, None);
        let mut read = Read {
            limits,
            ..Read::default()
        };
        read.zero(None, zeros);
        read
    }

    fn line(
        &mut self,
        kind: Kind,
        prefix: &str,
        rule: &str,
        suffix: &str,
        when: &str,
        limits: &[Limit],
    ) {
        if limits.is_empty() {
            return;
        }
        let id = ident(&mut self.ids, kind.target(), rule, suffix);
        self.lines.push(format!(
            "{prefix}rule {id} on {}{when} require {} then error",
            kind.target(),
            limits_text(limits)
        ));
    }

    /// A rule's lines with scope `when`: its own limits and its layers'.
    /// `prefix` is `"disabled "` for a rule written disabled, else empty.
    fn lines_of(&mut self, kind: Kind, prefix: &str, rule: &str, when: &str, read: &Read) {
        self.line(kind, prefix, rule, "", when, &read.limits);
        for (token, limits) in &read.layers {
            let on_layer = if when.is_empty() {
                format!(" when layer == {token}")
            } else {
                format!("{when} and layer == {token}")
            };
            self.line(
                kind,
                prefix,
                rule,
                &token.to_ascii_lowercase(),
                &on_layer,
                limits,
            );
        }
    }

    /// The board-wide rule: the setup takes what it has a field for, and
    /// the rule text all of its limits, as Signex checks only those.
    fn board(&mut self, kind: Kind, rule: &str, read: &Read) {
        match kind {
            Kind::Width => {
                self.track_min_width = read.limit("width", false);
                self.trace_width = read.preferred(Preferred::TraceWidth);
            }
            Kind::Vias => {
                self.via_min_diameter = read.limit("diameter", false);
                self.via_min_drill = read.limit("drill", false);
                self.via_diameter = read.preferred(Preferred::ViaDiameter);
                self.via_drill = read.preferred(Preferred::ViaDrill);
            }
            Kind::Holes => {}
        }
        self.lines_of(kind, "", rule, "", read);
        let defaults: Vec<(Option<f64>, f64)> = match kind {
            Kind::Width => vec![
                (self.track_min_width, PCB_TRACK_MIN_MM),
                (self.trace_width, PCB_DEFAULT_TRACE_WIDTH_MM),
            ],
            Kind::Vias => vec![
                (self.via_min_diameter, PCB_VIA_MIN_DIAMETER_MM),
                (self.via_min_drill, PCB_VIA_MIN_DRILL_MM),
                (self.via_diameter, PCB_DEFAULT_VIA_DIAMETER_MM),
                (self.via_drill, PCB_DEFAULT_VIA_DRILL_MM),
            ],
            Kind::Holes => Vec::new(),
        };
        let set: Vec<_> = (defaults.iter())
            .filter_map(|(v, d)| v.map(|v| (v, *d)))
            .collect();
        if !set.is_empty() && set.iter().all(|(v, d)| same_mm(*v, *d)) {
            self.note(
                "pcb.rule_default",
                format!(
                    "board-wide {} rule {rule}: its board setup values equal Signex's defaults",
                    kind.word()
                ),
                json!({ "rule": rule, "rule_kind": kind.rule_kind() }),
            );
        }
    }

    /// A scoped rule: its lines, and a net class's preferred values.
    fn scoped(&mut self, kind: Kind, rule: &str, shape: &Shape, read: &Read) {
        self.lines_of(kind, "", rule, &shape.when(), read);
        if read.preferred.is_empty() {
            return;
        }
        let Shape::Class(class) = shape else {
            self.note(
                "pcb.rule_preferred_unheld",
                format!(
                    "{} rule {rule}: its preferred size is not carried; only a net class keeps one",
                    kind.word()
                ),
                json!({ "rule": rule, "rule_kind": kind.rule_kind() }),
            );
            return;
        };
        let values = self.classes.entry(class.to_ascii_lowercase()).or_default();
        for (which, v) in &read.preferred {
            let slot = match which {
                Preferred::TraceWidth => &mut values.trace_width,
                Preferred::ViaDiameter => &mut values.via_diameter,
                Preferred::ViaDrill => &mut values.via_drill,
            };
            if slot.is_none() {
                *slot = Some(*v);
            }
        }
    }

    /// A rule written disabled: kept in the rule text as written disabled,
    /// not applied, as in the source; a board-wide one is said, as the
    /// board setup has no place for it. One whose scope does not read is
    /// said as for an enabled rule.
    fn disabled(&mut self, kind: Kind, rule: &Rule, names: &Names, layers: Option<&LayerNames>) {
        let rname = name(rule);
        let shape = match unary_shape(rule, names) {
            Ok(s) => s,
            Err(why) => {
                self.note(
                    "pcb.rule_scoped",
                    format!("disabled {} rule {rname} is not carried: {why}", kind.word()),
                    json!({ "rule": rname, "rule_kind": kind.rule_kind(), "scope1": scope(rule, 1) }),
                );
                return;
            }
        };
        if shape == Shape::Board {
            self.note(
                "pcb.rule_disabled",
                format!(
                    "board-wide {} rule {rname} is disabled; the board setup has no place for limits that do not apply, so it is not carried",
                    kind.word()
                ),
                json!({ "rule": rname, "rule_kind": kind.rule_kind() }),
            );
            return;
        }
        let ctx = Ctx {
            kind,
            rule,
            name: rname,
        };
        // What the rule holds is said only for rules that apply.
        let read = Plan::default().read(&ctx, layers);
        self.lines_of(kind, "disabled ", &ctx.name, &shape.when(), &read);
    }
}

/// A width rule's per-layer keys (`<LAYER>_MINWIDTH`, `_MAXWIDTH`,
/// `_PREFWIDTH`) by layer, with each key and its text.
#[derive(Default)]
struct LayerKeys<'a> {
    min: Option<(&'a str, &'a str)>,
    max: Option<(&'a str, &'a str)>,
    preferred: Option<&'a str>,
}

fn layer_keys(rule: &Rule) -> BTreeMap<Layer, LayerKeys<'_>> {
    let mut out: BTreeMap<Layer, LayerKeys> = BTreeMap::new();
    for (key, text) in rule.params.iter() {
        // Keys are as written; the reader matches them case aside.
        let upper = key.to_ascii_uppercase();
        let Some((layer, field)) = upper.rsplit_once('_') else {
            continue;
        };
        // `TOPLAYER`, `BOTTOMLAYER`, `MIDLAYER<n>`; a layer other than
        // copper has no copper token on the board and is left out there.
        let Some(layer) = Layer::from_name(layer) else {
            continue;
        };
        let keys = out.entry(layer).or_default();
        match field {
            "MINWIDTH" => keys.min = Some((key, text)),
            "MAXWIDTH" => keys.max = Some((key, text)),
            "PREFWIDTH" => keys.preferred = Some(text),
            _ => {}
        }
    }
    out
}

/// What a one-object rule covers: its first scope (as for the mask rule,
/// the second is not read).
fn unary_shape(rule: &Rule, names: &Names) -> Result<Shape, &'static str> {
    match side(&scope(rule, 1), names)? {
        Side::All => Ok(Shape::Board),
        Side::Net(n) => Ok(Shape::Net(n)),
        Side::Class(c) => Ok(Shape::Class(c)),
    }
}

/// The rules of `kind` that are enabled and ranked, highest first; one
/// whose `ENABLED` or `PRIORITY` does not read may rank anywhere, and is
/// said and left out.
fn ranked<'a>(plan: &mut Plan, kind: Kind, doc: &'a PcbDoc) -> Vec<&'a Rule> {
    rule_text::ranked(&doc.rules.rules, kind.names(), |rule| {
        (plan.notes).push(rule_text::uncertain(kind.word(), kind.rule_kind(), rule));
    })
}

/// The plan of `doc`'s width, via and hole rules: per kind, by priority,
/// first match. A rule below the board-wide one never applies.
pub(crate) fn plan(doc: &PcbDoc) -> Plan {
    let names = Names::of(doc);
    let layers = LayerNames::for_doc(doc).ok();
    let mut plan = Plan::default();
    for kind in Kind::ALL {
        let mut kept: Vec<Kept> = Vec::new();
        for rule in ranked(&mut plan, kind, doc) {
            let ctx = Ctx {
                kind,
                rule,
                name: name(rule),
            };
            let shape = match unary_shape(rule, &names) {
                Ok(s) => s,
                Err(why) => {
                    plan.note(
                        "pcb.rule_scoped",
                        format!("{} rule {} is not carried: {why}", kind.word(), ctx.name),
                        json!({ "rule": ctx.name, "rule_kind": kind.rule_kind(), "scope1": scope(rule, 1) }),
                    );
                    continue;
                }
            };
            let by = (kept.iter())
                .find(|k| k.shape == Shape::Board || k.shape == shape)
                .map(|k| k.rule.clone());
            if let Some(by) = by {
                plan.note(
                    "pcb.rule_shadowed",
                    format!(
                        "{} rule {} ranks below rule {by}, which covers the same objects, so it never applies",
                        kind.word(),
                        ctx.name
                    ),
                    json!({ "rule": ctx.name, "rule_kind": kind.rule_kind(), "by": by }),
                );
                continue;
            }
            let read = plan.read(&ctx, layers.as_ref());
            if read.held_apart() {
                // Applies in the source; nothing of it is written.
            } else if shape == Shape::Board {
                plan.board(kind, &ctx.name, &read);
            } else {
                plan.scoped(kind, &ctx.name, &shape, &read);
            }
            kept.push(Kept {
                shape,
                rule: ctx.name,
                read,
            });
        }
        reading::compare(&mut plan, kind, &kept, &names);
        for rule in rules_of(&doc.rules.rules, kind.names(), false) {
            plan.disabled(kind, rule, &names, layers.as_ref());
        }
    }
    plan
}

#[path = "routing_reading.rs"]
mod reading;

/// Set `board`'s setup from `doc`'s board-wide width and via rules, and
/// say what its width, via and hole rules leave out; once per board.
pub(crate) fn apply(doc: &PcbDoc, board: &mut PcbBoard, report: &mut Report) {
    let plan = plan(doc);
    if let Some(setup) = board.setup.as_mut() {
        set_setup(&plan, setup);
    }
    for (code, message, detail) in plan.notes {
        report.warn_detail(code, message, detail);
    }
}

fn set_setup(plan: &Plan, setup: &mut PcbSetup) {
    let fields = [
        (plan.track_min_width, &mut setup.track_min_width),
        (plan.trace_width, &mut setup.trace_width),
        (plan.via_min_diameter, &mut setup.via_min_diameter),
        (plan.via_min_drill, &mut setup.via_min_drill),
        (plan.via_diameter, &mut setup.via_diameter),
        (plan.via_drill, &mut setup.via_drill),
    ];
    for (value, field) in fields {
        if let Some(v) = value {
            *field = v;
        }
    }
}

/// The preferred values the rules give net class `class`, set on it.
pub(super) fn set_class_values(plan: &Plan, class: &mut NetClass) {
    let Some(values) = plan.classes.get(&class.name.to_ascii_lowercase()) else {
        return;
    };
    let fields = [
        (values.trace_width, &mut class.trace_width),
        (values.via_diameter, &mut class.via_diameter),
        (values.via_drill, &mut class.via_drill),
    ];
    for (value, field) in fields {
        if let Some(v) = value {
            *field = v;
        }
    }
}

/// For a board imported alone: once, the count of rule lines no project
/// holds (these and the spacing and height rules'), and that Signex does
/// not check the board setup's minimums the board-wide rules set. Nothing
/// for a board with neither.
pub(crate) fn report_without_project(doc: &PcbDoc, report: &mut Report) {
    let plan = plan(doc);
    let minimums = plan.sets_setup_minimum();
    let lines = plan.lines.len() + super::spacing_rules::plan(doc).lines.len();
    if lines == 0 && !minimums {
        return;
    }
    report.warn_detail(
        "pcb.rule_no_project",
        "the board's width, via, hole, spacing and height rules have no project for their rule lines: a board imported alone keeps only the board setup's track and via sizes, and Signex does not check the setup's smallest sizes yet; import the project to keep them checked",
        json!({ "rule_lines": lines, "setup_minimums": minimums }),
    );
}

#[cfg(test)]
#[path = "routing_rules_tests.rs"]
mod tests;
