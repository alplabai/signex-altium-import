//! Which of a board's solder mask or paste rules covers each pad, read from
//! the rules' scope expressions (#50). Each rule's first scope is parsed
//! ([`parse`]), checked against the supported subset ([`eval::compile`])
//! and evaluated for the pad ([`eval::Scope::holds`]): a match, no match,
//! or a skip with its reason. The rules are tried in priority order; a
//! skip passes to the next rule but leaves the pad's choice undecided.
//! Mapping and limits: `docs/CONVERSION.md`, "Solder mask and paste
//! expansion rules"; grammar: `docs/FORMAT_NOTES.md`, "Scope expressions".

mod class;
mod eval;
mod lex;
mod parse;

use altium_format::pcb::{self as apcb, Layer, PcbDoc};
use altium_format::pcb_rules::Rule;

use crate::report::Report;

pub(crate) use eval::{LayerClass, Owner, PadFacts, Position};

/// Why a rule's scope gives no answer for a pad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Skip {
    /// The text does not parse.
    Syntax(String),
    /// A name or form outside the supported subset.
    Unsupported(String),
    /// The evaluation reached a fact the pad cannot answer.
    Unresolved(&'static str),
    /// The rule's `ENABLED` or `PRIORITY` (named) does not read: it may
    /// apply, so it is a skip for every pad that reaches it.
    Field(&'static str),
}

impl Skip {
    fn kind(&self) -> &'static str {
        match self {
            Skip::Syntax(_) => "syntax",
            Skip::Unsupported(_) => "unsupported",
            Skip::Unresolved(_) => "unresolved",
            Skip::Field(_) => "field",
        }
    }

    fn what(&self) -> &str {
        match self {
            Skip::Syntax(s) | Skip::Unsupported(s) => s.as_str(),
            Skip::Unresolved(s) | Skip::Field(s) => s,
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

/// A scope that is one `HasFootprint(...)` and nothing else (#200), read
/// as every scope here is: `*` and `?` patterns, letter case folded.
#[derive(Debug, Clone)]
pub(crate) struct FootprintScope(eval::Scope);

impl FootprintScope {
    /// The scope `text` is, when it is exactly one `HasFootprint(...)`.
    pub(crate) fn of(text: &str) -> Option<Self> {
        let scope = eval::compile(&parse::parse(text).ok()?).ok()?;
        matches!(scope, eval::Scope::Of(eval::Of::Footprint, _)).then_some(Self(scope))
    }

    /// Whether the pad of facts `f` is in a part the scope names; a pad
    /// whose footprint name is not known is in none.
    pub(crate) fn holds(&self, f: &PadFacts) -> bool {
        self.0.holds(f) == Ok(true)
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

/// The rules of one kind and how each pad's rule is chosen.
pub(crate) struct RuleChoice {
    candidates: Vec<Candidate>,
    /// Per candidate, the first skip a pad met there, said once.
    skipped: Vec<Option<Skip>>,
    /// The kind's name in reports.
    kind: &'static str,
}

impl RuleChoice {
    /// The rules of `kind` (compared trimmed, case-folded) in `rules` that
    /// are not disabled, in ascending priority, ties in saved order. A rule
    /// whose `ENABLED` or `PRIORITY` does not read is a skip: at its
    /// priority, or first when that is not known ([`Skip::Field`]). A
    /// disabled one is dropped quietly.
    pub(crate) fn new(rules: &[Rule], kind: &str, name: &'static str) -> Self {
        let mut candidates: Vec<(i64, Candidate)> = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            if !rule.is_kind(kind) {
                continue;
            }
            let name = rule.params.string("NAME");
            // A rule whose ENABLED or PRIORITY does not read may apply, and
            // first when its priority is not known: it is a skip there.
            let (at, scope) = match (rule.enabled_value(), rule.priority_value()) {
                (Some(false), _) => continue,
                (None, p) => (p.unwrap_or(0), Compiled::Never(Skip::Field("ENABLED"))),
                (Some(true), None) => (0, Compiled::Never(Skip::Field("PRIORITY"))),
                (Some(true), Some(p)) => (p, compiled(rule.params.str("SCOPE1EXPRESSION"))),
            };
            candidates.push((at, Candidate { index, name, scope }));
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

/// What each pad of `doc` is, as a scope asks it, by pad index; each
/// component's designator and footprint name are read once.
pub(crate) fn board_facts(doc: &PcbDoc) -> Vec<PadFacts> {
    let owners = owners(doc);
    let maps = class::ClassMaps::of(&doc.classes);
    (doc.primitives.pads.iter())
        .map(|p| {
            let mut f = pad_facts(doc, p, &owners);
            if let Some(m) = &maps {
                f.classes = m.facts(doc, p, &f);
            }
            f
        })
        .collect()
}

/// Report a class stream that does not read, and classes with no name,
/// once each (#55).
pub(crate) fn report_classes(doc: &PcbDoc, report: &mut Report) {
    class::report_classes(&doc.classes, report);
}

/// What each via of `doc` is, as a scope asks it, by via index (#169):
/// as a pad is, with `via` set and no pad name (a via is in no pad class).
pub(crate) fn via_facts(doc: &PcbDoc) -> Vec<PadFacts> {
    let owners = owners(doc);
    let maps = class::ClassMaps::of(&doc.classes);
    (doc.primitives.vias.iter())
        .map(|v| {
            let mut f = PadFacts {
                via: true,
                ..object_facts(doc, &v.common, &owners)
            };
            if let Some(m) = &maps {
                f.classes = m.object_facts(doc, v.common.net, "", &f);
            }
            f
        })
        .collect()
}

/// Each component's facts: its designator and footprint name, read once.
fn owners(doc: &PcbDoc) -> Vec<Owner> {
    fn named(s: &str) -> Option<String> {
        (!s.trim().is_empty()).then(|| s.to_string())
    }
    let designators = crate::component_names::designators(doc);
    (doc.components.iter().zip(&designators))
        .map(|(c, d)| Owner::Placed(named(d), named(&c.pattern)))
        .collect()
}

/// What pad `p` of `doc` is, with `owners` the components' facts: a net
/// or a component the board does not list is not known.
fn pad_facts(doc: &PcbDoc, p: &apcb::Pad, owners: &[Owner]) -> PadFacts {
    object_facts(doc, &p.common, owners)
}

/// What an object of header `common` is, as a pad ([`pad_facts`]).
fn object_facts(doc: &PcbDoc, common: &apcb::Common, owners: &[Owner]) -> PadFacts {
    let net = (common.net).map(|n| {
        let name = doc.nets.get(usize::from(n));
        name.filter(|s| !s.trim().is_empty()).cloned()
    });
    let owner = match common.component {
        None => Owner::Free,
        Some(c) => {
            let known = owners.get(usize::from(c)).cloned();
            known.unwrap_or(Owner::Unknown)
        }
    };
    let (class, position) = layer_facts(common.layer);
    PadFacts {
        via: false,
        net,
        owner,
        class,
        position,
        classes: [None, None, None],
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
        // Mid 31 and up, Plane 17 and up, held by saved id (#82).
        l if l.mid_past_byte().is_some() => (Some(LayerClass::Signal), Position::Mid),
        l if l.plane_past_byte().is_some() => (Some(LayerClass::Plane), Position::Other),
        Layer(1..=74) => (Some(LayerClass::NonCopper), Position::Other),
        // Mechanical 17 and up, held by saved id (#80).
        l if l.mechanical().is_some() => (Some(LayerClass::NonCopper), Position::Other),
        _ => (None, Position::Other),
    }
}

#[cfg(test)]
mod tests;
