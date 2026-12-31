//! The board's clearance rules for its copper other than pours (#155). The
//! board-wide value becomes the board setup's clearance; each rule for a
//! net, a net class or a pair of classes, and each object-pair value, a
//! line of the project's DRC rule text; the board's net classes the
//! project's. Fields: `docs/FORMAT_NOTES.md`, "Design rules"; mapping and
//! limits: `docs/CONVERSION.md`, "Clearance rules".

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use altium_format::params::parse_length_mils;
use altium_format::pcb::PcbDoc;
use altium_format::pcb_classes::NET_CLASS;
use altium_format::pcb_rules::Rule;
use serde_json::{Value, json};
use signex_types::net_class::NetClass;
use signex_types::pcb::{PCB_DEFAULT_CLEARANCE_MM, PcbBoard};

use super::pour_rules::{CLEARANCE, in_net, is_all, length, name, of_kind, scope};
use super::rule_text::{flag, ident, rules_of};
use crate::report::Report;
use crate::units::mm;

/// The generic value of a rule with neither `GENERICCLEARANCE` nor `GAP`.
const DEFAULT_GENERIC_MILS: f64 = 10.0;

/// An object-pair value is a whole number of 0.0001 mil.
const PAIR_UNITS_PER_MIL: f64 = 10_000.0;

/// The rule language's clearance objects, each with the source object
/// kinds it measures as itself: an arc as a track, both pad kinds as a pad.
const OBJECTS: [(&str, &[&str]); 3] = [
    ("track", &["Track", "Arc"]),
    ("pad", &["SMDPad", "THPad"]),
    ("via", &["Via"]),
];

/// Source object kinds no clearance object of the rule language names.
/// `Poly` is not here: a pour keeps its own clearance (#123).
const UNHELD: [&str; 4] = ["Fill", "Region", "Text", "Hole"];

/// Every source object kind the pair table names.
const KINDS: [&str; 10] = [
    "Arc", "Track", "SMDPad", "THPad", "Via", "Fill", "Poly", "Region", "Text", "Hole",
];

/// Two lengths in mm that write the same in the rule text (10 nm).
pub(super) fn same_mm(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-6
}

/// The class name of `InNetClass('<name>')`, when the text is exactly that.
pub(super) fn in_net_class(text: &str) -> Option<&str> {
    let inner = text.strip_prefix("InNetClass(")?.strip_suffix(')')?.trim();
    inner.strip_prefix('\'')?.strip_suffix('\'')
}

/// The board's nets and net classes by folded name.
pub(super) struct Names {
    /// Folded source name -> the name the board writes.
    pub(super) nets: BTreeMap<String, String>,
    /// Folded class name -> its name and its members' folded board names.
    pub(super) classes: BTreeMap<String, (String, Vec<String>)>,
    /// Folded class names in the order the project lists them.
    pub(super) order: Vec<String>,
}

impl Names {
    pub(super) fn of(doc: &PcbDoc) -> Self {
        let nets = (doc.nets.iter())
            .filter(|n| !n.trim().is_empty())
            .map(|n| (n.to_ascii_lowercase(), crate::overline::name(n)))
            .collect();
        let mut classes = BTreeMap::new();
        let mut order = Vec::new();
        for c in board_net_classes(doc) {
            let members = (c.members.iter())
                .map(|m| crate::overline::name(m).to_ascii_lowercase())
                .collect();
            let name = c.name.trim();
            let key = name.to_ascii_lowercase();
            if let Entry::Vacant(slot) = classes.entry(key.clone()) {
                order.push(key);
                slot.insert((name.to_string(), members));
            }
        }
        Self {
            nets,
            classes,
            order,
        }
    }

    /// The members of class `class`, folded; empty for a class the board
    /// does not have.
    pub(super) fn members(&self, class: &str) -> &[String] {
        (self.classes.get(&class.to_ascii_lowercase())).map_or(&[], |(_, m)| m.as_slice())
    }
}

/// The board's own net classes: named, not built in. None when the class
/// stream does not read (said by `rule_scope::report_classes`).
fn board_net_classes(doc: &PcbDoc) -> Vec<&altium_format::pcb_classes::Class> {
    if doc.classes.unread {
        return Vec::new();
    }
    (doc.classes.classes.iter())
        .filter(|c| c.kind == NET_CLASS && !c.superclass && !c.name.trim().is_empty())
        .collect()
}

/// One side of a rule as the rule language holds it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Side {
    All,
    Net(String),
    Class(String),
}

/// What a rule covers, as the rule language holds it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Shape {
    Board,
    Net(String),
    Class(String),
    ClassPair(String, String),
}

impl Shape {
    /// The rule's `when` clause, with its leading space; empty for the
    /// board.
    pub(super) fn when(&self) -> String {
        match self {
            Shape::Board => String::new(),
            Shape::Net(n) => format!(" when net == \"{n}\""),
            Shape::Class(c) => format!(" when class == \"{c}\""),
            Shape::ClassPair(a, b) => format!(" when class == \"{a}\" and other_class == \"{b}\""),
        }
    }

    /// Whether the rule covers one side only: the other side keeps its own
    /// value in Signex, so the pair needs the larger of the two.
    fn one_sided(&self) -> bool {
        matches!(self, Shape::Net(_) | Shape::Class(_))
    }
}

/// One side of a rule, or why it cannot be held.
pub(super) fn side(text: &str, names: &Names) -> Result<Side, &'static str> {
    let text = text.trim();
    if is_all(text) {
        return Ok(Side::All);
    }
    let (arg, is_net) = match (in_net(text), in_net_class(text)) {
        (Some(n), _) => (n, true),
        (None, Some(c)) => (c, false),
        (None, None) => return Err("its scope is not a net, a net class or All"),
    };
    let arg = arg.trim();
    if arg.contains(['*', '?']) {
        return Err("its scope is a name pattern");
    }
    let key = arg.to_ascii_lowercase();
    let found = if is_net {
        names.nets.get(&key).cloned().map(Side::Net)
    } else {
        (names.classes.get(&key)).map(|(c, _)| Side::Class(c.clone()))
    };
    let side = found.ok_or("its scope names a net or class the board does not have")?;
    match &side {
        Side::Net(n) | Side::Class(n) if n.contains('"') => {
            Err("its scope's name holds a double quote, which the rule text cannot")
        }
        _ => Ok(side),
    }
}

/// What `rule` covers, or why it cannot be held.
fn shape(rule: &Rule, names: &Names) -> Result<Shape, &'static str> {
    let (a, b) = (side(&scope(rule, 1), names)?, side(&scope(rule, 2), names)?);
    match (a, b) {
        (Side::All, Side::All) => Ok(Shape::Board),
        (Side::Net(n), Side::All) | (Side::All, Side::Net(n)) => Ok(Shape::Net(n)),
        (Side::Class(c), Side::All) | (Side::All, Side::Class(c)) => Ok(Shape::Class(c)),
        // The two classes in one order, so A with B is B with A.
        (Side::Class(a), Side::Class(b)) if b.to_ascii_lowercase() < a.to_ascii_lowercase() => {
            Ok(Shape::ClassPair(b, a))
        }
        (Side::Class(a), Side::Class(b)) => Ok(Shape::ClassPair(a, b)),
        _ => Err("it pairs a net with another net or a class"),
    }
}

/// The rule's generic value in mils: `GENERICCLEARANCE`, else `GAP`, else
/// 10 mil; `None` when the key it reads does not read.
fn generic_mils(rule: &Rule) -> Option<f64> {
    let key = ["GENERICCLEARANCE", "GAP"]
        .into_iter()
        .find(|k| rule.params.get(k).is_some());
    let Some(key) = key else {
        return Some(DEFAULT_GENERIC_MILS);
    };
    (rule.params.get(key))
        .and_then(parse_length_mils)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// Object-pair values in mils, by pair in name order.
type Table = BTreeMap<(String, String), f64>;

/// A rule's value for each pair of rule-text objects, mm, with whether
/// the kinds it stands for differ, each pair once in `OBJECTS` order.
type Widest = Vec<((&'static str, &'static str), (f64, bool))>;

/// The largest clearance the rule text holds, mm.
const MAX_CLEARANCE_MM: f64 = 100.0;

fn ordered(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// The object kind of `ClearanceObj_<kind>`, one of [`KINDS`] in its exact
/// case.
fn object_kind(text: &str) -> Result<&str, ()> {
    let kind = text.trim().strip_prefix("ClearanceObj_").ok_or(())?;
    KINDS.contains(&kind).then_some(kind).ok_or(())
}

/// The object-pair table in mils: `Ok(None)` when the key is absent,
/// `Err` when an entry does not read, names an object kind not known (in
/// its exact case), or repeats a pair.
fn pair_table(rule: &Rule) -> Result<Option<Table>, ()> {
    let Some(text) = rule.params.get("OBJECTCLEARANCES") else {
        return Ok(None);
    };
    let mut table = BTreeMap::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (pair, value) = entry.split_once(':').ok_or(())?;
        let (a, b) = pair.split_once('-').ok_or(())?;
        let (a, b) = (object_kind(a)?, object_kind(b)?);
        let units: u64 = value.trim().parse().map_err(|_| ())?;
        if table
            .insert(ordered(a, b), units as f64 / PAIR_UNITS_PER_MIL)
            .is_some()
        {
            return Err(());
        }
    }
    Ok(Some(table))
}

/// A rule's value for each object pair, in mils
/// (`docs/FORMAT_NOTES.md`, "Design rules": the implied zeros).
struct Values {
    generic: f64,
    table: Option<Table>,
    /// Neither `GAP` nor `GENERICCLEARANCE` is written.
    no_value_keys: bool,
    /// `IGNOREPADTOPADCLEARANCEINFOOTPRINT` is written (any value).
    ignore_key: bool,
}

impl Values {
    fn of(rule: &Rule, generic: f64, table: Option<Table>) -> Self {
        let has = |k: &str| rule.params.get(k).is_some();
        Self {
            generic,
            table,
            no_value_keys: !has("GAP") && !has("GENERICCLEARANCE"),
            ignore_key: has("IGNOREPADTOPADCLEARANCEINFOOTPRINT"),
        }
    }

    /// Each pair of rule-text objects with its widest value, mm, and
    /// whether the kinds it stands for differ.
    fn widest(&self) -> Widest {
        let mut out = Widest::new();
        for (i, (a, a_kinds)) in OBJECTS.iter().enumerate() {
            for (b, b_kinds) in &OBJECTS[i..] {
                let values: Vec<f64> = (a_kinds.iter())
                    .flat_map(|x| b_kinds.iter().map(move |y| (*x, *y)))
                    .map(|(x, y)| mm(self.pair(x, y)))
                    .collect();
                let widest = values.iter().copied().fold(0.0_f64, f64::max);
                let differ = values.iter().any(|v| !same_mm(*v, widest));
                out.push(((*a, *b), (widest, differ)));
            }
        }
        out
    }

    fn pair(&self, a: &str, b: &str) -> f64 {
        let hole = a == "Hole" || b == "Hole";
        if hole && !self.ignore_key {
            return 0.0;
        }
        match &self.table {
            Some(t) => t.get(&ordered(a, b)).copied().unwrap_or(self.generic),
            None if hole && self.no_value_keys => 0.0,
            None => self.generic,
        }
    }
}

/// A rule kept for the rule text, highest priority first: its shape, name,
/// value (mm) and pairs.
struct Kept {
    shape: Shape,
    rule: String,
    gap: f64,
    values: Values,
}

/// What the board's clearance rules give: the board-wide value, the
/// project's rule lines, and what is said about them.
#[derive(Default)]
pub(crate) struct Plan {
    /// The board-wide clearance, mm; `None` when no board-wide rule reads.
    pub(crate) board_mm: Option<f64>,
    /// Lines of the project's DRC rule text.
    pub(crate) lines: Vec<String>,
    notes: Vec<(&'static str, String, Value)>,
    ids: Vec<String>,
}

impl Plan {
    fn note(&mut self, code: &'static str, message: impl Into<String>, detail: Value) {
        self.notes.push((code, message.into(), detail));
    }

    /// A line `rule <id> on clearance ...`, `prefix` `"disabled "` for a
    /// rule written disabled; a value past what the rule text holds is
    /// said instead.
    fn write(&mut self, prefix: &str, rule: &str, suffix: &str, scope: &str, gap: f64) {
        if gap > MAX_CLEARANCE_MM {
            self.note(
                "pcb.clearance_rule_too_large",
                format!(
                    "clearance rule {rule} asks {} mm, more than the rule text holds ({MAX_CLEARANCE_MM} mm); not carried",
                    length(gap)
                ),
                json!({ "rule": rule, "clearance_mm": gap }),
            );
            return;
        }
        let id = ident(&mut self.ids, "clearance", rule, suffix);
        self.lines.push(format!(
            "{prefix}rule {id} on clearance{scope} require clearance >= {}mm then error",
            length(gap)
        ));
    }

    fn line(&mut self, rule: &str, suffix: &str, between: &str, when: &str, gap: f64) {
        self.write("", rule, suffix, &format!("{between}{when}"), gap);
    }

    /// A rule written disabled: kept in the rule text as written disabled,
    /// not applied, as in the source; a board-wide one is said, as the
    /// board setup has no place for it. One whose scope or value does not
    /// read is said as for an enabled rule.
    fn disabled(&mut self, rule: &Rule, names: &Names) {
        let rname = name(rule);
        let shape = match shape(rule, names) {
            Ok(s) => s,
            Err(why) => {
                self.note(
                    "pcb.clearance_rule_scoped",
                    format!("disabled clearance rule {rname} is not carried: {why}"),
                    json!({ "rule": rname, "scope1": scope(rule, 1), "scope2": scope(rule, 2) }),
                );
                return;
            }
        };
        let Some(generic) = generic_mils(rule) else {
            self.note(
                "pcb.clearance_rule_unread",
                format!("disabled clearance rule {rname} is not carried: its value does not read"),
                json!({ "rule": rname }),
            );
            return;
        };
        if shape == Shape::Board {
            self.note(
                "pcb.clearance_rule_disabled",
                format!("board-wide clearance rule {rname} is disabled; the board setup has no place for a value that does not apply, so it is not carried"),
                json!({ "rule": rname, "clearance_mm": mm(generic) }),
            );
            return;
        }
        self.write("disabled ", &rname, "", &shape.when(), mm(generic));
    }

    /// The rule's object-pair lines, and what of its pairs is not held or
    /// Signex reads stricter. `board` holds the board-wide rule's pair
    /// values; `board_mm` is the board's clearance.
    fn pairs(&mut self, kept: &Kept, board: Option<&Widest>, board_mm: f64) {
        let when = kept.shape.when();
        let generic = mm(kept.values.generic);
        let mut mixed = Vec::new();
        for ((a, b), (widest, differ)) in kept.values.widest() {
            if differ {
                mixed.push(format!("{a}-{b}"));
            }
            if !same_mm(widest, generic) {
                let between = format!(" between {a} and {b}");
                self.line(&kept.rule, &format!("{a}_{b}"), &between, &when, widest);
            }
            let on_board = (board.and_then(|w| w.iter().find(|(p, _)| *p == (a, b))))
                .map_or(board_mm, |(_, v)| v.0);
            if kept.shape.one_sided() && widest < on_board && !same_mm(widest, on_board) {
                self.note(
                    "pcb.clearance_rule_stricter",
                    format!(
                        "clearance rule {} asks {} mm between {a} and {b}, less than the board's {} mm; Signex keeps the larger value of the two sides, so against copper the rule does not cover the board's applies",
                        kept.rule,
                        length(widest),
                        length(on_board)
                    ),
                    json!({ "rule": kept.rule, "pair": format!("{a}-{b}"), "clearance_mm": widest, "board_mm": on_board }),
                );
            }
        }
        let mut unheld = Vec::new();
        for u in UNHELD {
            // Pours keep their own clearance against all but texts and
            // holes (#123).
            let with_pours = u == "Text" || u == "Hole";
            for k in KINDS.iter().filter(|k| **k != "Poly" || with_pours) {
                let v = mm(kept.values.pair(u, k));
                let lost = if u == "Hole" || *k == "Hole" {
                    v > 0.0
                } else {
                    !same_mm(v, generic)
                };
                let (x, y) = ordered(u, k);
                let pair = format!("{x}-{y}");
                if lost && !unheld.contains(&pair) {
                    unheld.push(pair);
                }
            }
        }
        if !mixed.is_empty() || !unheld.is_empty() {
            self.note(
                "pcb.clearance_by_object",
                format!(
                    "clearance rule {}: object-pair values the rule text cannot hold; where one rule-text object stands for several kinds the widest is kept, fills, regions and texts are checked with the rule's own value, and holes are not checked against copper",
                    kept.rule
                ),
                json!({ "rule": kept.rule, "mixed": mixed, "unheld": unheld }),
            );
        }
    }
}

/// The plan of `doc`'s clearance rules: by priority, first match. A rule
/// below the board-wide one never applies, in the source as here.
pub(crate) fn plan(doc: &PcbDoc) -> Plan {
    let names = Names::of(doc);
    let mut plan = Plan::default();
    let mut kept: Vec<Kept> = Vec::new();
    let mut board_rule: Option<Kept> = None;
    // A rule whose ENABLED or PRIORITY does not read may rank anywhere.
    let uncertain = (doc.rules.rules.iter()).filter(|r| {
        r.is_kind(CLEARANCE)
            && (r.enabled_value().is_none() || (r.enabled() && r.priority_value().is_none()))
    });
    for rule in uncertain {
        let rname = name(rule);
        plan.note(
            "pcb.clearance_rule_uncertain",
            format!("clearance rule {rname} is not carried: its ENABLED or PRIORITY does not read, so whether and where it applies is not known"),
            json!({ "rule": rname }),
        );
    }
    let ranked = of_kind(&doc.rules.rules, CLEARANCE);
    for rule in ranked.into_iter().filter(|r| r.priority_value().is_some()) {
        let rname = name(rule);
        if let Some(by) = &board_rule {
            let by = by.rule.clone();
            plan.note(
                "pcb.clearance_rule_shadowed",
                format!("clearance rule {rname} ranks below the board-wide rule {by}, so it never applies"),
                json!({ "rule": rname, "by": by }),
            );
            continue;
        }
        let net_scope = rule.params.str("NETSCOPE").trim().to_ascii_lowercase();
        if matches!(net_scope.as_str(), "samenetonly" | "samenet") {
            plan.note(
                "pcb.clearance_same_net",
                format!(
                    "clearance rule {rname} checks copper of one net only, which Signex does not"
                ),
                json!({ "rule": rname, "netscope": net_scope }),
            );
            continue;
        }
        let shape = match shape(rule, &names) {
            Ok(s) => s,
            Err(why) => {
                plan.note(
                    "pcb.clearance_rule_scoped",
                    format!("clearance rule {rname} is not carried: {why}"),
                    json!({ "rule": rname, "scope1": scope(rule, 1), "scope2": scope(rule, 2) }),
                );
                continue;
            }
        };
        let Some(generic) = generic_mils(rule) else {
            plan.note(
                "pcb.clearance_rule_unread",
                format!("clearance rule {rname} is not carried: its value does not read"),
                json!({ "rule": rname }),
            );
            continue;
        };
        if let Some(by) = kept.iter().find(|k| k.shape == shape) {
            let by = by.rule.clone();
            plan.note(
                "pcb.clearance_rule_shadowed",
                format!("clearance rule {rname} ranks below rule {by} for the same objects, so it never applies"),
                json!({ "rule": rname, "by": by }),
            );
            continue;
        }
        let table = pair_table(rule).unwrap_or_else(|()| {
            plan.note(
                "pcb.clearance_pairs_unread",
                format!("clearance rule {rname}: its object-pair values do not read; its own value is kept for every pair"),
                json!({ "rule": rname, "field": "OBJECTCLEARANCES" }),
            );
            None
        });
        if net_scope == "anynet" {
            plan.note(
                "pcb.clearance_any_net",
                format!(
                    "clearance rule {rname} also checks copper of one net, which Signex does not"
                ),
                json!({ "rule": rname, "netscope": net_scope }),
            );
        }
        if flag(rule, "IGNOREPADTOPADCLEARANCEINFOOTPRINT") == Some(true) {
            plan.note(
                "pcb.clearance_ignore_pad_to_pad",
                format!("clearance rule {rname} sets IGNOREPADTOPADCLEARANCEINFOOTPRINT, whose meaning is not settled; it is not carried"),
                json!({ "rule": rname }),
            );
        }
        if (rule.params.str("LAYERKIND").trim()).eq_ignore_ascii_case("AdjacentLayer") {
            plan.note(
                "pcb.clearance_adjacent_layer",
                format!("clearance rule {rname} also checks copper on adjacent layers, which Signex does not"),
                json!({ "rule": rname }),
            );
        }
        let one = Kept {
            shape,
            rule: rname,
            gap: mm(generic),
            values: Values::of(rule, generic, table),
        };
        if one.shape == Shape::Board {
            board_rule = Some(one);
        } else {
            kept.push(one);
        }
    }
    let board = (board_rule.as_ref()).map_or(PCB_DEFAULT_CLEARANCE_MM, |b| b.gap);
    if let Some(b) = &board_rule {
        plan.board_mm = Some(b.gap);
        if same_mm(b.gap, PCB_DEFAULT_CLEARANCE_MM) {
            plan.note(
                "pcb.clearance_default",
                format!(
                    "board-wide clearance rule {} equals Signex's default",
                    b.rule
                ),
                json!({ "rule": b.rule, "clearance_mm": b.gap }),
            );
        }
    }
    let board_name = (board_rule.as_ref()).map(|b| b.rule.as_str());
    overlap::compare(&mut plan, &kept, &names, board, board_name);
    for (i, k) in kept.iter().enumerate() {
        overlap::report_class_overlap(&mut plan, k, &names);
        // A rule equal to the board writes no line only when no other kept
        // rule covers any of its copper: else Signex could apply that one.
        let alone = (kept.iter().enumerate())
            .all(|(o, other)| o == i || !overlap::overlaps(&k.shape, &other.shape, &names));
        if same_mm(k.gap, board) && alone {
            plan.note(
                "pcb.clearance_rule_redundant",
                format!("clearance rule {} equals the board's clearance", k.rule),
                json!({ "rule": k.rule }),
            );
        } else {
            let when = k.shape.when();
            plan.line(&k.rule, "", "", &when, k.gap);
        }
    }
    let board_pairs = (board_rule.as_ref()).map(|b| b.values.widest());
    for k in kept.iter().chain(board_rule.as_ref()) {
        plan.pairs(k, board_pairs.as_ref(), board);
    }
    for rule in rules_of(&doc.rules.rules, &[CLEARANCE], false) {
        plan.disabled(rule, &names);
    }
    plan
}

#[path = "clearance_overlap.rs"]
mod overlap;

/// Set `board`'s clearance from `doc`'s board-wide rule, and say what its
/// clearance rules leave out; once per board.
pub(crate) fn apply(doc: &PcbDoc, board: &mut PcbBoard, report: &mut Report) {
    let plan = plan(doc);
    if let (Some(mm), Some(setup)) = (plan.board_mm, board.setup.as_mut()) {
        setup.clearance = mm;
    }
    for (code, message, detail) in plan.notes {
        report.warn_detail(code, message, detail);
    }
}

/// The project's clearance rule lines from `doc`, its first board. Said
/// with the board (`apply`), so nothing is said here.
pub fn clearance_rule_lines(doc: &PcbDoc) -> Vec<String> {
    plan(doc).lines
}

/// The project's DRC rule text from `doc`, its first board: the outline
/// clearance line, the clearance lines, then the width, via and hole size
/// lines, one per line; `None` when there are none.
pub fn project_rule_text(doc: &PcbDoc, report: &mut Report) -> Option<String> {
    let lines: Vec<String> = (super::outline_rule_text(doc, report).into_iter())
        .chain(clearance_rule_lines(doc))
        .chain(super::routing_rules::plan(doc).lines)
        .chain(super::spacing_rules::plan(doc).lines)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The board's net classes as the project's (members by the names the
/// board writes), with the preferred track width and via size the width
/// and via rules give them; a class whose name repeats another's, case
/// aside, is left out and said.
pub fn project_net_classes(doc: &PcbDoc, report: &mut Report) -> Vec<NetClass> {
    let routing = super::routing_rules::plan(doc);
    let mut out: Vec<NetClass> = Vec::new();
    for c in board_net_classes(doc) {
        let name = c.name.trim();
        if (out.iter()).any(|o| o.name.eq_ignore_ascii_case(name)) {
            report.warn_detail(
                "pcb.net_class_repeated",
                format!("net class {name} repeats another class's name; only the first is kept"),
                json!({ "class": name }),
            );
            continue;
        }
        let mut class = NetClass::named(name);
        class.nets = c.members.iter().map(|m| crate::overline::name(m)).collect();
        super::routing_rules::set_class_values(&routing, &mut class);
        out.push(class);
    }
    out
}

/// For a board imported alone: no project holds its scoped clearance
/// rules or its net classes, nor the lines of its width, via and hole
/// size rules.
pub fn report_clearance_rules_without_project(doc: &PcbDoc, report: &mut Report) {
    super::routing_rules::report_without_project(doc, report);
    super::check_rules::report_without_project(doc, report);
    let lines = plan(doc).lines.len();
    let classes = board_net_classes(doc).len();
    if lines == 0 && classes == 0 {
        return;
    }
    report.warn_detail(
        "pcb.clearance_no_project",
        "the board's scoped clearance rules and net classes are not carried: a board imported alone has no project to hold them; import the project to keep them",
        json!({ "rule_lines": lines, "net_classes": classes }),
    );
}

#[cfg(test)]
#[path = "clearance_rules_tests.rs"]
mod tests;
