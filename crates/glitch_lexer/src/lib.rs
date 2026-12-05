//! UTF-8 lexer for the Glitch programming language.

use glitch_diag::{Diagnostic, FileId, Span};
use unicode_ident::{is_xid_continue, is_xid_start};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keyword {
    Var,
    Const,
    Make,
    Start,
    Struct,
    Enum,
    Impl,
    Trait,
    Use,
    Mod,
    Pub,
    Return,
    Break,
    Continue,
    Yield,
    Async,
    Await,
    If,
    Then,
    Elif,
    Else,
    Match,
    Case,
    Loop,
    While,
    For,
    In,
    To,
    Step,
    Write,
    Read,
    Len,
    Typeof,
    Assert,
    Panic,
    Try,
    Glitch,
    Ensure,
    Ok,
    Err,
    Some,
    None,
    Own,
    Ref,
    Mut,
    Int,
    Float,
    Bool,
    Str,
    Bytes,
    Void,
    Any,
    True,
    False,
    Null,
    And,
    Or,
    Not,
    As,
    Extern,
    SelfValue,
    SelfType,
}

impl Keyword {
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "var" => Self::Var,
            "const" => Self::Const,
            "make" => Self::Make,
            "start" => Self::Start,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "impl" => Self::Impl,
            "trait" => Self::Trait,
            "use" => Self::Use,
            "mod" => Self::Mod,
            "pub" => Self::Pub,
            "return" => Self::Return,
            "break" => Self::Break,
            "continue" => Self::Continue,
            "yield" => Self::Yield,
            "async" => Self::Async,
            "await" => Self::Await,
            "if" => Self::If,
            "then" => Self::Then,
            "elif" => Self::Elif,
            "else" => Self::Else,
            "match" => Self::Match,
            "case" => Self::Case,
            "loop" => Self::Loop,
            "while" => Self::While,
            "for" => Self::For,
            "in" => Self::In,
            "to" => Self::To,
            "step" => Self::Step,
            "write" => Self::Write,
            "read" => Self::Read,
            "len" => Self::Len,
            "typeof" => Self::Typeof,
            "assert" => Self::Assert,
            "panic" => Self::Panic,
            "try" => Self::Try,
            "glitch" => Self::Glitch,
            "ensure" => Self::Ensure,
            "ok" => Self::Ok,
            "err" => Self::Err,
            "some" => Self::Some,
            "none" => Self::None,
            "own" => Self::Own,
            "ref" => Self::Ref,
            "mut" => Self::Mut,
            "int" => Self::Int,
            "float" => Self::Float,
            "bool" => Self::Bool,
            "str" => Self::Str,
            "bytes" => Self::Bytes,
            "void" => Self::Void,
            "any" => Self::Any,
            "true" => Self::True,
            "false" => Self::False,
            "null" => Self::Null,
            "and" => Self::And,
            "or" => Self::Or,
            "not" => Self::Not,
            "as" => Self::As,
            "extern" => Self::Extern,
            "self" => Self::SelfValue,
            "Self" => Self::SelfType,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Var => "var",
            Self::Const => "const",
            Self::Make => "make",
            Self::Start => "start",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Impl => "impl",
            Self::Trait => "trait",
            Self::Use => "use",
            Self::Mod => "mod",
            Self::Pub => "pub",
            Self::Return => "return",
            Self::Break => "break",
            Self::Continue => "continue",
            Self::Yield => "yield",
            Self::Async => "async",
            Self::Await => "await",
            Self::If => "if",
            Self::Then => "then",
            Self::Elif => "elif",
            Self::Else => "else",
            Self::Match => "match",
            Self::Case => "case",
            Self::Loop => "loop",
            Self::While => "while",
            Self::For => "for",
            Self::In => "in",
            Self::To => "to",
            Self::Step => "step",
            Self::Write => "write",
            Self::Read => "read",
            Self::Len => "len",
            Self::Typeof => "typeof",
            Self::Assert => "assert",
            Self::Panic => "panic",
            Self::Try => "try",
            Self::Glitch => "glitch",
            Self::Ensure => "ensure",
            Self::Ok => "ok",
            Self::Err => "err",
            Self::Some => "some",
            Self::None => "none",
            Self::Own => "own",
            Self::Ref => "ref",
            Self::Mut => "mut",
            Self::Int => "int",
            Self::Float => "float",
            Self::Bool => "bool",
            Self::Str => "str",
            Self::Bytes => "bytes",
            Self::Void => "void",
            Self::Any => "any",
            Self::True => "true",
            Self::False => "false",
            Self::Null => "null",
            Self::And => "and",
            Self::Or => "or",
            Self::Not => "not",
            Self::As => "as",
            Self::Extern => "extern",
            Self::SelfValue => "self",
            Self::SelfType => "Self",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Identifier(String),
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    Keyword(Keyword),
    Newline,
    Eof,

    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Semicolon,
    Dot,
    DotDot,
    DotDotEq,
    ColonColon,
    Arrow,
    FatArrow,

    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    Eq,
    EqEq,
    Bang,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Question,
}

impl TokenKind {
    pub fn describe(&self) -> String {
        match self {
            Self::Identifier(s) => format!("identifier `{s}`"),
            Self::Int(v) => format!("integer `{v}`"),
            Self::Float(v) => format!("float `{v}`"),
            Self::Str(_) => "string literal".into(),
            Self::Bytes(_) => "bytes literal".into(),
            Self::Keyword(k) => format!("keyword `{}`", k.as_str()),
            Self::Newline => "newline".into(),
            Self::Eof => "end of file".into(),
            Self::LParen => "`(`".into(),
            Self::RParen => "`)`".into(),
            Self::LBrace => "`{`".into(),
            Self::RBrace => "`}`".into(),
            Self::LBracket => "`[`".into(),
            Self::RBracket => "`]`".into(),
            Self::Comma => "`,`".into(),
            Self::Colon => "`:`".into(),
            Self::Semicolon => "`;`".into(),
            Self::Dot => "`.`".into(),
            Self::DotDot => "`..`".into(),
            Self::DotDotEq => "`..=`".into(),
            Self::ColonColon => "`::`".into(),
            Self::Arrow => "`->`".into(),
            Self::FatArrow => "`=>`".into(),
            Self::Plus => "`+`".into(),
            Self::Minus => "`-`".into(),
            Self::Star => "`*`".into(),
            Self::Slash => "`/`".into(),
            Self::Percent => "`%`".into(),
            Self::PlusEq => "`+=`".into(),
            Self::MinusEq => "`-=`".into(),
            Self::StarEq => "`*=`".into(),
            Self::SlashEq => "`/=`".into(),
            Self::PercentEq => "`%=`".into(),
            Self::Eq => "`=`".into(),
            Self::EqEq => "`==`".into(),
            Self::Bang => "`!`".into(),
            Self::BangEq => "`!=`".into(),
            Self::Lt => "`<`".into(),
            Self::LtEq => "`<=`".into(),
            Self::Gt => "`>`".into(),
            Self::GtEq => "`>=`".into(),
            Self::AndAnd => "`&&`".into(),
            Self::OrOr => "`||`".into(),
            Self::Amp => "`&`".into(),
            Self::Pipe => "`|`".into(),
            Self::Caret => "`^`".into(),
            Self::Tilde => "`~`".into(),
            Self::Question => "`?`".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub struct Lexer<'a> {
    src: &'a str,
    file: FileId,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    pub fn new(file: FileId, src: &'a str) -> Self {
        Self {
            src,
            file,
            pos: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn lex(mut self) -> (Vec<Token>, Vec<Diagnostic>) {
        let mut tokens = Vec::new();
        if self.src.starts_with("#!") {
            while let Some(c) = self.peek() {
                self.bump();
                if c == '\n' {
                    break;
                }
            }
        }
        loop {
            self.skip_trivia(&mut tokens);
            let start = self.pos as u32;
            let Some(c) = self.peek() else {
                tokens.push(Token {
                    kind: TokenKind::Eof,
                    span: Span::empty(self.file, start),
                });
                break;
            };
            let kind = match c {
                '(' => self.single(TokenKind::LParen),
                ')' => self.single(TokenKind::RParen),
                '{' => self.single(TokenKind::LBrace),
                '}' => self.single(TokenKind::RBrace),
                '[' => self.single(TokenKind::LBracket),
                ']' => self.single(TokenKind::RBracket),
                ',' => self.single(TokenKind::Comma),
                ':' => {
                    self.bump();
                    if self.eat(':') {
                        TokenKind::ColonColon
                    } else {
                        TokenKind::Colon
                    }
                }
                ';' => self.single(TokenKind::Semicolon),
                '.' => {
                    self.bump();
                    if self.peek() == Some('.') {
                        self.bump();
                        if self.peek() == Some('=') {
                            self.bump();
                            TokenKind::DotDotEq
                        } else {
                            TokenKind::DotDot
                        }
                    } else {
                        TokenKind::Dot
                    }
                }
                '-' => {
                    self.bump();
                    if self.eat('>') {
                        TokenKind::Arrow
                    } else if self.eat('=') {
                        TokenKind::MinusEq
                    } else {
                        TokenKind::Minus
                    }
                }
                '=' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::EqEq
                    } else if self.eat('>') {
                        TokenKind::FatArrow
                    } else {
                        TokenKind::Eq
                    }
                }
                '+' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::PlusEq
                    } else {
                        TokenKind::Plus
                    }
                }
                '*' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::StarEq
                    } else {
                        TokenKind::Star
                    }
                }
                '/' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::SlashEq
                    } else {
                        TokenKind::Slash
                    }
                }
                '%' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::PercentEq
                    } else {
                        TokenKind::Percent
                    }
                }
                '!' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::BangEq
                    } else {
                        TokenKind::Bang
                    }
                }
                '<' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::LtEq
                    } else {
                        TokenKind::Lt
                    }
                }
                '>' => {
                    self.bump();
                    if self.eat('=') {
                        TokenKind::GtEq
                    } else {
                        TokenKind::Gt
                    }
                }
                '&' => {
                    self.bump();
                    if self.eat('&') {
                        TokenKind::AndAnd
                    } else {
                        TokenKind::Amp
                    }
                }
                '|' => {
                    self.bump();
                    if self.eat('|') {
                        TokenKind::OrOr
                    } else {
                        TokenKind::Pipe
                    }
                }
                '^' => self.single(TokenKind::Caret),
                '~' => self.single(TokenKind::Tilde),
                '?' => self.single(TokenKind::Question),
                '"' => match self.lex_string(false) {
                    Ok(v) => TokenKind::Str(v),
                    Err(d) => {
                        self.diagnostics.push(d);
                        TokenKind::Str(String::new())
                    }
                },
                '\'' => {
                    self.bump();
                    self.diagnostics.push(
                        Diagnostic::error("E0005", "character literals are not supported")
                            .with_span(self.span_from(start))
                            .with_note("use a string literal such as \"a\""),
                    );
                    TokenKind::Str(String::new())
                }
                '0'..='9' => self.lex_number(),
                'b' if self.peek2() == Some('"') => {
                    self.bump();
                    match self.lex_string(true) {
                        Ok(v) => TokenKind::Bytes(v.into_bytes()),
                        Err(d) => {
                            self.diagnostics.push(d);
                            TokenKind::Bytes(Vec::new())
                        }
                    }
                }
                c if is_ident_start(c) => self.lex_ident_or_keyword(),
                _ => {
                    self.bump();
                    self.diagnostics.push(
                        Diagnostic::error(
                            "E0006",
                            format!("unexpected character `{c}` in source"),
                        )
                        .with_span(self.span_from(start)),
                    );
                    continue;
                }
            };
            tokens.push(Token {
                kind,
                span: self.span_from(start),
            });
        }
        (tokens, self.diagnostics)
    }

    fn single(&mut self, kind: TokenKind) -> TokenKind {
        self.bump();
        kind
    }

    fn skip_trivia(&mut self, tokens: &mut Vec<Token>) {
        loop {
            match self.peek() {
                Some(' ') | Some('\t') | Some('\u{000B}') | Some('\u{000C}') => {
                    self.bump();
                }
                Some('\r') => {
                    self.bump();
                    if self.peek() == Some('\n') {
                        let start = self.pos as u32 - 1;
                        self.bump();
                        tokens.push(Token {
                            kind: TokenKind::Newline,
                            span: self.span_from(start),
                        });
                    }
                }
                Some('\n') => {
                    let start = self.pos as u32;
                    self.bump();
                    tokens.push(Token {
                        kind: TokenKind::Newline,
                        span: self.span_from(start),
                    });
                }
                Some('/') if self.peek2() == Some('/') => {
                    self.bump();
                    self.bump();
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                Some('/') if self.peek2() == Some('*') => {
                    let start = self.pos as u32;
                    self.bump();
                    self.bump();
                    let mut depth = 1usize;
                    while depth > 0 {
                        match self.peek() {
                            None => {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        "E0007",
                                        "unterminated block comment",
                                    )
                                    .with_span(self.span_from(start)),
                                );
                                return;
                            }
                            Some('/') if self.peek2() == Some('*') => {
                                self.bump();
                                self.bump();
                                depth += 1;
                            }
                            Some('*') if self.peek2() == Some('/') => {
                                self.bump();
                                self.bump();
                                depth -= 1;
                            }
                            Some('\n') => {
                                let nl = self.pos as u32;
                                self.bump();
                                tokens.push(Token {
                                    kind: TokenKind::Newline,
                                    span: self.span_from(nl),
                                });
                            }
                            _ => {
                                self.bump();
                            }
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn lex_ident_or_keyword(&mut self) -> TokenKind {
        let start = self.pos;
        self.bump();
        while let Some(c) = self.peek() {
            if is_ident_continue(c) {
                self.bump();
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        match Keyword::from_str(text) {
            Some(k) => TokenKind::Keyword(k),
            None => TokenKind::Identifier(text.to_string()),
        }
    }

    fn lex_number(&mut self) -> TokenKind {
        let start = self.pos as u32;
        let mut radix = 10u32;
        if self.peek() == Some('0') {
            match self.peek2() {
                Some('x') | Some('X') => {
                    radix = 16;
                    self.bump();
                    self.bump();
                }
                Some('o') | Some('O') => {
                    radix = 8;
                    self.bump();
                    self.bump();
                }
                Some('b') | Some('B') => {
                    radix = 2;
                    self.bump();
                    self.bump();
                }
                _ => {}
            }
        }
        let digits_start = self.pos;
        while let Some(c) = self.peek() {
            if c == '_' || c.is_digit(radix) {
                self.bump();
            } else {
                break;
            }
        }
        if self.pos == digits_start {
            self.diagnostics.push(
                Diagnostic::error("E0008", "expected digits after numeric prefix")
                    .with_span(self.span_from(start)),
            );
            return TokenKind::Int(0);
        }
        let mut text: String = self.src[digits_start..self.pos]
            .chars()
            .filter(|c| *c != '_')
            .collect();

        if radix == 10 {
            let is_float = match self.peek() {
                Some('.') if self.peek2() != Some('.') => true,
                Some('e') | Some('E') => true,
                _ => false,
            };
            if is_float {
                if self.peek() == Some('.') {
                    self.bump();
                    while let Some(c) = self.peek() {
                        if c == '_' || c.is_ascii_digit() {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
                if matches!(self.peek(), Some('e') | Some('E')) {
                    self.bump();
                    if matches!(self.peek(), Some('+') | Some('-')) {
                        self.bump();
                    }
                    let exp_start = self.pos;
                    while let Some(c) = self.peek() {
                        if c == '_' || c.is_ascii_digit() {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    if self.pos == exp_start {
                        self.diagnostics.push(
                            Diagnostic::error("E0009", "expected exponent digits")
                                .with_span(self.span_from(start)),
                        );
                    }
                }
                let raw: String = self.src[start as usize..self.pos]
                    .chars()
                    .filter(|c| *c != '_')
                    .collect();
                return match raw.parse::<f64>() {
                    Ok(v) if v.is_finite() => TokenKind::Float(v),
                    _ => {
                        self.diagnostics.push(
                            Diagnostic::error("E0009", "invalid floating point literal")
                                .with_span(self.span_from(start)),
                        );
                        TokenKind::Float(0.0)
                    }
                };
            }
        }

        match i64::from_str_radix(&text, radix) {
            Ok(v) => TokenKind::Int(v),
            Err(_) => {
                text.clear();
                self.diagnostics.push(
                    Diagnostic::error("E0010", "integer literal does not fit in `int` (i64)")
                        .with_span(self.span_from(start)),
                );
                TokenKind::Int(0)
            }
        }
    }

    fn lex_string(&mut self, is_bytes: bool) -> Result<String, Diagnostic> {
        let start = self.pos as u32;
        debug_assert_eq!(self.peek(), Some('"'));
        self.bump();
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(
                    Diagnostic::error("E0011", "unterminated string literal")
                        .with_span(Span::new(self.file, start, self.pos as u32)),
                );
            };
            match c {
                '"' => {
                    self.bump();
                    return Ok(out);
                }
                '\n' => {
                    return Err(
                        Diagnostic::error("E0012", "string literal contains a raw newline")
                            .with_span(Span::new(self.file, start, self.pos as u32))
                            .with_note("use `\\n` for a newline"),
                    );
                }
                '\\' => {
                    self.bump();
                    let Some(esc) = self.peek() else {
                        return Err(
                            Diagnostic::error("E0011", "unterminated string literal")
                                .with_span(Span::new(self.file, start, self.pos as u32)),
                        );
                    };
                    self.bump();
                    match esc {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '0' => out.push('\0'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        '\'' => out.push('\''),
                        'x' => {
                            let mut value = 0u32;
                            for _ in 0..2 {
                                let Some(h) = self.peek() else {
                                    return Err(Diagnostic::error(
                                        "E0013",
                                        "incomplete `\\xNN` escape",
                                    )
                                    .with_span(Span::new(self.file, start, self.pos as u32)));
                                };
                                let Some(d) = h.to_digit(16) else {
                                    return Err(Diagnostic::error(
                                        "E0013",
                                        "invalid hex digit in `\\xNN` escape",
                                    )
                                    .with_span(Span::new(
                                        self.file,
                                        start,
                                        self.pos as u32,
                                    )));
                                };
                                self.bump();
                                value = value * 16 + d;
                            }
                            if is_bytes {
                                out.push(char::from(value as u8));
                            } else if let Some(ch) = char::from_u32(value) {
                                out.push(ch);
                            } else {
                                return Err(Diagnostic::error(
                                    "E0013",
                                    "invalid `\\xNN` code point",
                                )
                                .with_span(Span::new(self.file, start, self.pos as u32)));
                            }
                        }
                        'u' => {
                            if !self.eat('{') {
                                return Err(Diagnostic::error(
                                    "E0014",
                                    "expected `{` after `\\u`",
                                )
                                .with_span(Span::new(self.file, start, self.pos as u32)));
                            }
                            let mut value = 0u32;
                            let mut count = 0;
                            loop {
                                let Some(h) = self.peek() else {
                                    return Err(Diagnostic::error(
                                        "E0014",
                                        "unterminated `\\u{...}` escape",
                                    )
                                    .with_span(Span::new(
                                        self.file,
                                        start,
                                        self.pos as u32,
                                    )));
                                };
                                if h == '}' {
                                    self.bump();
                                    break;
                                }
                                let Some(d) = h.to_digit(16) else {
                                    return Err(Diagnostic::error(
                                        "E0014",
                                        "invalid hex digit in `\\u{...}` escape",
                                    )
                                    .with_span(Span::new(
                                        self.file,
                                        start,
                                        self.pos as u32,
                                    )));
                                };
                                self.bump();
                                count += 1;
                                if count > 6 {
                                    return Err(Diagnostic::error(
                                        "E0014",
                                        "`\\u{...}` escape is too long",
                                    )
                                    .with_span(Span::new(
                                        self.file,
                                        start,
                                        self.pos as u32,
                                    )));
                                }
                                value = value * 16 + d;
                            }
                            let Some(ch) = char::from_u32(value) else {
                                return Err(Diagnostic::error(
                                    "E0014",
                                    "invalid Unicode scalar value",
                                )
                                .with_span(Span::new(self.file, start, self.pos as u32)));
                            };
                            out.push(ch);
                        }
                        other => {
                            return Err(Diagnostic::error(
                                "E0015",
                                format!("unknown escape sequence `\\{other}`"),
                            )
                            .with_span(Span::new(self.file, start, self.pos as u32)));
                        }
                    }
                }
                _ => {
                    self.bump();
                    out.push(c);
                }
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek2(&self) -> Option<char> {
        let mut it = self.src[self.pos..].chars();
        it.next();
        it.next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn span_from(&self, start: u32) -> Span {
        Span::new(self.file, start, self.pos as u32)
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || is_xid_start(c)
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || is_xid_continue(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        let (tokens, diags) = Lexer::new(0, src).lex();
        assert!(diags.is_empty(), "{diags:?}");
        tokens.into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn lexes_keywords_and_punctuation() {
        let k = kinds("make main() { var x = 1..=10 }");
        assert!(k.contains(&TokenKind::Keyword(Keyword::Make)));
        assert!(k.contains(&TokenKind::DotDotEq));
        assert!(k.contains(&TokenKind::Int(10)));
    }

    #[test]
    fn lexes_numbers_and_ranges() {
        let k = kinds("1 2.5 0xff 0b1010 1..10");
        assert!(k.contains(&TokenKind::Float(2.5)));
        assert!(k.contains(&TokenKind::Int(255)));
        assert!(k.contains(&TokenKind::Int(10)));
        assert!(k.contains(&TokenKind::DotDot));
    }

    #[test]
    fn lexes_strings_and_bytes() {
        let k = kinds(r#""hello\nworld" b"abc""#);
        assert!(k.contains(&TokenKind::Str("hello\nworld".into())));
        assert!(k.contains(&TokenKind::Bytes(b"abc".to_vec())));
    }

    #[test]
    fn unicode_identifiers() {
        let k = kinds("var café = 1");
        assert!(k.contains(&TokenKind::Identifier("café".into())));
    }

    #[test]
    fn reports_unterminated_string() {
        let (_, diags) = Lexer::new(0, "\"oops").lex();
        assert_eq!(diags[0].code, "E0011");
    }
}
