//! Recursive-descent parser with a Pratt expression parser.

use glitch_ast::*;
use glitch_diag::{Diagnostic, FileId, Span};
use glitch_lexer::{Keyword, Token, TokenKind};

pub type PResult<T> = Result<T, Diagnostic>;

#[allow(dead_code)]
pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    file: FileId,
    allow_struct_lit: bool,
}

pub fn parse_program(file: FileId, tokens: Vec<Token>) -> (Option<Program>, Vec<Diagnostic>) {
    let mut parser = Parser::new(file, tokens);
    let mut items = Vec::new();
    let mut diagnostics = Vec::new();
    let mut module_decl = None;

    loop {
        parser.skip_separators();
        if parser.at_eof() {
            break;
        }
        match parser.parse_item() {
            Ok(item) => {
                if let ItemKind::Mod(m) = &item.kind {
                    if module_decl.is_none() {
                        module_decl = Some(m.clone());
                    }
                }
                items.push(item);
            }
            Err(diag) => {
                diagnostics.push(diag);
                parser.recover_to_item_boundary();
            }
        }
    }

    let span = items
        .first()
        .map(|i| i.span)
        .unwrap_or_else(|| Span::empty(file, 0));
    (
        Some(Program {
            span,
            items,
            module_decl,
        }),
        diagnostics,
    )
}

impl Parser {
    pub fn new(file: FileId, tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            file,
            allow_struct_lit: true,
        }
    }

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn peek_at(&self, n: usize) -> &TokenKind {
        &self.tokens[(self.pos + n).min(self.tokens.len() - 1)].kind
    }

    fn span(&self) -> Span {
        self.tokens[self.pos].span
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), TokenKind::Eof)
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.peek() == kind
    }

    fn at_kw(&self, kw: Keyword) -> bool {
        matches!(self.peek(), TokenKind::Keyword(k) if *k == kw)
    }

    fn bump(&mut self) -> Token {
        let t = self.tokens[self.pos].clone();
        if !matches!(t.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, kw: Keyword) -> bool {
        if self.at_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: TokenKind) -> PResult<Token> {
        if self.at(&kind) {
            Ok(self.bump())
        } else {
            Err(self.error_here(
                "E0101",
                format!("expected {}, found {}", kind.describe(), self.peek().describe()),
            ))
        }
    }

    fn expect_kw(&mut self, kw: Keyword) -> PResult<Token> {
        if self.at_kw(kw) {
            Ok(self.bump())
        } else {
            Err(self.error_here(
                "E0102",
                format!(
                    "expected keyword `{}`, found {}",
                    kw.as_str(),
                    self.peek().describe()
                ),
            ))
        }
    }

    fn expect_ident(&mut self) -> PResult<(String, Span)> {
        match self.peek().clone() {
            TokenKind::Identifier(name) => {
                let span = self.span();
                self.bump();
                Ok((name, span))
            }
            TokenKind::Keyword(Keyword::SelfValue) => {
                let span = self.span();
                self.bump();
                Ok(("self".into(), span))
            }
            TokenKind::Keyword(Keyword::SelfType) => {
                let span = self.span();
                self.bump();
                Ok(("Self".into(), span))
            }
            other => Err(self.error_here(
                "E0103",
                format!("expected an identifier, found {}", other.describe()),
            )),
        }
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek(), TokenKind::Newline) {
            self.bump();
        }
    }

    fn skip_separators(&mut self) {
        while matches!(
            self.peek(),
            TokenKind::Newline | TokenKind::Semicolon
        ) {
            self.bump();
        }
    }

    fn error_here(&self, code: &'static str, message: impl Into<String>) -> Diagnostic {
        Diagnostic::error(code, message).with_span(self.span())
    }

    fn recover_to_item_boundary(&mut self) {
        let mut depth = 0i32;
        loop {
            match self.peek() {
                TokenKind::Eof => return,
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => {
                    depth += 1;
                    self.bump();
                }
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    if depth == 0 {
                        self.bump();
                        return;
                    }
                    depth -= 1;
                    self.bump();
                }
                TokenKind::Newline if depth == 0 => {
                    self.bump();
                    return;
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    fn recover_to_stmt_boundary(&mut self) {
        let mut depth = 0i32;
        loop {
            match self.peek() {
                TokenKind::Eof => return,
                TokenKind::Newline if depth == 0 => {
                    self.bump();
                    return;
                }
                TokenKind::Semicolon if depth == 0 => {
                    self.bump();
                    return;
                }
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => {
                    depth += 1;
                    self.bump();
                }
                TokenKind::RBrace if depth == 0 => return,
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    depth -= 1;
                    self.bump();
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    // ----------------------------------------------------------------- items

    fn parse_item(&mut self) -> PResult<Item> {
        let start = self.span();
        let public = self.eat_kw(Keyword::Pub);
        let is_async = self.eat_kw(Keyword::Async);
        let is_extern = self.eat_kw(Keyword::Extern);

        if is_async && !self.at_kw(Keyword::Make) {
            return Err(self.error_here("E0104", "`async` is only valid before `make`"));
        }

        let kind = if self.at_kw(Keyword::Make) {
            ItemKind::Fn(self.parse_fn(public, is_async, is_extern)?)
        } else if self.at_kw(Keyword::Const) {
            if is_async || is_extern {
                return Err(self.error_here("E0105", "`async`/`extern` is not valid on a const"));
            }
            ItemKind::Const(self.parse_const()?)
        } else if self.at_kw(Keyword::Struct) {
            ItemKind::Struct(self.parse_struct()?)
        } else if self.at_kw(Keyword::Enum) {
            ItemKind::Enum(self.parse_enum()?)
        } else if self.at_kw(Keyword::Impl) {
            ItemKind::Impl(self.parse_impl()?)
        } else if self.at_kw(Keyword::Trait) {
            ItemKind::Trait(self.parse_trait()?)
        } else if self.at_kw(Keyword::Use) {
            ItemKind::Use(self.parse_use()?)
        } else if self.at_kw(Keyword::Mod) {
            ItemKind::Mod(self.parse_mod()?)
        } else {
            return Err(self.error_here(
                "E0106",
                format!(
                    "expected an item (`make`, `const`, `struct`, `enum`, `impl`, `trait`, `use`, `mod`), found {}",
                    self.peek().describe()
                ),
            ));
        };

        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(Item {
            public,
            kind,
            span,
        })
    }

    fn parse_fn(&mut self, _public: bool, is_async: bool, is_extern: bool) -> PResult<FnDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Make)?;
        let (name, _) = self.expect_ident()?;
        self.skip_newlines();
        self.expect(TokenKind::LParen)?;
        let params = self.parse_params()?;
        self.expect(TokenKind::RParen)?;

        let ret = if self.eat(&TokenKind::Colon) || self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };

        self.skip_newlines();
        let (body, extern_symbol) = if self.at(&TokenKind::LBrace) {
            if is_extern {
                return Err(self.error_here(
                    "E0107",
                    "an `extern make` declaration cannot have a body",
                ));
            }
            (Some(self.parse_block()?), None)
        } else if is_extern {
            let symbol = if self.eat(&TokenKind::Eq) {
                match self.peek().clone() {
                    TokenKind::Str(s) => {
                        self.bump();
                        Some(s)
                    }
                    _ => {
                        return Err(self.error_here(
                            "E0108",
                            "expected a string literal symbol after `=`",
                        ));
                    }
                }
            } else {
                None
            };
            (None, symbol)
        } else {
            return Err(self.error_here("E0109", "expected a function body"));
        };

        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(FnDecl {
            name,
            params,
            ret,
            body,
            is_async,
            extern_symbol,
            span,
        })
    }

    fn parse_params(&mut self) -> PResult<Vec<Param>> {
        let mut params = Vec::new();
        self.skip_newlines();
        while !self.at(&TokenKind::RParen) {
            let start = self.span();
            let mode = if self.eat_kw(Keyword::Own) {
                ParamMode::Own
            } else if self.eat_kw(Keyword::Ref) {
                ParamMode::Ref
            } else if self.eat_kw(Keyword::Mut) {
                ParamMode::Mut
            } else {
                ParamMode::Value
            };
            let (name, _) = self.expect_ident()?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
            params.push(Param {
                mode,
                name,
                ty,
                span,
            });
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            self.skip_newlines();
        }
        Ok(params)
    }

    fn parse_const(&mut self) -> PResult<ConstDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Const)?;
        let (name, _) = self.expect_ident()?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq)?;
        self.skip_newlines();
        let value = self.parse_expr()?;
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(ConstDecl {
            name,
            ty,
            value,
            span,
        })
    }

    fn parse_struct(&mut self) -> PResult<StructDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Struct)?;
        let (name, _) = self.expect_ident()?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            let fstart = self.span();
            let public = self.eat_kw(Keyword::Pub);
            let (fname, _) = self.expect_ident()?;
            self.expect(TokenKind::Colon)?;
            let ty = self.parse_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                self.skip_newlines();
                Some(self.parse_expr()?)
            } else {
                None
            };
            let span = fstart.merge(self.tokens[self.pos.saturating_sub(1)].span);
            fields.push(FieldDecl {
                public,
                name: fname,
                ty,
                default,
                span,
            });
            self.skip_separators();
            self.eat(&TokenKind::Comma);
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(StructDecl { name, fields, span })
    }

    fn parse_enum(&mut self) -> PResult<EnumDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Enum)?;
        let (name, _) = self.expect_ident()?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace)?;
        let mut variants = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            let vstart = self.span();
            let (vname, _) = self.expect_ident()?;
            let payload = if self.eat(&TokenKind::LParen) {
                let mut types = Vec::new();
                self.skip_newlines();
                while !self.at(&TokenKind::RParen) {
                    types.push(self.parse_type()?);
                    self.skip_newlines();
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                    self.skip_newlines();
                }
                self.expect(TokenKind::RParen)?;
                VariantPayload::Tuple(types)
            } else if self.at(&TokenKind::LBrace) {
                self.bump();
                let mut fields = Vec::new();
                loop {
                    self.skip_separators();
                    if self.eat(&TokenKind::RBrace) {
                        break;
                    }
                    let fstart = self.span();
                    let public = self.eat_kw(Keyword::Pub);
                    let (fname, _) = self.expect_ident()?;
                    self.expect(TokenKind::Colon)?;
                    let ty = self.parse_type()?;
                    let span = fstart.merge(self.tokens[self.pos.saturating_sub(1)].span);
                    fields.push(FieldDecl {
                        public,
                        name: fname,
                        ty,
                        default: None,
                        span,
                    });
                    self.skip_separators();
                    self.eat(&TokenKind::Comma);
                }
                VariantPayload::Struct(fields)
            } else {
                VariantPayload::Unit
            };
            let span = vstart.merge(self.tokens[self.pos.saturating_sub(1)].span);
            variants.push(EnumVariant {
                name: vname,
                payload,
                span,
            });
            self.skip_separators();
            self.eat(&TokenKind::Comma);
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(EnumDecl {
            name,
            variants,
            span,
        })
    }

    fn parse_impl(&mut self) -> PResult<ImplDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Impl)?;
        let first = self.parse_type()?;
        self.skip_newlines();
        let (trait_path, self_ty) = if self.eat_kw(Keyword::For) {
            let path = match &first.kind {
                TypeKind::Named(p) => p.clone(),
                _ => {
                    return Err(self.error_here(
                        "E0110",
                        "a trait path in `impl` must be a named type",
                    ));
                }
            };
            (Some(path), self.parse_type()?)
        } else {
            (None, first)
        };
        self.skip_newlines();
        self.expect(TokenKind::LBrace)?;
        let mut items = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            match self.parse_item() {
                Ok(item) => items.push(item),
                Err(d) => {
                    // Impl items cannot recover past the closing brace.
                    if matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                        self.eat(&TokenKind::RBrace);
                        break;
                    }
                    return Err(d);
                }
            }
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(ImplDecl {
            trait_path,
            self_ty,
            items,
            span,
        })
    }

    fn parse_trait(&mut self) -> PResult<TraitDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Trait)?;
        let (name, _) = self.expect_ident()?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace)?;
        let mut methods = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            let mstart = self.span();
            self.expect_kw(Keyword::Make)?;
            let (mname, _) = self.expect_ident()?;
            self.expect(TokenKind::LParen)?;
            let params = self.parse_params()?;
            self.expect(TokenKind::RParen)?;
            let ret = if self.eat(&TokenKind::Colon) || self.eat(&TokenKind::Arrow) {
                Some(self.parse_type()?)
            } else {
                None
            };
            let span = mstart.merge(self.tokens[self.pos.saturating_sub(1)].span);
            methods.push(FnSig {
                name: mname,
                params,
                ret,
                span,
            });
            self.skip_separators();
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(TraitDecl {
            name,
            methods,
            span,
        })
    }

    fn parse_use(&mut self) -> PResult<UseDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Use)?;
        let mut path = Vec::new();
        loop {
            let (seg, _) = self.expect_ident()?;
            path.push(seg);
            if self.eat(&TokenKind::ColonColon) {
                if self.eat(&TokenKind::Star) {
                    let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                    return Ok(UseDecl {
                        path,
                        glob: true,
                        alias: None,
                        span,
                    });
                }
                continue;
            }
            break;
        }
        let alias = if self.eat_kw(Keyword::As) {
            Some(self.expect_ident()?.0)
        } else {
            None
        };
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(UseDecl {
            path,
            glob: false,
            alias,
            span,
        })
    }

    fn parse_mod(&mut self) -> PResult<ModDecl> {
        let start = self.span();
        self.expect_kw(Keyword::Mod)?;
        let mut name = Vec::new();
        loop {
            let (seg, _) = self.expect_ident()?;
            name.push(seg);
            if self.eat(&TokenKind::ColonColon) {
                continue;
            }
            break;
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(ModDecl { name, span })
    }

    // ------------------------------------------------------------ statements

    fn parse_block(&mut self) -> PResult<Block> {
        let start = self.span();
        self.expect(TokenKind::LBrace)?;
        let mut stmts = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.error_here("E0111", "unterminated block"));
            }
            match self.parse_stmt() {
                Ok(stmt) => stmts.push(stmt),
                Err(diag) => {
                    self.recover_to_stmt_boundary();
                    // Preserve the diagnostic by returning it to the enclosing
                    // item after collecting no more statements.
                    return Err(diag);
                }
            }
            if !matches!(
                self.peek(),
                TokenKind::Newline | TokenKind::Semicolon | TokenKind::RBrace
            ) {
                // Glitch uses whitespace-separated statements. Keep going.
            }
            self.skip_separators();
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(Block { stmts, span })
    }

    fn parse_stmt(&mut self) -> PResult<Stmt> {
        self.skip_newlines();
        let start = self.span();
        let kind = if self.at_kw(Keyword::Var) {
            self.bump();
            let (name, _) = self.expect_ident()?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            self.expect(TokenKind::Eq)?;
            self.skip_newlines();
            let value = self.parse_expr()?;
            StmtKind::Var {
                mutable: true,
                name,
                ty,
                value,
            }
        } else if self.at_kw(Keyword::Const) {
            self.bump();
            let (name, _) = self.expect_ident()?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            self.expect(TokenKind::Eq)?;
            self.skip_newlines();
            let value = self.parse_expr()?;
            StmtKind::Const { name, ty, value }
        } else if self.at_kw(Keyword::Write) {
            self.bump();
            self.skip_newlines();
            StmtKind::Write(self.parse_expr()?)
        } else if self.at_kw(Keyword::If) {
            StmtKind::If(self.parse_if()?)
        } else if self.at_kw(Keyword::Match) {
            StmtKind::Match(self.parse_match()?)
        } else if self.at_kw(Keyword::Loop) {
            self.bump();
            self.skip_newlines();
            StmtKind::Loop(self.parse_block()?)
        } else if self.at_kw(Keyword::While) {
            self.bump();
            self.expect(TokenKind::LParen)?;
            self.skip_newlines();
            let cond = self.parse_expr()?;
            self.skip_newlines();
            self.expect(TokenKind::RParen)?;
            self.skip_newlines();
            let body = self.parse_block()?;
            StmtKind::While { cond, body }
        } else if self.at_kw(Keyword::For) {
            self.parse_for()?
        } else if self.at_kw(Keyword::Break) {
            self.bump();
            StmtKind::Break
        } else if self.at_kw(Keyword::Continue) {
            self.bump();
            StmtKind::Continue
        } else if self.at_kw(Keyword::Return) {
            self.bump();
            let expr = if matches!(
                self.peek(),
                TokenKind::Newline
                    | TokenKind::Semicolon
                    | TokenKind::RBrace
                    | TokenKind::Eof
            ) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            StmtKind::Return(expr)
        } else if self.at_kw(Keyword::Assert) {
            self.bump();
            self.expect(TokenKind::LParen)?;
            self.skip_newlines();
            let cond = self.parse_expr()?;
            let message = if self.eat(&TokenKind::Comma) {
                self.skip_newlines();
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.skip_newlines();
            self.expect(TokenKind::RParen)?;
            StmtKind::Assert { cond, message }
        } else if self.at_kw(Keyword::Panic) {
            self.bump();
            self.expect(TokenKind::LParen)?;
            self.skip_newlines();
            let expr = self.parse_expr()?;
            self.skip_newlines();
            self.expect(TokenKind::RParen)?;
            StmtKind::Panic(expr)
        } else if self.at_kw(Keyword::Yield) {
            self.bump();
            let expr = if matches!(
                self.peek(),
                TokenKind::Newline
                    | TokenKind::Semicolon
                    | TokenKind::RBrace
                    | TokenKind::Eof
            ) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            StmtKind::Yield(expr)
        } else if self.at_kw(Keyword::Try) && matches!(self.peek_at(1), TokenKind::LBrace) {
            self.parse_try_stmt()?
        } else if self.at(&TokenKind::LBrace) {
            StmtKind::Block(self.parse_block()?)
        } else {
            StmtKind::Expr(self.parse_expr()?)
        };
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(Stmt { kind, span })
    }

    fn parse_if(&mut self) -> PResult<IfChain> {
        let start = self.span();
        self.expect_kw(Keyword::If)?;
        self.expect(TokenKind::LParen)?;
        self.skip_newlines();
        let cond = self.parse_no_struct_expr()?;
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        self.skip_newlines();
        self.expect_kw(Keyword::Then)?;
        let body = self.parse_action()?;
        let first_span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        let mut branches = vec![IfBranch {
            cond,
            body,
            span: first_span,
        }];
        let mut else_branch = None;

        loop {
            self.skip_newlines();
            if self.at_kw(Keyword::Elif) {
                let bstart = self.span();
                self.bump();
                self.expect(TokenKind::LParen)?;
                self.skip_newlines();
                let cond = self.parse_no_struct_expr()?;
                self.skip_newlines();
                self.expect(TokenKind::RParen)?;
                let _ = self.eat(&TokenKind::Colon);
                let _ = self.eat_kw(Keyword::Then);
                self.skip_newlines();
                let body = self.parse_action()?;
                let span = bstart.merge(self.tokens[self.pos.saturating_sub(1)].span);
                branches.push(IfBranch { cond, body, span });
                continue;
            }
            if self.at_kw(Keyword::Else) {
                self.bump();
                self.skip_newlines();
                else_branch = Some(self.parse_action()?);
            }
            break;
        }

        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(IfChain {
            branches,
            else_branch,
            span,
        })
    }

    fn parse_action(&mut self) -> PResult<Action> {
        self.skip_newlines();
        if self.at(&TokenKind::LBrace) {
            Ok(Action::Block(self.parse_block()?))
        } else if self.eat(&TokenKind::LParen) {
            self.skip_newlines();
            let action = if self.at(&TokenKind::LBrace) {
                Action::Block(self.parse_block()?)
            } else {
                Action::Stmt(Box::new(self.parse_stmt()?))
            };
            self.skip_newlines();
            self.expect(TokenKind::RParen)?;
            Ok(action)
        } else {
            Ok(Action::Stmt(Box::new(self.parse_stmt()?)))
        }
    }

    fn parse_match(&mut self) -> PResult<MatchStmt> {
        let start = self.span();
        self.expect_kw(Keyword::Match)?;
        let scrutinee = self.parse_no_struct_expr()?;
        self.skip_newlines();
        self.expect(TokenKind::LBrace)?;
        let mut arms = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            self.expect_kw(Keyword::Case)?;
            self.skip_newlines();
            let pat = self.parse_pattern()?;
            self.skip_newlines();
            if !(self.eat(&TokenKind::FatArrow) || self.eat(&TokenKind::Colon)) {
                return Err(self.error_here("E0101", "expected `=>` or `:` in match arm"));
            }
            self.skip_newlines();
            let body = self.parse_action()?;
            let span = pat.span.merge(self.tokens[self.pos.saturating_sub(1)].span);
            arms.push(MatchArm {
                pattern: pat,
                body,
                span,
            });
            self.skip_separators();
            self.eat(&TokenKind::Comma);
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(MatchStmt {
            scrutinee,
            arms,
            span,
        })
    }

    fn parse_for(&mut self) -> PResult<StmtKind> {
        self.expect_kw(Keyword::For)?;
        let (binding, _) = self.expect_ident()?;
        self.expect_kw(Keyword::In)?;
        self.skip_newlines();
        let first = self.parse_no_struct_expr()?;

        let iter = if self.at(&TokenKind::DotDot) || self.at(&TokenKind::DotDotEq) {
            let inclusive = self.at(&TokenKind::DotDotEq);
            self.bump();
            self.skip_newlines();
            let end = self.parse_no_struct_expr()?;
            let step = if self.eat_kw(Keyword::Step) {
                self.skip_newlines();
                Some(self.parse_no_struct_expr()?)
            } else {
                None
            };
            ForIter::Range {
                start: first,
                end,
                inclusive,
                step,
            }
        } else if self.eat_kw(Keyword::To) {
            self.skip_newlines();
            let end = self.parse_no_struct_expr()?;
            let step = if self.eat_kw(Keyword::Step) {
                self.skip_newlines();
                Some(self.parse_no_struct_expr()?)
            } else {
                None
            };
            ForIter::Range {
                start: first,
                end,
                inclusive: true,
                step,
            }
        } else {
            ForIter::Collection(first)
        };

        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(StmtKind::For {
            binding,
            iter,
            body,
        })
    }

    fn parse_try_stmt(&mut self) -> PResult<StmtKind> {
        self.expect_kw(Keyword::Try)?;
        self.skip_newlines();
        let body = self.parse_block()?;
        self.skip_newlines();
        let catch = if self.eat_kw(Keyword::Glitch) {
            let (name, _) = if self.eat(&TokenKind::LParen) {
                let n = self.expect_ident()?;
                self.expect(TokenKind::RParen)?;
                n
            } else {
                ("err".to_string(), self.span())
            };
            self.skip_newlines();
            Some((name, self.parse_block()?))
        } else {
            None
        };
        self.skip_newlines();
        let ensure = if self.eat_kw(Keyword::Ensure) {
            self.skip_newlines();
            Some(self.parse_block()?)
        } else {
            None
        };
        Ok(StmtKind::Try {
            body,
            catch,
            ensure,
        })
    }

    fn parse_no_struct_expr(&mut self) -> PResult<Expr> {
        let saved = self.allow_struct_lit;
        self.allow_struct_lit = false;
        let result = self.parse_expr();
        self.allow_struct_lit = saved;
        result
    }

    fn parse_with_struct_expr(&mut self) -> PResult<Expr> {
        let saved = self.allow_struct_lit;
        self.allow_struct_lit = true;
        let result = self.parse_expr();
        self.allow_struct_lit = saved;
        result
    }

    fn parse_pattern(&mut self) -> PResult<Pattern> {
        let start = self.span();
        let mut alternatives = vec![self.parse_pattern_atom()?];
        while self.eat(&TokenKind::Pipe) {
            self.skip_newlines();
            alternatives.push(self.parse_pattern_atom()?);
        }
        if alternatives.len() == 1 {
            Ok(alternatives.pop().unwrap())
        } else {
            let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
            Ok(Pattern {
                kind: PatternKind::Or(alternatives),
                span,
            })
        }
    }

    fn parse_pattern_atom(&mut self) -> PResult<Pattern> {
        let start = self.span();
        match self.peek().clone() {
            TokenKind::Identifier(name) if name == "_" => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Wildcard,
                    span: start,
                })
            }
            TokenKind::Identifier(name) => {
                self.bump();
                let mut path = vec![name];
                while self.eat(&TokenKind::ColonColon) {
                    path.push(self.expect_ident()?.0);
                }
                let fields = if self.eat(&TokenKind::LParen) {
                    let mut pats = Vec::new();
                    self.skip_newlines();
                    while !self.at(&TokenKind::RParen) {
                        pats.push(self.parse_pattern()?);
                        self.skip_newlines();
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        self.skip_newlines();
                    }
                    self.expect(TokenKind::RParen)?;
                    pats
                } else {
                    Vec::new()
                };
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                if path.len() > 1 || !fields.is_empty() {
                    Ok(Pattern {
                        kind: PatternKind::Enum { path, fields },
                        span,
                    })
                } else {
                    Ok(Pattern {
                        kind: PatternKind::Binding(path.into_iter().next().unwrap()),
                        span,
                    })
                }
            }
            TokenKind::Keyword(k @ (Keyword::Some | Keyword::None | Keyword::Ok | Keyword::Err)) => {
                self.bump();
                let name = k.as_str().to_string();
                let fields = if self.eat(&TokenKind::LParen) {
                    let mut pats = Vec::new();
                    self.skip_newlines();
                    while !self.at(&TokenKind::RParen) {
                        pats.push(self.parse_pattern()?);
                        self.skip_newlines();
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        self.skip_newlines();
                    }
                    self.expect(TokenKind::RParen)?;
                    pats
                } else {
                    Vec::new()
                };
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Pattern {
                    kind: PatternKind::Enum {
                        path: vec![name],
                        fields,
                    },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::True) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Bool(true)),
                    span: start,
                })
            }
            TokenKind::Keyword(Keyword::False) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Bool(false)),
                    span: start,
                })
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Null),
                    span: start,
                })
            }
            TokenKind::Int(v) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Int(v)),
                    span: start,
                })
            }
            TokenKind::Str(v) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Literal(Literal::Str(v)),
                    span: start,
                })
            }
            TokenKind::Minus => {
                self.bump();
                match self.peek().clone() {
                    TokenKind::Int(v) => {
                        self.bump();
                        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                        Ok(Pattern {
                            kind: PatternKind::Literal(Literal::Int(-v)),
                            span,
                        })
                    }
                    TokenKind::Float(v) => {
                        self.bump();
                        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                        Ok(Pattern {
                            kind: PatternKind::Literal(Literal::Float(-v)),
                            span,
                        })
                    }
                    _ => Err(self.error_here("E0112", "expected a numeric pattern after `-`")),
                }
            }
            other => Err(self.error_here(
                "E0113",
                format!("expected a pattern, found {}", other.describe()),
            )),
        }
    }

    // ----------------------------------------------------------- expressions

    pub fn parse_expr(&mut self) -> PResult<Expr> {
        self.parse_expr_bp(0)
    }

    fn parse_expr_bp(&mut self, min_bp: u8) -> PResult<Expr> {
        let mut lhs = self.parse_prefix()?;
        lhs = self.parse_postfix(lhs)?;

        loop {
            let op = match self.peek() {
                TokenKind::Eq => Some(AssignOp::Assign),
                TokenKind::PlusEq => Some(AssignOp::Add),
                TokenKind::MinusEq => Some(AssignOp::Sub),
                TokenKind::StarEq => Some(AssignOp::Mul),
                TokenKind::SlashEq => Some(AssignOp::Div),
                TokenKind::PercentEq => Some(AssignOp::Rem),
                _ => None,
            };
            if let Some(op) = op {
                if min_bp > 0 {
                    break;
                }
                self.bump();
                self.skip_newlines();
                let rhs = self.parse_expr_bp(0)?;
                let span = lhs.span.merge(rhs.span);
                lhs = Expr {
                    kind: ExprKind::Assign {
                        op,
                        target: Box::new(lhs),
                        value: Box::new(rhs),
                    },
                    span,
                };
                continue;
            }

            let (lbp, rbp, bop) = match self.peek() {
                TokenKind::Keyword(Keyword::Or) | TokenKind::OrOr => (1, 2, BinaryOp::Or),
                TokenKind::Keyword(Keyword::And) | TokenKind::AndAnd => (3, 4, BinaryOp::And),
                TokenKind::EqEq => (5, 6, BinaryOp::Eq),
                TokenKind::BangEq => (5, 6, BinaryOp::Ne),
                TokenKind::Lt => (5, 6, BinaryOp::Lt),
                TokenKind::LtEq => (5, 6, BinaryOp::Le),
                TokenKind::Gt => (5, 6, BinaryOp::Gt),
                TokenKind::GtEq => (5, 6, BinaryOp::Ge),
                TokenKind::Pipe => (7, 8, BinaryOp::BitOr),
                TokenKind::Caret => (9, 10, BinaryOp::BitXor),
                TokenKind::Amp => (11, 12, BinaryOp::BitAnd),
                TokenKind::Plus => (13, 14, BinaryOp::Add),
                TokenKind::Minus => (13, 14, BinaryOp::Sub),
                TokenKind::Star => (15, 16, BinaryOp::Mul),
                TokenKind::Slash => (15, 16, BinaryOp::Div),
                TokenKind::Percent => (15, 16, BinaryOp::Rem),
                _ => break,
            };
            if lbp < min_bp {
                break;
            }
            self.bump();
            self.skip_newlines();
            let rhs = self.parse_expr_bp(rbp)?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op: bop,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_prefix(&mut self) -> PResult<Expr> {
        let start = self.span();
        match self.peek().clone() {
            TokenKind::Int(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Int(v)),
                    span: start,
                })
            }
            TokenKind::Float(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Float(v)),
                    span: start,
                })
            }
            TokenKind::Str(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Str(v)),
                    span: start,
                })
            }
            TokenKind::Bytes(v) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Bytes(v)),
                    span: start,
                })
            }
            TokenKind::Keyword(Keyword::True) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Bool(true)),
                    span: start,
                })
            }
            TokenKind::Keyword(Keyword::False) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Bool(false)),
                    span: start,
                })
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Literal(Literal::Null),
                    span: start,
                })
            }
            TokenKind::Keyword(Keyword::Start) => self.parse_start_call(),
            TokenKind::Keyword(Keyword::Read) => {
                self.bump();
                let prompt = if self.eat(&TokenKind::LParen) {
                    self.skip_newlines();
                    let p = if self.at(&TokenKind::RParen) {
                        None
                    } else {
                        Some(Box::new(self.parse_with_struct_expr()?))
                    };
                    self.skip_newlines();
                    self.expect(TokenKind::RParen)?;
                    p
                } else {
                    None
                };
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::Read { prompt },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Len) => {
                self.bump();
                let arg = self.parse_single_paren_expr()?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::Len(Box::new(arg)),
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Typeof) => {
                self.bump();
                let arg = self.parse_single_paren_expr()?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::TypeOf(Box::new(arg)),
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Some) => {
                self.bump();
                let args = self.parse_builtin_args()?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::BuiltinCall {
                        name: Builtin::Some,
                        args,
                    },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Ok) => {
                self.bump();
                let args = self.parse_builtin_args()?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::BuiltinCall {
                        name: Builtin::Ok,
                        args,
                    },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Err) => {
                self.bump();
                let args = self.parse_builtin_args()?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::BuiltinCall {
                        name: Builtin::Err,
                        args,
                    },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::None) => {
                self.bump();
                let args = if self.at(&TokenKind::LParen) {
                    self.parse_builtin_args()?
                } else {
                    Vec::new()
                };
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::BuiltinCall {
                        name: Builtin::None,
                        args,
                    },
                    span,
                })
            }
            TokenKind::Minus => {
                self.bump();
                let expr = self.parse_expr_bp(17)?;
                let span = start.merge(expr.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Not) | TokenKind::Bang => {
                self.bump();
                let expr = self.parse_expr_bp(17)?;
                let span = start.merge(expr.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Not,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Tilde => {
                self.bump();
                let expr = self.parse_expr_bp(17)?;
                let span = start.merge(expr.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::BitNot,
                        expr: Box::new(expr),
                    },
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Try) => {
                self.bump();
                let expr = self.parse_expr_bp(17)?;
                let span = start.merge(expr.span);
                Ok(Expr {
                    kind: ExprKind::Try(Box::new(expr)),
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Await) => {
                self.bump();
                let expr = self.parse_expr_bp(17)?;
                let span = start.merge(expr.span);
                Ok(Expr {
                    kind: ExprKind::Await(Box::new(expr)),
                    span,
                })
            }
            TokenKind::LParen => {
                self.bump();
                self.skip_newlines();
                let expr = self.parse_with_struct_expr()?;
                self.skip_newlines();
                self.expect(TokenKind::RParen)?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr { kind: expr.kind, span })
            }
            TokenKind::LBracket => {
                self.bump();
                let mut elems = Vec::new();
                self.skip_newlines();
                while !self.at(&TokenKind::RBracket) {
                    elems.push(self.parse_with_struct_expr()?);
                    self.skip_newlines();
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                    self.skip_newlines();
                }
                self.expect(TokenKind::RBracket)?;
                let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                Ok(Expr {
                    kind: ExprKind::ArrayLit(elems),
                    span,
                })
            }
            TokenKind::Identifier(_) | TokenKind::Keyword(Keyword::SelfValue) => {
                let mut path = vec![self.expect_ident()?.0];
                while self.eat(&TokenKind::ColonColon) {
                    path.push(self.expect_ident()?.0);
                }
                if self.allow_struct_lit && self.at(&TokenKind::LBrace) {
                    self.parse_struct_literal(path, start)
                } else if self.at(&TokenKind::LParen) && path.len() > 1 {
                    let args = self.parse_expr_args()?;
                    let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
                    Ok(Expr {
                        kind: ExprKind::EnumCtor { path, args },
                        span,
                    })
                } else if path.len() == 1 {
                    Ok(Expr {
                        kind: ExprKind::Ident(path.pop().unwrap()),
                        span: start,
                    })
                } else {
                    Ok(Expr {
                        kind: ExprKind::Path(path),
                        span: start,
                    })
                }
            }
            other => Err(self.error_here(
                "E0114",
                format!("expected an expression, found {}", other.describe()),
            )),
        }
    }

    fn parse_postfix(&mut self, mut expr: Expr) -> PResult<Expr> {
        loop {
            if self.at(&TokenKind::LParen) {
                // Function/method call: foo(...), path::foo(...), obj.method(...)
                let args = self.parse_call_args()?;
                let span = expr.span.merge(self.tokens[self.pos.saturating_sub(1)].span);
                let callee = match expr.kind {
                    ExprKind::Ident(name) => Callee::Name(vec![name]),
                    ExprKind::Path(path) => Callee::Name(path),
                    ExprKind::Field { base, name } => Callee::Method { base, name },
                    _ => {
                        return Err(Diagnostic::error("E0115", "expression is not callable").with_span(expr.span));
                    }
                };
                expr = Expr {
                    kind: ExprKind::StartCall { callee, args },
                    span,
                };
            } else if self.eat(&TokenKind::Dot) {
                let (name, _) = self.expect_ident()?;
                let span = expr.span.merge(self.tokens[self.pos.saturating_sub(1)].span);
                expr = Expr {
                    kind: ExprKind::Field {
                        base: Box::new(expr),
                        name,
                    },
                    span,
                };
            } else if self.eat(&TokenKind::LBracket) {
                self.skip_newlines();
                let index = self.parse_with_struct_expr()?;
                self.skip_newlines();
                self.expect(TokenKind::RBracket)?;
                let span = expr.span.merge(self.tokens[self.pos.saturating_sub(1)].span);
                expr = Expr {
                    kind: ExprKind::Index {
                        base: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
            } else if self.eat(&TokenKind::Question) {
                let span = expr.span.merge(self.tokens[self.pos.saturating_sub(1)].span);
                expr = Expr {
                    kind: ExprKind::Try(Box::new(expr)),
                    span,
                };
            } else if self.at_kw(Keyword::As) {
                self.bump();
                let ty = self.parse_type()?;
                let span = expr.span.merge(ty.span);
                expr = Expr {
                    kind: ExprKind::Cast {
                        expr: Box::new(expr),
                        ty,
                    },
                    span,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_struct_literal(&mut self, path: Vec<String>, start: Span) -> PResult<Expr> {
        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        loop {
            self.skip_separators();
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            let (name, _) = self.expect_ident()?;
            let value = if self.eat(&TokenKind::Colon) {
                self.skip_newlines();
                self.parse_with_struct_expr()?
            } else {
                // Field shorthand.
                Expr {
                    kind: ExprKind::Ident(name.clone()),
                    span: start,
                }
            };
            fields.push((name, value));
            self.skip_separators();
            self.eat(&TokenKind::Comma);
        }
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(Expr {
            kind: ExprKind::StructLit { path, fields },
            span,
        })
    }

    fn parse_start_call(&mut self) -> PResult<Expr> {
        let start = self.span();
        self.expect_kw(Keyword::Start)?;
        let mut path = vec![self.expect_ident()?.0];
        while self.eat(&TokenKind::ColonColon) {
            path.push(self.expect_ident()?.0);
        }
        let mut callee_expr = if path.len() == 1 {
            Expr {
                kind: ExprKind::Ident(path[0].clone()),
                span: start,
            }
        } else {
            Expr {
                kind: ExprKind::Path(path),
                span: start,
            }
        };
        while self.eat(&TokenKind::Dot) {
            let (name, _) = self.expect_ident()?;
            let span = callee_expr.span.merge(self.tokens[self.pos.saturating_sub(1)].span);
            callee_expr = Expr {
                kind: ExprKind::Field {
                    base: Box::new(callee_expr),
                    name,
                },
                span,
            };
        }
        let callee = match callee_expr.kind {
            ExprKind::Ident(name) => Callee::Name(vec![name]),
            ExprKind::Path(p) => Callee::Name(p),
            ExprKind::Field { base, name } => Callee::Method { base, name },
            _ => {
                return Err(self.error_here("E0115", "invalid callee after `start`"));
            }
        };
        let args = self.parse_call_args()?;
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(Expr {
            kind: ExprKind::StartCall { callee, args },
            span,
        })
    }

    fn parse_call_args(&mut self) -> PResult<Vec<CallArg>> {
        self.expect(TokenKind::LParen)?;
        let mut args = Vec::new();
        self.skip_newlines();
        while !self.at(&TokenKind::RParen) {
            let astart = self.span();
            let mode = if self.eat_kw(Keyword::Own) {
                Some(ParamMode::Own)
            } else if self.eat_kw(Keyword::Ref) {
                Some(ParamMode::Ref)
            } else if self.eat_kw(Keyword::Mut) {
                Some(ParamMode::Mut)
            } else {
                None
            };
            let expr = self.parse_with_struct_expr()?;
            let span = astart.merge(expr.span);
            args.push(CallArg { mode, expr, span });
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            self.skip_newlines();
        }
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        Ok(args)
    }

    fn parse_expr_args(&mut self) -> PResult<Vec<Expr>> {
        self.expect(TokenKind::LParen)?;
        let mut args = Vec::new();
        self.skip_newlines();
        while !self.at(&TokenKind::RParen) {
            args.push(self.parse_with_struct_expr()?);
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            self.skip_newlines();
        }
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        Ok(args)
    }

    fn parse_builtin_args(&mut self) -> PResult<Vec<Expr>> {
        if self.at(&TokenKind::LParen) {
            self.parse_expr_args()
        } else {
            Err(self.error_here("E0116", "expected `(` after builtin constructor"))
        }
    }

    fn parse_single_paren_expr(&mut self) -> PResult<Expr> {
        self.expect(TokenKind::LParen)?;
        self.skip_newlines();
        let expr = self.parse_with_struct_expr()?;
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        Ok(expr)
    }

    // ----------------------------------------------------------------- types

    fn parse_type(&mut self) -> PResult<TypeExpr> {
        let start = self.span();
        let kind = match self.peek().clone() {
            TokenKind::Keyword(
                k @ (Keyword::Int
                | Keyword::Float
                | Keyword::Bool
                | Keyword::Str
                | Keyword::Bytes
                | Keyword::Void
                | Keyword::Any),
            ) => {
                self.bump();
                TypeKind::Named(vec![k.as_str().to_string()])
            }
            TokenKind::Keyword(Keyword::SelfType) => {
                self.bump();
                TypeKind::Named(vec!["Self".into()])
            }
            TokenKind::Identifier(_) => {
                let mut path = vec![self.expect_ident()?.0];
                while self.eat(&TokenKind::ColonColon) {
                    path.push(self.expect_ident()?.0);
                }
                if self.eat(&TokenKind::Lt) {
                    let mut args = Vec::new();
                    self.skip_newlines();
                    while !self.at(&TokenKind::Gt) {
                        args.push(self.parse_type()?);
                        self.skip_newlines();
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        self.skip_newlines();
                    }
                    self.expect(TokenKind::Gt)?;
                    TypeKind::Generic { path, args }
                } else {
                    TypeKind::Named(path)
                }
            }
            TokenKind::LBracket => {
                self.bump();
                self.skip_newlines();
                let inner = self.parse_type()?;
                self.skip_newlines();
                self.expect(TokenKind::RBracket)?;
                TypeKind::Array(Box::new(inner))
            }
            TokenKind::Amp => {
                self.bump();
                let mutability = if self.eat_kw(Keyword::Mut) {
                    Mutability::Mutable
                } else {
                    Mutability::Immutable
                };
                let inner = self.parse_type()?;
                TypeKind::Ref {
                    mutability,
                    inner: Box::new(inner),
                }
            }
            TokenKind::LParen => {
                self.bump();
                let mut elems = Vec::new();
                self.skip_newlines();
                while !self.at(&TokenKind::RParen) {
                    elems.push(self.parse_type()?);
                    self.skip_newlines();
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                    self.skip_newlines();
                }
                self.expect(TokenKind::RParen)?;
                if elems.is_empty() {
                    TypeKind::Named(vec!["void".into()])
                } else {
                    TypeKind::Tuple(elems)
                }
            }
            other => {
                return Err(self.error_here(
                    "E0117",
                    format!("expected a type, found {}", other.describe()),
                ));
            }
        };
        let span = start.merge(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(TypeExpr { kind, span })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glitch_lexer::Lexer;

    fn parse(src: &str) -> Program {
        let (tokens, lex_diags) = Lexer::new(0, src).lex();
        assert!(lex_diags.is_empty(), "{lex_diags:?}");
        let (program, diags) = parse_program(0, tokens);
        assert!(diags.is_empty(), "{diags:?}");
        program.unwrap()
    }

    #[test]
    fn parses_function_and_vars() {
        let p = parse("make main() { var x: int = 1 const y = 2 write x + y }");
        assert_eq!(p.items.len(), 1);
        match &p.items[0].kind {
            ItemKind::Fn(f) => {
                assert_eq!(f.name, "main");
                assert_eq!(f.body.as_ref().unwrap().stmts.len(), 3);
            }
            _ => panic!("expected function"),
        }
    }

    #[test]
    fn parses_if_chain() {
        let p = parse(
            "make f() { if(x) then(y = 1) elif(z == 2):(y = 2) else(y = 3) }",
        );
        match &p.items[0].kind {
            ItemKind::Fn(f) => match &f.body.as_ref().unwrap().stmts[0].kind {
                StmtKind::If(c) => {
                    assert_eq!(c.branches.len(), 2);
                    assert!(c.else_branch.is_some());
                }
                _ => panic!("expected if"),
            },
            _ => panic!(),
        }
    }

    #[test]
    fn parses_ranges_and_loops() {
        let p = parse("make f() { for i in 0..10 step 2 { write i } while(true) { break } }");
        match &p.items[0].kind {
            ItemKind::Fn(f) => {
                assert_eq!(f.body.as_ref().unwrap().stmts.len(), 2);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parses_struct_literal_and_field_access() {
        let p = parse("make f() { const j = Job { name: \"x\", critical: true } write j.name }");
        match &p.items[0].kind {
            ItemKind::Fn(f) => match &f.body.as_ref().unwrap().stmts[0].kind {
                StmtKind::Const { value, .. } => {
                    assert!(matches!(value.kind, ExprKind::StructLit { .. }));
                }
                _ => panic!(),
            },
            _ => panic!(),
        }
    }
}
