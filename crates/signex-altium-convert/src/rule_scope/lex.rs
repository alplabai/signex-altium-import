//! The tokens of a scope expression (`docs/FORMAT_NOTES.md`, "Scope
//! expressions"). Comments count as whitespace; strings join touching
//! quoted parts and `#nnn` character codes.

/// The most characters a scope expression may hold.
pub(crate) const MAX_CHARS: usize = 8192;
/// The most tokens a scope expression may hold.
pub(crate) const MAX_TOKENS: usize = 2048;

/// A reserved word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    And,
    Or,
    Xor,
    Not,
    Div,
    Mod,
    Shl,
    Shr,
    Like,
    Between,
    Nil,
}

/// A symbol; a single `&` or `|` reads as `&&` or `||`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sym {
    Open,
    Close,
    Comma,
    Eq,
    Lt,
    Gt,
    Le,
    Ge,
    Ne,
    Plus,
    Minus,
    Star,
    Slash,
    CloseBracket,
    AndAnd,
    OrOr,
    Semi,
}

/// One token.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    /// A name as written; names compare case-folded.
    Name(String),
    Word(Word),
    /// A string; `codes_only` when it is made of `#nnn` codes alone.
    Str {
        text: String,
        codes_only: bool,
    },
    Num(f64),
    Sym(Sym),
}

/// Why a text does not read as tokens.
pub(crate) type LexError = String;

/// The tokens of `text`, or why it does not read.
pub(crate) fn tokens(text: &str) -> Result<Vec<Token>, LexError> {
    if text.chars().count() > MAX_CHARS {
        return Err(format!("longer than {MAX_CHARS} characters"));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lexer = Lexer { chars, at: 0 };
    let mut out = Vec::new();
    while let Some(token) = lexer.token()? {
        out.push(token);
        if out.len() > MAX_TOKENS {
            return Err(format!("more than {MAX_TOKENS} tokens"));
        }
    }
    Ok(out)
}

struct Lexer {
    chars: Vec<char>,
    at: usize,
}

impl Lexer {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// The next token after whitespace and comments; none at the end.
    fn token(&mut self) -> Result<Option<Token>, LexError> {
        self.skip_blank()?;
        let Some(c) = self.peek(0) else {
            return Ok(None);
        };
        let token = match c {
            '\'' | '#' => self.string()?,
            '$' => self.hex()?,
            c if c.is_ascii_digit() => self.number()?,
            c if c.is_ascii_alphabetic() || c == '_' => self.name()?,
            _ => Token::Sym(self.symbol(c)?),
        };
        Ok(Some(token))
    }

    /// Skip whitespace and the three comment forms; an unclosed `{` or
    /// `(*` does not read.
    fn skip_blank(&mut self) -> Result<(), LexError> {
        loop {
            match (self.peek(0), self.peek(1)) {
                (Some(c), _) if c.is_whitespace() => self.at += 1,
                (Some('{'), _) => {
                    let end = (self.at + 1..self.chars.len()).find(|&i| self.chars[i] == '}');
                    self.at = end.ok_or("a { comment is not closed")? + 1;
                }
                (Some('('), Some('*')) => {
                    let end = (self.at + 2..self.chars.len().saturating_sub(1))
                        .find(|&i| self.chars[i] == '*' && self.chars[i + 1] == ')');
                    self.at = end.ok_or("a (* comment is not closed")? + 2;
                }
                (Some('/'), Some('/')) => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    /// Quoted parts and `#nnn` codes, joined while they touch.
    fn string(&mut self) -> Result<Token, LexError> {
        let mut text = String::new();
        let mut codes_only = true;
        loop {
            match self.peek(0) {
                Some('\'') => {
                    codes_only = false;
                    self.at += 1;
                    loop {
                        match self.peek(0) {
                            None => return Err("a string is not closed".into()),
                            Some('\'') if self.peek(1) == Some('\'') => {
                                text.push('\'');
                                self.at += 2;
                            }
                            Some('\'') => {
                                self.at += 1;
                                break;
                            }
                            Some(c) if c.is_control() && c != '\t' => {
                                return Err("a control character in a string".into());
                            }
                            Some(c) => {
                                text.push(c);
                                self.at += 1;
                            }
                        }
                    }
                }
                Some('#') => {
                    self.at += 1;
                    let start = self.at;
                    while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                        self.at += 1;
                    }
                    let digits: String = self.chars[start..self.at].iter().collect();
                    let code = (digits.parse::<u32>().ok())
                        .and_then(char::from_u32)
                        .ok_or("a # character code that does not read")?;
                    text.push(code);
                }
                _ => return Ok(Token::Str { text, codes_only }),
            }
        }
    }

    fn hex(&mut self) -> Result<Token, LexError> {
        self.at += 1;
        let start = self.at;
        while self.peek(0).is_some_and(|c| c.is_ascii_hexdigit()) {
            self.at += 1;
        }
        let digits: String = self.chars[start..self.at].iter().collect();
        let value = u64::from_str_radix(&digits, 16).map_err(|_| "a $ number not read")?;
        Ok(Token::Num(value as f64))
    }

    /// Digits, an optional fraction, an optional exponent.
    fn number(&mut self) -> Result<Token, LexError> {
        let start = self.at;
        let digits = |l: &mut Lexer| {
            while l.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                l.at += 1;
            }
        };
        digits(self);
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
            digits(self);
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let sign = usize::from(matches!(self.peek(1), Some('+' | '-')));
            if self.peek(1 + sign).is_some_and(|c| c.is_ascii_digit()) {
                self.at += 1 + sign;
                digits(self);
            }
        }
        let text: String = self.chars[start..self.at].iter().collect();
        text.parse()
            .map(Token::Num)
            .map_err(|_| "a number that does not read".into())
    }

    /// A name or a reserved word; `in` and `is` do not read.
    fn name(&mut self) -> Result<Token, LexError> {
        let start = self.at;
        let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        while self.peek(0).is_some_and(part) {
            self.at += 1;
        }
        let text: String = self.chars[start..self.at].iter().collect();
        let word = match text.to_ascii_lowercase().as_str() {
            "and" => Word::And,
            "or" => Word::Or,
            "xor" => Word::Xor,
            "not" => Word::Not,
            "div" => Word::Div,
            "mod" => Word::Mod,
            "shl" => Word::Shl,
            "shr" => Word::Shr,
            "like" => Word::Like,
            "between" => Word::Between,
            "nil" => Word::Nil,
            "in" | "is" => return Err(format!("the reserved word {text}")),
            _ => return Ok(Token::Name(text)),
        };
        Ok(Token::Word(word))
    }

    fn symbol(&mut self, c: char) -> Result<Sym, LexError> {
        let two = |l: &mut Lexer, next: char, long: Sym, short: Sym| {
            if l.peek(1) == Some(next) {
                l.at += 2;
                long
            } else {
                l.at += 1;
                short
            }
        };
        let sym = match c {
            '<' if self.peek(1) == Some('>') => {
                self.at += 2;
                Sym::Ne
            }
            '<' => two(self, '=', Sym::Le, Sym::Lt),
            '>' => two(self, '=', Sym::Ge, Sym::Gt),
            '&' => two(self, '&', Sym::AndAnd, Sym::AndAnd),
            '|' => two(self, '|', Sym::OrOr, Sym::OrOr),
            _ => {
                let sym = match c {
                    '(' => Sym::Open,
                    ')' => Sym::Close,
                    ',' => Sym::Comma,
                    '=' => Sym::Eq,
                    '+' => Sym::Plus,
                    '-' => Sym::Minus,
                    '*' => Sym::Star,
                    '/' => Sym::Slash,
                    ']' => Sym::CloseBracket,
                    ';' => Sym::Semi,
                    _ => return Err(format!("the character {c:?}")),
                };
                self.at += 1;
                sym
            }
        };
        Ok(sym)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<Token> {
        tokens(text).expect("reads")
    }

    #[test]
    fn comments_are_whitespace() {
        let t = names("IsPad {a} (* b *) // c\n and\tIsVia");
        assert_eq!(
            t,
            [
                Token::Name("IsPad".into()),
                Token::Word(Word::And),
                Token::Name("IsVia".into())
            ]
        );
        assert!(tokens("IsPad {open").is_err());
        assert!(tokens("IsPad (* open").is_err());
    }

    #[test]
    fn strings_join_quotes_and_codes() {
        let str = |text: &str, codes_only| Token::Str {
            text: text.into(),
            codes_only,
        };
        assert_eq!(names("'it''s'"), [str("it's", false)]);
        assert_eq!(names("'a'#13'b'"), [str("a\rb", false)]);
        assert_eq!(names("#65#66"), [str("AB", true)]);
        assert_eq!(names("'a\tb'"), [str("a\tb", false)]);
        assert!(tokens("'a\nb'").is_err());
        assert!(tokens("'open").is_err());
        assert!(tokens("\"GND\"").is_err());
    }

    #[test]
    fn numbers_read_as_integers_reals_and_hex() {
        let want = [12.0, 3.5, 255.0, 100.0].map(Token::Num);
        assert_eq!(names("12 3.5 $FF 1e2"), want);
        assert!(tokens("$").is_err());
    }

    #[test]
    fn single_and_and_or_are_the_double_forms() {
        let t = names("a & b | c <> d");
        assert_eq!(t[1], Token::Sym(Sym::AndAnd));
        assert_eq!(t[3], Token::Sym(Sym::OrOr));
        assert_eq!(t[5], Token::Sym(Sym::Ne));
    }

    #[test]
    fn bad_characters_and_reserved_words_do_not_read() {
        for text in ["[", "a @ b", "x in y", "IS", "é"] {
            assert!(tokens(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_length_and_token_limits_hold() {
        assert!(tokens(&"a".repeat(MAX_CHARS)).is_ok());
        assert!(tokens(&"a".repeat(MAX_CHARS + 1)).is_err());
        assert!(tokens(&"a ".repeat(MAX_TOKENS)).is_ok());
        assert!(tokens(&"a ".repeat(MAX_TOKENS + 1)).is_err());
    }
}
