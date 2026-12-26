//! A parsed scope checked against the supported subset, and evaluated for
//! one pad (`docs/FORMAT_NOTES.md`, "Scope expressions").

use super::parse::{Expr, Op};

/// What a pad is, as a scope asks it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PadFacts {
    /// A via, not a pad.
    pub(crate) via: bool,
    /// The net: `None` with no net; `Some(None)` with one whose name is
    /// not known (blank, or a net the board does not list).
    pub(crate) net: Option<Option<String>>,
    pub(crate) owner: Owner,
    /// The net, component and pad classes the pad's objects are in, by
    /// [`ClassKind`]; `None` where they cannot be known (#55).
    pub(crate) classes: [Option<ClassFact>; 3],
    /// The copper class of the pad's layer; `None` when it cannot be classed.
    pub(crate) class: Option<LayerClass>,
    pub(crate) position: Position,
}

/// The component a pad is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum Owner {
    /// A free pad.
    #[default]
    Free,
    /// A component the board does not list: not known.
    Unknown,
    /// The component's designator and footprint name, each `None` when
    /// blank.
    Placed(Option<String>, Option<String>),
}

/// The copper class of a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerClass {
    MultiLayer,
    Signal,
    Plane,
    NonCopper,
}

/// Where a layer sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Position {
    MultiLayer,
    Top,
    Bottom,
    Mid,
    Silkscreen,
    #[default]
    Other,
}

/// A predicate a pad answers by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bare {
    All,
    IsPad,
    IsVia,
    InAnyNet,
    InAnyComponent,
    IsFree,
    IsSmtPin,
    IsThruPin,
    OnTop,
    OnBottom,
    OnMultiLayer,
    OnCopper,
}

/// The kind of a class predicate (#55), and its place in
/// [`PadFacts::classes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClassKind {
    Net = 0,
    Component = 1,
    Pad = 2,
}

/// The classes of one kind a pad's object is in: the folded names of the
/// classes that hold it, and of those whose members are not known (a
/// computed component class).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ClassFact {
    pub(crate) holding: Vec<String>,
    pub(crate) unknown: Vec<String>,
}

/// A predicate of one name argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of {
    Net,
    Component,
    Footprint,
}

/// An argument as written: a quoted pattern, or an unquoted name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Arg {
    Quoted(String),
    Name(String),
}

/// A scope in the supported subset.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Scope {
    Const(bool),
    Bare(Bare),
    /// Matches when any argument matches.
    Of(Of, Vec<Arg>),
    /// A name in the subset that no pad fact answers here (`OnLayer`,
    /// testpoints): it skips when reached.
    Unresolved(&'static str),
    /// The pad's net, component or pad is in the class of this folded
    /// name (#55).
    Class(ClassKind, String),
    Not(Box<Scope>),
    And(Box<Scope>, Box<Scope>),
    Or(Box<Scope>, Box<Scope>),
    Xor(Box<Scope>, Box<Scope>),
}

/// Why a parse is outside the supported subset.
pub(crate) type Unsupported = String;

fn bare(name: &str) -> Option<Bare> {
    Some(match name {
        "all" => Bare::All,
        "ispad" => Bare::IsPad,
        "isvia" => Bare::IsVia,
        "inanynet" => Bare::InAnyNet,
        "inanycomponent" => Bare::InAnyComponent,
        "isfree" => Bare::IsFree,
        "issmtpin" => Bare::IsSmtPin,
        "isthrupin" => Bare::IsThruPin,
        "ontop" | "ontoplayer" => Bare::OnTop,
        "onbottom" | "onbottomlayer" => Bare::OnBottom,
        "onmultilayer" => Bare::OnMultiLayer,
        "oncopper" => Bare::OnCopper,
        _ => return None,
    })
}

/// Bare names in the subset that no pad fact answers here. Testpoint
/// kinds: our reading, `docs/FORMAT_NOTES.md`.
const UNRESOLVED_BARE: [&str; 3] = ["istestpoint", "isfabtestpoint", "isassytestpoint"];

/// One-argument calls in the subset that no pad fact answers here. That
/// each takes one argument is our reading, `docs/FORMAT_NOTES.md`.
const UNRESOLVED_CALLS: [&str; 1] = ["onlayer"];

/// The class calls (#55), each of one quoted argument.
const CLASS_CALLS: [(&str, ClassKind); 3] = [
    ("innetclass", ClassKind::Net),
    ("incomponentclass", ClassKind::Component),
    ("inpadclass", ClassKind::Pad),
];

/// Names a comparison reads; never an unquoted argument.
const PROPERTIES: [&str; 5] = ["net", "layer", "component", "name", "objectkind"];

/// `e` in the supported subset, or why not.
pub(crate) fn compile(e: &Expr) -> Result<Scope, Unsupported> {
    fn both(l: &Expr, r: &Expr) -> Result<(Box<Scope>, Box<Scope>), Unsupported> {
        Ok((Box::new(compile(l)?), Box::new(compile(r)?)))
    }
    Ok(match e {
        Expr::Bool(b) => Scope::Const(*b),
        Expr::Not(x) => Scope::Not(Box::new(compile(x)?)),
        Expr::Bin(Op::AndAnd | Op::And, l, r) => {
            let (l, r) = both(l, r)?;
            Scope::And(l, r)
        }
        Expr::Bin(Op::OrOr | Op::Or, l, r) => {
            let (l, r) = both(l, r)?;
            Scope::Or(l, r)
        }
        Expr::Bin(Op::Xor, l, r) => {
            let (l, r) = both(l, r)?;
            Scope::Xor(l, r)
        }
        Expr::Name(n) => name(n)?,
        Expr::Call(n, args) => call(n, args)?,
        Expr::Bin(op, ..) => return Err(format!("the operator {op:?}")),
        Expr::Neg(_) | Expr::Plus(_) => return Err("a unary sign".into()),
        Expr::Between(..) => return Err("between".into()),
        Expr::Nil => return Err("nil".into()),
        Expr::Num(_) | Expr::Str { .. } => return Err("a value where a test belongs".into()),
    })
}

fn name(n: &str) -> Result<Scope, Unsupported> {
    let folded = n.to_ascii_lowercase();
    if let Some(b) = bare(&folded) {
        return Ok(Scope::Bare(b));
    }
    if let Some(u) = UNRESOLVED_BARE.iter().find(|u| **u == folded) {
        return Ok(Scope::Unresolved(u));
    }
    Err(format!("the name {n}"))
}

fn call(n: &str, args: &[Expr]) -> Result<Scope, Unsupported> {
    let folded = n.to_ascii_lowercase();
    let of = match folded.as_str() {
        "innet" => Of::Net,
        "incomponent" => Of::Component,
        "hasfootprint" => Of::Footprint,
        _ => {
            let class = CLASS_CALLS.iter().find(|(c, _)| *c == folded);
            let class = class.map(|(_, k)| *k);
            let unresolved = UNRESOLVED_CALLS.iter().find(|u| **u == folded);
            let make: Box<dyn Fn(String) -> Scope> = match (class, unresolved) {
                (Some(kind), _) => Box::new(move |name| Scope::Class(kind, name)),
                (None, Some(u)) => Box::new(move |_| Scope::Unresolved(u)),
                (None, None) => return Err(format!("the call {n}")),
            };
            if args.len() != 1 {
                return Err(format!("{n} with {} argument(s)", args.len()));
            }
            // Only InNet, InComponent and HasFootprint take an unquoted
            // name; these take a quoted one.
            let Arg::Quoted(name) = argument(n, &args[0])? else {
                return Err(format!("an unquoted argument of {n}"));
            };
            return Ok(make(name.to_ascii_lowercase()));
        }
    };
    let args: Vec<Arg> = (args.iter())
        .map(|a| argument(n, a))
        .collect::<Result<Vec<Arg>, Unsupported>>()?;
    Ok(Scope::Of(of, args))
}

/// One argument of call `n`: a quoted, non-empty string not made of codes
/// alone, or an unquoted name that is not a predicate or a property (the
/// caller refuses one for `OnLayer`).
fn argument(n: &str, a: &Expr) -> Result<Arg, Unsupported> {
    match a {
        Expr::Str { text, codes_only } if !*codes_only && !text.is_empty() => {
            Ok(Arg::Quoted(text.clone()))
        }
        Expr::Name(id) => {
            let f = id.to_ascii_lowercase();
            let calls = ["innet", "incomponent", "hasfootprint"];
            let reserved = bare(&f).is_some()
                || UNRESOLVED_BARE.contains(&f.as_str())
                || UNRESOLVED_CALLS.contains(&f.as_str())
                || CLASS_CALLS.iter().any(|(c, _)| *c == f)
                || calls.contains(&f.as_str())
                || PROPERTIES.contains(&f.as_str());
            if reserved {
                return Err(format!("{id} as an argument of {n}"));
            }
            Ok(Arg::Name(f))
        }
        _ => Err(format!("an argument of {n} that is not a name")),
    }
}

/// Whether a pad's scope holds; `Err` names the fact it cannot answer.
pub(crate) type Truth = Result<bool, &'static str>;

impl Scope {
    /// Evaluate for pad `f`, short-circuit: AND stops on false, OR on true,
    /// XOR reads both sides.
    pub(crate) fn holds(&self, f: &PadFacts) -> Truth {
        match self {
            Scope::Const(b) => Ok(*b),
            Scope::Bare(b) => bare_holds(*b, f),
            Scope::Of(of, args) => of_holds(*of, args, f),
            Scope::Unresolved(what) => Err(*what),
            // A via is in no pad class.
            Scope::Class(ClassKind::Pad, _) if f.via => Ok(false),
            Scope::Class(kind, name) => match &f.classes[*kind as usize] {
                None => Err("the pad's classes"),
                Some(c) if c.holding.contains(name) => Ok(true),
                Some(c) if c.unknown.contains(name) => Err("a computed class's members"),
                Some(_) => Ok(false),
            },
            Scope::Not(x) => Ok(!x.holds(f)?),
            Scope::And(l, r) => Ok(l.holds(f)? && r.holds(f)?),
            Scope::Or(l, r) => Ok(l.holds(f)? || r.holds(f)?),
            Scope::Xor(l, r) => Ok(l.holds(f)? != r.holds(f)?),
        }
    }
}

fn bare_holds(b: Bare, f: &PadFacts) -> Truth {
    let multi = f.class == Some(LayerClass::MultiLayer);
    Ok(match b {
        Bare::All => true,
        Bare::IsPad => !f.via,
        Bare::IsVia => f.via,
        Bare::InAnyNet => f.net.is_some(),
        Bare::InAnyComponent => match f.owner {
            Owner::Unknown => return Err("the pad's component"),
            ref o => *o != Owner::Free,
        },
        // Either present: false; else either not known: a skip.
        Bare::IsFree => match (&f.net, &f.owner) {
            (Some(_), _) | (_, Owner::Placed(..)) => false,
            (_, Owner::Unknown) => return Err("the pad's component"),
            (None, Owner::Free) => true,
        },
        Bare::IsSmtPin => !f.via && f.position != Position::MultiLayer,
        Bare::IsThruPin => !f.via && f.position == Position::MultiLayer,
        Bare::OnTop => f.position == Position::Top,
        Bare::OnBottom => f.position == Position::Bottom,
        Bare::OnMultiLayer => multi,
        Bare::OnCopper => match f.class {
            Some(LayerClass::NonCopper) => false,
            Some(_) => true,
            None => return Err("the layer's copper class"),
        },
    })
}

fn of_holds(of: Of, args: &[Arg], f: &PadFacts) -> Truth {
    let value = match of {
        Of::Net => match &f.net {
            None => return Ok(false),
            Some(None) => return Err("the net's name"),
            Some(Some(n)) => n,
        },
        // A blank designator never matches.
        Of::Component => match &f.owner {
            Owner::Unknown => return Err("the pad's component"),
            Owner::Placed(Some(d), _) => d,
            _ => return Ok(false),
        },
        Of::Footprint => match &f.owner {
            Owner::Free => return Ok(false),
            Owner::Unknown | Owner::Placed(_, None) => return Err("the footprint's name"),
            Owner::Placed(_, Some(n)) => n,
        },
    };
    Ok(args.iter().any(|a| matches(a, value)))
}

/// Whether argument `a` names `value`: a quoted one by ASCII-folded
/// equality, else as an anchored `*`/`?` pattern; an unquoted one by
/// folded equality alone. Nothing is trimmed.
fn matches(a: &Arg, value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    match a {
        Arg::Name(n) => *n == value,
        Arg::Quoted(q) => {
            let q = q.to_ascii_lowercase();
            let (q, value): (Vec<char>, Vec<char>) = (q.chars().collect(), value.chars().collect());
            q == value || wildcard(&q, &value)
        }
    }
}

/// An anchored match of `pattern` (`*` any run, `?` one character) over
/// `text`, by characters after folding: iterative, so no input recurses.
fn wildcard(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    p = sp + 1;
                    t = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::super::parse::parse;
    use super::*;

    fn scope(text: &str) -> Scope {
        compile(&parse(text).expect("parses")).expect("in the subset")
    }

    fn pad() -> PadFacts {
        PadFacts {
            via: false,
            net: Some(Some("GND".into())),
            owner: Owner::Placed(Some("U1".into()), Some("SOT23".into())),
            class: Some(LayerClass::Signal),
            position: Position::Top,
            // Not known unless a test says so.
            classes: [None, None, None],
        }
    }

    fn holds(text: &str, f: &PadFacts) -> Truth {
        scope(text).holds(f)
    }

    #[test]
    fn each_bare_predicate_on_a_top_surface_pad() {
        let f = pad();
        for (text, want) in [
            ("All", true),
            ("IsPad", true),
            ("IsVia", false),
            ("InAnyNet", true),
            ("InAnyComponent", true),
            ("IsFree", false),
            ("IsSMTPin", true),
            ("IsThruPin", false),
            ("OnTop", true),
            ("OnTopLayer", true),
            ("OnBottom", false),
            ("OnBottomLayer", false),
            ("OnMultiLayer", false),
            ("OnCopper", true),
        ] {
            assert_eq!(holds(text, &f), Ok(want), "{text}");
        }
    }

    #[test]
    fn a_through_pad_and_a_free_pad() {
        let through = PadFacts {
            class: Some(LayerClass::MultiLayer),
            position: Position::MultiLayer,
            ..pad()
        };
        assert_eq!(holds("IsThruPin and OnMultiLayer", &through), Ok(true));
        assert_eq!(holds("OnTop or OnBottom or IsSMTPin", &through), Ok(false));
        let free = PadFacts {
            net: None,
            owner: Owner::Free,
            ..pad()
        };
        assert_eq!(holds("IsFree", &free), Ok(true));
        assert_eq!(holds("InNet('GND') or InComponent('U1')", &free), Ok(false));
        assert_eq!(holds("HasFootprint('SOT23')", &free), Ok(false));
    }

    /// #55: a via is in no pad class, whatever the pad classes are known to
    /// be; its net classes are read as a pad's.
    #[test]
    fn a_via_is_in_no_pad_class() {
        let power = ClassFact {
            holding: vec!["power".into()],
            unknown: Vec::new(),
        };
        let via = PadFacts {
            via: true,
            classes: [Some(power), None, None],
            ..pad()
        };
        assert_eq!(holds("InPadClass('All Pads')", &via), Ok(false));
        assert_eq!(holds("InNetClass('Power')", &via), Ok(true));
    }

    #[test]
    fn name_arguments_match_folded_then_by_wildcard() {
        let f = pad();
        assert_eq!(holds("InNet('gnd')", &f), Ok(true));
        assert_eq!(holds("InNet(GND)", &f), Ok(true));
        assert_eq!(holds("InNet('G*')", &f), Ok(true));
        assert_eq!(holds("InNet('G?D')", &f), Ok(true));
        assert_eq!(holds("InNet(' GND')", &f), Ok(false), "no trimming");
        assert_eq!(holds("InNet('G*X')", &f), Ok(false));
        assert_eq!(holds("InComponent('R1', 'u1')", &f), Ok(true));
        assert_eq!(holds("HasFootprint('sot*')", &f), Ok(true));
    }

    #[test]
    fn unknown_facts_skip_only_where_reached() {
        let blank = PadFacts {
            net: Some(None),
            class: None,
            ..pad()
        };
        assert!(holds("InNet('GND')", &blank).is_err());
        assert!(holds("OnCopper", &blank).is_err());
        assert!(holds("OnLayer('Top Layer')", &pad()).is_err());
        assert!(holds("InNetClass('Power')", &pad()).is_err());
        assert!(holds("IsTestpoint", &pad()).is_err());
        // Short-circuit: the unknown fact is never reached.
        assert_eq!(holds("IsVia and InNetClass('X')", &pad()), Ok(false));
        assert_eq!(holds("IsPad or InNetClass('X')", &pad()), Ok(true));
        assert!(holds("IsPad xor InNetClass('X')", &pad()).is_err());
        let no_designator = PadFacts {
            owner: Owner::Placed(None, None),
            ..pad()
        };
        assert_eq!(holds("InComponent('U1')", &no_designator), Ok(false));
        assert!(holds("HasFootprint('X')", &no_designator).is_err());
        // A component the board does not list: not known.
        let dangling = PadFacts {
            net: None,
            owner: Owner::Unknown,
            ..pad()
        };
        let reached = ["InComponent('U1')", "InAnyComponent", "IsFree"];
        for text in reached.into_iter().chain(["HasFootprint('X')"]) {
            assert!(holds(text, &dangling).is_err(), "{text}");
        }
    }

    #[test]
    fn forms_outside_the_subset_are_refused() {
        for text in [
            "IsPad and Net = 'GND'",
            "Net = 'GND'",
            "IsPad or Unknown()",
            "Nonsense",
            "IsPad('x')",
            "InNet",
            "-IsPad",
            "nil",
            "1 between 0 and 2",
            "'All'",
            "InNet('')",
            "InNet(#65)",
            "InNet(IsPad)",
            "InNet(Net)",
            "OnLayer(TopLayer)",
            "InRegion('A')",
            "WithinRoom('R')",
            "InNetClass('A', 'B')",
            "IsPad + IsVia",
            // Only InNet, InComponent and HasFootprint take unquoted names,
            // and a call's name is not one.
            "InNetClass(Power)",
            "InPadClass(Wide)",
            "InNet(InNet)",
            "InComponent(HasFootprint)",
        ] {
            let parsed = parse(text).expect(text);
            assert!(compile(&parsed).is_err(), "{text}");
        }
    }

    #[test]
    fn the_wildcard_is_anchored_and_iterative() {
        let w = |p: &str, t: &str| {
            let (p, t): (Vec<char>, Vec<char>) = (p.chars().collect(), t.chars().collect());
            wildcard(&p, &t)
        };
        assert!(w("a*b*c", "axxbyyc"));
        assert!(!w("a*b", "ab_"));
        assert!(w("*", ""));
        assert!(!w("?", ""));
        // `?` is one character, not one byte.
        assert!(w("v?", "vä"));
        let long = "a".repeat(4000);
        let stars = format!("{}b", "*".repeat(50));
        assert!(!w(&stars, &long));
    }
}
