//! Compile-time evaluation for module-level `const` items.

use glitch_ast as ast;
use glitch_diag::Diagnostic;
use glitch_hir as hir;

use crate::Analyzer;

impl Analyzer {
    pub(crate) fn eval_module_consts(&mut self) {
        for idx in 0..self.hir.consts.len() {
            let id = hir::ConstId(idx as u32);
            if self.const_cache[idx].is_some() {
                continue;
            }
            if let Err(diag) = self.eval_const(id) {
                self.diagnostics.push(diag);
            }
        }
    }

    pub(crate) fn eval_const(
        &mut self,
        id: hir::ConstId,
    ) -> Result<(hir::ConstValue, hir::Ty), Diagnostic> {
        if let Some(cached) = &self.const_cache[id.0 as usize] {
            return Ok(cached.clone());
        }
        let Some(source) = self.const_sources[id.0 as usize].clone() else {
            return Err(Diagnostic::error(
                "E0240",
                "internal error: missing const source",
            ));
        };
        if !self.const_visiting.insert(id) {
            return Err(Diagnostic::error(
                "E0241",
                format!("constant `{}` depends on itself", source.decl.name),
            )
            .with_span(source.decl.span));
        }

        let module_idx = self
            .module_by_name
            .get(&source.module)
            .copied()
            .unwrap_or(0);
        let result = self.eval_const_expr(module_idx, &source.decl.value);
        self.const_visiting.remove(&id);
        let (value, ty) = result?;

        let ty = if let Some(te) = &source.decl.ty {
            let declared = self.resolve_type(module_idx, te, None)?;
            if !const_compatible(&declared, &ty) {
                return Err(Diagnostic::error(
                    "E0242",
                    format!(
                        "constant `{}` is declared as `{}` but its value has type `{}`",
                        source.decl.name,
                        self.ty_display(&declared),
                        self.ty_display(&ty)
                    ),
                )
                .with_span(source.decl.span));
            }
            declared
        } else {
            ty
        };

        if !matches!(
            ty,
            hir::Ty::Int | hir::Ty::Float | hir::Ty::Bool | hir::Ty::Str | hir::Ty::Bytes
        ) {
            return Err(Diagnostic::error(
                "E0243",
                format!(
                    "constant `{}` has type `{}`; only scalar and string constants are supported",
                    source.decl.name,
                    self.ty_display(&ty)
                ),
            )
            .with_span(source.decl.span)
            .with_note("use a `var` or `const` binding inside a function for aggregate values"));
        }

        let idx = id.0 as usize;
        self.hir.consts[idx].ty = ty.clone();
        self.hir.consts[idx].value = value.clone();
        self.const_cache[idx] = Some((value.clone(), ty.clone()));
        Ok((value, ty))
    }

    fn eval_const_expr(
        &mut self,
        module_idx: usize,
        expr: &ast::Expr,
    ) -> Result<(hir::ConstValue, hir::Ty), Diagnostic> {
        use ast::ExprKind;
        match &expr.kind {
            ExprKind::Literal(lit) => Ok(match lit {
                ast::Literal::Int(v) => (hir::ConstValue::Int(*v), hir::Ty::Int),
                ast::Literal::Float(v) => (hir::ConstValue::Float(*v), hir::Ty::Float),
                ast::Literal::Bool(v) => (hir::ConstValue::Bool(*v), hir::Ty::Bool),
                ast::Literal::Str(v) => (hir::ConstValue::Str(v.clone()), hir::Ty::Str),
                ast::Literal::Bytes(v) => (hir::ConstValue::Bytes(v.clone()), hir::Ty::Bytes),
                ast::Literal::Null => {
                    return Err(Diagnostic::error(
                        "E0244",
                        "`null` is not a constant value",
                    )
                    .with_span(expr.span))
                }
            }),
            ExprKind::Ident(name) => {
                let item = self.lookup_item(module_idx, name).ok_or_else(|| {
                    Diagnostic::error("E0245", format!("cannot find constant `{name}`"))
                        .with_span(expr.span)
                })?;
                self.eval_const_item(item, expr.span)
            }
            ExprKind::Path(path) => {
                let (item, _) = self.resolve_item_path(module_idx, path, expr.span)?;
                self.eval_const_item(item, expr.span)
            }
            ExprKind::Unary { op, expr: inner } => {
                let (value, ty) = self.eval_const_expr(module_idx, inner)?;
                match (op, value) {
                    (ast::UnaryOp::Neg, hir::ConstValue::Int(v)) if ty == hir::Ty::Int => {
                        Ok((hir::ConstValue::Int(v.wrapping_neg()), hir::Ty::Int))
                    }
                    (ast::UnaryOp::Neg, hir::ConstValue::Float(v)) if ty == hir::Ty::Float => {
                        Ok((hir::ConstValue::Float(-v), hir::Ty::Float))
                    }
                    (ast::UnaryOp::Not, hir::ConstValue::Bool(v)) if ty == hir::Ty::Bool => {
                        Ok((hir::ConstValue::Bool(!v), hir::Ty::Bool))
                    }
                    (ast::UnaryOp::BitNot, hir::ConstValue::Int(v)) if ty == hir::Ty::Int => {
                        Ok((hir::ConstValue::Int(!v), hir::Ty::Int))
                    }
                    _ => Err(Diagnostic::error(
                        "E0246",
                        "invalid unary operation in a constant expression",
                    )
                    .with_span(expr.span)),
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let (lv, lt) = self.eval_const_expr(module_idx, lhs)?;
                let (rv, rt) = self.eval_const_expr(module_idx, rhs)?;
                eval_const_binary(*op, lv, lt, rv, rt, expr.span)
            }
            ExprKind::Len(inner) => {
                let (value, ty) = self.eval_const_expr(module_idx, inner)?;
                match value {
                    hir::ConstValue::Str(s) if ty == hir::Ty::Str => {
                        Ok((hir::ConstValue::Int(s.chars().count() as i64), hir::Ty::Int))
                    }
                    hir::ConstValue::Bytes(b) if ty == hir::Ty::Bytes => {
                        Ok((hir::ConstValue::Int(b.len() as i64), hir::Ty::Int))
                    }
                    _ => Err(Diagnostic::error(
                        "E0247",
                        "`len` in a constant expression requires a string or bytes value",
                    )
                    .with_span(expr.span)),
                }
            }
            ExprKind::TypeOf(inner) => {
                let (_, ty) = self.eval_const_expr(module_idx, inner)?;
                Ok((
                    hir::ConstValue::Str(self.ty_display(&ty)),
                    hir::Ty::Str,
                ))
            }
            ExprKind::Cast { expr: inner, ty } => {
                let (value, from) = self.eval_const_expr(module_idx, inner)?;
                let to = self.resolve_type(module_idx, ty, None)?;
                let value = const_cast(value, &from, &to).ok_or_else(|| {
                    Diagnostic::error(
                        "E0248",
                        format!(
                            "cannot cast `{}` to `{}` in a constant expression",
                            self.ty_display(&from),
                            self.ty_display(&to)
                        ),
                    )
                    .with_span(expr.span)
                })?;
                Ok((value, to))
            }
            other => Err(Diagnostic::error(
                "E0249",
                format!(
                    "{} is not allowed in a constant expression",
                    describe_const_expr(other)
                ),
            )
            .with_span(expr.span)
            .with_note("constants may only use literals, other constants, arithmetic, and casts")),
        }
    }

    fn eval_const_item(
        &mut self,
        item: crate::ItemRef,
        span: glitch_diag::Span,
    ) -> Result<(hir::ConstValue, hir::Ty), Diagnostic> {
        match item {
            crate::ItemRef::Const(id) => self.eval_const(id),
            _ => Err(Diagnostic::error(
                "E0250",
                "this name is not a constant",
            )
            .with_span(span)),
        }
    }
}

fn describe_const_expr(kind: &ast::ExprKind) -> &'static str {
    use ast::ExprKind;
    match kind {
        ExprKind::StartCall { .. } => "a function call",
        ExprKind::StructLit { .. } => "a struct literal",
        ExprKind::ArrayLit(_) => "an array literal",
        ExprKind::Read { .. } => "`read`",
        ExprKind::Assign { .. } => "an assignment",
        ExprKind::Field { .. } => "a field access",
        ExprKind::Index { .. } => "an index expression",
        ExprKind::EnumCtor { .. } => "an enum constructor",
        ExprKind::BuiltinCall { .. } => "an `Option`/`Result` constructor",
        ExprKind::Try(_) => "`try`",
        ExprKind::Await(_) => "`await`",
        _ => "this expression",
    }
}

fn const_compatible(declared: &hir::Ty, found: &hir::Ty) -> bool {
    declared == found
        || (*declared == hir::Ty::Float && *found == hir::Ty::Int)
        || matches!(declared, hir::Ty::Error)
        || matches!(found, hir::Ty::Error)
}

fn const_cast(value: hir::ConstValue, from: &hir::Ty, to: &hir::Ty) -> Option<hir::ConstValue> {
    Some(match (value, from, to) {
        (hir::ConstValue::Int(v), hir::Ty::Int, hir::Ty::Float) => {
            hir::ConstValue::Float(v as f64)
        }
        (hir::ConstValue::Int(v), hir::Ty::Int, hir::Ty::Bool) => {
            hir::ConstValue::Bool(v != 0)
        }
        (hir::ConstValue::Float(v), hir::Ty::Float, hir::Ty::Int) => {
            hir::ConstValue::Int(v as i64)
        }
        (hir::ConstValue::Bool(v), hir::Ty::Bool, hir::Ty::Int) => {
            hir::ConstValue::Int(v as i64)
        }
        (hir::ConstValue::Int(v), hir::Ty::Int, hir::Ty::Int) => hir::ConstValue::Int(v),
        (hir::ConstValue::Float(v), hir::Ty::Float, hir::Ty::Float) => {
            hir::ConstValue::Float(v)
        }
        (hir::ConstValue::Bool(v), hir::Ty::Bool, hir::Ty::Bool) => hir::ConstValue::Bool(v),
        (hir::ConstValue::Str(v), hir::Ty::Str, hir::Ty::Str) => hir::ConstValue::Str(v),
        _ => return None,
    })
}

fn eval_const_binary(
    op: ast::BinaryOp,
    lv: hir::ConstValue,
    lt: hir::Ty,
    rv: hir::ConstValue,
    rt: hir::Ty,
    span: glitch_diag::Span,
) -> Result<(hir::ConstValue, hir::Ty), Diagnostic> {
    use ast::BinaryOp as B;
    use hir::ConstValue as C;

    let mismatch = || {
        Diagnostic::error(
            "E0251",
            format!(
                "operator `{}` cannot be applied to these constant types",
                op.as_str()
            ),
        )
        .with_span(span)
    };

    if lt == hir::Ty::Str && rt == hir::Ty::Str {
        let (C::Str(a), C::Str(b)) = (lv, rv) else {
            return Err(mismatch());
        };
        return Ok(match op {
            B::Add => (C::Str(format!("{a}{b}")), hir::Ty::Str),
            B::Eq => (C::Bool(a == b), hir::Ty::Bool),
            B::Ne => (C::Bool(a != b), hir::Ty::Bool),
            B::Lt => (C::Bool(a < b), hir::Ty::Bool),
            B::Le => (C::Bool(a <= b), hir::Ty::Bool),
            B::Gt => (C::Bool(a > b), hir::Ty::Bool),
            B::Ge => (C::Bool(a >= b), hir::Ty::Bool),
            _ => return Err(mismatch()),
        });
    }

    if lt == hir::Ty::Bool && rt == hir::Ty::Bool {
        let (C::Bool(a), C::Bool(b)) = (lv, rv) else {
            return Err(mismatch());
        };
        return Ok(match op {
            B::And => (C::Bool(a && b), hir::Ty::Bool),
            B::Or => (C::Bool(a || b), hir::Ty::Bool),
            B::Eq => (C::Bool(a == b), hir::Ty::Bool),
            B::Ne => (C::Bool(a != b), hir::Ty::Bool),
            _ => return Err(mismatch()),
        });
    }

    let numeric = match (lt, rt) {
        (hir::Ty::Int, hir::Ty::Int) => {
            let (C::Int(a), C::Int(b)) = (lv, rv) else {
                return Err(mismatch());
            };
            return Ok(match op {
                B::Add => (C::Int(a.wrapping_add(b)), hir::Ty::Int),
                B::Sub => (C::Int(a.wrapping_sub(b)), hir::Ty::Int),
                B::Mul => (C::Int(a.wrapping_mul(b)), hir::Ty::Int),
                B::Div => {
                    if b == 0 {
                        return Err(Diagnostic::error("E0252", "division by zero in constant")
                            .with_span(span));
                    }
                    (C::Int(a.wrapping_div(b)), hir::Ty::Int)
                }
                B::Rem => {
                    if b == 0 {
                        return Err(Diagnostic::error("E0252", "division by zero in constant")
                            .with_span(span));
                    }
                    (C::Int(a.wrapping_rem(b)), hir::Ty::Int)
                }
                B::Eq => (C::Bool(a == b), hir::Ty::Bool),
                B::Ne => (C::Bool(a != b), hir::Ty::Bool),
                B::Lt => (C::Bool(a < b), hir::Ty::Bool),
                B::Le => (C::Bool(a <= b), hir::Ty::Bool),
                B::Gt => (C::Bool(a > b), hir::Ty::Bool),
                B::Ge => (C::Bool(a >= b), hir::Ty::Bool),
                B::BitAnd => (C::Int(a & b), hir::Ty::Int),
                B::BitOr => (C::Int(a | b), hir::Ty::Int),
                B::BitXor => (C::Int(a ^ b), hir::Ty::Int),
                _ => return Err(mismatch()),
            });
        }
        (hir::Ty::Float, hir::Ty::Float) => {
            let (C::Float(a), C::Float(b)) = (lv, rv) else {
                return Err(mismatch());
            };
            return Ok(match op {
                B::Add => (C::Float(a + b), hir::Ty::Float),
                B::Sub => (C::Float(a - b), hir::Ty::Float),
                B::Mul => (C::Float(a * b), hir::Ty::Float),
                B::Div => (C::Float(a / b), hir::Ty::Float),
                B::Rem => (C::Float(a % b), hir::Ty::Float),
                B::Eq => (C::Bool(a == b), hir::Ty::Bool),
                B::Ne => (C::Bool(a != b), hir::Ty::Bool),
                B::Lt => (C::Bool(a < b), hir::Ty::Bool),
                B::Le => (C::Bool(a <= b), hir::Ty::Bool),
                B::Gt => (C::Bool(a > b), hir::Ty::Bool),
                B::Ge => (C::Bool(a >= b), hir::Ty::Bool),
                _ => return Err(mismatch()),
            });
        }
        (hir::Ty::Int, hir::Ty::Float) | (hir::Ty::Float, hir::Ty::Int) => {
            let a = match lv {
                C::Int(v) => v as f64,
                C::Float(v) => v,
                _ => return Err(mismatch()),
            };
            let b = match rv {
                C::Int(v) => v as f64,
                C::Float(v) => v,
                _ => return Err(mismatch()),
            };
            return Ok(match op {
                B::Add => (C::Float(a + b), hir::Ty::Float),
                B::Sub => (C::Float(a - b), hir::Ty::Float),
                B::Mul => (C::Float(a * b), hir::Ty::Float),
                B::Div => (C::Float(a / b), hir::Ty::Float),
                B::Rem => (C::Float(a % b), hir::Ty::Float),
                B::Eq => (C::Bool(a == b), hir::Ty::Bool),
                B::Ne => (C::Bool(a != b), hir::Ty::Bool),
                B::Lt => (C::Bool(a < b), hir::Ty::Bool),
                B::Le => (C::Bool(a <= b), hir::Ty::Bool),
                B::Gt => (C::Bool(a > b), hir::Ty::Bool),
                B::Ge => (C::Bool(a >= b), hir::Ty::Bool),
                _ => return Err(mismatch()),
            });
        }
        _ => return Err(mismatch()),
    };
    #[allow(unreachable_code)]
    Err(numeric)
}
