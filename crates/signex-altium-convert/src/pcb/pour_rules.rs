//! The board's rules for its polygon pours (#123): the clearance a pour
//! keeps from copper of other nets, how it joins the pads of its own net,
//! and the gap it keeps from the board outline. Mapping and limits:
//! `docs/CONVERSION.md`, "Pour rules".

use std::collections::BTreeMap;

use altium_format::params::parse_length_mils;
use altium_format::pcb::{Layer, PcbDoc};
use altium_format::pcb_rules::Rule;
use signex_sketch::geom::{Point2, point_in_polygon};
use signex_types::pad_thermal::PadThermal;

use crate::rule_scope::PadFacts;
use signex_types::pcb::{PcbBoard, Zone};
use signex_types::schematic::Point;

use super::Frame;

use crate::report::Report;
use crate::units::mm;

pub(crate) const CLEARANCE: &str = "Clearance";
pub(crate) const POLYGON_CONNECT: &str = "PolygonConnect";
pub(crate) const OUTLINE_CLEARANCE: &str = "BoardOutlineClearance";

/// An object-pair clearance is written in 1/10000 mil.
const PAIR_UNITS_PER_MIL: f64 = 10_000.0;

/// The pair-list name of a polygon pour.
const POUR: &str = "Poly";

/// The pair-list name of the board outline.
const OUTLINE_EDGE: &str = "OutlineEdge";

/// The copper a pour keeps clear of, as the pair list names each kind.
const COPPER_KINDS: [&str; 8] = [
    "Arc", "Track", "SMDPad", "THPad", "Via", "Fill", "Region", POUR,
];

/// The relief spokes and their angle Signex draws round a pad.
pub(super) const SIGNEX_SPOKES: &str = "4";
const SIGNEX_SPOKE_ANGLE: &str = "90 Angle";

/// The name the board outline clearance rule gets in the project's rules.
pub(crate) const OUTLINE_RULE_NAME: &str = "board_outline_clearance";

/// How one scope expression reads for one pour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Yes,
    No,
    /// A form this reader does not evaluate for a pour.
    Unknown,
}

pub(super) fn is_all(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("All")
}

/// `All`, `InPolygon` and `InNet('<name>')` are read; anything else is
/// unknown.
fn fits_pour(text: &str, net: &str) -> Fit {
    let t = text.trim();
    if is_all(t) || t.eq_ignore_ascii_case("InPolygon") {
        return Fit::Yes;
    }
    match in_net(t) {
        Some(name) if !net.is_empty() && name.eq_ignore_ascii_case(net) => Fit::Yes,
        Some(_) => Fit::No,
        None => Fit::Unknown,
    }
}

/// Whether `text`, on the objects' side of a connect rule, reaches every
/// object a pour of `net` joins: `All`, or `InNet` of that same net, since
/// a pour joins only its own net's objects (#198).
fn joins_every_object(text: &str, net: &str) -> bool {
    let t = text.trim();
    is_all(t) || in_net(t).is_some_and(|name| !net.is_empty() && name.eq_ignore_ascii_case(net))
}

/// The net name of `InNet('<name>')`, when the text is exactly that.
pub(super) fn in_net(text: &str) -> Option<&str> {
    let inner = text.strip_prefix("InNet(")?.strip_suffix(')')?.trim();
    inner.strip_prefix('\'')?.strip_suffix('\'')
}

pub(super) fn scope(rule: &Rule, n: u8) -> String {
    rule.params
        .str(&format!("SCOPE{n}EXPRESSION"))
        .trim()
        .to_string()
}

pub(super) fn name(rule: &Rule) -> String {
    rule.params.str("NAME").trim().to_string()
}

/// The enabled rules of `kind`, highest priority (1) first, then in file
/// order.
pub(super) fn of_kind<'a>(rules: &'a [Rule], kind: &str) -> Vec<&'a Rule> {
    let mut out: Vec<&Rule> = rules
        .iter()
        .filter(|r| r.is_kind(kind) && r.enabled())
        .collect();
    out.sort_by_key(|r| r.priority());
    out
}

/// One `OBJECTCLEARANCES` entry for the pair `a`/`b`, in either order, in
/// mils.
fn pair_mils(rule: &Rule, a: &str, b: &str) -> Option<f64> {
    match pair_entry(rule, a, b) {
        Entry::Mils(v) => Some(v),
        Entry::Absent | Entry::Unread => None,
    }
}

/// One `OBJECTCLEARANCES` entry as it reads.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Entry {
    Absent,
    /// Present, but not a number of at least 0.
    Unread,
    Mils(f64),
}

/// The `OBJECTCLEARANCES` entry for the pair `a`/`b`, in either order.
fn pair_entry(rule: &Rule, a: &str, b: &str) -> Entry {
    let list = rule.params.str("OBJECTCLEARANCES");
    let want =
        |x: &str, y: &str| x == format!("ClearanceObj_{a}") && y == format!("ClearanceObj_{b}");
    let value = list.split(';').find_map(|entry| {
        let (pair, value) = entry.trim().split_once(':')?;
        let (x, y) = pair.split_once('-')?;
        (want(x, y) || want(y, x)).then_some(value)
    });
    match value.map(|v| v.trim().parse::<f64>()) {
        None => Entry::Absent,
        Some(Ok(v)) if v.is_finite() && v >= 0.0 => Entry::Mils(v / PAIR_UNITS_PER_MIL),
        Some(_) => Entry::Unread,
    }
}

/// A clearance rule's own value (`GAP`), in mils.
fn gap_mils(rule: &Rule) -> Option<f64> {
    rule.params
        .get("GAP")
        .and_then(parse_length_mils)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// What the rules decide for one pour, and what they leave out.
#[derive(Debug, Default)]
struct Notes {
    /// Clearance rules for some objects near a pour only.
    clearance_scoped: Vec<String>,
    /// Rules whose value or scope does not read: (rule, field).
    unread: Vec<(String, &'static str)>,
    /// A clearance that differs by object kind: (rule, narrowest, widest), mm.
    by_kind: Vec<(String, f64, f64)>,
    /// Connect rules for some pads or vias only.
    connect_scoped: Vec<String>,
    /// A connect rule whose pad kinds differ on a pour that meets both:
    /// (rule, pour layer, kind kept, through-hole pads, surface pads).
    connect_by_kind: Vec<(String, String, &'static str, usize, usize)>,
    /// Relief spokes or angle Signex does not draw: (rule, entries, angle).
    spokes: Vec<(String, String, String)>,
    /// Outline clearance values that do not read for a pour: (rule,
    /// field, what the pour keeps instead).
    edge_unread: Vec<(String, &'static str, &'static str)>,
    /// Outline clearance rules that may cover a pour in a scope not read
    /// for it.
    edge_skipped: Vec<String>,
}

/// The board's pour rules, read once and applied to each pour.
pub(crate) struct PourRules<'a> {
    doc: &'a PcbDoc,
    /// The board's frame, to find its pads in its pours.
    frame: Frame,
    clearance: Vec<&'a Rule>,
    connect: Vec<&'a Rule>,
    outline: Vec<&'a Rule>,
    notes: Notes,
    /// A pad's own connect style and relief values from a rule for its
    /// part (#200), by the pad's place in the file.
    pad_thermals: BTreeMap<usize, PadThermal>,
    /// What each pad is as a scope asks it, by its place in the file; only
    /// read when a connect rule is for some parts' pads.
    facts: Vec<PadFacts>,
}

impl<'a> PourRules<'a> {
    pub(crate) fn read(doc: &'a PcbDoc) -> Self {
        let rules = &doc.rules.rules;
        let connect = of_kind(rules, POLYGON_CONNECT);
        Self {
            doc,
            frame: Frame::for_doc(doc),
            clearance: of_kind(rules, CLEARANCE),
            facts: pad_connect::facts_for(doc, &connect),
            connect,
            outline: of_kind(rules, OUTLINE_CLEARANCE),
            notes: Notes::default(),
            pad_thermals: BTreeMap::new(),
        }
    }

    /// The pads the rules give values of their own, by their place in the
    /// file, once every pour is applied.
    pub(crate) fn take_pad_thermals(&mut self) -> BTreeMap<usize, PadThermal> {
        std::mem::take(&mut self.pad_thermals)
    }

    /// Set `zone`'s clearance, board-edge clearance and relief from the
    /// rules that cover it.
    pub(crate) fn apply(&mut self, zone: &mut Zone) {
        if let Some(mm) = self.clearance_mm(&zone.net_name) {
            zone.clearance = mm;
        }
        if let Some(mm) = self.edge_mm(&zone.net_name) {
            zone.edge_clearance = Some(mm);
        }
        self.connect(zone);
    }

    /// The board-edge clearance this pour keeps as its own, mm (#128): from
    /// the first board outline clearance rule by priority with the pour on
    /// one side (`All`, `InPolygon`, or `InNet` of its net) and `All` on
    /// the other: its value for pours
    /// (`ClearanceObj_Poly-ClearanceObj_OutlineEdge`), else its `GAP`.
    /// `None` when no rule decides, its values do not read, or both are 0:
    /// the pour then follows the board's edge rule.
    fn edge_mm(&mut self, net: &str) -> Option<f64> {
        let mut found = None;
        for rule in self.outline.clone() {
            let (s1, s2) = (scope(rule, 1), scope(rule, 2));
            let (f1, f2) = (fits_pour(&s1, net), fits_pour(&s2, net));
            if (f1 == Fit::Yes && is_all(&s2)) || (f2 == Fit::Yes && is_all(&s1)) {
                found = Some(rule);
                break;
            }
            // May cover this pour, but its scope is not read for it: the
            // pour goes on to the next rule, and the board says so.
            let unknown =
                (f1 == Fit::Unknown && f2 != Fit::No) || (f2 == Fit::Unknown && f1 != Fit::No);
            let unpaired = !is_all(&s1) && !is_all(&s2) && (f1 == Fit::Yes || f2 == Fit::Yes);
            if unknown || unpaired {
                push_once(&mut self.notes.edge_skipped, name(rule));
            }
        }
        let rule = found?;
        let board_wide = is_all(&scope(rule, 1)) && is_all(&scope(rule, 2));
        let gap = gap_mils(rule);
        // The board-wide rule's GAP is reported with the project rule
        // (`outline_rule_text`); a rule for pours alone is said here.
        if gap.is_none() && !board_wide && rule.params.get("GAP").is_some() {
            self.edge_unread(
                name(rule),
                "GAP",
                "the value for pours, else no gap of its own",
            );
        }
        let pours = match pair_entry(rule, POUR, OUTLINE_EDGE) {
            Entry::Mils(v) => v,
            Entry::Absent => gap?,
            Entry::Unread => {
                let keeps = if gap.is_some() {
                    "the rule's GAP"
                } else {
                    "no gap of its own"
                };
                self.edge_unread(name(rule), POUR_EDGE_FIELD, keeps);
                gap?
            }
        };
        (mm(pours) > 0.0 || gap.is_some_and(|g| mm(g) > 0.0)).then_some(mm(pours))
    }

    fn edge_unread(&mut self, rule: String, field: &'static str, keeps: &'static str) {
        let list = &mut self.notes.edge_unread;
        if !list.iter().any(|(r, f, _)| *r == rule && *f == field) {
            list.push((rule, field, keeps));
        }
    }

    /// The clearance of the first rule, by priority, that covers this pour
    /// against every other object; `None` when no rule does or its value
    /// does not read (the board's clearance then applies).
    fn clearance_mm(&mut self, net: &str) -> Option<f64> {
        for rule in self.clearance.clone() {
            if rule
                .params
                .str("NETSCOPE")
                .trim()
                .eq_ignore_ascii_case("SameNet")
            {
                continue;
            }
            let (s1, s2) = (scope(rule, 1), scope(rule, 2));
            let (f1, f2) = (fits_pour(&s1, net), fits_pour(&s2, net));
            let decides = (f1 == Fit::Yes && is_all(&s2)) || (f2 == Fit::Yes && is_all(&s1));
            if !decides {
                // Covers this pour against some objects only, or may: one
                // side is the pour or a form not read for it.
                if f1 != Fit::No || f2 != Fit::No {
                    push_once(&mut self.notes.clearance_scoped, name(rule));
                }
                continue;
            }
            return self.rule_clearance_mm(rule);
        }
        None
    }

    /// A deciding rule's clearance from a pour: its pair value for each
    /// copper kind, else its own value; the widest when they differ.
    fn rule_clearance_mm(&mut self, rule: &Rule) -> Option<f64> {
        let gap = gap_mils(rule);
        let values: Vec<f64> = COPPER_KINDS
            .iter()
            .filter_map(|kind| pair_mils(rule, kind, POUR).or(gap))
            .collect();
        if values.len() < COPPER_KINDS.len() {
            push_unread(&mut self.notes.unread, name(rule), "GAP");
            return None;
        }
        let (lo, hi) = values
            .iter()
            .fold((f64::MAX, 0.0_f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        if hi <= 0.0 {
            push_unread(&mut self.notes.unread, name(rule), "GAP");
            return None;
        }
        if mm(hi) != mm(lo) && !self.notes.by_kind.iter().any(|(n, _, _)| *n == name(rule)) {
            self.notes.by_kind.push((name(rule), mm(lo), mm(hi)));
        }
        Some(mm(hi))
    }

    /// Relief from the first connect rule that covers this pour against
    /// every object: `All`, `InPolygon` or `InNet` of its net on one side,
    /// `All` or `InNet` of its net on the other, as the pour joins only
    /// its own net's objects (#198). A rule for another net's pour does
    /// not cover it. A rule for vias only that joins them directly is what
    /// Signex does already; a rule above it for the pads of some placed
    /// parts goes to those pads (`pad_connect`, #200); any other rule for
    /// some objects only is reported.
    fn connect(&mut self, zone: &mut Zone) {
        let mut by_part: Vec<pad_connect::PartRule<'_>> = Vec::new();
        for rule in self.connect.clone() {
            let (s1, s2) = (scope(rule, 1), scope(rule, 2));
            let (f1, f2) = (
                fits_pour(&s1, &zone.net_name),
                fits_pour(&s2, &zone.net_name),
            );
            let net = &zone.net_name;
            if (f1 == Fit::Yes && joins_every_object(&s2, net))
                || (f2 == Fit::Yes && joins_every_object(&s1, net))
            {
                let kind = self.pad_kind(rule, zone);
                self.relief(rule, kind, zone);
                self.part_pads(&by_part, zone);
                return;
            }
            if f1 == Fit::No || f2 == Fit::No {
                continue;
            }
            if f2 == Fit::Yes
                && let Some(part) = pad_connect::part_rule(rule)
            {
                by_part.push(part);
                continue;
            }
            let vias_direct = s1.eq_ignore_ascii_case("IsVia")
                && is_all(&s2)
                && style(rule, "").eq_ignore_ascii_case("Direct");
            if !vias_direct {
                push_once(&mut self.notes.connect_scoped, name(rule));
            }
        }
        self.part_pads(&by_part, zone);
    }

    /// The key prefix of the values this pour takes from `rule` (#194):
    /// none for a rule with one style; for a rule that sets them per object
    /// kind, those of the pad kind of the pour's net inside the pour on its
    /// layer. Plated through-hole pads meet every layer, surface pads only
    /// their own. A pour meeting both, where the kinds differ, takes the
    /// kind with more pads (through-hole on a tie), as Signex holds one
    /// style per pour, and says so; a pour meeting neither takes the
    /// through-hole values. Signex joins vias directly: a via style that is
    /// set and is not Direct is said.
    fn pad_kind(&mut self, rule: &Rule, zone: &Zone) -> &'static str {
        if !per_kind(rule) {
            return "";
        }
        let via = style(rule, VIA);
        if !via.is_empty() && !via.eq_ignore_ascii_case("Direct") {
            push_once(&mut self.notes.connect_scoped, name(rule));
        }
        let (through, surface) = self.pads_meeting(zone);
        if through == 0 && surface > 0 {
            return SURFACE;
        }
        if surface == 0 || kind_values(rule, THROUGH) == kind_values(rule, SURFACE) {
            return THROUGH;
        }
        let kept = if surface > through { SURFACE } else { THROUGH };
        let layer = zone.layer.clone();
        let note = (name(rule), layer, kind_name(kept), through, surface);
        if !self.notes.connect_by_kind.contains(&note) {
            self.notes.connect_by_kind.push(note);
        }
        kept
    }

    /// How many plated through-hole and surface pads of `zone`'s net meet
    /// its layer inside it ([`Self::pads_in`]).
    fn pads_meeting(&self, zone: &Zone) -> (usize, usize) {
        let pads = self.pads_in(zone);
        let through = pads.iter().filter(|(_, through)| *through).count();
        (through, pads.len() - through)
    }

    /// The pads of `zone`'s net that meet its layer inside it, by their
    /// place in the file, each with whether it is a plated through-hole
    /// pad: their centre inside its outline and in none of its holes.
    /// Plated through-hole pads meet every layer, surface pads only their
    /// own; an unplated hole is never joined.
    fn pads_in(&self, zone: &Zone) -> Vec<(usize, bool)> {
        let Some(net) = (self.doc.nets.iter()).position(|n| *n == zone.net_name) else {
            return Vec::new();
        };
        let side = match zone.layer.as_str() {
            "TopCopper" => Some(Layer::TOP),
            "BottomCopper" => Some(Layer::BOTTOM),
            _ => None,
        };
        let ring = |points: &[Point]| -> Vec<Point2> {
            points.iter().map(|p| Point2::new(p.x, p.y)).collect()
        };
        let outline = ring(&zone.outline);
        let holes: Vec<Vec<Point2>> = zone.holes.iter().map(|h| ring(h)).collect();
        let inside = |p: Point| {
            let p = Point2::new(p.x, p.y);
            point_in_polygon(p, &outline) && !holes.iter().any(|h| point_in_polygon(p, h))
        };
        let pads = self.doc.primitives.pads.iter().enumerate();
        let of_net = pads.filter(|(_, p)| p.common.net.map(usize::from) == Some(net));
        let mut out = Vec::new();
        for (i, pad) in of_net.filter(|(_, p)| inside(self.frame.world(p.position))) {
            if pad.hole > 0.0 {
                if pad.plated {
                    out.push((i, true));
                }
            } else if side == Some(pad.common.layer) {
                out.push((i, false));
            }
        }
        out
    }

    fn relief(&mut self, rule: &Rule, kind: &str, zone: &mut Zone) {
        let key = |field: &str| format!("{kind}{field}");
        let style = style(rule, kind);
        if style.eq_ignore_ascii_case("Direct") {
            zone.thermal_relief = false;
            return;
        }
        if !style.eq_ignore_ascii_case("Relief") {
            push_unread(&mut self.notes.unread, name(rule), "CONNECTSTYLE");
            return;
        }
        zone.thermal_relief = true;
        match rule
            .params
            .pcb_mils(&key("AIRGAPWIDTH"))
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            Some(gap) => zone.thermal_gap = mm(gap),
            None => push_unread(&mut self.notes.unread, name(rule), "AIRGAPWIDTH"),
        }
        let width = rule.params.pcb_mils(&key("RELIEFCONDUCTORWIDTH"));
        match width.filter(|v| v.is_finite() && *v > 0.0) {
            Some(width) => zone.thermal_width = mm(width),
            None => push_unread(&mut self.notes.unread, name(rule), "RELIEFCONDUCTORWIDTH"),
        }
        let entries = rule.params.str(&key("RELIEFENTRIES")).trim().to_string();
        let angle = rule
            .params
            .str(&key("POLYGONRELIEFANGLE"))
            .trim()
            .to_string();
        let odd = |v: &str, signex: &str| !v.is_empty() && !v.eq_ignore_ascii_case(signex);
        if (odd(&entries, SIGNEX_SPOKES) || odd(&angle, SIGNEX_SPOKE_ANGLE))
            && !self.notes.spokes.iter().any(|(n, _, _)| *n == name(rule))
        {
            self.notes.spokes.push((name(rule), entries, angle));
        }
    }

    /// Say once per board what the rules held that the pours do not.
    pub(crate) fn report(self, report: &mut Report) {
        report_clearance(&self.notes, report);
        report_connect(&self.notes, report);
        report_edge(&self.notes, report);
    }
}

/// One line for a once-per-board list of rules, when it has any.
fn say_rules(report: &mut Report, code: &'static str, message: &str, rules: &[String]) {
    if !rules.is_empty() {
        report.warn_detail(code, message, serde_json::json!({ "rules": rules }));
    }
}

/// What the clearance rules held that the pours do not.
fn report_clearance(n: &Notes, report: &mut Report) {
    say_rules(
        report,
        "pcb.pour_clearance_scoped",
        CLEARANCE_SCOPED,
        &n.clearance_scoped,
    );
    for (rule, lo, hi) in &n.by_kind {
        report.warn_detail(
            "pcb.pour_clearance_by_object",
            CLEARANCE_BY_OBJECT,
            serde_json::json!({ "rule": rule, "narrowest_mm": lo, "widest_mm": hi }),
        );
    }
}

/// What the connect rules held that the pours do not, and the pour rule
/// values that did not read.
fn report_connect(n: &Notes, report: &mut Report) {
    say_rules(
        report,
        "pcb.pour_connect_scoped",
        CONNECT_SCOPED,
        &n.connect_scoped,
    );
    for (rule, layer, kept, through, surface) in &n.connect_by_kind {
        report.warn_detail(
            "pcb.pour_connect_by_kind",
            CONNECT_BY_KIND,
            serde_json::json!({
                "rule": rule,
                "layer": layer,
                "kept": kept,
                "through_hole_pads": through,
                "surface_pads": surface,
            }),
        );
    }
    for (rule, entries, angle) in &n.spokes {
        report.warn_detail(
            "pcb.pour_relief_spokes",
            RELIEF_SPOKES,
            serde_json::json!({ "rule": rule, "entries": entries, "angle": angle }),
        );
    }
    for (rule, field) in &n.unread {
        report.warn_detail(
            "pcb.pour_rule_unread",
            RULE_UNREAD,
            serde_json::json!({ "rule": rule, "field": field }),
        );
    }
}

/// What the board outline clearance rules held that the pours do not.
fn report_edge(n: &Notes, report: &mut Report) {
    say_rules(
        report,
        "pcb.pour_edge_scoped",
        EDGE_POURS_SCOPED,
        &n.edge_skipped,
    );
    for (rule, field, keeps) in &n.edge_unread {
        report.warn_detail(
            "pcb.pour_rule_unread",
            format!("a pour's board outline clearance does not read: the pour keeps {keeps}"),
            serde_json::json!({ "rule": rule, "field": field, "falls_back_to": keeps }),
        );
    }
}

/// The pair entry of a pour's gap to the board outline.
const POUR_EDGE_FIELD: &str = "ClearanceObj_Poly-ClearanceObj_OutlineEdge";

/// The key prefixes of a connect rule that sets its values per object
/// kind.
const THROUGH: &str = "THPAD.";
const SURFACE: &str = "SMDPAD.";
const VIA: &str = "VIA.";

/// Whether a connect rule sets its values per object kind: it has no plain
/// `CONNECTSTYLE` and a style for some kind.
fn per_kind(rule: &Rule) -> bool {
    rule.params.get("CONNECTSTYLE").is_none()
        && [THROUGH, SURFACE, VIA]
            .iter()
            .any(|kind| rule.params.get(&format!("{kind}CONNECTSTYLE")).is_some())
}

/// A connect rule's style, with the key prefix of one object kind, or
/// none.
fn style(rule: &Rule, kind: &str) -> String {
    rule.params
        .str(&format!("{kind}CONNECTSTYLE"))
        .trim()
        .to_string()
}

/// What one object kind of `rule` joins a pad with: its style, and for
/// a relief its air gap and spoke width as written.
fn kind_values(rule: &Rule, kind: &str) -> (String, String, String) {
    let style = style(rule, kind).to_ascii_lowercase();
    if style == "direct" {
        return (style, String::new(), String::new());
    }
    let value = |field: &str| {
        rule.params
            .str(&format!("{kind}{field}"))
            .trim()
            .to_string()
    };
    (style, value("AIRGAPWIDTH"), value("RELIEFCONDUCTORWIDTH"))
}

/// The pad kind a key prefix names, as the report says it.
fn kind_name(kind: &str) -> &'static str {
    if kind == SURFACE {
        "surface"
    } else {
        "through-hole"
    }
}

fn push_once(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn push_unread(list: &mut Vec<(String, &'static str)>, rule: String, field: &'static str) {
    if !list.iter().any(|(r, f)| *r == rule && *f == field) {
        list.push((rule, field));
    }
}

pub(crate) const CLEARANCE_SCOPED: &str = "a clearance rule that covers only some objects near a \
     pour is not carried: each pour keeps one clearance to all copper of other nets";
pub(crate) const CLEARANCE_BY_OBJECT: &str = "a pour's clearance differs by object kind in the \
     source; the pour keeps the widest to all copper";
pub(crate) const CONNECT_SCOPED: &str = "a pour connect rule for some pads or vias only, or \
     one that relieves vias, is not carried: each pour joins the pads it gives no style of their \
     own one way, and its vias directly";
pub(crate) const CONNECT_BY_KIND: &str = "a pour meets through-hole and surface pads its \
     connect rule joins differently: the pour joins all its pads as the kind with more pads";
pub(crate) const RELIEF_SPOKES: &str = "a pour's relief spoke count or angle is not carried: \
     Signex draws 4 spokes along the pad's axes";
pub(crate) const RULE_UNREAD: &str = "a pour rule's value does not read: the pour keeps the \
     board's clearance or Signex's relief for it";

/// Whether `rule` covers pours alone: `InPolygon` on one side, `All` on
/// the other. Its value is each pour's own, so nothing of it is lost.
fn for_pours_alone(rule: &Rule) -> bool {
    let (s1, s2) = (scope(rule, 1), scope(rule, 2));
    let pours = |s: &str| s.trim().eq_ignore_ascii_case("InPolygon");
    (pours(&s1) && is_all(&s2)) || (pours(&s2) && is_all(&s1))
}

/// The board outline clearance as a line of the project's DRC rule text,
/// from the first rule by priority that covers the whole board; `None`
/// when no such rule sets a gap above 0. Rules for some objects only are
/// reported, except those for pours alone. A gap for pours is not the
/// rule's: each pour keeps it as its own (`PourRules::edge_mm`).
pub fn outline_rule_text(doc: &PcbDoc, report: &mut Report) -> Option<String> {
    let mut scoped = Vec::new();
    let mut text = None;
    for rule in of_kind(&doc.rules.rules, OUTLINE_CLEARANCE) {
        if !(is_all(&scope(rule, 1)) && is_all(&scope(rule, 2))) {
            if !for_pours_alone(rule) {
                push_once(&mut scoped, name(rule));
            }
            continue;
        }
        let Some(all) = gap_mils(rule) else {
            report.warn_detail(
                "pcb.pour_rule_unread",
                RULE_UNREAD,
                serde_json::json!({ "rule": name(rule), "field": "GAP" }),
            );
            break;
        };
        if mm(all) > 0.0 {
            text = Some(format!(
                // The rule language asks for a severity (`then error`);
                // without it the whole text does not parse (#155).
                "rule {OUTLINE_RULE_NAME} on edge require clearance >= {}mm then error",
                length(mm(all))
            ));
        }
        break;
    }
    if !scoped.is_empty() {
        report.warn_detail(
            "pcb.edge_clearance_scoped",
            EDGE_SCOPED,
            serde_json::json!({ "rules": scoped }),
        );
    }
    text
}

/// A length in mm as the rule text takes it: up to 5 decimals (10 nm),
/// trailing zeros cut.
pub(super) fn length(mm: f64) -> String {
    let s = format!("{mm:.5}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// The gap of the project's edge rule [`outline_rule_text`] writes for
/// `doc`, mm; `None` when it writes none.
fn project_edge_mm(doc: &PcbDoc) -> Option<f64> {
    of_kind(&doc.rules.rules, OUTLINE_CLEARANCE)
        .into_iter()
        .find(|r| is_all(&scope(r, 1)) && is_all(&scope(r, 2)))
        .and_then(gap_mils)
        .map(mm)
        .filter(|v| *v > 0.0)
}

/// For a board in a project whose edge rule comes from `project_board`
/// (#128): a pour whose own edge clearance equals that rule's gap sets
/// none and follows the rule, so the board keeps its older format. A pour
/// whose value differs keeps it. A board imported alone has no rule to
/// follow and keeps every pour's value.
pub fn follow_project_edge_rule(board: &mut PcbBoard, project_board: &PcbDoc) {
    // No project rule: each pour keeps its own value, 0 included.
    let Some(rule) = project_edge_mm(project_board) else {
        return;
    };
    for zone in &mut board.zones {
        if zone.edge_clearance == Some(rule) {
            zone.edge_clearance = None;
        }
    }
}

pub(crate) const EDGE_SCOPED: &str = "a board outline clearance rule for some objects only is \
     not carried for tracks, pads and other copper; one for a net (InNet) is kept on that net's \
     pours";
pub(crate) const EDGE_POURS_SCOPED: &str = "a board outline clearance rule that may cover a pour \
     in a scope not read for pours is not carried for them: each pour takes the next rule that \
     covers it";
pub(crate) const EDGE_NO_PROJECT: &str = "the board outline clearance is not carried for tracks, \
     pads and other copper: a board imported alone has no project to hold the rule (its pours keep \
     theirs); import the project to keep it";

/// For a board imported alone: [`outline_rule_text`]'s reports, and when
/// it gives a rule, that no project holds it.
pub fn report_outline_rule_without_project(doc: &PcbDoc, report: &mut Report) {
    if let Some(rule) = outline_rule_text(doc, report) {
        report.warn_detail(
            "pcb.edge_clearance_no_project",
            EDGE_NO_PROJECT,
            serde_json::json!({ "rule": rule }),
        );
    }
}

#[path = "pour_pad_connect.rs"]
pub(super) mod pad_connect;

#[cfg(test)]
#[path = "pour_rules_tests.rs"]
mod tests;
