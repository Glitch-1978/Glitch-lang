//! Final type substitution: remove inference variables before the LLVM backend
//! sees the program.

use glitch_diag::Span;
use glitch_hir as hir;

use crate::Analyzer;

impl Analyzer {
    pub(crate) fn finalize(&mut self) {
        for idx in 0..self.hir.functions.len() {
            let mut function = self.hir.functions[idx].clone();
            for param in &mut function.params {
                param.ty = self.finalize_ty(&param.ty, param.span);
            }
            function.ret = self.finalize_ty(&function.ret, function.span);
            for local in &mut function.locals {
                local.ty = self.finalize_ty(&local.ty, local.span);
            }
            if let Some(body) = &mut function.body {
                self.finalize_block(body);
            }
            self.hir.functions[idx] = function;
        }

        for idx in 0..self.hir.consts.len() {
            let span = self.hir.consts[idx].span;
            let ty = self.hir.consts[idx].ty.clone();
            self.hir.consts[idx].ty = self.finalize_ty(&ty, span);
        }

        if let Some(entry) = self.hir.entry {
            let ret = self.hir.functions[entry.0 as usize].ret.clone();
            self.hir.entry = Some(entry);
            let _ = ret;
        }
    }

    fn finalize_ty(&mut self, ty: &hir::Ty, span: Span) -> hir::Ty {
        let resolved = self.infer.resolve(ty);
        let result = match resolved {
            hir::Ty::Var(id) => {
                self.error(
                    "E0350",
                    span,
                    format!("cannot infer the type of this expression (unresolved `?{id}`)"),
                );
                hir::Ty::Error
            }
            hir::Ty::Array(inner) => {
                hir::Ty::Array(Box::new(self.finalize_ty(&inner, span)))
            }
            hir::Ty::Option(inner) => {
                hir::Ty::Option(Box::new(self.finalize_ty(&inner, span)))
            }
            hir::Ty::Result(ok, err) => hir::Ty::Result(
                Box::new(self.finalize_ty(&ok, span)),
                Box::new(self.finalize_ty(&err, span)),
            ),
            hir::Ty::Tuple(items) => {
                hir::Ty::Tuple(items.iter().map(|t| self.finalize_ty(t, span)).collect())
            }
            other => other,
        };
        result
    }

    fn finalize_block(&mut self, block: &mut hir::Block) {
        for stmt in &mut block.stmts {
            self.finalize_stmt(stmt);
        }
    }

    fn finalize_stmt(&mut self, stmt: &mut hir::Stmt) {
        let span = stmt.span;
        match &mut stmt.kind {
            hir::StmtKind::Let { init, .. } => self.finalize_expr(init),
            hir::StmtKind::Assign { place, value, .. } => {
                self.finalize_place(place);
                self.finalize_expr(value);
            }
            hir::StmtKind::Write(expr) | hir::StmtKind::Panic(expr) => self.finalize_expr(expr),
            hir::StmtKind::If {
                branches,
                else_branch,
            } => {
                for (cond, body) in branches {
                    self.finalize_expr(cond);
                    self.finalize_block(body);
                }
                if let Some(body) = else_branch {
                    self.finalize_block(body);
                }
            }
            hir::StmtKind::Match { scrutinee, arms } => {
                self.finalize_expr(scrutinee);
                for arm in arms {
                    self.finalize_pattern(&mut arm.pattern);
                    self.finalize_block(&mut arm.body);
                }
            }
            hir::StmtKind::Loop { body } => self.finalize_block(body),
            hir::StmtKind::While { cond, body } => {
                self.finalize_expr(cond);
                self.finalize_block(body);
            }
            hir::StmtKind::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                self.finalize_expr(start);
                self.finalize_expr(end);
                if let Some(step) = step {
                    self.finalize_expr(step);
                }
                self.finalize_block(body);
            }
            hir::StmtKind::ForEach {
                iter,
                elem_ty,
                body,
                ..
            } => {
                self.finalize_expr(iter);
                *elem_ty = self.finalize_ty(elem_ty, span);
                self.finalize_block(body);
            }
            hir::StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    self.finalize_expr(expr);
                }
            }
            hir::StmtKind::Expr(expr) => self.finalize_expr(expr),
            hir::StmtKind::Assert { cond, message } => {
                self.finalize_expr(cond);
                if let Some(message) = message {
                    self.finalize_expr(message);
                }
            }
            hir::StmtKind::Ensure { body, ensure } => {
                self.finalize_block(body);
                self.finalize_block(ensure);
            }
            hir::StmtKind::Do(body) => self.finalize_block(body),
            hir::StmtKind::Break | hir::StmtKind::Continue => {}
        }
    }

    fn finalize_place(&mut self, place: &mut hir::Place) {
        match place {
            hir::Place::Local(_) => {}
            hir::Place::Field { base, ty, .. } => {
                self.finalize_place(base);
                let span = Span::empty(0, 0);
                *ty = self.finalize_ty(ty, span);
            }
            hir::Place::Index {
                base,
                index,
                elem_ty,
            } => {
                self.finalize_place(base);
                self.finalize_expr(index);
                let span = index.span;
                *elem_ty = self.finalize_ty(elem_ty, span);
            }
        }
    }

    fn finalize_pattern(&mut self, pattern: &mut hir::Pattern) {
        match pattern {
            hir::Pattern::Binding { ty, .. } => {
                let span = Span::empty(0, 0);
                *ty = self.finalize_ty(ty, span);
            }
            hir::Pattern::Enum { fields, .. } => {
                for field in fields {
                    self.finalize_pattern(field);
                }
            }
            hir::Pattern::Or(items) => {
                for item in items {
                    self.finalize_pattern(item);
                }
            }
            _ => {}
        }
    }

    fn finalize_expr(&mut self, expr: &mut hir::Expr) {
        match &mut expr.kind {
            hir::ExprKind::Call { args, .. } => {
                for arg in args {
                    self.finalize_expr(&mut arg.expr);
                    if let Some(place) = &mut arg.place {
                        self.finalize_place(place);
                    }
                }
            }
            hir::ExprKind::Ctor { fields, .. } | hir::ExprKind::Struct { fields, .. } => {
                for field in fields {
                    self.finalize_expr(field);
                }
            }
            hir::ExprKind::Array { elems, elem_ty } => {
                for elem in elems {
                    self.finalize_expr(elem);
                }
                let span = expr.span;
                *elem_ty = self.finalize_ty(elem_ty, span);
            }
            hir::ExprKind::Binary { lhs, rhs, .. } => {
                self.finalize_expr(lhs);
                self.finalize_expr(rhs);
            }
            hir::ExprKind::Unary { expr: inner, .. }
            | hir::ExprKind::Len(inner)
            | hir::ExprKind::TypeOf(inner)
            | hir::ExprKind::Cast { expr: inner }
            | hir::ExprKind::Try(inner)
            | hir::ExprKind::Await(inner) => self.finalize_expr(inner),
            hir::ExprKind::Field { base, .. } => self.finalize_expr(base),
            hir::ExprKind::Index {
                base,
                index,
                elem_ty,
            } => {
                self.finalize_expr(base);
                self.finalize_expr(index);
                let span = expr.span;
                *elem_ty = self.finalize_ty(elem_ty, span);
            }
            hir::ExprKind::Read { prompt } => {
                if let Some(prompt) = prompt {
                    self.finalize_expr(prompt);
                }
            }
            hir::ExprKind::Int(_)
            | hir::ExprKind::Float(_)
            | hir::ExprKind::Bool(_)
            | hir::ExprKind::Str(_)
            | hir::ExprKind::Bytes(_)
            | hir::ExprKind::Local(_)
            | hir::ExprKind::Const(_) => {}
        }
        let span = expr.span;
        expr.ty = self.finalize_ty(&expr.ty, span);
    }
}
