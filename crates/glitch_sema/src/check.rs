//! Function-body checking and lowering to typed HIR.

use std::collections::HashMap;

use glitch_ast as ast;
use glitch_diag::Span;
use glitch_hir as hir;

use crate::{Analyzer, FnSigData, ItemRef};

pub(crate) struct FnCtx {
    pub locals: Vec<hir::Local>,
    pub scopes: Vec<HashMap<String, hir::LocalId>>,
    pub loop_depth: usize,
}

pub(crate) struct FnChecker<'a> {
    a: &'a mut Analyzer,
    ctx: FnCtx,
    module: usize,
    self_ty: Option<hir::Ty>,
    ret: hir::Ty,
    #[allow(dead_code)]
    fn_span: Span,
}

impl Analyzer {
    pub(crate) fn check_functions(&mut self) {
        for idx in 0..self.hir.functions.len() {
            if self.hir.functions[idx].is_extern {
                continue;
            }
            let Some(source) = self.fn_sources[idx].clone() else {
                continue;
            };
            let Some(body) = source.decl.body.clone() else {
                continue;
            };
            let module = self
                .module_by_name
                .get(&source.module)
                .copied()
                .unwrap_or(0);
            let ret = self.hir.functions[idx].ret.clone();
            let params = self.hir.functions[idx].params.clone();
            let span = source.decl.span;

            self.current_fn = Some(source.id);
            self.current_module = module;
            self.current_self = source.self_ty.clone();

            let mut checker = FnChecker::new(self, module, source.self_ty.clone(), ret, span);
            for param in &params {
                let storage = if param.mode.is_ref() {
                    hir::LocalStorage::Ref {
                        mutable: param.mode.is_mut(),
                    }
                } else {
                    hir::LocalStorage::Value
                };
                checker.declare(
                    &param.name,
                    param.ty.clone(),
                    param.mode.is_mut(),
                    storage,
                    param.span,
                );
            }
            let body = checker.check_block(&body);
            let locals = std::mem::take(&mut checker.ctx.locals);
            drop(checker);

            self.hir.functions[idx].locals = locals;
            self.hir.functions[idx].body = Some(body);
        }
        self.current_fn = None;
        self.current_self = None;
    }
}

impl<'a> FnChecker<'a> {
    fn new(
        a: &'a mut Analyzer,
        module: usize,
        self_ty: Option<hir::Ty>,
        ret: hir::Ty,
        fn_span: Span,
    ) -> Self {
        Self {
            a,
            ctx: FnCtx {
                locals: Vec::new(),
                scopes: vec![HashMap::new()],
                loop_depth: 0,
            },
            module,
            self_ty,
            ret,
            fn_span,
        }
    }

    // ------------------------------------------------------------- helpers

    fn error(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        self.a.error(code, span, message);
    }

    fn error_note(
        &mut self,
        code: &'static str,
        span: Span,
        message: impl Into<String>,
        note: impl Into<String>,
    ) {
        self.a.error_note(code, span, message, note);
    }

    fn fresh(&mut self) -> hir::Ty {
        self.a.infer.fresh()
    }

    fn resolve(&self, ty: &hir::Ty) -> hir::Ty {
        self.a.infer.resolve(ty)
    }

    fn display(&self, ty: &hir::Ty) -> String {
        self.a.ty_display(&self.resolve(ty))
    }

    fn unify_ty(&mut self, span: Span, expected: &hir::Ty, found: &hir::Ty) -> bool {
        if self.a.infer.unify(expected, found) {
            return true;
        }
        let expected = self.display(expected);
        let found = self.display(found);
        self.a.error(
            "E0300",
            span,
            format!("type mismatch: expected `{expected}`, found `{found}`"),
        );
        false
    }

    fn push_scope(&mut self) {
        self.ctx.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.ctx.scopes.pop();
    }

    fn declare(
        &mut self,
        name: &str,
        ty: hir::Ty,
        mutable: bool,
        storage: hir::LocalStorage,
        span: Span,
    ) -> hir::LocalId {
        if self
            .ctx
            .scopes
            .last()
            .map(|s| s.contains_key(name))
            .unwrap_or(false)
        {
            self.a.error(
                "E0301",
                span,
                format!("`{name}` is already defined in this scope"),
            );
        }
        let id = hir::LocalId(self.ctx.locals.len() as u32);
        self.ctx.locals.push(hir::Local {
            id,
            name: name.to_string(),
            ty,
            mutable,
            storage,
            span,
        });
        if let Some(scope) = self.ctx.scopes.last_mut() {
            scope.insert(name.to_string(), id);
        }
        id
    }

    fn lookup_local(&self, name: &str) -> Option<&hir::Local> {
        for scope in self.ctx.scopes.iter().rev() {
            if let Some(id) = scope.get(name) {
                return self.ctx.locals.get(id.0 as usize);
            }
        }
        None
    }

    fn check_block(&mut self, block: &ast::Block) -> hir::Block {
        self.push_scope();
        let mut stmts = Vec::new();
        for stmt in &block.stmts {
            let checked = self.check_stmt(stmt);
            stmts.push(checked);
        }
        self.pop_scope();
        hir::Block {
            stmts,
            span: block.span,
        }
    }

    fn action_block(&mut self, action: &ast::Action) -> hir::Block {
        match action {
            ast::Action::Block(block) => self.check_block(block),
            ast::Action::Stmt(stmt) => {
                self.push_scope();
                let checked = self.check_stmt(stmt);
                self.pop_scope();
                hir::Block {
                    stmts: vec![checked],
                    span: stmt.span,
                }
            }
        }
    }

    fn empty_block(&self, span: Span) -> hir::Block {
        hir::Block {
            stmts: Vec::new(),
            span,
        }
    }

    // ------------------------------------------------------------ statements

    fn check_stmt(&mut self, stmt: &ast::Stmt) -> hir::Stmt {
        use ast::StmtKind as K;
        let kind = match &stmt.kind {
            K::Var {
                mutable,
                name,
                ty,
                value,
            } => self.check_let(name, ty.as_ref(), value, *mutable, stmt.span),
            K::Const { name, ty, value } => {
                self.check_let(name, ty.as_ref(), value, false, stmt.span)
            }
            K::Write(expr) => {
                let checked = self.check_expr(expr);
                if self.resolve(&checked.ty) == hir::Ty::Void {
                    self.error("E0302", expr.span, "cannot write a `void` value");
                }
                hir::StmtKind::Write(checked)
            }
            K::If(chain) => self.check_if(chain),
            K::Match(m) => self.check_match(m),
            K::Loop(body) => {
                self.ctx.loop_depth += 1;
                let body = self.check_block(body);
                self.ctx.loop_depth -= 1;
                hir::StmtKind::Loop { body }
            }
            K::While { cond, body } => {
                let cond = self.check_expr_expected(cond, Some(&hir::Ty::Bool));
                self.ctx.loop_depth += 1;
                let body = self.check_block(body);
                self.ctx.loop_depth -= 1;
                hir::StmtKind::While { cond, body }
            }
            K::For {
                binding,
                iter,
                body,
            } => self.check_for(binding, iter, body, stmt.span),
            K::Break => {
                if self.ctx.loop_depth == 0 {
                    self.error("E0303", stmt.span, "`break` outside of a loop");
                }
                hir::StmtKind::Break
            }
            K::Continue => {
                if self.ctx.loop_depth == 0 {
                    self.error("E0304", stmt.span, "`continue` outside of a loop");
                }
                hir::StmtKind::Continue
            }
            K::Return(expr) => {
                let ret = self.ret.clone();
                let ret = self.resolve(&ret);
                match expr {
                    Some(expr) => {
                        if ret == hir::Ty::Void {
                            self.error(
                                "E0305",
                                stmt.span,
                                "cannot return a value from a function that returns `void`",
                            );
                            let checked = self.check_expr(expr);
                            hir::StmtKind::Return(Some(checked))
                        } else {
                            let checked = self.check_expr_expected(expr, Some(&ret));
                            hir::StmtKind::Return(Some(checked))
                        }
                    }
                    None => {
                        if ret != hir::Ty::Void {
                            self.error(
                                "E0306",
                                stmt.span,
                                format!(
                                    "`return` needs a value of type `{}`",
                                    self.display(&ret)
                                ),
                            );
                        }
                        hir::StmtKind::Return(None)
                    }
                }
            }
            K::Expr(expr) => {
                if let ast::ExprKind::Assign { op, target, value } = &expr.kind {
                    self.check_assign(*op, target, value, expr.span)
                } else {
                    hir::StmtKind::Expr(self.check_expr(expr))
                }
            }
            K::Block(block) => hir::StmtKind::Do(self.check_block(block)),
            K::Assert { cond, message } => {
                let cond = self.check_expr_expected(cond, Some(&hir::Ty::Bool));
                let message = message
                    .as_ref()
                    .map(|m| self.check_expr_expected(m, Some(&hir::Ty::Str)));
                hir::StmtKind::Assert { cond, message }
            }
            K::Panic(expr) => {
                let expr = self.check_expr_expected(expr, Some(&hir::Ty::Str));
                hir::StmtKind::Panic(expr)
            }
            K::Yield(expr) => {
                self.error_note(
                    "E0307",
                    stmt.span,
                    "generators are not supported",
                    "`yield` has no lowering in the native backend; use a function returning a value",
                );
                if let Some(expr) = expr {
                    let _ = self.check_expr(expr);
                }
                hir::StmtKind::Do(self.empty_block(stmt.span))
            }
            K::Try {
                body,
                catch,
                ensure,
            } => {
                let body = self.check_block(body);
                if let Some((name, catch_body)) = catch {
                    self.error_note(
                        "E0308",
                        stmt.span,
                        "`glitch` catch clauses are not supported by the native backend",
                        "use `Result`/`Option` and `try`-propagation instead",
                    );
                    let inner = self.check_block(catch_body);
                    let _ = (name, inner);
                }
                let ensure = ensure.as_ref().map(|b| self.check_block(b));
                match ensure {
                    Some(ensure) => hir::StmtKind::Ensure { body, ensure },
                    None => hir::StmtKind::Do(body),
                }
            }
        };
        hir::Stmt {
            kind,
            span: stmt.span,
        }
    }

    fn check_let(
        &mut self,
        name: &str,
        ty: Option<&ast::TypeExpr>,
        value: &ast::Expr,
        mutable: bool,
        span: Span,
    ) -> hir::StmtKind {
        let (declared, init) = if let Some(te) = ty {
            match self.a.resolve_type(self.module, te, self.self_ty.as_ref()) {
                Ok(ty) => {
                    let init = self.check_expr_expected(value, Some(&ty));
                    (ty, init)
                }
                Err(diag) => {
                    self.a.diagnostics.push(diag);
                    let init = self.check_expr(value);
                    (hir::Ty::Error, init)
                }
            }
        } else {
            let init = self.check_expr(value);
            let ty = init.ty.clone();
            (ty, init)
        };
        let ty = self.resolve(&declared);
        let local = self.declare(name, ty, mutable, hir::LocalStorage::Value, span);
        hir::StmtKind::Let { local, init }
    }

    fn check_if(&mut self, chain: &ast::IfChain) -> hir::StmtKind {
        let mut branches = Vec::new();
        for branch in &chain.branches {
            let cond = self.check_expr_expected(&branch.cond, Some(&hir::Ty::Bool));
            let body = self.action_block(&branch.body);
            branches.push((cond, body));
        }
        let else_branch = chain.else_branch.as_ref().map(|a| self.action_block(a));
        hir::StmtKind::If {
            branches,
            else_branch,
        }
    }

    fn check_for(
        &mut self,
        binding: &str,
        iter: &ast::ForIter,
        body: &ast::Block,
        span: Span,
    ) -> hir::StmtKind {
        self.push_scope();
        let kind = match iter {
            ast::ForIter::Range {
                start,
                end,
                inclusive,
                step,
            } => {
                let start = self.check_expr_expected(start, Some(&hir::Ty::Int));
                let end = self.check_expr_expected(end, Some(&hir::Ty::Int));
                let step = step
                    .as_ref()
                    .map(|s| self.check_expr_expected(s, Some(&hir::Ty::Int)));
                let local = self.declare(
                    binding,
                    hir::Ty::Int,
                    false,
                    hir::LocalStorage::Value,
                    span,
                );
                self.ctx.loop_depth += 1;
                let body = self.check_block(body);
                self.ctx.loop_depth -= 1;
                hir::StmtKind::ForRange {
                    local,
                    start,
                    end,
                    inclusive: *inclusive,
                    step,
                    body,
                }
            }
            ast::ForIter::Collection(iter) => {
                let iter = self.check_expr(iter);
                let iter_ty = self.resolve(&iter.ty);
                let (elem_ty, kind) = match &iter_ty {
                    hir::Ty::Array(inner) => ((**inner).clone(), hir::IterKind::Array),
                    hir::Ty::Str => (hir::Ty::Int, hir::IterKind::Str),
                    hir::Ty::Bytes => (hir::Ty::Int, hir::IterKind::Bytes),
                    hir::Ty::Error => (hir::Ty::Error, hir::IterKind::Array),
                    other => {
                        let name = self.display(other);
                        self.error(
                            "E0309",
                            span,
                            format!("cannot iterate over a value of type `{name}`"),
                        );
                        (hir::Ty::Error, hir::IterKind::Array)
                    }
                };
                let local = self.declare(
                    binding,
                    elem_ty.clone(),
                    false,
                    hir::LocalStorage::Value,
                    span,
                );
                self.ctx.loop_depth += 1;
                let body = self.check_block(body);
                self.ctx.loop_depth -= 1;
                hir::StmtKind::ForEach {
                    local,
                    iter,
                    elem_ty,
                    kind,
                    body,
                }
            }
        };
        self.pop_scope();
        kind
    }

    fn check_match(&mut self, m: &ast::MatchStmt) -> hir::StmtKind {
        let scrutinee = self.check_expr(&m.scrutinee);
        let mut arms = Vec::new();
        for arm in &m.arms {
            self.push_scope();
            let pattern = self.check_pattern(&arm.pattern, &scrutinee.ty.clone());
            let body = self.action_block(&arm.body);
            self.pop_scope();
            arms.push(hir::MatchArm {
                pattern,
                body,
                span: arm.span,
            });
        }
        hir::StmtKind::Match { scrutinee, arms }
    }

    fn check_assign(
        &mut self,
        op: ast::AssignOp,
        target: &ast::Expr,
        value: &ast::Expr,
        span: Span,
    ) -> hir::StmtKind {
        let Some(place) = self.check_place(target, true) else {
            let _ = self.check_expr(value);
            return hir::StmtKind::Do(self.empty_block(span));
        };
        let place_ty = place.ty(&self.ctx.locals);
        let value = self.check_expr_expected(value, Some(&place_ty));
        if let Some(bin) = op.binary() {
            let lt = self.resolve(&place_ty);
            let rt = self.resolve(&value.ty);
            if bin == ast::BinaryOp::Add && (lt == hir::Ty::Str || rt == hir::Ty::Str) {
                // String concatenation assignment is allowed.
            } else if !(is_numeric(&lt) && is_numeric(&rt)) {
                let lt_name = self.display(&lt);
                let rt_name = self.display(&rt);
                self.error(
                    "E0310",
                    span,
                    format!(
                        "operator `{}` cannot be applied to `{lt_name}` and `{rt_name}`",
                        op.as_str()
                    ),
                );
            }
        }
        hir::StmtKind::Assign {
            place,
            op: map_assign(op),
            value,
        }
    }

    // -------------------------------------------------------------- patterns

    fn check_pattern(&mut self, pattern: &ast::Pattern, expected: &hir::Ty) -> hir::Pattern {
        use ast::PatternKind as P;
        match &pattern.kind {
            P::Wildcard => hir::Pattern::Wildcard,
            P::Literal(lit) => match lit {
                ast::Literal::Int(v) => {
                    self.unify_ty(pattern.span, expected, &hir::Ty::Int);
                    hir::Pattern::Int(*v)
                }
                ast::Literal::Float(v) => {
                    self.unify_ty(pattern.span, expected, &hir::Ty::Float);
                    hir::Pattern::Float(*v)
                }
                ast::Literal::Bool(v) => {
                    self.unify_ty(pattern.span, expected, &hir::Ty::Bool);
                    hir::Pattern::Bool(*v)
                }
                ast::Literal::Str(v) => {
                    self.unify_ty(pattern.span, expected, &hir::Ty::Str);
                    hir::Pattern::Str(v.clone())
                }
                ast::Literal::Bytes(_) | ast::Literal::Null => {
                    self.error(
                        "E0311",
                        pattern.span,
                        "this literal cannot be used as a pattern",
                    );
                    hir::Pattern::Wildcard
                }
            },
            P::Binding(name) => {
                let ty = self.resolve(expected);
                let local = self.declare(
                    name,
                    ty.clone(),
                    false,
                    hir::LocalStorage::Value,
                    pattern.span,
                );
                hir::Pattern::Binding { local, ty }
            }
            P::Or(alternatives) => {
                let checked = alternatives
                    .iter()
                    .map(|p| self.check_pattern(p, expected))
                    .collect();
                hir::Pattern::Or(checked)
            }
            P::Enum { path, fields } => self.check_enum_pattern(path, fields, expected, pattern.span),
        }
    }

    fn check_enum_pattern(
        &mut self,
        path: &[String],
        fields: &[ast::Pattern],
        expected: &hir::Ty,
        span: Span,
    ) -> hir::Pattern {
        let expected = self.resolve(expected);
        let name = path.last().cloned().unwrap_or_default();
        let ctor = match (&expected, name.as_str()) {
            (hir::Ty::Option(_), "Some") => Some(hir::Ctor::OptionSome),
            (hir::Ty::Option(_), "None") => Some(hir::Ctor::OptionNone),
            (hir::Ty::Result(_, _), "Ok") => Some(hir::Ctor::ResultOk),
            (hir::Ty::Result(_, _), "Err") => Some(hir::Ctor::ResultErr),
            (hir::Ty::Enum(id), _) => self
                .a
                .hir
                .enums[id.0 as usize]
                .variants
                .iter()
                .position(|v| v.name == name)
                .map(|variant| hir::Ctor::User {
                    enum_id: *id,
                    variant: variant as u32,
                }),
            _ => None,
        };
        let Some(ctor) = ctor else {
            self.error(
                "E0312",
                span,
                format!("`{name}` is not a variant of `{}`", self.display(&expected)),
            );
            return hir::Pattern::Wildcard;
        };

        let field_tys: Vec<hir::Ty> = match ctor {
            hir::Ctor::OptionSome => match &expected {
                hir::Ty::Option(inner) => vec![(**inner).clone()],
                _ => Vec::new(),
            },
            hir::Ctor::ResultOk => match &expected {
                hir::Ty::Result(ok, _) => vec![(**ok).clone()],
                _ => Vec::new(),
            },
            hir::Ctor::ResultErr => match &expected {
                hir::Ty::Result(_, err) => vec![(**err).clone()],
                _ => Vec::new(),
            },
            hir::Ctor::OptionNone => Vec::new(),
            hir::Ctor::User { enum_id, variant } => self.a.hir.enums[enum_id.0 as usize].variants
                [variant as usize]
                .fields
                .iter()
                .map(|(_, ty)| ty.clone())
                .collect(),
        };

        if fields.len() != field_tys.len() {
            self.error(
                "E0313",
                span,
                format!(
                    "variant `{name}` has {} field(s), but the pattern binds {}",
                    field_tys.len(),
                    fields.len()
                ),
            );
        }

        let mut checked = Vec::new();
        for (i, pat) in fields.iter().enumerate() {
            let ty = field_tys.get(i).cloned().unwrap_or(hir::Ty::Error);
            checked.push(self.check_pattern(pat, &ty));
        }
        hir::Pattern::Enum {
            ctor,
            fields: checked,
        }
    }

    // ----------------------------------------------------------- expressions

    fn check_expr(&mut self, expr: &ast::Expr) -> hir::Expr {
        self.check_expr_inner(expr, None)
    }

    fn check_expr_expected(&mut self, expr: &ast::Expr, expected: Option<&hir::Ty>) -> hir::Expr {
        let checked = self.check_expr_inner(expr, expected);
        match expected {
            Some(target) => self.coerce_to(checked, target, expr.span),
            None => checked,
        }
    }

    fn coerce_to(&mut self, expr: hir::Expr, target: &hir::Ty, span: Span) -> hir::Expr {
        let target = self.resolve(target);
        let found = self.resolve(&expr.ty);
        if target == found || matches!(found, hir::Ty::Error | hir::Ty::Never) {
            return expr;
        }
        if matches!(target, hir::Ty::Error) {
            return expr;
        }
        if is_numeric(&target) && is_numeric(&found) {
            if target == found {
                return expr;
            }
            let converted = hir::Expr {
                kind: hir::ExprKind::Cast {
                    expr: Box::new(expr),
                },
                ty: target,
                span,
            };
            return converted;
        }
        self.unify_ty(span, &target, &found);
        expr
    }

    fn error_expr(&self, span: Span) -> hir::Expr {
        hir::Expr {
            kind: hir::ExprKind::Int(0),
            ty: hir::Ty::Error,
            span,
        }
    }

    fn check_expr_inner(&mut self, expr: &ast::Expr, expected: Option<&hir::Ty>) -> hir::Expr {
        use ast::ExprKind as E;
        match &expr.kind {
            E::Literal(lit) => match lit {
                ast::Literal::Int(v) => {
                    let want_float = expected
                        .map(|t| self.resolve(t) == hir::Ty::Float)
                        .unwrap_or(false);
                    if want_float {
                        hir::Expr {
                            kind: hir::ExprKind::Float(*v as f64),
                            ty: hir::Ty::Float,
                            span: expr.span,
                        }
                    } else {
                        hir::Expr {
                            kind: hir::ExprKind::Int(*v),
                            ty: hir::Ty::Int,
                            span: expr.span,
                        }
                    }
                }
                ast::Literal::Float(v) => hir::Expr {
                    kind: hir::ExprKind::Float(*v),
                    ty: hir::Ty::Float,
                    span: expr.span,
                },
                ast::Literal::Bool(v) => hir::Expr {
                    kind: hir::ExprKind::Bool(*v),
                    ty: hir::Ty::Bool,
                    span: expr.span,
                },
                ast::Literal::Str(v) => hir::Expr {
                    kind: hir::ExprKind::Str(v.clone()),
                    ty: hir::Ty::Str,
                    span: expr.span,
                },
                ast::Literal::Bytes(v) => hir::Expr {
                    kind: hir::ExprKind::Bytes(v.clone()),
                    ty: hir::Ty::Bytes,
                    span: expr.span,
                },
                ast::Literal::Null => {
                    let inner = self.fresh();
                    hir::Expr {
                        kind: hir::ExprKind::Ctor {
                            ctor: hir::Ctor::OptionNone,
                            fields: Vec::new(),
                        },
                        ty: hir::Ty::Option(Box::new(inner)),
                        span: expr.span,
                    }
                }
            },
            E::Ident(name) => self.check_ident(name, expr.span),
            E::Path(path) => self.check_path(path, expr.span),
            E::StartCall { callee, args } => self.check_start_call(callee, args, expr.span),
            E::BuiltinCall { name, args } => self.check_builtin(*name, args, expected, expr.span),
            E::Read { prompt } => {
                let prompt = prompt
                    .as_ref()
                    .map(|p| Box::new(self.check_expr_expected(p, Some(&hir::Ty::Str))));
                hir::Expr {
                    kind: hir::ExprKind::Read { prompt },
                    ty: hir::Ty::Str,
                    span: expr.span,
                }
            }
            E::Unary { op, expr: inner } => {
                let inner = self.check_expr(inner);
                let ty = match op {
                    ast::UnaryOp::Neg => {
                        let t = self.resolve(&inner.ty);
                        if !is_numeric(&t) {
                            self.error(
                                "E0314",
                                expr.span,
                                format!("cannot negate a value of type `{}`", self.display(&t)),
                            );
                            hir::Ty::Error
                        } else {
                            t
                        }
                    }
                    ast::UnaryOp::Not => {
                        self.unify_ty(expr.span, &hir::Ty::Bool, &inner.ty);
                        hir::Ty::Bool
                    }
                    ast::UnaryOp::BitNot => {
                        self.unify_ty(expr.span, &hir::Ty::Int, &inner.ty);
                        hir::Ty::Int
                    }
                };
                hir::Expr {
                    kind: hir::ExprKind::Unary {
                        op: match op {
                            ast::UnaryOp::Neg => hir::UnaryOp::Neg,
                            ast::UnaryOp::Not => hir::UnaryOp::Not,
                            ast::UnaryOp::BitNot => hir::UnaryOp::BitNot,
                        },
                        expr: Box::new(inner),
                    },
                    ty,
                    span: expr.span,
                }
            }
            E::Binary { op, lhs, rhs } => self.check_binary(*op, lhs, rhs, expr.span),
            E::Assign { .. } => {
                self.error_note(
                    "E0315",
                    expr.span,
                    "assignment is a statement, not an expression",
                    "write the assignment on its own line",
                );
                self.error_expr(expr.span)
            }
            E::Field { base, name } => {
                let base = self.check_expr(base);
                let base_ty = self.resolve(&base.ty);
                let (index, ty) = match &base_ty {
                    hir::Ty::Struct(id) => {
                        let def = &self.a.hir.structs[id.0 as usize];
                        match def.fields.iter().position(|f| &f.name == name) {
                            Some(index) => (index as u32, def.fields[index].ty.clone()),
                            None => {
                                let sname = def.name.clone();
                                self.error(
                                    "E0316",
                                    expr.span,
                                    format!("struct `{sname}` has no field named `{name}`"),
                                );
                                (0, hir::Ty::Error)
                            }
                        }
                    }
                    hir::Ty::Error => (0, hir::Ty::Error),
                    other => {
                        let name = self.display(other);
                        self.error(
                            "E0317",
                            expr.span,
                            format!("cannot access a field on a value of type `{name}`"),
                        );
                        (0, hir::Ty::Error)
                    }
                };
                hir::Expr {
                    kind: hir::ExprKind::Field {
                        base: Box::new(base),
                        index,
                    },
                    ty,
                    span: expr.span,
                }
            }
            E::Index { base, index } => {
                let base = self.check_expr(base);
                let index = self.check_expr_expected(index, Some(&hir::Ty::Int));
                let base_ty = self.resolve(&base.ty);
                let elem_ty = match &base_ty {
                    hir::Ty::Array(inner) => (**inner).clone(),
                    hir::Ty::Str | hir::Ty::Bytes => hir::Ty::Int,
                    hir::Ty::Error => hir::Ty::Error,
                    other => {
                        let name = self.display(other);
                        self.error(
                            "E0318",
                            expr.span,
                            format!("cannot index a value of type `{name}`"),
                        );
                        hir::Ty::Error
                    }
                };
                hir::Expr {
                    kind: hir::ExprKind::Index {
                        base: Box::new(base),
                        index: Box::new(index),
                        elem_ty: elem_ty.clone(),
                    },
                    ty: elem_ty,
                    span: expr.span,
                }
            }
            E::StructLit { path, fields } => self.check_struct_lit(path, fields, expr.span),
            E::ArrayLit(elems) => self.check_array_lit(elems, expected, expr.span),
            E::EnumCtor { path, args } => self.check_enum_ctor(path, args, expected, expr.span),
            E::Len(inner) => {
                let inner = self.check_expr(inner);
                let ty = self.resolve(&inner.ty);
                if !matches!(
                    ty,
                    hir::Ty::Array(_) | hir::Ty::Str | hir::Ty::Bytes | hir::Ty::Error
                ) {
                    self.error(
                        "E0319",
                        expr.span,
                        format!("`len` is not defined for `{}`", self.display(&ty)),
                    );
                }
                hir::Expr {
                    kind: hir::ExprKind::Len(Box::new(inner)),
                    ty: hir::Ty::Int,
                    span: expr.span,
                }
            }
            E::TypeOf(inner) => {
                let inner = self.check_expr(inner);
                let text = self.display(&inner.ty);
                hir::Expr {
                    kind: hir::ExprKind::Str(text),
                    ty: hir::Ty::Str,
                    span: expr.span,
                }
            }
            E::Cast { expr: inner, ty } => {
                let inner = self.check_expr(inner);
                match self.a.resolve_type(self.module, ty, self.self_ty.as_ref()) {
                    Ok(target) => hir::Expr {
                        kind: hir::ExprKind::Cast {
                            expr: Box::new(inner),
                        },
                        ty: target,
                        span: expr.span,
                    },
                    Err(diag) => {
                        self.a.diagnostics.push(diag);
                        self.error_expr(expr.span)
                    }
                }
            }
            E::Try(inner) => {
                let inner = self.check_expr(inner);
                let ty = match self.resolve(&inner.ty) {
                    hir::Ty::Option(t) | hir::Ty::Result(t, _) => (*t).clone(),
                    hir::Ty::Error => hir::Ty::Error,
                    other => {
                        let name = self.display(&other);
                        self.error(
                            "E0320",
                            expr.span,
                            format!("`try` requires an `Option` or `Result`, found `{name}`"),
                        );
                        hir::Ty::Error
                    }
                };
                hir::Expr {
                    kind: hir::ExprKind::Try(Box::new(inner)),
                    ty,
                    span: expr.span,
                }
            }
            E::Await(inner) => {
                let inner = self.check_expr(inner);
                let ty = inner.ty.clone();
                hir::Expr {
                    kind: hir::ExprKind::Await(Box::new(inner)),
                    ty,
                    span: expr.span,
                }
            }
        }
    }

    fn check_ident(&mut self, name: &str, span: Span) -> hir::Expr {
        if let Some(local) = self.lookup_local(name) {
            return hir::Expr {
                kind: hir::ExprKind::Local(local.id),
                ty: local.ty.clone(),
                span,
            };
        }
        match self.a.lookup_item(self.module, name) {
            Some(ItemRef::Const(id)) => match self.a.eval_const(id) {
                Ok((value, ty)) => hir::Expr {
                    kind: hir::ExprKind::Const(value),
                    ty,
                    span,
                },
                Err(diag) => {
                    self.a.diagnostics.push(diag);
                    self.error_expr(span)
                }
            },
            Some(ItemRef::Fn(id)) => {
                let sig = self.a.fn_sigs[id.0 as usize].clone().unwrap_or(FnSigData { params: Vec::new(), modes: Vec::new(), ret: hir::Ty::Void });
                if sig.params.is_empty() {
                    hir::Expr {
                        kind: hir::ExprKind::Call { func: id, args: Vec::new() },
                        ty: sig.ret,
                        span,
                    }
                } else {
                    self.error_note(
                        "E0321",
                        span,
                        format!("function `{name}` cannot be used as a value"),
                        "call it with arguments",
                    );
                    self.error_expr(span)
                }
            }
            Some(ItemRef::Struct(_) | ItemRef::Enum(_) | ItemRef::Trait(_)) => {
                self.error("E0322", span, format!("`{name}` is a type, not a value"));
                self.error_expr(span)
            }
            None => {
                self.error(
                    "E0323",
                    span,
                    format!("cannot find `{name}` in this scope"),
                );
                self.error_expr(span)
            }
        }
    }

    fn check_path(&mut self, path: &[String], span: Span) -> hir::Expr {
        // A path could name a constant or a unit enum variant.
        match self.a.resolve_item_path(self.module, path, span) {
            Ok((ItemRef::Const(id), _)) => {
                return match self.a.eval_const(id) {
                    Ok((value, ty)) => hir::Expr {
                        kind: hir::ExprKind::Const(value),
                        ty,
                        span,
                    },
                    Err(diag) => {
                        self.a.diagnostics.push(diag);
                        self.error_expr(span)
                    }
                };
            }
            Ok((ItemRef::Enum(id), _)) => {
                self.error(
                    "E0324",
                    span,
                    format!(
                        "enum `{}` must be followed by a variant name",
                        self.a.hir.enums[id.0 as usize].name
                    ),
                );
                return self.error_expr(span);
            }
            Ok(_) | Err(_) => {}
        }

        if let Some((ctor, field_tys)) = self.resolve_enum_path(path, span) {
            if !field_tys.is_empty() {
                self.error(
                    "E0325",
                    span,
                    "this enum variant has fields; use it as a constructor",
                );
                return self.error_expr(span);
            }
            return hir::Expr {
                kind: hir::ExprKind::Ctor {
                    ctor,
                    fields: Vec::new(),
                },
                ty: self.ctor_ty(ctor, &[]),
                span,
            };
        }

        self.error(
            "E0323",
            span,
            format!("cannot resolve `{}`", path.join("::")),
        );
        self.error_expr(span)
    }

    fn ctor_ty(&mut self, ctor: hir::Ctor, fields: &[hir::Expr]) -> hir::Ty {
        match ctor {
            hir::Ctor::OptionSome => hir::Ty::Option(Box::new(
                fields.first().map(|e| e.ty.clone()).unwrap_or(hir::Ty::Void),
            )),
            hir::Ctor::OptionNone => hir::Ty::Option(Box::new(hir::Ty::Void)),
            hir::Ctor::ResultOk => hir::Ty::Result(
                Box::new(fields.first().map(|e| e.ty.clone()).unwrap_or(hir::Ty::Void)),
                Box::new(hir::Ty::Void),
            ),
            hir::Ctor::ResultErr => hir::Ty::Result(
                Box::new(hir::Ty::Void),
                Box::new(fields.first().map(|e| e.ty.clone()).unwrap_or(hir::Ty::Void)),
            ),
            hir::Ctor::User { enum_id, .. } => hir::Ty::Enum(enum_id),
        }
    }

    fn resolve_enum_path(
        &self,
        path: &[String],
        span: Span,
    ) -> Option<(hir::Ctor, Vec<hir::Ty>)> {
        if path.len() < 2 {
            return None;
        }
        let variant = path.last()?.clone();
        let prefix = &path[..path.len() - 1];
        if prefix.len() == 1 && prefix[0] == "Option" {
            return match variant.as_str() {
                "Some" => Some((hir::Ctor::OptionSome, vec![hir::Ty::Void])),
                "None" => Some((hir::Ctor::OptionNone, Vec::new())),
                _ => None,
            };
        }
        if prefix.len() == 1 && prefix[0] == "Result" {
            return match variant.as_str() {
                "Ok" => Some((hir::Ctor::ResultOk, vec![hir::Ty::Void])),
                "Err" => Some((hir::Ctor::ResultErr, vec![hir::Ty::Void])),
                _ => None,
            };
        }
        let Ok((ItemRef::Enum(id), _)) = self.a.resolve_item_path(self.module, prefix, span) else {
            return None;
        };
        let def = &self.a.hir.enums[id.0 as usize];
        let vi = def.variants.iter().position(|v| v.name == variant)?;
        let fields = def.variants[vi]
            .fields
            .iter()
            .map(|(_, ty)| ty.clone())
            .collect();
        Some((
            hir::Ctor::User {
                enum_id: id,
                variant: vi as u32,
            },
            fields,
        ))
    }

    fn check_builtin(
        &mut self,
        name: ast::Builtin,
        args: &[ast::Expr],
        expected: Option<&hir::Ty>,
        span: Span,
    ) -> hir::Expr {
        use ast::Builtin as B;
        let expected = expected.map(|t| self.resolve(t));
        match name {
            B::Some => {
                if args.len() != 1 {
                    self.error("E0326", span, "`Some` takes exactly one value");
                    return self.error_expr(span);
                }
                let inner = match &expected {
                    Some(hir::Ty::Option(inner)) => Some((**inner).clone()),
                    _ => None,
                };
                let value = self.check_expr_expected(&args[0], inner.as_ref());
                let ty = hir::Ty::Option(Box::new(value.ty.clone()));
                hir::Expr {
                    kind: hir::ExprKind::Ctor {
                        ctor: hir::Ctor::OptionSome,
                        fields: vec![value],
                    },
                    ty,
                    span,
                }
            }
            B::None => {
                if !args.is_empty() {
                    self.error("E0327", span, "`None` does not take any values");
                }
                let inner = match &expected {
                    Some(hir::Ty::Option(inner)) => (**inner).clone(),
                    _ => self.fresh(),
                };
                hir::Expr {
                    kind: hir::ExprKind::Ctor {
                        ctor: hir::Ctor::OptionNone,
                        fields: Vec::new(),
                    },
                    ty: hir::Ty::Option(Box::new(inner)),
                    span,
                }
            }
            B::Ok => {
                if args.len() != 1 {
                    self.error("E0328", span, "`Ok` takes exactly one value");
                    return self.error_expr(span);
                }
                let (ok_expected, err_ty) = match &expected {
                    Some(hir::Ty::Result(ok, err)) => {
                        (Some((**ok).clone()), (**err).clone())
                    }
                    _ => (None, self.fresh()),
                };
                let value = self.check_expr_expected(&args[0], ok_expected.as_ref());
                let ty = hir::Ty::Result(Box::new(value.ty.clone()), Box::new(err_ty));
                hir::Expr {
                    kind: hir::ExprKind::Ctor {
                        ctor: hir::Ctor::ResultOk,
                        fields: vec![value],
                    },
                    ty,
                    span,
                }
            }
            B::Err => {
                if args.len() != 1 {
                    self.error("E0329", span, "`Err` takes exactly one value");
                    return self.error_expr(span);
                }
                let (ok_ty, err_expected) = match &expected {
                    Some(hir::Ty::Result(ok, err)) => {
                        ((**ok).clone(), Some((**err).clone()))
                    }
                    _ => (self.fresh(), None),
                };
                let value = self.check_expr_expected(&args[0], err_expected.as_ref());
                let ty = hir::Ty::Result(Box::new(ok_ty), Box::new(value.ty.clone()));
                hir::Expr {
                    kind: hir::ExprKind::Ctor {
                        ctor: hir::Ctor::ResultErr,
                        fields: vec![value],
                    },
                    ty,
                    span,
                }
            }
        }
    }

    fn check_binary(
        &mut self,
        op: ast::BinaryOp,
        lhs: &ast::Expr,
        rhs: &ast::Expr,
        span: Span,
    ) -> hir::Expr {
        use ast::BinaryOp as B;
        let lhs = self.check_expr(lhs);
        let rhs = self.check_expr(rhs);
        let lt = self.resolve(&lhs.ty);
        let rt = self.resolve(&rhs.ty);

        let build = |lhs: hir::Expr, rhs: hir::Expr, ty: hir::Ty| hir::Expr {
            kind: hir::ExprKind::Binary {
                op: map_binary(op),
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            },
            ty,
            span,
        };

        match op {
            B::Add if lt == hir::Ty::Str || rt == hir::Ty::Str => {
                return build(lhs, rhs, hir::Ty::Str);
            }
            B::And | B::Or => {
                self.unify_ty(span, &hir::Ty::Bool, &lhs.ty);
                self.unify_ty(span, &hir::Ty::Bool, &rhs.ty);
                return build(lhs, rhs, hir::Ty::Bool);
            }
            B::Eq | B::Ne => {
                if is_numeric(&lt) && is_numeric(&rt) {
                    let (lhs, rhs) = self.coerce_numeric_pair(lhs, rhs, span);
                    return build(lhs, rhs, hir::Ty::Bool);
                }
                let same = lt == rt
                    && matches!(
                        lt,
                        hir::Ty::Bool | hir::Ty::Str | hir::Ty::Bytes | hir::Ty::Error
                    );
                if !same {
                    self.unify_ty(span, &lt, &rt);
                }
                return build(lhs, rhs, hir::Ty::Bool);
            }
            B::Lt | B::Le | B::Gt | B::Ge => {
                if is_numeric(&lt) && is_numeric(&rt) {
                    let (lhs, rhs) = self.coerce_numeric_pair(lhs, rhs, span);
                    return build(lhs, rhs, hir::Ty::Bool);
                }
                if lt == hir::Ty::Str && rt == hir::Ty::Str {
                    return build(lhs, rhs, hir::Ty::Bool);
                }
                self.error(
                    "E0330",
                    span,
                    format!(
                        "operator `{}` cannot compare `{}` with `{}`",
                        op.as_str(),
                        self.display(&lt),
                        self.display(&rt)
                    ),
                );
                return build(lhs, rhs, hir::Ty::Error);
            }
            B::BitAnd | B::BitOr | B::BitXor => {
                self.unify_ty(span, &hir::Ty::Int, &lhs.ty);
                self.unify_ty(span, &hir::Ty::Int, &rhs.ty);
                return build(lhs, rhs, hir::Ty::Int);
            }
            B::Add | B::Sub | B::Mul | B::Div | B::Rem | B::Pow => {
                if is_numeric(&lt) && is_numeric(&rt) {
                    let (lhs, rhs) = self.coerce_numeric_pair(lhs, rhs, span);
                    let ty = self.resolve(&lhs.ty);
                    return build(lhs, rhs, ty);
                }
                self.error(
                    "E0331",
                    span,
                    format!(
                        "operator `{}` cannot be applied to `{}` and `{}`",
                        op.as_str(),
                        self.display(&lt),
                        self.display(&rt)
                    ),
                );
                return build(lhs, rhs, hir::Ty::Error);
            }
        }
    }

    fn coerce_numeric_pair(
        &mut self,
        lhs: hir::Expr,
        rhs: hir::Expr,
        span: Span,
    ) -> (hir::Expr, hir::Expr) {
        let lt = self.resolve(&lhs.ty);
        let rt = self.resolve(&rhs.ty);
        let target = if lt == hir::Ty::Float || rt == hir::Ty::Float {
            hir::Ty::Float
        } else if lt == hir::Ty::Error || rt == hir::Ty::Error {
            hir::Ty::Error
        } else {
            hir::Ty::Int
        };
        if target == hir::Ty::Error {
            return (lhs, rhs);
        }
        (self.coerce_to(lhs, &target, span), self.coerce_to(rhs, &target, span))
    }

    fn check_struct_lit(
        &mut self,
        path: &[String],
        fields: &[(String, ast::Expr)],
        span: Span,
    ) -> hir::Expr {
        let Ok((ItemRef::Struct(id), _)) = self.a.resolve_item_path(self.module, path, span) else {
            self.error(
                "E0332",
                span,
                format!("`{}` does not name a struct", path.join("::")),
            );
            return self.error_expr(span);
        };
        let def = self.a.hir.structs[id.0 as usize].clone();
        let mut provided: HashMap<&str, &ast::Expr> = HashMap::new();
        for (name, value) in fields {
            if provided.insert(name.as_str(), value).is_some() {
                self.error(
                    "E0333",
                    span,
                    format!("field `{name}` is initialized more than once"),
                );
            }
        }
        let mut checked = Vec::new();
        for field in &def.fields {
            let default_expr = self
                .a
                .struct_decls
                .get(id.0 as usize)
                .and_then(|d| d.as_ref())
                .and_then(|d| d.fields.iter().find(|f| f.name == field.name))
                .and_then(|f| f.default.as_ref())
                .cloned();
            let value = if let Some(expr) = provided.remove(field.name.as_str()) {
                self.check_expr_expected(expr, Some(&field.ty))
            } else if let Some(default) = default_expr {
                self.check_expr_expected(&default, Some(&field.ty))
            } else {
                self.error(
                    "E0334",
                    span,
                    format!(
                        "missing field `{}` in initializer for `{}`",
                        field.name, def.name
                    ),
                );
                self.error_expr(span)
            };
            checked.push(value);
        }
        for (name, expr) in fields {
            if !def.fields.iter().any(|f| &f.name == name) {
                self.error(
                    "E0335",
                    expr.span,
                    format!("struct `{}` has no field named `{name}`", def.name),
                );
            }
        }
        hir::Expr {
            kind: hir::ExprKind::Struct { def: id, fields: checked },
            ty: hir::Ty::Struct(id),
            span,
        }
    }

    fn check_array_lit(
        &mut self,
        elems: &[ast::Expr],
        expected: Option<&hir::Ty>,
        span: Span,
    ) -> hir::Expr {
        let expected_elem = expected.and_then(|t| match self.resolve(t) {
            hir::Ty::Array(inner) => Some((*inner).clone()),
            _ => None,
        });
        let elem_ty = expected_elem.unwrap_or_else(|| {
            elems
                .first()
                .map(|_| self.fresh())
                .unwrap_or_else(|| hir::Ty::Void)
        });
        let mut checked = Vec::new();
        for elem in elems {
            checked.push(self.check_expr_expected(elem, Some(&elem_ty)));
        }
        hir::Expr {
            kind: hir::ExprKind::Array {
                elems: checked,
                elem_ty: elem_ty.clone(),
            },
            ty: hir::Ty::Array(Box::new(elem_ty)),
            span,
        }
    }

    fn check_enum_ctor(
        &mut self,
        path: &[String],
        args: &[ast::Expr],
        expected: Option<&hir::Ty>,
        span: Span,
    ) -> hir::Expr {
        let Some((ctor, field_tys)) = self.resolve_enum_path(path, span) else {
            self.error(
                "E0336",
                span,
                format!("`{}` does not name an enum variant", path.join("::")),
            );
            return self.error_expr(span);
        };
        let expected = expected.map(|t| self.resolve(t));
        let field_tys = self.refine_builtin_fields(ctor, field_tys, expected.as_ref());
        if args.len() != field_tys.len() {
            self.error(
                "E0337",
                span,
                format!(
                    "variant expects {} field(s), but {} were supplied",
                    field_tys.len(),
                    args.len()
                ),
            );
        }
        let mut fields = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let ty = field_tys.get(i).cloned().unwrap_or(hir::Ty::Error);
            fields.push(self.check_expr_expected(arg, Some(&ty)));
        }
        let ty = self.ctor_ty_for(ctor, &fields, expected.as_ref());
        hir::Expr {
            kind: hir::ExprKind::Ctor { ctor, fields },
            ty,
            span,
        }
    }

    fn refine_builtin_fields(
        &self,
        ctor: hir::Ctor,
        mut field_tys: Vec<hir::Ty>,
        expected: Option<&hir::Ty>,
    ) -> Vec<hir::Ty> {
        if let Some(expected) = expected {
            match (ctor, expected) {
                (hir::Ctor::OptionSome, hir::Ty::Option(inner)) if !field_tys.is_empty() => {
                    field_tys[0] = (**inner).clone();
                }
                (hir::Ctor::ResultOk, hir::Ty::Result(ok, _)) if !field_tys.is_empty() => {
                    field_tys[0] = (**ok).clone();
                }
                (hir::Ctor::ResultErr, hir::Ty::Result(_, err)) if !field_tys.is_empty() => {
                    field_tys[0] = (**err).clone();
                }
                _ => {}
            }
        }
        field_tys
    }

    fn ctor_ty_for(
        &self,
        ctor: hir::Ctor,
        fields: &[hir::Expr],
        expected: Option<&hir::Ty>,
    ) -> hir::Ty {
        match ctor {
            hir::Ctor::OptionSome => {
                let inner = fields
                    .first()
                    .map(|e| e.ty.clone())
                    .unwrap_or(hir::Ty::Void);
                hir::Ty::Option(Box::new(inner))
            }
            hir::Ctor::OptionNone => {
                if let Some(hir::Ty::Option(inner)) = expected {
                    hir::Ty::Option(inner.clone())
                } else {
                    hir::Ty::Option(Box::new(hir::Ty::Void))
                }
            }
            hir::Ctor::ResultOk => {
                let ok = fields
                    .first()
                    .map(|e| e.ty.clone())
                    .unwrap_or(hir::Ty::Void);
                let err = match expected {
                    Some(hir::Ty::Result(_, err)) => (**err).clone(),
                    _ => hir::Ty::Void,
                };
                hir::Ty::Result(Box::new(ok), Box::new(err))
            }
            hir::Ctor::ResultErr => {
                let err = fields
                    .first()
                    .map(|e| e.ty.clone())
                    .unwrap_or(hir::Ty::Void);
                let ok = match expected {
                    Some(hir::Ty::Result(ok, _)) => (**ok).clone(),
                    _ => hir::Ty::Void,
                };
                hir::Ty::Result(Box::new(ok), Box::new(err))
            }
            hir::Ctor::User { enum_id, .. } => hir::Ty::Enum(enum_id),
        }
    }

    fn check_start_call(
        &mut self,
        callee: &ast::Callee,
        args: &[ast::CallArg],
        span: Span,
    ) -> hir::Expr {
        match callee {
            ast::Callee::Name(path) => {
                let Ok((ItemRef::Fn(id), _)) = self.a.resolve_item_path(self.module, path, span)
                else {
                    self.error(
                        "E0338",
                        span,
                        format!("`{}` is not a function", path.join("::")),
                    );
                    for arg in args {
                        let _ = self.check_expr(&arg.expr);
                    }
                    return self.error_expr(span);
                };
                let sig = self.a.fn_sigs[id.0 as usize].clone().unwrap_or(FnSigData {
                    params: Vec::new(),
                    modes: Vec::new(),
                    ret: hir::Ty::Void,
                });
                let checked = self.check_args(args, &sig, span);
                hir::Expr {
                    kind: hir::ExprKind::Call {
                        func: id,
                        args: checked,
                    },
                    ty: sig.ret,
                    span,
                }
            }
            ast::Callee::Method { base, name } => {
                let base_expr = self.check_expr(base);
                let base_ty = self.resolve(&base_expr.ty);
                let struct_id = match base_ty {
                    hir::Ty::Struct(id) => id,
                    hir::Ty::Error => return self.error_expr(span),
                    other => {
                        let name = self.display(&other);
                        self.error(
                            "E0339",
                            span,
                            format!("cannot call a method on a value of type `{name}`"),
                        );
                        return self.error_expr(span);
                    }
                };
                let Some(id) = self.a.methods.get(&(struct_id, name.clone())).copied() else {
                    let sname = self.a.hir.structs[struct_id.0 as usize].name.clone();
                    self.error(
                        "E0340",
                        span,
                        format!("struct `{sname}` has no method named `{name}`"),
                    );
                    return self.error_expr(span);
                };
                let sig = self.a.fn_sigs[id.0 as usize].clone().unwrap_or(FnSigData {
                    params: Vec::new(),
                    modes: Vec::new(),
                    ret: hir::Ty::Void,
                });
                if sig.params.is_empty() {
                    self.error("E0341", span, "method has no `self` parameter");
                    return self.error_expr(span);
                }
                let self_mode = sig.modes[0];
                self.unify_ty(span, &sig.params[0], &base_expr.ty);
                let place = if self_mode.is_ref() {
                    self.check_place(base, self_mode.is_mut())
                } else {
                    None
                };
                let mut checked = vec![hir::Arg {
                    expr: base_expr,
                    place,
                    mode: self_mode,
                }];
                let rest = self.check_args(
                    args,
                    &FnSigData {
                        params: sig.params[1..].to_vec(),
                        modes: sig.modes[1..].to_vec(),
                        ret: sig.ret.clone(),
                    },
                    span,
                );
                checked.extend(rest);
                hir::Expr {
                    kind: hir::ExprKind::Call {
                        func: id,
                        args: checked,
                    },
                    ty: sig.ret,
                    span,
                }
            }
        }
    }

    fn check_args(
        &mut self,
        args: &[ast::CallArg],
        sig: &FnSigData,
        span: Span,
    ) -> Vec<hir::Arg> {
        if args.len() != sig.params.len() {
            self.error(
                "E0342",
                span,
                format!(
                    "expected {} argument(s), found {}",
                    sig.params.len(),
                    args.len()
                ),
            );
        }
        let mut checked = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let (ty, mode) = match (sig.params.get(i), sig.modes.get(i)) {
                (Some(ty), Some(mode)) => (ty.clone(), *mode),
                _ => (hir::Ty::Error, hir::ParamMode::Value),
            };
            if let Some(explicit) = arg.mode {
                let requested = match explicit {
                    ast::ParamMode::Value | ast::ParamMode::Own => hir::ParamMode::Value,
                    ast::ParamMode::Ref => hir::ParamMode::Ref,
                    ast::ParamMode::Mut => hir::ParamMode::Mut,
                };
                if requested != mode {
                    self.error(
                        "E0343",
                        arg.span,
                        "the argument's passing mode does not match the parameter",
                    );
                }
            }
            let mut place = None;
            if mode.is_ref() {
                place = self.check_place(&arg.expr, mode.is_mut());
                if place.is_none() {
                    self.error(
                        "E0344",
                        arg.span,
                        "this argument must be a variable, field, or index for a reference parameter",
                    );
                }
                let expr = self.check_expr(&arg.expr);
                self.unify_ty(arg.span, &ty, &expr.ty);
                checked.push(hir::Arg { expr, place, mode });
            } else {
                let expr = self.check_expr_expected(&arg.expr, Some(&ty));
                checked.push(hir::Arg {
                    expr,
                    place,
                    mode,
                });
            }
        }
        checked
    }

    fn check_place(&mut self, expr: &ast::Expr, require_mut: bool) -> Option<hir::Place> {
        use ast::ExprKind as E;
        let place = match &expr.kind {
            E::Ident(name) => match self.lookup_local(name) {
                Some(local) => hir::Place::Local(local.id),
                None => {
                    self.error(
                        "E0345",
                        expr.span,
                        format!("cannot assign to `{name}`: not a local variable"),
                    );
                    return None;
                }
            },
            E::Field { base, name } => {
                let base_place = self.check_place(base, require_mut)?;
                let base_ty = base_place.ty(&self.ctx.locals);
                let base_ty = self.resolve(&base_ty);
                match base_ty {
                    hir::Ty::Struct(id) => {
                        let def = &self.a.hir.structs[id.0 as usize];
                        match def.fields.iter().position(|f| &f.name == name) {
                            Some(index) => hir::Place::Field {
                                base: Box::new(base_place),
                                index: index as u32,
                                ty: def.fields[index].ty.clone(),
                            },
                            None => {
                                let sname = def.name.clone();
                                self.error(
                                    "E0316",
                                    expr.span,
                                    format!("struct `{sname}` has no field named `{name}`"),
                                );
                                return None;
                            }
                        }
                    }
                    _ => {
                        self.error(
                            "E0346",
                            expr.span,
                            "field assignment requires a struct value",
                        );
                        return None;
                    }
                }
            }
            E::Index { base, index } => {
                let base_place = self.check_place(base, require_mut)?;
                let base_ty = base_place.ty(&self.ctx.locals);
                let base_ty = self.resolve(&base_ty);
                let elem_ty = match base_ty {
                    hir::Ty::Array(inner) => (*inner).clone(),
                    _ => {
                        self.error(
                            "E0347",
                            expr.span,
                            "index assignment requires an array value",
                        );
                        return None;
                    }
                };
                let index = self.check_expr_expected(index, Some(&hir::Ty::Int));
                hir::Place::Index {
                    base: Box::new(base_place),
                    index,
                    elem_ty,
                }
            }
            _ => {
                self.error("E0348", expr.span, "invalid assignment target");
                return None;
            }
        };

        if require_mut {
            let root = place.root_local();
            let local = &self.ctx.locals[root.0 as usize];
            let mutable = local.mutable
                || matches!(local.storage, hir::LocalStorage::Ref { mutable: true });
            if !mutable {
                self.error_note(
                    "E0349",
                    expr.span,
                    format!("cannot assign to immutable binding `{}`", local.name),
                    "declare it with `var`, or accept it as `mut`",
                );
            }
        }
        Some(place)
    }
}

fn is_numeric(ty: &hir::Ty) -> bool {
    matches!(ty, hir::Ty::Int | hir::Ty::Float)
}

fn map_assign(op: ast::AssignOp) -> hir::AssignOp {
    use ast::AssignOp as A;
    match op {
        A::Assign => hir::AssignOp::Assign,
        A::Add => hir::AssignOp::Add,
        A::Sub => hir::AssignOp::Sub,
        A::Mul => hir::AssignOp::Mul,
        A::Div => hir::AssignOp::Div,
        A::Rem => hir::AssignOp::Rem,
    }
}

fn map_binary(op: ast::BinaryOp) -> hir::BinaryOp {
    use ast::BinaryOp as B;
    match op {
        B::Add => hir::BinaryOp::Add,
        B::Sub => hir::BinaryOp::Sub,
        B::Mul => hir::BinaryOp::Mul,
        B::Div => hir::BinaryOp::Div,
        B::Rem => hir::BinaryOp::Rem,
        B::Pow => hir::BinaryOp::Pow,
        B::Eq => hir::BinaryOp::Eq,
        B::Ne => hir::BinaryOp::Ne,
        B::Lt => hir::BinaryOp::Lt,
        B::Le => hir::BinaryOp::Le,
        B::Gt => hir::BinaryOp::Gt,
        B::Ge => hir::BinaryOp::Ge,
        B::And => hir::BinaryOp::And,
        B::Or => hir::BinaryOp::Or,
        B::BitAnd => hir::BinaryOp::BitAnd,
        B::BitOr => hir::BinaryOp::BitOr,
        B::BitXor => hir::BinaryOp::BitXor,
    }
}
