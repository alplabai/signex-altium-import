//! The board's plane connect and plane clearance rules (#157), on the
//! pours internal planes become. A plane pour takes its relief and its
//! clearance from the first enabled rule, by priority, for the whole
//! board or for the plane's net. Fields: `docs/FORMAT_NOTES.md`, "Design
//! rules"; mapping: `docs/CONVERSION.md`, "Plane rules".

use altium_format::pcb::PcbDoc;
use altium_format::pcb_rules::Rule;
use serde_json::{Value, json};
use signex_types::pcb::Zone;

use super::clearance_rules::{Names, in_net_class};
use super::pour_rules::{SIGNEX_SPOKES, in_net, is_all, name, scope};
use super::rule_text;
use crate::report::Report;
use crate::units::mm;

/// Every name of the kinds read here, for the kinds not imported.
pub(crate) const READ_KINDS: [&str; 4] = [
    "PlaneConnect",
    "PowerPlaneConnectStyle",
    "PlaneClearance",
    "PowerPlaneClearance",
];

const CONNECT: [&str; 2] = ["PlaneConnect", "PowerPlaneConnectStyle"];
const CLEARANCE: [&str; 2] = ["PlaneClearance", "PowerPlaneClearance"];

/// Defaults of a plane connect rule's fields, mil (entries: a count).
const AIR_GAP_MILS: f64 = 10.0;
const CONDUCTOR_MILS: f64 = 10.0;
const EXPANSION_MILS: f64 = 20.0;
/// A plane clearance rule's clearance with no `CLEARANCE`, mil.
const PLANE_CLEARANCE_MILS: f64 = 20.0;

/// The connect fields; `PAD.` and `VIA.` copies override them.
const CONNECT_KEYS: [&str; 5] = [
    "PLANECONNECTSTYLE",
    "RELIEFAIRGAP",
    "RELIEFCONDUCTORWIDTH",
    "RELIEFENTRIES",
    "RELIEFEXPANSION",
];

/// A plane connect style.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Style {
    Direct,
    Relief,
    None,
}

fn style_of(text: &str) -> Option<Style> {
    match text.trim().to_ascii_lowercase().as_str() {
        "direct" | "directconnect" | "directconnecttoplane" | "edirectconnecttoplane" => {
            Some(Style::Direct)
        }
        "relief" | "reliefconnect" | "reliefconnecttoplane" | "ereliefconnecttoplane" => {
            Some(Style::Relief)
        }
        "noconnect" | "enoconnect" => Some(Style::None),
        _ => None,
    }
}

/// The board's plane rules, read once and applied to each plane pour.
pub(crate) struct PlaneRules<'a> {
    connect: Vec<&'a Rule>,
    clearance: Vec<&'a Rule>,
    notes: Vec<(&'static str, String, Value)>,
    planes: usize,
    names: Names,
}

/// Whether the first scope names the plane's net: `InNet` of it, or
/// `InNetClass` of a class that holds it. `None` for any other form.
fn names_net(s1: &str, net: &str, names: &Names) -> Option<bool> {
    let s1 = s1.trim();
    if let Some(n) = in_net(s1) {
        return Some(n.eq_ignore_ascii_case(net));
    }
    let class = in_net_class(s1)?;
    let net = net.to_ascii_lowercase();
    Some(names.members(class).iter().any(|m| *m == net))
}

/// Whether `rule` covers a plane on `net`: its first scope `All`, the
/// plane's net or a class holding it, its second (when written) `All`.
fn covers(rule: &Rule, net: &str, names: &Names) -> bool {
    let (s1, s2) = (scope(rule, 1), scope(rule, 2));
    let first = is_all(&s1) || names_net(&s1, net, names) == Some(true);
    first && (s2.trim().is_empty() || is_all(&s2))
}

/// Whether `rule` could cover objects on the plane without covering the
/// whole plane: a scope that is neither `All` nor another net or class.
fn partly(rule: &Rule, net: &str, names: &Names) -> bool {
    let s1 = scope(rule, 1);
    names_net(&s1, net, names).unwrap_or(!is_all(&s1))
}

impl<'a> PlaneRules<'a> {
    pub(crate) fn read(doc: &'a PcbDoc) -> Self {
        let mut notes = Vec::new();
        let mut ranked = |kinds: &[&str], word: &str, rule_kind: &str| {
            rule_text::ranked(&doc.rules.rules, kinds, |rule| {
                notes.push(rule_text::uncertain(word, rule_kind, rule));
            })
        };
        let connect = ranked(&CONNECT, "plane connect", CONNECT[0]);
        let clearance = ranked(&CLEARANCE, "plane clearance", CLEARANCE[0]);
        let mut notes = notes;
        for (kinds, word) in [(&CONNECT, "plane connect"), (&CLEARANCE, "plane clearance")] {
            for rule in rule_text::rules_of(&doc.rules.rules, kinds, false) {
                notes.push(rule_text::disabled(word, kinds[0], rule));
            }
        }
        Self {
            connect,
            clearance,
            notes,
            planes: 0,
            names: Names::of(doc),
        }
    }

    fn note(&mut self, code: &'static str, message: String, detail: Value) {
        if !self.notes.iter().any(|n| n.0 == code && n.2 == detail) {
            self.notes.push((code, message, detail));
        }
    }

    /// Set the plane pour's relief and clearance from the rules that cover
    /// its net.
    pub(crate) fn apply(&mut self, zone: &mut Zone) {
        self.planes += 1;
        let net = zone.net_name.clone();
        let connect = self.first(&self.connect.clone(), &net, CONNECT[0]);
        if let Some(rule) = connect {
            self.relief(rule, zone);
        }
        let clearance = self.first(&self.clearance.clone(), &net, CLEARANCE[0]);
        if let Some(rule) = clearance {
            match length(rule, "CLEARANCE", PLANE_CLEARANCE_MILS) {
                Some(v) if v > 0.0 => {
                    zone.clearance = mm(v);
                    let rname = name(rule);
                    self.note(
                        "pcb.plane_clearance_from_land",
                        format!(
                            "plane clearance rule {rname} is kept from the other net's copper in Signex, not from its hole, so the plane clears more where that copper is wider than the hole"
                        ),
                        json!({ "rule": rname }),
                    );
                }
                Some(_) => {}
                None => self.unread(rule, CLEARANCE[0], "CLEARANCE"),
            }
        }
    }

    /// The first rule covering the plane on `net`; a rule above it that
    /// covers only some of its objects is said.
    fn first(&mut self, rules: &[&'a Rule], net: &str, rule_kind: &str) -> Option<&'a Rule> {
        for &rule in rules {
            if covers(rule, net, &self.names) {
                return Some(rule);
            }
            if partly(rule, net, &self.names) {
                let rname = name(rule);
                self.note(
                    "pcb.plane_rule_scoped",
                    format!(
                        "plane rule {rname} is for some objects on the plane only; Signex's plane pour has one setting, from the rule for the whole plane"
                    ),
                    json!({ "rule": rname, "rule_kind": rule_kind, "scope1": scope(rule, 1) }),
                );
            }
        }
        None
    }

    fn unread(&mut self, rule: &Rule, rule_kind: &str, field: &str) {
        let rname = name(rule);
        self.note(
            "pcb.rule_value_unread",
            format!("plane rule {rname}: its {field} does not read; it is not carried"),
            json!({ "rule": rname, "rule_kind": rule_kind, "field": field }),
        );
    }

    fn relief(&mut self, rule: &Rule, zone: &mut Zone) {
        let rname = name(rule);
        let text = rule.params.get("PLANECONNECTSTYLE").unwrap_or("Relief");
        let Some(style) = style_of(text) else {
            return self.unread(rule, CONNECT[0], "PLANECONNECTSTYLE");
        };
        self.overrides(rule);
        match style {
            Style::Direct => zone.thermal_relief = false,
            Style::None => self.note(
                "pcb.plane_no_connect",
                format!(
                    "plane connect rule {rname} leaves pads and vias unjoined to the plane; Signex joins them, with its relief"
                ),
                json!({ "rule": rname }),
            ),
            Style::Relief => {
                zone.thermal_relief = true;
                match length(rule, "RELIEFAIRGAP", AIR_GAP_MILS) {
                    Some(v) if v > 0.0 => zone.thermal_gap = mm(v),
                    _ => self.unread(rule, CONNECT[0], "RELIEFAIRGAP"),
                }
                match length(rule, "RELIEFCONDUCTORWIDTH", CONDUCTOR_MILS) {
                    Some(v) if v > 0.0 => zone.thermal_width = mm(v),
                    _ => self.unread(rule, CONNECT[0], "RELIEFCONDUCTORWIDTH"),
                }
                let entries = rule.params.str("RELIEFENTRIES").trim().to_string();
                let expansion = length(rule, "RELIEFEXPANSION", EXPANSION_MILS);
                let odd_entries = !entries.is_empty() && entries != SIGNEX_SPOKES;
                if odd_entries || rule.params.get("RELIEFEXPANSION").is_some() {
                    self.note(
                        "pcb.plane_relief_unheld",
                        format!(
                            "plane connect rule {rname}: its relief entries and expansion are not carried; Signex's relief has {SIGNEX_SPOKES} spokes"
                        ),
                        json!({ "rule": rname, "entries": entries, "expansion_mm": expansion.map(mm) }),
                    );
                }
            }
        }
    }

    /// `PAD.` and `VIA.` copies that differ from the rule's own fields.
    fn overrides(&mut self, rule: &Rule) {
        let own = |key: &str| rule.params.get(key).map(|v| v.trim().to_ascii_lowercase());
        let mut differ: Vec<String> = Vec::new();
        for prefix in ["PAD.", "VIA."] {
            for key in CONNECT_KEYS {
                let copy = format!("{prefix}{key}");
                let Some(v) = rule.params.get(&copy) else {
                    continue;
                };
                if own(key).as_deref() != Some(v.trim().to_ascii_lowercase().as_str()) {
                    differ.push(copy);
                }
            }
        }
        if !differ.is_empty() {
            let rname = name(rule);
            self.note(
                "pcb.plane_connect_split",
                format!(
                    "plane connect rule {rname} sets pads and vias apart; Signex's plane pour has one relief, the rule's own"
                ),
                json!({ "rule": rname, "fields": differ }),
            );
        }
    }

    /// Say once per board what the plane pours did not hold, and that the
    /// rules had no plane to apply to.
    pub(crate) fn report(self, report: &mut Report) {
        let any = !self.connect.is_empty() || !self.clearance.is_empty();
        if self.planes == 0 && any {
            report.warn(
                "pcb.plane_rule_no_plane",
                "plane connect and plane clearance rules apply to no plane: the board has none",
            );
        }
        for (code, message, detail) in self.notes {
            report.warn_detail(code, message, detail);
        }
    }
}

/// A length field, mil: its default when absent, `None` when it does not
/// read.
fn length(rule: &Rule, key: &str, default: f64) -> Option<f64> {
    match rule.params.get(key) {
        None => Some(default),
        Some(_) => rule.params.pcb_mils(key).filter(|v| v.is_finite()),
    }
}

#[cfg(test)]
#[path = "plane_rules_tests.rs"]
mod tests;
