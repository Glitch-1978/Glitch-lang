//! Semantic analysis: module graph, name resolution, type inference, const
//! checking, and lowering to typed HIR.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use glitch_ast as ast;
use glitch_diag::{Diagnostic, FileId, Span};
use glitch_hir as hir;

mod check;
mod consts;
mod finalize;

pub struct SourceUnit {
    pub file: FileId,
    pub path: PathBuf,
    pub module: Vec<String>,
    pub program: ast::Program,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemRef {
    Fn(hir::FuncId),
    Const(hir::ConstId),
    Struct(hir::StructId),
    Enum(hir::EnumId),
    Trait(usize),
}

#[derive(Debug, Clone)]
pub(crate) struct ItemEntry {
    pub item: ItemRef,
    pub public: bool,
    pub span: Span,
}

#[derive(Debug, Default)]
pub(crate) struct ModuleInfo {
    pub name: String,
    pub unit: usize,
    pub items: BTreeMap<String, ItemEntry>,
    pub imports: BTreeMap<String, ItemRef>,
    pub module_aliases: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct FnSource {
    pub id: hir::FuncId,
    pub decl: ast::FnDecl,
    pub module: String,
    pub public: bool,
    pub owner: Option<hir::StructId>,
    pub self_ty: Option<hir::Ty>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct ConstSource {
    pub id: hir::ConstId,
    pub decl: ast::ConstDecl,
    pub module: String,
    pub public: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct FnSigData {
    pub params: Vec<hir::Ty>,
    pub modes: Vec<hir::ParamMode>,
    pub ret: hir::Ty,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct TraitInfo {
    pub name: String,
    pub module: String,
    pub methods: Vec<ast::FnSig>,
    pub span: Span,
}

#[derive(Debug)]
pub(crate) struct Infer {
    vars: Vec<Option<hir::Ty>>,
}

impl Infer {
    fn new() -> Self {
        Self { vars: Vec::new() }
    }

    pub(crate) fn fresh(&mut self) -> hir::Ty {
        let id = self.vars.len() as u32;
        self.vars.push(None);
        hir::Ty::Var(id)
    }

    pub(crate) fn resolve(&self, ty: &hir::Ty) -> hir::Ty {
        match ty {
            hir::Ty::Var(id) => match self.vars.get(*id as usize).and_then(|v| v.clone()) {
                Some(bound) => self.resolve(&bound),
                None => ty.clone(),
            },
            hir::Ty::Array(inner) => hir::Ty::Array(Box::new(self.resolve(inner))),
            hir::Ty::Option(inner) => hir::Ty::Option(Box::new(self.resolve(inner))),
            hir::Ty::Result(ok, err) => hir::Ty::Result(
                Box::new(self.resolve(ok)),
                Box::new(self.resolve(err)),
            ),
            hir::Ty::Tuple(items) => {
                hir::Ty::Tuple(items.iter().map(|t| self.resolve(t)).collect())
            }
            _ => ty.clone(),
        }
    }

    fn occurs(&self, id: u32, ty: &hir::Ty) -> bool {
        match self.resolve(ty) {
            hir::Ty::Var(other) => other == id,
            hir::Ty::Array(inner) | hir::Ty::Option(inner) => self.occurs(id, &inner),
            hir::Ty::Result(ok, err) => self.occurs(id, &ok) || self.occurs(id, &err),
            hir::Ty::Tuple(items) => items.iter().any(|t| self.occurs(id, t)),
            _ => false,
        }
    }

    fn bind(&mut self, id: u32, ty: hir::Ty) -> bool {
        if self.occurs(id, &ty) {
            return false;
        }
        self.vars[id as usize] = Some(ty);
        true
    }

    pub(crate) fn unify(&mut self, a: &hir::Ty, b: &hir::Ty) -> bool {
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (hir::Ty::Var(x), hir::Ty::Var(y)) if x == y => true,
            (hir::Ty::Var(x), other) => self.bind(*x, other.clone()),
            (other, hir::Ty::Var(y)) => self.bind(*y, other.clone()),
            (hir::Ty::Array(x), hir::Ty::Array(y)) => self.unify(x, y),
            (hir::Ty::Option(x), hir::Ty::Option(y)) => self.unify(x, y),
            (hir::Ty::Result(a1, b1), hir::Ty::Result(a2, b2)) => {
                self.unify(a1, a2) && self.unify(b1, b2)
            }
            (hir::Ty::Tuple(a), hir::Ty::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| self.unify(x, y))
            }
            (hir::Ty::Never, _) | (_, hir::Ty::Never) => true,
            (hir::Ty::Error, _) | (_, hir::Ty::Error) => true,
            _ => a == b,
        }
    }
}

pub(crate) struct Analyzer {
    pub units: Vec<SourceUnit>,
    pub modules: Vec<ModuleInfo>,
    pub module_by_name: HashMap<String, usize>,
    pub hir: hir::Program,
    pub infer: Infer,
    pub diagnostics: Vec<Diagnostic>,
    pub fn_sources: Vec<Option<FnSource>>,
    pub fn_sigs: Vec<Option<FnSigData>>,
    pub const_sources: Vec<Option<ConstSource>>,
    pub const_cache: Vec<Option<(hir::ConstValue, hir::Ty)>>,
    pub const_visiting: HashSet<hir::ConstId>,
    pub traits: Vec<TraitInfo>,
    pub methods: HashMap<(hir::StructId, String), hir::FuncId>,
    pub struct_decls: Vec<Option<ast::StructDecl>>,
    pub enum_decls: Vec<Option<ast::EnumDecl>>,
    pub impls: Vec<(usize, ast::ImplDecl)>,
    pub current_module: usize,
    pub current_fn: Option<hir::FuncId>,
    pub current_self: Option<hir::Ty>,
    pub entry: Option<hir::FuncId>,
}

pub fn analyze(units: Vec<SourceUnit>) -> Result<hir::Program, Vec<Diagnostic>> {
    let mut analyzer = Analyzer::new(units);
    analyzer.run();
    if analyzer.diagnostics.iter().any(|d| d.is_error()) {
        Err(analyzer.diagnostics)
    } else {
        Ok(analyzer.hir)
    }
}

impl Analyzer {
    fn new(units: Vec<SourceUnit>) -> Self {
        let source_name = units
            .first()
            .and_then(|u| u.path.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("glitch")
            .to_string();
        Self {
            units,
            modules: Vec::new(),
            module_by_name: HashMap::new(),
            hir: hir::Program {
                structs: Vec::new(),
                enums: Vec::new(),
                functions: Vec::new(),
                consts: Vec::new(),
                entry: None,
                source_name,
            },
            infer: Infer::new(),
            diagnostics: Vec::new(),
            fn_sources: Vec::new(),
            fn_sigs: Vec::new(),
            const_sources: Vec::new(),
            const_cache: Vec::new(),
            const_visiting: HashSet::new(),
            traits: Vec::new(),
            methods: HashMap::new(),
            struct_decls: Vec::new(),
            enum_decls: Vec::new(),
            impls: Vec::new(),
            current_module: 0,
            current_fn: None,
            current_self: None,
            entry: None,
        }
    }

    fn run(&mut self) {
        if !self.register_modules() {
            return;
        }
        self.collect_declarations();
        self.build_imports();
        self.resolve_aggregate_defs();
        self.register_impls();
        self.register_signatures();
        self.eval_module_consts();
        if self.has_errors() {
            return;
        }
        self.check_functions();
        self.detect_entry();
        if !self.has_errors() {
            self.finalize();
        }
    }

    pub(crate) fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.is_error())
    }

    pub(crate) fn error(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error(code, message).with_span(span));
    }

    pub(crate) fn error_note(
        &mut self,
        code: &'static str,
        span: Span,
        message: impl Into<String>,
        note: impl Into<String>,
    ) {
        self.diagnostics.push(
            Diagnostic::error(code, message)
                .with_span(span)
                .with_note(note),
        );
    }

    pub(crate) fn ty_display(&self, ty: &hir::Ty) -> String {
        ty.display(&self.hir)
    }

    #[allow(dead_code)]
    fn type_mismatch(&mut self, span: Span, expected: &hir::Ty, found: &hir::Ty) {
        let expected = self.ty_display(&self.infer.resolve(expected));
        let found = self.ty_display(&self.infer.resolve(found));
        self.error(
            "E0300",
            span,
            format!("type mismatch: expected `{expected}`, found `{found}`"),
        );
    }

    #[allow(dead_code)]
    fn unify_or_error(&mut self, span: Span, expected: &hir::Ty, found: &hir::Ty) -> bool {
        if self.infer.unify(expected, found) {
            true
        } else {
            self.type_mismatch(span, expected, found);
            false
        }
    }

    // ------------------------------------------------------------- modules

    fn register_modules(&mut self) -> bool {
        for unit_idx in 0..self.units.len() {
            let file = self.units[unit_idx].file;
            let module = self.units[unit_idx].module.clone();
            if module.is_empty() {
                self.error(
                    "E0200",
                    Span::empty(file, 0),
                    "source file has no module name",
                );
                continue;
            }
            let name = module.join("::");
            if let Some(prev) = self.module_by_name.get(&name).copied() {
                let prev_file = self.units[self.modules[prev].unit].path.clone();
                self.error_note(
                    "E0201",
                    Span::empty(file, 0),
                    format!("duplicate module `{name}`"),
                    format!("already defined by `{}`", prev_file.display()),
                );
                continue;
            }
            let idx = self.modules.len();
            self.module_by_name.insert(name.clone(), idx);
            self.modules.push(ModuleInfo {
                name,
                unit: unit_idx,
                ..ModuleInfo::default()
            });
        }
        !self.has_errors()
    }

    fn collect_declarations(&mut self) {
        for module_idx in 0..self.modules.len() {
            let unit_idx = self.modules[module_idx].unit;
            let items = self.units[unit_idx].program.items.clone();
            for item in items {
                self.current_module = module_idx;
                match item.kind {
                    ast::ItemKind::Fn(decl) => {
                        let name = decl.name.clone();
                        let id = self.push_function(
                            module_idx,
                            decl,
                            item.public,
                            None,
                            None,
                            true,
                        );
                        self.add_item(module_idx, name, ItemRef::Fn(id.0), item.public, item.span);
                    }
                    ast::ItemKind::Const(decl) => {
                        let id = hir::ConstId(self.hir.consts.len() as u32);
                        let module = self.modules[module_idx].name.clone();
                        self.hir.consts.push(hir::ConstItem {
                            id,
                            name: decl.name.clone(),
                            module,
                            ty: hir::Ty::Void,
                            value: hir::ConstValue::Int(0),
                            public: item.public,
                            span: item.span,
                        });
                        self.const_sources.push(Some(ConstSource {
                            id,
                            decl,
                            module: self.modules[module_idx].name.clone(),
                            public: item.public,
                        }));
                        self.const_cache.push(None);
                        let name = self.hir.consts[id.0 as usize].name.clone();
                        self.add_item(module_idx, name, ItemRef::Const(id), item.public, item.span);
                    }
                    ast::ItemKind::Struct(decl) => {
                        let id = hir::StructId(self.hir.structs.len() as u32);
                        let name = decl.name.clone();
                        let module = self.modules[module_idx].name.clone();
                        self.hir.structs.push(hir::StructDef {
                            id,
                            symbol: mangle_struct(&module, &name),
                            name: name.clone(),
                            module,
                            fields: Vec::new(),
                            span: item.span,
                        });
                        self.struct_decls.push(Some(decl));
                        self.add_item(module_idx, name, ItemRef::Struct(id), item.public, item.span);
                    }
                    ast::ItemKind::Enum(decl) => {
                        let id = hir::EnumId(self.hir.enums.len() as u32);
                        let name = decl.name.clone();
                        let module = self.modules[module_idx].name.clone();
                        self.hir.enums.push(hir::EnumDef {
                            id,
                            symbol: mangle_struct(&module, &name),
                            name: name.clone(),
                            module,
                            variants: Vec::new(),
                            span: item.span,
                        });
                        self.enum_decls.push(Some(decl));
                        self.add_item(module_idx, name, ItemRef::Enum(id), item.public, item.span);
                    }
                    ast::ItemKind::Trait(decl) => {
                        let id = self.traits.len();
                        let module = self.modules[module_idx].name.clone();
                        self.traits.push(TraitInfo {
                            name: decl.name.clone(),
                            module,
                            methods: decl.methods,
                            span: item.span,
                        });
                        let name = decl.name.clone();
                        self.add_item(module_idx, name, ItemRef::Trait(id), item.public, item.span);
                    }
                    ast::ItemKind::Impl(decl) => {
                        self.impls.push((module_idx, decl));
                    }
                    ast::ItemKind::Use(_) | ast::ItemKind::Mod(_) => {}
                }
            }
        }
    }

    fn add_item(
        &mut self,
        module_idx: usize,
        name: String,
        item: ItemRef,
        public: bool,
        span: Span,
    ) {
        if let Some(prev) = self.modules[module_idx].items.get(&name).cloned() {
            self.error_note(
                "E0202",
                span,
                format!("duplicate definition of `{name}` in this module"),
                format!("previous definition at {:?}", prev.span),
            );
            return;
        }
        self.modules[module_idx].items.insert(
            name,
            ItemEntry {
                item,
                public,
                span,
            },
        );
    }

    #[allow(dead_code)]
    fn item_name(&self, item: ItemRef) -> String {
        match item {
            ItemRef::Fn(id) => self.hir.functions[id.0 as usize].name.clone(),
            ItemRef::Const(id) => self.hir.consts[id.0 as usize].name.clone(),
            ItemRef::Struct(id) => self.hir.structs[id.0 as usize].name.clone(),
            ItemRef::Enum(id) => self.hir.enums[id.0 as usize].name.clone(),
            ItemRef::Trait(id) => self.traits[id].name.clone(),
        }
    }

    fn push_function(
        &mut self,
        module_idx: usize,
        decl: ast::FnDecl,
        public: bool,
        owner: Option<hir::StructId>,
        self_ty: Option<hir::Ty>,
        is_module_item: bool,
    ) -> (hir::FuncId, String) {
        let id = hir::FuncId(self.hir.functions.len() as u32);
        let module = self.modules[module_idx].name.clone();
        let display_name = if let Some(owner) = owner {
            format!(
                "{}::{}",
                self.hir.structs[owner.0 as usize].name, decl.name
            )
        } else if is_module_item {
            format!("{module}::{}", decl.name)
        } else {
            decl.name.clone()
        };
        let symbol = if let Some(sym) = &decl.extern_symbol {
            sym.clone()
        } else if let Some(owner) = owner {
            mangle_method(&module, &self.hir.structs[owner.0 as usize].name, &decl.name)
        } else {
            mangle(&module, &decl.name)
        };
        let is_extern = decl.body.is_none();
        self.hir.functions.push(hir::Function {
            id,
            name: display_name,
            symbol,
            module,
            params: Vec::new(),
            ret: hir::Ty::Void,
            locals: Vec::new(),
            body: None,
            is_extern,
            is_async: decl.is_async,
            span: decl.span,
        });
        self.fn_sources.push(Some(FnSource {
            id,
            decl,
            module: self.modules[module_idx].name.clone(),
            public,
            owner,
            self_ty,
        }));
        self.fn_sigs.push(None);
        (id, self.hir.functions[id.0 as usize].symbol.clone())
    }

    // ------------------------------------------------------------- imports

    fn build_imports(&mut self) {
        let mut uses = Vec::new();
        for (module_idx, module) in self.modules.iter().enumerate() {
            let unit_idx = module.unit;
            for item in &self.units[unit_idx].program.items {
                if let ast::ItemKind::Use(decl) = &item.kind {
                    uses.push((module_idx, decl.clone()));
                }
            }
        }
        let mut seen: HashSet<(usize, String)> = HashSet::new();
        for (module_idx, decl) in uses {
            if let Err(diag) = self.apply_use(module_idx, &decl, &mut seen) {
                self.diagnostics.push(diag);
            }
        }
    }

    fn apply_use(
        &mut self,
        module_idx: usize,
        decl: &ast::UseDecl,
        seen: &mut HashSet<(usize, String)>,
    ) -> Result<(), Diagnostic> {
        let module_name = self.modules[module_idx].name.clone();
        let full = decl.path.join("::");

        // Exact module path: `use std::io` (or `use std::io::*`).
        if self.module_by_name.contains_key(&full) {
            if decl.glob {
                return self.import_glob(module_idx, &full, decl, seen);
            }
            if decl.path.len() < 1 {
                return Err(Diagnostic::error("E0203", "empty `use` path")
                    .with_span(decl.span));
            }
            let alias = decl
                .alias
                .clone()
                .unwrap_or_else(|| decl.path.last().unwrap().clone());
            if self.modules[module_idx].items.contains_key(&alias)
                || self.modules[module_idx].imports.contains_key(&alias)
            {
                return Err(Diagnostic::error(
                    "E0204",
                    format!("import name `{alias}` conflicts with an existing definition"),
                )
                .with_span(decl.span));
            }
            self.modules[module_idx]
                .module_aliases
                .insert(alias, full);
            return Ok(());
        }

        // Longest known module prefix, then one item.
        let mut target = None;
        for k in (1..decl.path.len()).rev() {
            let prefix = decl.path[..k].join("::");
            if self.module_by_name.contains_key(&prefix) {
                target = Some((prefix, decl.path[k..].to_vec()));
                break;
            }
        }
        let Some((target_module, rest)) = target else {
            return Err(Diagnostic::error(
                "E0205",
                format!("cannot resolve import path `{full}`"),
            )
            .with_span(decl.span)
            .with_note("modules must be declared by a `.👾` file or the standard library"));
        };
        if decl.glob {
            if !rest.is_empty() {
                return Err(Diagnostic::error(
                    "E0206",
                    "glob imports must end with `::*`",
                )
                .with_span(decl.span));
            }
            return self.import_glob(module_idx, &target_module, decl, seen);
        }
        if rest.len() != 1 {
            return Err(Diagnostic::error(
                "E0207",
                format!("`{full}` does not name an importable item"),
            )
            .with_span(decl.span));
        }
        let item_name = &rest[0];
        let target_idx = self.module_by_name[&target_module];
        let Some(entry) = self.modules[target_idx].items.get(item_name).cloned() else {
            return Err(Diagnostic::error(
                "E0208",
                format!("module `{target_module}` has no item named `{item_name}`"),
            )
            .with_span(decl.span));
        };
        if !entry.public && target_idx != module_idx {
            return Err(Diagnostic::error(
                "E0209",
                format!("item `{item_name}` is private to module `{target_module}`"),
            )
            .with_span(decl.span)
            .with_note("mark it with `pub` to import it"));
        }
        let alias = decl.alias.clone().unwrap_or_else(|| item_name.clone());
        if self.modules[module_idx].items.contains_key(&alias)
            || self.modules[module_idx].imports.contains_key(&alias)
            || self.modules[module_idx].module_aliases.contains_key(&alias)
        {
            return Err(Diagnostic::error(
                "E0210",
                format!("import name `{alias}` conflicts with an existing definition"),
            )
            .with_span(decl.span));
        }
        if !seen.insert((module_idx, alias.clone())) {
            return Err(Diagnostic::error(
                "E0211",
                format!("duplicate import of `{alias}`"),
            )
            .with_span(decl.span));
        }
        self.modules[module_idx].imports.insert(alias, entry.item);
        let _ = module_name;
        Ok(())
    }

    fn import_glob(
        &mut self,
        module_idx: usize,
        target_module: &str,
        decl: &ast::UseDecl,
        seen: &mut HashSet<(usize, String)>,
    ) -> Result<(), Diagnostic> {
        let Some(&target_idx) = self.module_by_name.get(target_module) else {
            return Err(Diagnostic::error(
                "E0205",
                format!("unknown module `{target_module}`"),
            )
            .with_span(decl.span));
        };
        let entries: Vec<_> = self.modules[target_idx]
            .items
            .iter()
            .filter(|(_, e)| e.public)
            .map(|(n, e)| (n.clone(), e.item))
            .collect();
        for (name, item) in entries {
            if self.modules[module_idx].items.contains_key(&name)
                || self.modules[module_idx].imports.contains_key(&name)
                || self.modules[module_idx].module_aliases.contains_key(&name)
            {
                return Err(Diagnostic::error(
                    "E0210",
                    format!("glob import name `{name}` conflicts with an existing definition"),
                )
                .with_span(decl.span));
            }
            if !seen.insert((module_idx, name.clone())) {
                return Err(Diagnostic::error(
                    "E0211",
                    format!("duplicate import of `{name}`"),
                )
                .with_span(decl.span));
            }
            self.modules[module_idx].imports.insert(name, item);
        }
        Ok(())
    }

    // ------------------------------------------------------------- lookup

    pub(crate) fn lookup_item(&self, module_idx: usize, name: &str) -> Option<ItemRef> {
        self.modules[module_idx]
            .items
            .get(name)
            .map(|e| e.item)
            .or_else(|| self.modules[module_idx].imports.get(name).copied())
    }

    pub(crate) fn resolve_item_path(
        &self,
        module_idx: usize,
        path: &[String],
        span: Span,
    ) -> Result<(ItemRef, bool), Diagnostic> {
        if path.is_empty() {
            return Err(Diagnostic::error("E0212", "empty name").with_span(span));
        }
        if path.len() == 1 {
            return self
                .lookup_item(module_idx, &path[0])
                .map(|item| (item, true))
                .ok_or_else(|| {
                    Diagnostic::error(
                        "E0213",
                        format!("cannot find `{}` in this scope", path[0]),
                    )
                    .with_span(span)
                });
        }

        // Imported module alias: `io::println`.
        if let Some(target) = self.modules[module_idx]
            .module_aliases
            .get(&path[0])
            .cloned()
        {
            if path.len() != 2 {
                return Err(Diagnostic::error(
                    "E0214",
                    format!("cannot resolve qualified path `{}`", path.join("::")),
                )
                .with_span(span));
            }
            let target_idx = self.module_by_name[&target];
            let entry = self.modules[target_idx]
                .items
                .get(&path[1])
                .ok_or_else(|| {
                    Diagnostic::error(
                        "E0208",
                        format!("module `{target}` has no item named `{}`", path[1]),
                    )
                    .with_span(span)
                })?;
            if !entry.public && target_idx != module_idx {
                return Err(Diagnostic::error(
                    "E0209",
                    format!("item `{}` is private to module `{target}`", path[1]),
                )
                .with_span(span));
            }
            return Ok((entry.item, entry.public));
        }

        // Longest module path prefix.
        for k in (1..path.len()).rev() {
            let prefix = path[..k].join("::");
            if let Some(&target_idx) = self.module_by_name.get(&prefix) {
                if path[k..].len() != 1 {
                    continue;
                }
                let item_name = &path[k];
                let Some(entry) = self.modules[target_idx].items.get(item_name) else {
                    continue;
                };
                if !entry.public && target_idx != module_idx {
                    return Err(Diagnostic::error(
                        "E0209",
                        format!("item `{item_name}` is private to module `{prefix}`"),
                    )
                    .with_span(span));
                }
                return Ok((entry.item, entry.public));
            }
        }

        Err(Diagnostic::error(
            "E0213",
            format!("cannot resolve `{}`", path.join("::")),
        )
        .with_span(span))
    }

    pub(crate) fn resolve_type_path(
        &self,
        module_idx: usize,
        path: &[String],
        span: Span,
    ) -> Result<hir::Ty, Diagnostic> {
        if path.len() == 1 {
            let name = path[0].as_str();
            if let Some(builtin) = builtin_type(name) {
                return Ok(builtin);
            }
        }
        let (item, _) = self.resolve_item_path(module_idx, path, span)?;
        match item {
            ItemRef::Struct(id) => Ok(hir::Ty::Struct(id)),
            ItemRef::Enum(id) => Ok(hir::Ty::Enum(id)),
            _ => Err(Diagnostic::error(
                "E0215",
                format!("`{}` is not a type", path.join("::")),
            )
            .with_span(span)),
        }
    }

    // ------------------------------------------------------- aggregates

    fn resolve_aggregate_defs(&mut self) {
        for idx in 0..self.hir.structs.len() {
            let id = hir::StructId(idx as u32);
            let Some(decl) = self.struct_decls[idx].clone() else {
                continue;
            };
            let module_idx = self
                .module_by_name
                .get(&self.hir.structs[idx].module)
                .copied()
                .unwrap_or(0);
            let mut fields = Vec::new();
            let mut names = HashSet::new();
            for field in &decl.fields {
                if !names.insert(field.name.clone()) {
                    self.error(
                        "E0216",
                        field.span,
                        format!("duplicate field `{}`", field.name),
                    );
                    continue;
                }
                match self.resolve_type(module_idx, &field.ty, None) {
                    Ok(ty) => fields.push(hir::FieldDef {
                        name: field.name.clone(),
                        ty,
                        public: field.public,
                        span: field.span,
                    }),
                    Err(d) => self.diagnostics.push(d),
                }
            }
            self.hir.structs[idx].fields = fields;
            let _ = id;
        }

        for idx in 0..self.hir.enums.len() {
            let Some(decl) = self.enum_decls[idx].clone() else {
                continue;
            };
            let module_idx = self
                .module_by_name
                .get(&self.hir.enums[idx].module)
                .copied()
                .unwrap_or(0);
            let mut variants = Vec::new();
            let mut names = HashSet::new();
            for variant in &decl.variants {
                if !names.insert(variant.name.clone()) {
                    self.error(
                        "E0217",
                        variant.span,
                        format!("duplicate enum variant `{}`", variant.name),
                    );
                    continue;
                }
                let mut fields = Vec::new();
                match &variant.payload {
                    ast::VariantPayload::Unit => {}
                    ast::VariantPayload::Tuple(types) => {
                        for (i, te) in types.iter().enumerate() {
                            match self.resolve_type(module_idx, te, None) {
                                Ok(ty) => fields.push((format!("_{i}"), ty)),
                                Err(d) => self.diagnostics.push(d),
                            }
                        }
                    }
                    ast::VariantPayload::Struct(decl_fields) => {
                        for f in decl_fields {
                            match self.resolve_type(module_idx, &f.ty, None) {
                                Ok(ty) => fields.push((f.name.clone(), ty)),
                                Err(d) => self.diagnostics.push(d),
                            }
                        }
                    }
                }
                variants.push(hir::VariantDef {
                    name: variant.name.clone(),
                    fields,
                    span: variant.span,
                });
            }
            self.hir.enums[idx].variants = variants;
        }

        self.check_recursive_structs();
    }

    fn check_recursive_structs(&mut self) {
        fn visit(
            start: usize,
            at: usize,
            structs: &[hir::StructDef],
            stack: &mut Vec<usize>,
        ) -> bool {
            if stack.contains(&at) {
                return at == start;
            }
            stack.push(at);
            for f in &structs[at].fields {
                if let hir::Ty::Struct(next) = f.ty {
                    if visit(start, next.0 as usize, structs, stack) {
                        stack.pop();
                        return true;
                    }
                }
            }
            stack.pop();
            false
        }
        for idx in 0..self.hir.structs.len() {
            let mut stack = Vec::new();
            if visit(idx, idx, &self.hir.structs, &mut stack) {
                let span = self.hir.structs[idx].span;
                let name = self.hir.structs[idx].name.clone();
                self.error(
                    "E0218",
                    span,
                    format!("recursive by-value struct `{name}` has infinite size"),
                );
            }
        }
    }

    fn register_impls(&mut self) {
        let impls = std::mem::take(&mut self.impls);
        for (module_idx, decl) in impls {
            self.current_module = module_idx;
            let self_ty = match self.resolve_type(module_idx, &decl.self_ty, None) {
                Ok(ty) => ty,
                Err(d) => {
                    self.diagnostics.push(d);
                    continue;
                }
            };
            let struct_id = match self_ty {
                hir::Ty::Struct(id) => id,
                _ => {
                    self.error(
                        "E0219",
                        decl.span,
                        "`impl` blocks currently require a struct type",
                    );
                    continue;
                }
            };
            if let Some(trait_path) = &decl.trait_path {
                match self.resolve_item_path(module_idx, trait_path, decl.span) {
                    Ok((ItemRef::Trait(tid), _)) => {
                        let trait_info = self.traits[tid].clone();
                        for item in &decl.items {
                            if let ast::ItemKind::Fn(f) = &item.kind {
                                if !trait_info.methods.iter().any(|m| m.name == f.name) {
                                    self.error(
                                        "E0220",
                                        f.span,
                                        format!(
                                            "method `{}` is not part of trait `{}`",
                                            f.name, trait_info.name
                                        ),
                                    );
                                }
                            }
                        }
                    }
                    _ => {
                        self.error(
                            "E0221",
                            decl.span,
                            "trait in `impl ... for ...` could not be resolved",
                        );
                    }
                }
            }
            for item in decl.items.clone() {
                if let ast::ItemKind::Fn(fn_decl) = item.kind {
                    let name = fn_decl.name.clone();
                    let id = self.push_function(
                        module_idx,
                        fn_decl,
                        item.public,
                        Some(struct_id),
                        Some(self_ty.clone()),
                        false,
                    );
                    if self
                        .methods
                        .insert((struct_id, name.clone()), id.0)
                        .is_some()
                    {
                        self.error(
                            "E0222",
                            item.span,
                            format!(
                                "duplicate method `{name}` for struct `{}`",
                                self.hir.structs[struct_id.0 as usize].name
                            ),
                        );
                    }
                } else {
                    self.error(
                        "E0223",
                        item.span,
                        "only methods are currently supported inside `impl`",
                    );
                }
            }
        }
    }

    // ---------------------------------------------------------- signatures

    fn register_signatures(&mut self) {
        for idx in 0..self.fn_sources.len() {
            let Some(source) = self.fn_sources[idx].clone() else {
                continue;
            };
            let module_idx = self
                .module_by_name
                .get(&source.module)
                .copied()
                .unwrap_or(0);
            let mut params = Vec::new();
            let mut modes = Vec::new();
            let mut ok = true;
            for (pi, param) in source.decl.params.iter().enumerate() {
                let ty = if param.name == "self" {
                    if pi != 0 {
                        self.error(
                            "E0224",
                            param.span,
                            "`self` must be the first parameter",
                        );
                        ok = false;
                        hir::Ty::Error
                    } else if let Some(self_ty) = &source.self_ty {
                        self_ty.clone()
                    } else {
                        self.error(
                            "E0225",
                            param.span,
                            "`self` is only valid inside an `impl` method",
                        );
                        ok = false;
                        hir::Ty::Error
                    }
                } else if let Some(te) = &param.ty {
                    match self.resolve_type(module_idx, te, source.self_ty.as_ref()) {
                        Ok(t) => t,
                        Err(d) => {
                            self.diagnostics.push(d);
                            ok = false;
                            hir::Ty::Error
                        }
                    }
                } else {
                    self.error(
                        "E0226",
                        param.span,
                        format!("parameter `{}` needs a type annotation", param.name),
                    );
                    ok = false;
                    hir::Ty::Error
                };
                let mode = match param.mode {
                    ast::ParamMode::Value | ast::ParamMode::Own => hir::ParamMode::Value,
                    ast::ParamMode::Ref => hir::ParamMode::Ref,
                    ast::ParamMode::Mut => hir::ParamMode::Mut,
                };
                if mode.is_ref() && param.name == "self" && source.owner.is_none() {
                    self.error(
                        "E0227",
                        param.span,
                        "reference `self` requires an `impl` method",
                    );
                }
                params.push(ty.clone());
                modes.push(mode);
                self.hir.functions[idx].params.push(hir::Param {
                    name: param.name.clone(),
                    ty,
                    mode,
                    span: param.span,
                });
            }

            let ret = if let Some(te) = &source.decl.ret {
                match self.resolve_type(module_idx, te, source.self_ty.as_ref()) {
                    Ok(t) => t,
                    Err(d) => {
                        self.diagnostics.push(d);
                        ok = false;
                        hir::Ty::Error
                    }
                }
            } else {
                hir::Ty::Void
            };
            self.hir.functions[idx].ret = ret.clone();
            self.fn_sigs[idx] = Some(FnSigData { params, modes, ret });
            let _ = ok;
        }
    }

    pub(crate) fn resolve_type(
        &self,
        module_idx: usize,
        te: &ast::TypeExpr,
        self_ty: Option<&hir::Ty>,
    ) -> Result<hir::Ty, Diagnostic> {
        use ast::TypeKind;
        Ok(match &te.kind {
            TypeKind::Named(path) => {
                if path.len() == 1 {
                    match path[0].as_str() {
                        "Self" => {
                            return self_ty.cloned().ok_or_else(|| {
                                Diagnostic::error(
                                    "E0228",
                                    "`Self` is only valid inside an `impl` block",
                                )
                                .with_span(te.span)
                            });
                        }
                        "Option" | "Result" => {
                            return Err(Diagnostic::error(
                                "E0229",
                                format!("`{}` requires type arguments", path[0]),
                            )
                            .with_span(te.span));
                        }
                        _ => {}
                    }
                }
                self.resolve_type_path(module_idx, path, te.span)?
            }
            TypeKind::Generic { path, args } => {
                let name = path.last().cloned().unwrap_or_default();
                match name.as_str() {
                    "Option" if args.len() == 1 => hir::Ty::Option(Box::new(
                        self.resolve_type(module_idx, &args[0], self_ty)?,
                    )),
                    "Result" if args.len() == 2 => hir::Ty::Result(
                        Box::new(self.resolve_type(module_idx, &args[0], self_ty)?),
                        Box::new(self.resolve_type(module_idx, &args[1], self_ty)?),
                    ),
                    "Option" | "Result" => {
                        return Err(Diagnostic::error(
                            "E0229",
                            format!("wrong number of type arguments for `{name}`"),
                        )
                        .with_span(te.span));
                    }
                    _ => {
                        return Err(Diagnostic::error(
                            "E0230",
                            format!("generic type `{name}` is not supported"),
                        )
                        .with_span(te.span)
                        .with_note("only `Option<T>` and `Result<T, E>` accept type arguments"));
                    }
                }
            }
            TypeKind::Array(inner) => hir::Ty::Array(Box::new(self.resolve_type(
                module_idx,
                inner,
                self_ty,
            )?)),
            TypeKind::Ref { .. } => {
                return Err(Diagnostic::error(
                    "E0231",
                    "reference type syntax is not supported here",
                )
                .with_span(te.span)
                .with_note("use `ref` or `mut` on function parameters to borrow"));
            }
            TypeKind::Tuple(items) => hir::Ty::Tuple(
                items
                    .iter()
                    .map(|t| self.resolve_type(module_idx, t, self_ty))
                    .collect::<Result<_, _>>()?,
            ),
        })
    }

    // --------------------------------------------------------------- entry

    fn detect_entry(&mut self) {
        let Some(&main_idx) = self.module_by_name.get("main") else {
            return;
        };
        let Some(entry) = self.modules[main_idx].items.get("main").cloned() else {
            return;
        };
        let ItemRef::Fn(id) = entry.item else {
            self.error(
                "E0232",
                entry.span,
                "`main` must be a function",
            );
            return;
        };
        let sig = self.fn_sigs[id.0 as usize].clone().unwrap();
        if !sig.params.is_empty() {
            self.error(
                "E0233",
                self.hir.functions[id.0 as usize].span,
                "the entry point `main` must take no parameters",
            );
            return;
        }
        let ret = self.infer.resolve(&sig.ret);
        if !matches!(ret, hir::Ty::Void | hir::Ty::Int | hir::Ty::Error) {
            let span = self.hir.functions[id.0 as usize].span;
            let name = self.ty_display(&ret);
            self.error(
                "E0234",
                span,
                format!("the entry point `main` must return `void` or `int`, found `{name}`"),
            );
            return;
        }
        self.entry = Some(id);
        self.hir.entry = Some(id);
    }
}

pub(crate) fn builtin_type(name: &str) -> Option<hir::Ty> {
    Some(match name {
        "int" => hir::Ty::Int,
        "float" => hir::Ty::Float,
        "bool" => hir::Ty::Bool,
        "str" => hir::Ty::Str,
        "bytes" => hir::Ty::Bytes,
        "void" => hir::Ty::Void,
        "any" => hir::Ty::Any,
        _ => return None,
    })
}

pub(crate) fn sanitize(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            out.push(byte as char);
        } else {
            out.push_str(&format!("_u{byte:02x}"));
        }
    }
    out
}

pub(crate) fn mangle(module: &str, name: &str) -> String {
    format!("glitch_{}_{}", sanitize(&module.replace("::", "__")), sanitize(name))
}

pub(crate) fn mangle_struct(module: &str, name: &str) -> String {
    format!("glitch_ty_{}_{}", sanitize(&module.replace("::", "__")), sanitize(name))
}

pub(crate) fn mangle_method(module: &str, owner: &str, name: &str) -> String {
    format!(
        "glitch_m_{}_{}_{}",
        sanitize(&module.replace("::", "__")),
        sanitize(owner),
        sanitize(name)
    )
}
