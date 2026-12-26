//! Which of a board's solder mask or paste rules covers each pad, read from
//! the rules' scope expressions (#50). Each rule's first scope is parsed
//! ([`parse`]), checked against the supported subset ([`eval::compile`])
//! and evaluated for the pad ([`eval::Scope::holds`]): a match, no match,
//! or a skip with its reason. The rules are tried in priority order; a
//! skip passes to the next rule but leaves the pad's choice undecided.
//! Mapping and limits: `docs/CONVERSION.md`, "Solder mask and paste
//! expansion rules"; grammar: `docs/FORMAT_NOTES.md`, "Scope expressions".

mod eval;
mod lex;
mod parse;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_rules::Rule;

use crate::report::Report;

pub(crate) use eval::{LayerClass, PadFacts, Position};

/// Why a rule's scope gives no answer for a pad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skip {
    /// The text does not parse.
    Syntax(String),
    /// A name or form outside the supported subset.
    Unsupported(String),
    /// The evaluation reached a fact the pad cannot answer.
    Unresolved(&'static str),
}

impl Skip {
    fn kind(&self) -> &'static str {
        match self {
            Skip::Syntax(_) => "syntax",
            Skip::Unsupported(_) => "unsupported",
            Skip::Unresolved(_) => "unresolved",
        }
    }

    fn what(&self) -> &str {
        match self {
            Skip::Syntax(s) | Skip::Unsupported(s) => s.as_str(),
            Skip::Unresolved(s) => *s,
        }
    }
}

/// A rule's first scope, ready to evaluate.
#[derive(Debug, Clone)]
enum Compiled {
    /// `All`, read without parsing.
    All,
    Scope(eval::Scope),
    /// Skipped for every pad.
    Never(Skip),
}

fn compiled(text: &str) -> Compiled {
    if text.trim().eq_ignore_ascii_case("all") {
        return Compiled::All;
    }
    match parse::parse(text) {
        Err(e) => Compiled::Never(Skip::Syntax(e)),
        Ok(expr) => match eval::compile(&expr) {
            Err(e) => Compiled::Never(Skip::Unsupported(e)),
            Ok(scope) => Compiled::Scope(scope),
        },
    }
}

/// One enabled rule of a kind, in the order the rules are tried.
struct Candidate {
    /// Its place among the board's rules.
    index: usize,
    name: String,
    scope: Compiled,
}

/// Which rule covers a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The rule at that place among the board's rules.
    Rule(usize),
    /// No rule matches, and none was skipped: the kind's default.
    Default,
    /// A rule was skipped before any match, or nothing matched after a
    /// skip: the rule that covers the pad is not known.
    Undecided,
}

/// A rule's `ENABLED`: `None` when missing or not a boolean.
fn enabled(rule: &Rule) -> Option<bool> {
    let text = rule.params.get("ENABLED")?.trim().to_ascii_uppercase();
    match text.as_str() {
        "TRUE" | "T" | "1" | "YES" => Some(true),
        "FALSE" | "F" | "0" | "NO" => Some(false),
        _ => None,
    }
}

/// A rule's `PRIORITY`: the integer part of the number in its text; `None`
/// when missing, not a number, or below 1.
fn priority(rule: &Rule) -> Option<i64> {
    let value: f64 = rule.params.get("PRIORITY")?.trim().parse().ok()?;
    let whole = value.trunc();
    (whole.is_finite() && whole >= 1.0 && whole <= i64::MAX as f64).then_some(whole as i64)
}

/// The rules of one kind and how each pad's rule is chosen.
pub(crate) struct RuleChoice {
    candidates: Vec<Candidate>,
    /// Per candidate, the first skip a pad met there, said once.
    skipped: Vec<Option<Skip>>,
    /// The kind's name in reports.
    kind: &'static str,
}

impl RuleChoice {
    /// The enabled rules of `kind` (compared trimmed, case-folded) in
    /// `rules`, in ascending priority, ties in saved order. A rule whose
    /// `ENABLED` or `PRIORITY` does not read is left out, reported; a
    /// disabled one quietly.
    pub(crate) fn new(rules: &[Rule], kind: &str, name: &'static str, report: &mut Report) -> Self {
        let mut candidates: Vec<(i64, Candidate)> = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            let rule_kind = rule.params.str("RULEKIND").trim();
            if !rule_kind.eq_ignore_ascii_case(kind) {
                continue;
            }
            let rule_name = rule.params.string("NAME");
            let field = match (enabled(rule), priority(rule)) {
                (Some(false), _) => continue,
                (None, _) => "ENABLED",
                (Some(true), None) => "PRIORITY",
                (Some(true), Some(p)) => {
                    let scope = compiled(rule.params.str("SCOPE1EXPRESSION"));
                    let name = rule_name;
                    candidates.push((p, Candidate { index, name, scope }));
                    continue;
                }
            };
            report.warn_detail(
                "pcb.rule_scope_skipped",
                format!(
                    "the {} rule {rule_name:?} is not used: its {field} does not read",
                    name.replace('_', " ")
                ),
                serde_json::json!({ "rule": rule_name, "kind": name, "reason": "field", "field": field }),
            );
        }
        candidates.sort_by_key(|(p, _)| *p);
        let candidates: Vec<Candidate> = candidates.into_iter().map(|(_, c)| c).collect();
        let skipped = (candidates.iter())
            .map(|c| match &c.scope {
                Compiled::Never(skip) => Some(skip.clone()),
                _ => None,
            })
            .collect();
        RuleChoice {
            candidates,
            skipped,
            kind: name,
        }
    }

    /// The rule that covers a pad of facts `f`: the first whose scope
    /// holds, unless a rule before it was skipped.
    pub(crate) fn choose(&mut self, f: &PadFacts) -> Choice {
        let mut skipped = false;
        for (k, c) in self.candidates.iter().enumerate() {
            let outcome = match &c.scope {
                Compiled::All => Ok(true),
                Compiled::Scope(s) => s.holds(f).map_err(Skip::Unresolved),
                Compiled::Never(skip) => Err(skip.clone()),
            };
            match outcome {
                Ok(true) if skipped => return Choice::Undecided,
                Ok(true) => return Choice::Rule(c.index),
                Ok(false) => {}
                Err(skip) => {
                    skipped = true;
                    self.skipped[k].get_or_insert(skip);
                }
            }
        }
        if skipped {
            Choice::Undecided
        } else {
            Choice::Default
        }
    }

    /// Report each rule skipped for a pad, once, with its reason; a rule
    /// that does not parse or is outside the subset is said even when no
    /// pad reached it.
    pub(crate) fn report_skips(&self, report: &mut Report) {
        let what = self.kind.replace('_', " ");
        for (c, skip) in self.candidates.iter().zip(&self.skipped) {
            let Some(skip) = skip else { continue };
            report.warn_detail(
                "pcb.rule_scope_skipped",
                format!(
                    "the {what} rule {:?} is skipped where its scope is reached ({}: {}); a pad it could cover keeps its saved value",
                    c.name,
                    skip.kind(),
                    skip.what()
                ),
                serde_json::json!({
                    "rule": c.name,
                    "kind": self.kind,
                    "reason": skip.kind(),
                    "detail": skip.what(),
                }),
            );
        }
    }
}

/// What pad `p` of `doc` is, as a scope asks it.
pub(crate) fn pad_facts(doc: &PcbDoc, p: &apcb::Pad) -> PadFacts {
    fn named(s: &str) -> Option<String> {
        (!s.trim().is_empty()).then(|| s.to_string())
    }
    let net = (p.common.net)
        .and_then(|n| doc.nets.get(usize::from(n)))
        .map(|n| named(n.as_str()));
    let owner = (p.common.component)
        .filter(|&c| usize::from(c) < doc.components.len())
        .map(|c| {
            let designator = crate::component_names::designator(doc, c);
            let footprint = &doc.components[usize::from(c)].pattern;
            (named(&designator), named(footprint))
        });
    let (class, position) = layer_facts(p.common.layer);
    PadFacts {
        via: false,
        net,
        owner,
        class,
        position,
    }
}

/// The copper class and position of `layer`; no class for a number no
/// layer has.
fn layer_facts(layer: Layer) -> (Option<LayerClass>, Position) {
    match layer {
        Layer::MULTI_LAYER => (Some(LayerClass::MultiLayer), Position::MultiLayer),
        Layer::TOP => (Some(LayerClass::Signal), Position::Top),
        Layer::BOTTOM => (Some(LayerClass::Signal), Position::Bottom),
        Layer::TOP_OVERLAY | Layer::BOTTOM_OVERLAY => {
            (Some(LayerClass::NonCopper), Position::Silkscreen)
        }
        l if l.mid().is_some() => (Some(LayerClass::Signal), Position::Mid),
        l if l.plane().is_some() => (Some(LayerClass::Plane), Position::Other),
        Layer(1..=74) => (Some(LayerClass::NonCopper), Position::Other),
        _ => (None, Position::Other),
    }
}

#[cfg(test)]
mod tests;
