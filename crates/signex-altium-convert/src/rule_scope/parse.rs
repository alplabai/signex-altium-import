//! A scope expression parsed to a tree (`docs/FORMAT_NOTES.md`, "Scope
//! expressions"). Lowest precedence first, each level left-associative:
//! `&&` `||`; one comparison; `+ - or xor`; `* / div mod and like shl shr`
//! and `between`; then unary `not - +`, parentheses, literals and names.

use super::lex::{LexError, Sym, Token, Word, tokens};

/// The most nodes a tree may hold.
pub(crate) const MAX_NODES: usize = 512;
/// The deepest a tree may nest.
pub(crate) const MAX_DEPTH: usize = 64;

/// A binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    /// `&&` and `||`.
    AndAnd,
    OrOr,
    /// The comparisons.
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `+ - or xor`.
    Add,
    Sub,
    Or,
    Xor,
    /// `* / div mod and like shl shr`.
    Mul,
    Div,
    IntDiv,
    Mod,
    And,
    Like,
    Shl,
    Shr,
}

/// A parsed expression.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Bool(bool),
    Num(f64),
    Str {
        text: String,
        codes_only: bool,
    },
    Nil,
    /// A bare name, as written.
    Name(String),
    /// A call, its name as written.
    Call(String, Vec<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Plus(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    /// `x between a and b`.
    Between(Box<Expr>, Box<Expr>, Box<Expr>),
}

/// Why a text does not parse.
pub(crate) type SyntaxError = LexError;

/// The calls whose argument count is fixed by the grammar: a wrong count
/// does not parse. `InComponent` takes one or more.
fn arity_fits(name: &str, count: usize) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "innet" | "onlayer" | "hasfootprint" => count == 1,
        "incomponent" => count >= 1,
        _ => true,
    }
}

/// The tree of scope text `text`, or why it does not parse.
pub(crate) fn parse(text: &str) -> Result<Expr, SyntaxError> {
    let toks = tokens(text)?;
    if toks.is_empty() {
        return Err("no expression".into());
    }
    let mut p = Parser {
        toks,
        at: 0,
        nodes: 0,
        depth: 0,
    };
    let expr = p.junction()?;
    if p.peek() == Some(&Token::Sym(Sym::Semi)) {
        p.at += 1;
    }
    match p.peek() {
        None => Ok(expr),
        Some(t) => Err(format!("{t:?} after the expression")),
    }
}

struct Parser {
    toks: Vec<Token>,
    at: usize,
    nodes: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.toks.get(self.at)
    }

    fn eat(&mut self, want: &Token) -> bool {
        let found = self.peek() == Some(want);
        if found {
            self.at += 1;
        }
        found
    }

    /// Count one node, refusing past the limit.
    fn node(&mut self, e: Expr) -> Result<Expr, SyntaxError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(format!("more than {MAX_NODES} nodes"));
        }
        Ok(e)
    }

    fn bin(&mut self, op: Op, l: Expr, r: Expr) -> Result<Expr, SyntaxError> {
        self.node(Expr::Bin(op, Box::new(l), Box::new(r)))
    }

    /// Enter one level of nesting, refusing past the limit; every
    /// recursion passes here, so the parser never nests deeper.
    fn enter(&mut self) -> Result<(), SyntaxError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("nested deeper than {MAX_DEPTH}"));
        }
        Ok(())
    }

    /// L0: `&&` and `||`, of equal rank.
    fn junction(&mut self) -> Result<Expr, SyntaxError> {
        self.enter()?;
        let mut l = self.comparison()?;
        loop {
            let op = match self.peek() {
                Some(Token::Sym(Sym::AndAnd)) => Op::AndAnd,
                Some(Token::Sym(Sym::OrOr)) => Op::OrOr,
                _ => break,
            };
            self.at += 1;
            let r = self.comparison()?;
            l = self.bin(op, l, r)?;
        }
        self.depth -= 1;
        Ok(l)
    }

    /// L1: one comparison, not chained.
    fn comparison(&mut self) -> Result<Expr, SyntaxError> {
        let l = self.additive()?;
        let Some(op) = self.comparison_op() else {
            return Ok(l);
        };
        self.at += 1;
        let r = self.additive()?;
        if self.comparison_op().is_some() {
            return Err("chained comparisons".into());
        }
        self.bin(op, l, r)
    }

    fn comparison_op(&self) -> Option<Op> {
        match self.peek()? {
            Token::Sym(Sym::Eq) => Some(Op::Eq),
            Token::Sym(Sym::Ne) => Some(Op::Ne),
            Token::Sym(Sym::Lt) => Some(Op::Lt),
            Token::Sym(Sym::Le) => Some(Op::Le),
            Token::Sym(Sym::Gt) => Some(Op::Gt),
            Token::Sym(Sym::Ge) => Some(Op::Ge),
            _ => None,
        }
    }

    /// L2: `+ - or xor`.
    fn additive(&mut self) -> Result<Expr, SyntaxError> {
        let mut l = self.multiplicative()?;
        loop {
            let op = match self.peek() {
                Some(Token::Sym(Sym::Plus)) => Op::Add,
                Some(Token::Sym(Sym::Minus)) => Op::Sub,
                Some(Token::Word(Word::Or)) => Op::Or,
                Some(Token::Word(Word::Xor)) => Op::Xor,
                _ => break,
            };
            self.at += 1;
            let r = self.multiplicative()?;
            l = self.bin(op, l, r)?;
        }
        Ok(l)
    }

    /// L3: `* / div mod and like shl shr`, and `x between a and b`.
    fn multiplicative(&mut self) -> Result<Expr, SyntaxError> {
        let mut l = self.factor()?;
        loop {
            let op = match self.peek() {
                Some(Token::Sym(Sym::Star)) => Op::Mul,
                Some(Token::Sym(Sym::Slash)) => Op::Div,
                Some(Token::Word(Word::Div)) => Op::IntDiv,
                Some(Token::Word(Word::Mod)) => Op::Mod,
                Some(Token::Word(Word::And)) => Op::And,
                Some(Token::Word(Word::Like)) => Op::Like,
                Some(Token::Word(Word::Shl)) => Op::Shl,
                Some(Token::Word(Word::Shr)) => Op::Shr,
                Some(Token::Word(Word::Between)) => {
                    self.at += 1;
                    let low = self.factor()?;
                    if !self.eat(&Token::Word(Word::And)) {
                        return Err("between without and".into());
                    }
                    let high = self.factor()?;
                    let e = Expr::Between(Box::new(l), Box::new(low), Box::new(high));
                    l = self.node(e)?;
                    continue;
                }
                _ => break,
            };
            self.at += 1;
            let r = self.factor()?;
            l = self.bin(op, l, r)?;
        }
        Ok(l)
    }

    /// Unary `not - +`, `( )`, literals, `nil`, names and calls.
    fn factor(&mut self) -> Result<Expr, SyntaxError> {
        let Some(token) = self.peek().cloned() else {
            return Err("the expression ends early".into());
        };
        self.at += 1;
        let e = match token {
            Token::Word(Word::Not) => Expr::Not(Box::new(self.unary()?)),
            Token::Sym(Sym::Minus) => Expr::Neg(Box::new(self.unary()?)),
            Token::Sym(Sym::Plus) => Expr::Plus(Box::new(self.unary()?)),
            Token::Sym(Sym::Open) => {
                let inner = self.junction()?;
                if !self.eat(&Token::Sym(Sym::Close)) {
                    return Err("a ( is not closed".into());
                }
                return Ok(inner);
            }
            Token::Word(Word::Nil) => Expr::Nil,
            Token::Num(n) => Expr::Num(n),
            Token::Str { text, codes_only } => Expr::Str { text, codes_only },
            Token::Name(name) => return self.name(name),
            t => return Err(format!("{t:?} where a value belongs")),
        };
        self.node(e)
    }

    /// The operand of a unary operator, one level deeper.
    fn unary(&mut self) -> Result<Expr, SyntaxError> {
        self.enter()?;
        let e = self.factor()?;
        self.depth -= 1;
        Ok(e)
    }

    /// A constant, a bare name, or a call with its arguments.
    fn name(&mut self, name: String) -> Result<Expr, SyntaxError> {
        if !self.eat(&Token::Sym(Sym::Open)) {
            let e = match name.to_ascii_lowercase().as_str() {
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                _ => Expr::Name(name),
            };
            return self.node(e);
        }
        let mut args = Vec::new();
        if !self.eat(&Token::Sym(Sym::Close)) {
            loop {
                args.push(self.junction()?);
                if self.eat(&Token::Sym(Sym::Close)) {
                    break;
                }
                if !self.eat(&Token::Sym(Sym::Comma)) {
                    return Err(format!("the arguments of {name} are not closed"));
                }
            }
        }
        if !arity_fits(&name, args.len()) {
            return Err(format!("{name} with {} argument(s)", args.len()));
        }
        self.node(Expr::Call(name, args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str) -> Box<Expr> {
        Box::new(Expr::Name(n.into()))
    }

    fn bin(op: Op, l: Box<Expr>, r: Box<Expr>) -> Box<Expr> {
        Box::new(Expr::Bin(op, l, r))
    }

    #[test]
    fn precedence_and_association() {
        let (a, b, c) = (|| name("A"), || name("B"), || name("C"));
        assert_eq!(
            parse("A or B and C"),
            Ok(*bin(Op::Or, a(), bin(Op::And, b(), c())))
        );
        assert_eq!(
            parse("A && B or C"),
            Ok(*bin(Op::AndAnd, a(), bin(Op::Or, b(), c())))
        );
        assert_eq!(
            parse("not A and B"),
            Ok(*bin(Op::And, Box::new(Expr::Not(a())), b()))
        );
        assert_eq!(
            parse("A || B && C"),
            Ok(*bin(Op::AndAnd, bin(Op::OrOr, a(), b()), c()))
        );
    }

    /// `IsPad and Net = 'GND'` is `(IsPad and Net) = 'GND'`.
    #[test]
    fn a_comparison_binds_looser_than_and() {
        let gnd = Box::new(Expr::Str {
            text: "GND".into(),
            codes_only: false,
        });
        assert_eq!(
            parse("IsPad and Net = 'GND'"),
            Ok(*bin(Op::Eq, bin(Op::And, name("IsPad"), name("Net")), gnd))
        );
        assert!(parse("a = b = c").is_err());
    }

    #[test]
    fn calls_check_their_argument_counts() {
        assert!(parse("InNet('GND')").is_ok());
        assert!(parse("InNet('GND', 'VCC')").is_err());
        assert!(parse("OnLayer()").is_err());
        assert!(parse("HasFootprint").is_ok(), "a bare name parses");
        assert!(parse("InComponent('U1', 'U2')").is_ok());
        assert!(parse("InComponent()").is_err());
        assert!(parse("Whatever(1, 2, 3)").is_ok(), "an unknown call parses");
    }

    #[test]
    fn constants_between_and_the_end() {
        assert_eq!(parse("true"), Ok(Expr::Bool(true)));
        assert_eq!(parse("FALSE;"), Ok(Expr::Bool(false)));
        assert_eq!(parse("True()"), Ok(Expr::Call("True".into(), vec![])));
        assert!(matches!(parse("x between 1 and 2"), Ok(Expr::Between(..))));
        assert!(parse("IsPad;;").is_err());
        assert!(parse("IsPad IsVia").is_err());
        assert!(parse("=IsPad").is_err());
        assert!(parse("").is_err());
        assert!(parse("  ").is_err());
        assert!(parse("(IsPad").is_err());
    }

    #[test]
    fn the_depth_and_node_limits_hold() {
        let nested = |n: usize| format!("{}IsPad{}", "(".repeat(n), ")".repeat(n));
        assert!(parse(&nested(MAX_DEPTH - 1)).is_ok());
        assert!(parse(&nested(MAX_DEPTH)).is_err());
        let nots = |n: usize| format!("{}IsPad", "not ".repeat(n));
        assert!(parse(&nots(MAX_DEPTH - 1)).is_ok());
        assert!(parse(&nots(MAX_DEPTH + 1)).is_err());
        let wide = |n: usize| vec!["a"; n].join(" or ");
        // n names and n - 1 joins.
        assert!(parse(&wide(MAX_NODES / 2)).is_ok());
        assert!(parse(&wide(MAX_NODES / 2 + 2)).is_err());
    }
}
