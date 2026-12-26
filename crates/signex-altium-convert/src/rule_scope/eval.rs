//! A parsed scope checked against the supported subset, and evaluated for
//! one pad (`docs/FORMAT_NOTES.md`, "Scope expressions").

use super::parse::{Expr, Op};

/// What a pad is, as a scope asks it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PadFacts {
    /// A via, not a pad.
    pub(crate) via: bool,
    /// The net: `None` with no net; `Some(None)` with one whose name is
    /// blank (not known).
    pub(crate) net: Option<Option<String>>,
    /// The component's designator and footprint name, each `None` when
    /// blank: `None` for a free pad.
    pub(crate) owner: Option<(Option<String>, Option<String>)>,
    /// The copper class of the pad's layer; `None` when it cannot be classed.
    pub(crate) class: Option<LayerClass>,
    pub(crate) position: Position,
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
    /// A name in the subset that no pad fact answers here (`OnLayer`, the
    /// classes, testpoints): it skips when reached.
    Unresolved(&'static str),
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
const UNRESOLVED_CALLS: [&str; 4] = ["onlayer", "innetclass", "incomponentclass", "inpadclass"];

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
        return Ok(Scope::Unresolved(*u));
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
            if let Some(u) = UNRESOLVED_CALLS.iter().find(|u| **u == folded) {
                if args.len() != 1 {
                    return Err(format!("{n} with {} argument(s)", args.len()));
                }
                // OnLayer takes a quoted name only.
                let unquoted = folded == "onlayer" && !matches!(args[0], Expr::Str { .. });
                if unquoted {
                    return Err("an unquoted OnLayer argument".into());
                }
                argument(n, &args[0])?;
                return Ok(Scope::Unresolved(*u));
            }
            return Err(format!("the call {n}"));
        }
    };
    let args = (args.iter())
        .map(|a| argument(n, a))
        .collect::<Result<_, _>>()?;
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
            let reserved = bare(&f).is_some()
                || UNRESOLVED_BARE.contains(&f.as_str())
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
        Bare::InAnyComponent => f.owner.is_some(),
        Bare::IsFree => f.net.is_none() && f.owner.is_none(),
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
            Some((Some(d), _)) => d,
            _ => return Ok(false),
        },
        Of::Footprint => match &f.owner {
            None => return Ok(false),
            Some((_, None)) => return Err("the footprint's name"),
            Some((_, Some(n))) => n,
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
            q == value || wildcard(q.as_bytes(), value.as_bytes())
        }
    }
}

/// An anchored match of `pattern` (`*` any run, `?` one character) over
/// `text`, by bytes after folding: iterative, so no input recurses.
fn wildcard(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == b'?' || c == text[t] => {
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
    pattern[p..].iter().all(|&c| c == b'*')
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
            owner: Some((Some("U1".into()), Some("SOT23".into()))),
            class: Some(LayerClass::Signal),
            position: Position::Top,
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
            owner: None,
            ..pad()
        };
        assert_eq!(holds("IsFree", &free), Ok(true));
        assert_eq!(holds("InNet('GND') or InComponent('U1')", &free), Ok(false));
        assert_eq!(holds("HasFootprint('SOT23')", &free), Ok(false));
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
            owner: Some((None, None)),
            ..pad()
        };
        assert_eq!(holds("InComponent('U1')", &no_designator), Ok(false));
        assert!(holds("HasFootprint('X')", &no_designator).is_err());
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
        ] {
            let parsed = parse(text).expect(text);
            assert!(compile(&parsed).is_err(), "{text}");
        }
    }

    #[test]
    fn the_wildcard_is_anchored_and_iterative() {
        assert!(wildcard(b"a*b*c", b"axxbyyc"));
        assert!(!wildcard(b"a*b", b"ab_"));
        assert!(wildcard(b"*", b""));
        assert!(!wildcard(b"?", b""));
        let long = vec![b'a'; 4000];
        let mut stars = vec![b'*'; 50];
        stars.push(b'b');
        assert!(!wildcard(&stars, &long));
    }
}
