//! LLVM IR generation for Glitch.
//!
//! This backend lowers typed HIR into real LLVM IR using inkwell. It emits
//! `.ll`, `.bc`, and `.o` files and can run LLVM optimization passes
//! (including `mem2reg`) to produce SSA form for promotable locals.

use std::collections::HashMap;
use std::path::Path;

use glitch_diag::Diagnostic;
use glitch_hir as hir;
use inkwell::basic_block::BasicBlock;
use inkwell::builder::Builder;
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine,
};
use inkwell::types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, StructType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValueEnum, FunctionValue, IntValue, PointerValue,
};
use inkwell::AddressSpace;
use inkwell::OptimizationLevel;

pub struct EmitArtifacts {
    pub ll: Option<std::path::PathBuf>,
    pub bc: Option<std::path::PathBuf>,
    pub obj: Option<std::path::PathBuf>,
}

pub struct CodegenOutput<'ctx> {
    pub context: &'ctx Context,
    pub module: Module<'ctx>,
    pub target_machine: TargetMachine,
}

pub fn emit(
    program: &hir::Program,
    ll: Option<&Path>,
    bc: Option<&Path>,
    obj: Option<&Path>,
    opt: &str,
) -> Result<EmitArtifacts, Vec<Diagnostic>> {
    let context = Context::create();
    let output = compile_program(&context, program, opt).map_err(|d| vec![d])?;

    if let Some(path) = ll {
        output
            .module
            .print_to_file(path)
            .map_err(|e| vec![diag(format!("failed to write LLVM IR: {e}"))])?;
    }
    if let Some(path) = bc {
        if !output.module.write_bitcode_to_path(path) {
            return Err(vec![diag(format!(
                "failed to write LLVM bitcode to `{}`",
                path.display()
            ))]);
        }
    }
    if let Some(path) = obj {
        output
            .target_machine
            .write_to_file(&output.module, FileType::Object, path)
            .map_err(|e| vec![diag(format!("failed to write object file: {e}"))])?;
    }

    Ok(EmitArtifacts {
        ll: ll.map(|p| p.to_path_buf()),
        bc: bc.map(|p| p.to_path_buf()),
        obj: obj.map(|p| p.to_path_buf()),
    })
}

pub fn compile_to_object(
    program: &hir::Program,
    obj: &Path,
    opt: &str,
) -> Result<(), Vec<Diagnostic>> {
    emit(program, None, None, Some(obj), opt).map(|_| ())
}

pub fn compile_program<'ctx>(
    context: &'ctx Context,
    program: &hir::Program,
    opt: &str,
) -> Result<CodegenOutput<'ctx>, Diagnostic> {
    let module = context.create_module(&program.source_name);
    let target_machine = configure_target(&module)?;
    let mut cg = Compiler::new(context, module, program);
    cg.declare_runtime();
    cg.declare_user_functions();
    cg.define_functions()?;
    cg.emit_main_wrapper()?;
    cg.verify()?;
    cg.optimize(opt)?;
    Ok(CodegenOutput {
        context,
        module: cg.module,
        target_machine,
    })
}

fn configure_target(module: &Module<'_>) -> Result<TargetMachine, Diagnostic> {
    Target::initialize_native(&InitializationConfig::default())
        .map_err(|e| diag(format!("failed to initialize LLVM target: {e}")))?;
    let triple = TargetMachine::get_default_triple();
    let target = Target::from_triple(&triple)
        .map_err(|e| diag(format!("failed to get LLVM target for {}: {e}", triple.to_string())))?;
    let cpu = TargetMachine::get_host_cpu_name();
    let features = TargetMachine::get_host_cpu_features();
    let machine = target
        .create_target_machine(
            &triple,
            cpu.to_str().unwrap_or("generic"),
            features.to_str().unwrap_or(""),
            OptimizationLevel::Default,
            RelocMode::PIC,
            CodeModel::Default,
        )
        .ok_or_else(|| diag("failed to create LLVM target machine"))?;
    module.set_triple(&triple);
    module.set_data_layout(&machine.get_target_data().get_data_layout());
    Ok(machine)
}

fn diag(message: impl Into<String>) -> Diagnostic {
    Diagnostic::error("E1000", message)
}

struct Compiler<'ctx, 'a> {
    context: &'ctx Context,
    module: Module<'ctx>,
    builder: Builder<'ctx>,
    program: &'a hir::Program,
    fn_values: HashMap<hir::FuncId, FunctionValue<'ctx>>,
    struct_types: HashMap<hir::StructId, StructType<'ctx>>,
    string_ty: StructType<'ctx>,
    bytes_ty: StructType<'ctx>,
    array_ty: StructType<'ctx>,
}

struct FnLower<'ctx, 'a, 'b> {
    cg: &'a Compiler<'ctx, 'b>,
    fn_value: FunctionValue<'ctx>,
    function: &'b hir::Function,
    locals: HashMap<hir::LocalId, LocalSlot<'ctx>>,
    loop_stack: Vec<LoopTargets<'ctx>>,
    current_block_terminated: bool,
}

#[derive(Clone)]
struct LocalSlot<'ctx> {
    ptr: PointerValue<'ctx>,
    ty: hir::Ty,
    /// If Some, this local is a ref parameter and the slot holds the pointee pointer.
    ref_mode: Option<bool>,
}

#[derive(Clone, Copy)]
struct LoopTargets<'ctx> {
    break_bb: BasicBlock<'ctx>,
    continue_bb: BasicBlock<'ctx>,
}

impl<'ctx, 'a> Compiler<'ctx, 'a> {
    fn new(context: &'ctx Context, module: Module<'ctx>, program: &'a hir::Program) -> Self {
        let i8_ptr = context.ptr_type(AddressSpace::default());
        let i64_ty = context.i64_type();
        let string_ty = context.struct_type(&[i8_ptr.into(), i64_ty.into()], false);
        let bytes_ty = context.struct_type(&[i8_ptr.into(), i64_ty.into()], false);
        let array_ty = context.struct_type(&[i8_ptr.into(), i64_ty.into()], false);
        Self {
            context,
            module,
            builder: context.create_builder(),
            program,
            fn_values: HashMap::new(),
            struct_types: HashMap::new(),
            string_ty,
            bytes_ty,
            array_ty,
        }
    }

    fn ptr_ty(&self) -> inkwell::types::PointerType<'ctx> {
        self.context.ptr_type(AddressSpace::default())
    }

    fn ll_ty(&self, ty: &hir::Ty) -> BasicTypeEnum<'ctx> {
        match ty {
            hir::Ty::Int => self.context.i64_type().into(),
            hir::Ty::Float => self.context.f64_type().into(),
            hir::Ty::Bool => self.context.bool_type().into(),
            hir::Ty::Str => self.string_ty.into(),
            hir::Ty::Bytes => self.bytes_ty.into(),
            hir::Ty::Void | hir::Ty::Never | hir::Ty::Error => {
                // Represent void as an empty struct for storage uniformity.
                self.context.struct_type(&[], false).into()
            }
            hir::Ty::Array(_inner) => self.array_ty.into(),
            hir::Ty::Struct(id) => self.struct_types[id].into(),
            hir::Ty::Enum(_) | hir::Ty::Option(_) | hir::Ty::Result(_, _) => {
                // Simple tagged representation: { i32 tag, i64 payload0, i64 payload1 }
                // Enough for core examples (Option/Result primitives/common cases).
                let tag = self.context.i32_type();
                let p0 = self.context.i64_type();
                let p1 = self.context.i64_type();
                self.context
                    .struct_type(&[tag.into(), p0.into(), p1.into()], false)
                    .into()
            }
            hir::Ty::Tuple(items) => {
                let fields: Vec<BasicTypeEnum<'ctx>> = items.iter().map(|t| self.ll_ty(t)).collect();
                self.context.struct_type(&fields, false).into()
            }
            hir::Ty::Any | hir::Ty::Var(_) => self.string_ty.into(),
        }
    }

    fn ll_value_ty(&self, ty: &hir::Ty) -> Option<BasicTypeEnum<'ctx>> {
        match ty {
            hir::Ty::Void => None,
            _ => Some(self.ll_ty(ty)),
        }
    }

    fn declare_runtime(&mut self) {
        let ptr = self.ptr_ty();
        let i64_ty = self.context.i64_type();
        let f64_ty = self.context.f64_type();
        let i8_ty = self.context.i8_type();
        let void_ty = self.context.void_type();

        let decl = |m: &Module<'ctx>, name: &str, ty: inkwell::types::FunctionType<'ctx>| {
            if m.get_function(name).is_none() {
                m.add_function(name, ty, None);
            }
        };

        decl(&self.module, "glitch_alloc", ptr.fn_type(&[i64_ty.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_write_i64", void_ty.fn_type(&[i64_ty.into()], false));
        decl(&self.module, "glitch_write_f64", void_ty.fn_type(&[f64_ty.into()], false));
        decl(&self.module, "glitch_write_bool", void_ty.fn_type(&[i8_ty.into()], false));
        decl(&self.module, "glitch_write_str", void_ty.fn_type(&[ptr.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_write_nl", void_ty.fn_type(&[], false));
        decl(&self.module, "glitch_read_line", void_ty.fn_type(&[ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_panic", void_ty.fn_type(&[ptr.into(), i64_ty.into()], false));
        decl(
            &self.module,
            "glitch_str_eq",
            i8_ty.fn_type(&[ptr.into(), i64_ty.into(), ptr.into(), i64_ty.into()], false),
        );
        decl(
            &self.module,
            "glitch_str_concat",
            void_ty.fn_type(
                &[ptr.into(), i64_ty.into(), ptr.into(), i64_ty.into(), ptr.into(), ptr.into()],
                false,
            ),
        );
        decl(&self.module, "glitch_int_to_str", void_ty.fn_type(&[i64_ty.into(), ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_float_to_str", void_ty.fn_type(&[f64_ty.into(), ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_bool_to_str", void_ty.fn_type(&[i8_ty.into(), ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_str_to_int", i64_ty.fn_type(&[ptr.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_str_to_float", f64_ty.fn_type(&[ptr.into(), i64_ty.into()], false));

        // CLI/app/runtime helpers
        decl(&self.module, "glitch_args_len", i64_ty.fn_type(&[], false));
        decl(&self.module, "glitch_arg", void_ty.fn_type(&[i64_ty.into(), ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_exit", void_ty.fn_type(&[i64_ty.into()], false));
        decl(&self.module, "glitch_get_env", i8_ty.fn_type(&[ptr.into(), i64_ty.into(), ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_read_file", i8_ty.fn_type(&[ptr.into(), i64_ty.into(), ptr.into(), ptr.into()], false));
        decl(&self.module, "glitch_write_file", i8_ty.fn_type(&[ptr.into(), i64_ty.into(), ptr.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_file_exists", i8_ty.fn_type(&[ptr.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_exec", i64_ty.fn_type(&[ptr.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_eprint_str", void_ty.fn_type(&[ptr.into(), i64_ty.into()], false));
        decl(&self.module, "glitch_eprint_nl", void_ty.fn_type(&[], false));
        decl(&self.module, "glitch_sleep_ms", void_ty.fn_type(&[i64_ty.into()], false));
        decl(&self.module, "glitch_time_ms", i64_ty.fn_type(&[], false));
        decl(&self.module, "glitch_term_is_tty", i8_ty.fn_type(&[], false));
        decl(&self.module, "glitch_term_raw_mode", i8_ty.fn_type(&[i8_ty.into()], false));
        decl(&self.module, "glitch_term_read_byte", i64_ty.fn_type(&[], false));
        decl(&self.module, "glitch_term_size", void_ty.fn_type(&[ptr.into(), ptr.into()], false));
    }

    fn declare_user_functions(&mut self) {
        // Predeclare struct types as opaque-ish named structs then set bodies.
        for def in &self.program.structs {
            let st = self.context.opaque_struct_type(&def.symbol);
            self.struct_types.insert(def.id, st);
        }
        for def in &self.program.structs {
            let fields: Vec<BasicTypeEnum<'ctx>> = def.fields.iter().map(|f| self.ll_ty(&f.ty)).collect();
            self.struct_types[&def.id].set_body(&fields, false);
        }

        for func in &self.program.functions {
            let mut params: Vec<BasicMetadataTypeEnum<'ctx>> = Vec::new();
            for p in &func.params {
                if p.mode.is_ref() {
                    params.push(self.ptr_ty().into());
                } else {
                    params.push(self.ll_ty(&p.ty).into());
                }
            }
            // Extern/runtime ABI uses i8 for bool params/returns (C ABI friendly).
            if func.is_extern {
                params = Vec::new();
                for p in &func.params {
                    if p.mode.is_ref() {
                        params.push(self.ptr_ty().into());
                    } else if p.ty == hir::Ty::Bool {
                        params.push(self.context.i8_type().into());
                    } else {
                        params.push(self.ll_ty(&p.ty).into());
                    }
                }
            }
            let fn_ty = if func.ret == hir::Ty::Void {
                self.context.void_type().fn_type(&params, false)
            } else if func.is_extern && func.ret == hir::Ty::Bool {
                self.context.i8_type().fn_type(&params, false)
            } else {
                match self.ll_value_ty(&func.ret) {
                    Some(ret) => ret.fn_type(&params, false),
                    None => self.context.void_type().fn_type(&params, false),
                }
            };
            let fv = if let Some(existing) = self.module.get_function(&func.symbol) {
                // If stdlib/runtime decls were predeclared, reuse them.
                existing
            } else {
                self.module.add_function(&func.symbol, fn_ty, None)
            };
            self.fn_values.insert(func.id, fv);
        }
    }

    fn runtime(&self, name: &str) -> FunctionValue<'ctx> {
        self.module.get_function(name).unwrap_or_else(|| panic!("missing runtime function {name}"))
    }

    fn verify(&self) -> Result<(), Diagnostic> {
        self.module
            .verify()
            .map_err(|e| diag(format!("LLVM module verification failed: {}", e.to_string())))
    }

    fn optimize(&self, opt: &str) -> Result<(), Diagnostic> {
        let passes = match opt {
            "0" | "none" => "default<O0>",
            "1" => "default<O1>",
            "2" => "default<O2>",
            "3" => "default<O3>",
            "s" => "default<Os>",
            "z" => "default<Oz>",
            other => {
                return Err(diag(format!(
                    "unknown optimization level `{other}` (expected 0,1,2,3,s,z)"
                )));
            }
        };
        let config = InitializationConfig::default();
        Target::initialize_native(&config).map_err(|e| diag(e.to_string()))?;
        let triple = TargetMachine::get_default_triple();
        let target = Target::from_triple(&triple).map_err(|e| diag(e.to_string()))?;
        let machine = target
            .create_target_machine(
                &triple,
                TargetMachine::get_host_cpu_name().to_str().unwrap_or("generic"),
                TargetMachine::get_host_cpu_features().to_str().unwrap_or(""),
                OptimizationLevel::Default,
                RelocMode::PIC,
                CodeModel::Default,
            )
            .ok_or_else(|| diag("failed to create target machine for optimization"))?;
        let options = PassBuilderOptions::create();
        // Always include mem2reg through the standard pipelines; O0 still gives
        // us a clean promotable-alloca result in practice and explicit pipelines
        // can be requested via opt level.
        self.module
            .run_passes(passes, &machine, options)
            .map_err(|e| diag(format!("LLVM pass pipeline failed: {}", e.to_string())))
    }

    fn define_functions(&mut self) -> Result<(), Diagnostic> {
        let funcs = self.program.functions.clone();
        for func in &funcs {
            if func.is_extern || func.body.is_none() {
                continue;
            }
            let fv = self.fn_values[&func.id];
            let entry = self.context.append_basic_block(fv, "entry");
            self.builder.position_at_end(entry);

            let mut lower = FnLower {
                cg: self,
                fn_value: fv,
                function: func,
                locals: HashMap::new(),
                loop_stack: Vec::new(),
                current_block_terminated: false,
            };
            lower.alloc_locals()?;
            lower.store_params()?;
            lower.emit_block(func.body.as_ref().unwrap())?;
            if !lower.current_block_terminated {
                if func.ret == hir::Ty::Void {
                    lower.cg.builder.build_return(None).map_err(|e| diag(e.to_string()))?;
                } else {
                    let zero = lower.default_value(&func.ret);
                    lower.cg.builder.build_return(Some(&zero)).map_err(|e| diag(e.to_string()))?;
                }
            }
        }
        Ok(())
    }

    fn emit_main_wrapper(&mut self) -> Result<(), Diagnostic> {
        let Some(entry) = self.program.entry else {
            return Ok(());
        };
        let entry_fn = &self.program.functions[entry.0 as usize];
        let fv = self.fn_values[&entry];
        let i32_ty = self.context.i32_type();
        let main_ty = i32_ty.fn_type(&[], false);
        let main = self.module.add_function("main", main_ty, None);
        let block = self.context.append_basic_block(main, "entry");
        self.builder.position_at_end(block);
        if entry_fn.ret == hir::Ty::Void {
            self.builder
                .build_call(fv, &[], "call_main")
                .map_err(|e| diag(e.to_string()))?;
            self.builder
                .build_return(Some(&i32_ty.const_int(0, false)))
                .map_err(|e| diag(e.to_string()))?;
        } else {
            let call = self
                .builder
                .build_call(fv, &[], "call_main")
                .map_err(|e| diag(e.to_string()))?;
            let value = call
                .try_as_basic_value()
                .basic()
                .ok_or_else(|| diag("entry function did not return a value"))?;
            let int_val = value.into_int_value();
            let cast = self
                .builder
                .build_int_cast(int_val, i32_ty, "exit_code")
                .map_err(|e| diag(e.to_string()))?;
            self.builder
                .build_return(Some(&cast))
                .map_err(|e| diag(e.to_string()))?;
        }
        Ok(())
    }
}

impl<'ctx, 'a, 'b> FnLower<'ctx, 'a, 'b> {
    fn alloc_locals(&mut self) -> Result<(), Diagnostic> {
        let entry = self.fn_value.get_first_basic_block().ok_or_else(|| diag("function missing entry block"))?;
        // place builder at entry for allocas (already is)
        let builder = self.cg.context.create_builder();
        if let Some(first) = entry.get_first_instruction() {
            builder.position_before(&first);
        } else {
            builder.position_at_end(entry);
        }
        for local in &self.function.locals {
            let name = format!("_l{}", local.id.0);
            let alloca_ty = match local.storage {
                hir::LocalStorage::Ref { .. } => self.cg.ptr_ty().into(),
                hir::LocalStorage::Value => self.cg.ll_ty(&local.ty),
            };
            let ptr = builder.build_alloca(alloca_ty, &name).map_err(|e| diag(e.to_string()))?;
            let ref_mode = match local.storage {
                hir::LocalStorage::Ref { mutable } => Some(mutable),
                hir::LocalStorage::Value => None,
            };
            self.locals.insert(local.id, LocalSlot { ptr, ty: local.ty.clone(), ref_mode });
        }
        Ok(())
    }

    fn store_params(&mut self) -> Result<(), Diagnostic> {
        for (i, _param) in self.function.params.iter().enumerate() {
            let value = self.fn_value.get_nth_param(i as u32).ok_or_else(|| diag("missing llvm param"))?;
            let local_id = hir::LocalId(i as u32);
            let slot = self.locals.get(&local_id).ok_or_else(|| diag("missing local slot for param"))?.clone();
            self.cg.builder.build_store(slot.ptr, value).map_err(|e| diag(e.to_string()))?;
        }
        Ok(())
    }

    fn emit_block(&mut self, block: &hir::Block) -> Result<(), Diagnostic> {
        for stmt in &block.stmts {
            if self.current_block_terminated {
                break;
            }
            self.emit_stmt(stmt)?;
        }
        Ok(())
    }

    fn emit_stmt(&mut self, stmt: &hir::Stmt) -> Result<(), Diagnostic> {
        match &stmt.kind {
            hir::StmtKind::Let { local, init } => {
                let v = self.emit_expr(init)?;
                let slot = self.locals.get(local).ok_or_else(|| diag("unknown local"))?.clone();
                if let Some(val) = v {
                    self.cg.builder.build_store(slot.ptr, val).map_err(|e| diag(e.to_string()))?;
                }
            }
            hir::StmtKind::Assign { place, op, value } => {
                let rhs = self.emit_expr(value)?.ok_or_else(|| diag("assignment rhs has no value"))?;
                let (ptr, pty) = self.place_ptr(place)?;
                let new_val = if matches!(op, hir::AssignOp::Assign) {
                    rhs
                } else {
                    let cur = self.load_ptr(ptr, &pty, "assign_cur")?;
                    self.emit_binary(match op {
                        hir::AssignOp::Add => hir::BinaryOp::Add,
                        hir::AssignOp::Sub => hir::BinaryOp::Sub,
                        hir::AssignOp::Mul => hir::BinaryOp::Mul,
                        hir::AssignOp::Div => hir::BinaryOp::Div,
                        hir::AssignOp::Rem => hir::BinaryOp::Rem,
                        hir::AssignOp::Assign => unreachable!(),
                    }, cur, rhs, &pty, &value.ty)?
                };
                self.cg.builder.build_store(ptr, new_val).map_err(|e| diag(e.to_string()))?;
            }
            hir::StmtKind::Write(expr) => {
                let val = self.emit_expr(expr)?.ok_or_else(|| diag("write missing value"))?;
                self.emit_write(val, &expr.ty)?;
                self.cg.builder.build_call(self.cg.runtime("glitch_write_nl"), &[], "").map_err(|e| diag(e.to_string()))?;
            }
            hir::StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    let v = self.emit_expr(expr)?;
                    if let Some(v) = v {
                        let v = self.coerce(v, &expr.ty, &self.function.ret)?;
                        self.cg.builder.build_return(Some(&v)).map_err(|e| diag(e.to_string()))?;
                    } else {
                        self.cg.builder.build_return(None).map_err(|e| diag(e.to_string()))?;
                    }
                } else {
                    self.cg.builder.build_return(None).map_err(|e| diag(e.to_string()))?;
                }
                self.current_block_terminated = true;
            }
            hir::StmtKind::Expr(expr) => { let _ = self.emit_expr(expr)?; }
            hir::StmtKind::If { branches, else_branch } => {
                self.emit_if(branches, else_branch.as_ref())?;
            }
            hir::StmtKind::While { cond, body } => {
                self.emit_while(cond, body)?;
            }
            hir::StmtKind::Loop { body } => {
                self.emit_loop(body)?;
            }
            hir::StmtKind::Break => {
                let target = self.loop_stack.last().ok_or_else(|| diag("break outside loop"))?.break_bb;
                self.cg.builder.build_unconditional_branch(target).map_err(|e| diag(e.to_string()))?;
                self.current_block_terminated = true;
            }
            hir::StmtKind::Continue => {
                let target = self.loop_stack.last().ok_or_else(|| diag("continue outside loop"))?.continue_bb;
                self.cg.builder.build_unconditional_branch(target).map_err(|e| diag(e.to_string()))?;
                self.current_block_terminated = true;
            }
            hir::StmtKind::ForRange { local, start, end, inclusive, step, body } => {
                self.emit_for_range(*local, start, end, *inclusive, step.as_ref(), body)?;
            }
            hir::StmtKind::ForEach { local, iter, elem_ty, kind, body } => {
                self.emit_for_each(*local, iter, elem_ty, *kind, body)?;
            }
            hir::StmtKind::Match { scrutinee, arms } => {
                self.emit_match(scrutinee, arms)?;
            }
            hir::StmtKind::Do(block) => self.emit_block(block)?,
            hir::StmtKind::Ensure { body, ensure } => {
                // No unwinding/panic catching yet; execute body then ensure.
                self.emit_block(body)?;
                if !self.current_block_terminated {
                    self.emit_block(ensure)?;
                }
            }
            hir::StmtKind::Assert { cond, message } => {
                let cond = self.emit_expr(cond)?.ok_or_else(|| diag("assert cond"))?.into_int_value();
                let fail = self.cg.context.append_basic_block(self.fn_value, "assert.fail");
                let ok = self.cg.context.append_basic_block(self.fn_value, "assert.ok");
                self.cg.builder.build_conditional_branch(cond, ok, fail).map_err(|e| diag(e.to_string()))?;
                self.cg.builder.position_at_end(fail);
                let (ptr, len) = if let Some(msg) = message {
                    self.emit_string_value(msg)?
                } else {
                    self.const_string("assertion failed")
                };
                self.cg.builder.build_call(self.cg.runtime("glitch_panic"), &[ptr.into(), len.into()], "").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_unreachable().map_err(|e| diag(e.to_string()))?;
                self.cg.builder.position_at_end(ok);
            }
            hir::StmtKind::Panic(expr) => {
                let (ptr, len) = self.emit_string_value(expr)?;
                self.cg.builder.build_call(self.cg.runtime("glitch_panic"), &[ptr.into(), len.into()], "").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_unreachable().map_err(|e| diag(e.to_string()))?;
                self.current_block_terminated = true;
            }
        }
        Ok(())
    }

    fn emit_if(&mut self, branches: &[(hir::Expr, hir::Block)], else_branch: Option<&hir::Block>) -> Result<(), Diagnostic> {
        let end_bb = self.cg.context.append_basic_block(self.fn_value, "if.end");
        for (i, (cond, body)) in branches.iter().enumerate() {
            let then_bb = self.cg.context.append_basic_block(self.fn_value, &format!("if.then{i}"));
            let next_bb = if i + 1 < branches.len() || else_branch.is_some() {
                self.cg.context.append_basic_block(self.fn_value, &format!("if.next{i}"))
            } else {
                end_bb
            };
            let condv = self.emit_expr(cond)?.ok_or_else(|| diag("if cond"))?.into_int_value();
            self.cg.builder.build_conditional_branch(condv, then_bb, next_bb).map_err(|e| diag(e.to_string()))?;

            self.cg.builder.position_at_end(then_bb);
            self.current_block_terminated = false;
            self.emit_block(body)?;
            if !self.current_block_terminated {
                self.cg.builder.build_unconditional_branch(end_bb).map_err(|e| diag(e.to_string()))?;
            }
            self.cg.builder.position_at_end(next_bb);
            self.current_block_terminated = false;
            if next_bb == end_bb && i + 1 == branches.len() && else_branch.is_none() {
                // nothing
            }
        }
        if let Some(else_block) = else_branch {
            self.current_block_terminated = false;
            self.emit_block(else_block)?;
            if !self.current_block_terminated {
                self.cg.builder.build_unconditional_branch(end_bb).map_err(|e| diag(e.to_string()))?;
            }
        }
        self.cg.builder.position_at_end(end_bb);
        self.current_block_terminated = false;
        Ok(())
    }

    fn emit_while(&mut self, cond: &hir::Expr, body: &hir::Block) -> Result<(), Diagnostic> {
        let cond_bb = self.cg.context.append_basic_block(self.fn_value, "while.cond");
        let body_bb = self.cg.context.append_basic_block(self.fn_value, "while.body");
        let end_bb = self.cg.context.append_basic_block(self.fn_value, "while.end");
        self.cg.builder.build_unconditional_branch(cond_bb).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.position_at_end(cond_bb);
        let condv = self.emit_expr(cond)?.ok_or_else(|| diag("while cond"))?.into_int_value();
        self.cg.builder.build_conditional_branch(condv, body_bb, end_bb).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.position_at_end(body_bb);
        self.current_block_terminated = false;
        self.loop_stack.push(LoopTargets { break_bb: end_bb, continue_bb: cond_bb });
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.current_block_terminated {
            self.cg.builder.build_unconditional_branch(cond_bb).map_err(|e| diag(e.to_string()))?;
        }
        self.cg.builder.position_at_end(end_bb);
        self.current_block_terminated = false;
        Ok(())
    }

    fn emit_loop(&mut self, body: &hir::Block) -> Result<(), Diagnostic> {
        let body_bb = self.cg.context.append_basic_block(self.fn_value, "loop.body");
        let end_bb = self.cg.context.append_basic_block(self.fn_value, "loop.end");
        self.cg.builder.build_unconditional_branch(body_bb).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.position_at_end(body_bb);
        self.current_block_terminated = false;
        self.loop_stack.push(LoopTargets { break_bb: end_bb, continue_bb: body_bb });
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.current_block_terminated {
            self.cg.builder.build_unconditional_branch(body_bb).map_err(|e| diag(e.to_string()))?;
        }
        self.cg.builder.position_at_end(end_bb);
        self.current_block_terminated = false;
        Ok(())
    }

    fn emit_for_range(&mut self, local: hir::LocalId, start: &hir::Expr, end: &hir::Expr, inclusive: bool, step: Option<&hir::Expr>, body: &hir::Block) -> Result<(), Diagnostic> {
        let startv = self.emit_expr(start)?.ok_or_else(|| diag("range start"))?.into_int_value();
        let endv = self.emit_expr(end)?.ok_or_else(|| diag("range end"))?.into_int_value();
        let stepv = if let Some(step) = step {
            self.emit_expr(step)?.ok_or_else(|| diag("range step"))?.into_int_value()
        } else {
            self.cg.context.i64_type().const_int(1, false)
        };
        let slot = self.locals.get(&local).ok_or_else(|| diag("missing range local"))?.clone();
        self.cg.builder.build_store(slot.ptr, startv).map_err(|e| diag(e.to_string()))?;

        let cond_bb = self.cg.context.append_basic_block(self.fn_value, "for.cond");
        let body_bb = self.cg.context.append_basic_block(self.fn_value, "for.body");
        let step_bb = self.cg.context.append_basic_block(self.fn_value, "for.step");
        let end_bb = self.cg.context.append_basic_block(self.fn_value, "for.end");
        self.cg.builder.build_unconditional_branch(cond_bb).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.position_at_end(cond_bb);
        let cur = self.cg.builder.build_load(self.cg.context.i64_type(), slot.ptr, "for.cur").map_err(|e| diag(e.to_string()))?.into_int_value();
        let pred = if inclusive { inkwell::IntPredicate::SLE } else { inkwell::IntPredicate::SLT };
        let cmp = self.cg.builder.build_int_compare(pred, cur, endv, "for.cmp").map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_conditional_branch(cmp, body_bb, end_bb).map_err(|e| diag(e.to_string()))?;

        self.cg.builder.position_at_end(body_bb);
        self.current_block_terminated = false;
        self.loop_stack.push(LoopTargets { break_bb: end_bb, continue_bb: step_bb });
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.current_block_terminated {
            self.cg.builder.build_unconditional_branch(step_bb).map_err(|e| diag(e.to_string()))?;
        }

        self.cg.builder.position_at_end(step_bb);
        let cur2 = self.cg.builder.build_load(self.cg.context.i64_type(), slot.ptr, "for.cur2").map_err(|e| diag(e.to_string()))?.into_int_value();
        let next = self.cg.builder.build_int_add(cur2, stepv, "for.next").map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_store(slot.ptr, next).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_unconditional_branch(cond_bb).map_err(|e| diag(e.to_string()))?;

        self.cg.builder.position_at_end(end_bb);
        self.current_block_terminated = false;
        Ok(())
    }



    fn emit_match(&mut self, scrutinee: &hir::Expr, arms: &[hir::MatchArm]) -> Result<(), Diagnostic> {
        let scrut_val = self.emit_expr(scrutinee)?.ok_or_else(|| diag("match scrutinee"))?;
        let end_bb = self.cg.context.append_basic_block(self.fn_value, "match.end");
        for (i, arm) in arms.iter().enumerate() {
            let arm_bb = self.cg.context.append_basic_block(self.fn_value, &format!("match.arm{i}"));
            let is_last = i + 1 == arms.len();
            let next_bb = if is_last {
                end_bb
            } else {
                self.cg.context.append_basic_block(self.fn_value, &format!("match.next{i}"))
            };
            let cond = self.emit_pattern_test(&arm.pattern, scrut_val, &scrutinee.ty)?;
            self.cg.builder.build_conditional_branch(cond, arm_bb, next_bb).map_err(|e| diag(e.to_string()))?;

            self.cg.builder.position_at_end(arm_bb);
            self.current_block_terminated = false;
            self.emit_pattern_bind(&arm.pattern, scrut_val, &scrutinee.ty)?;
            self.emit_block(&arm.body)?;
            if !self.current_block_terminated {
                self.cg.builder.build_unconditional_branch(end_bb).map_err(|e| diag(e.to_string()))?;
            }

            self.cg.builder.position_at_end(next_bb);
            self.current_block_terminated = false;
        }
        // end_bb is already positioned as current block for last arm fallthrough/no-arms case.
        // Ensure we're positioned at end.
        self.cg.builder.position_at_end(end_bb);
        self.current_block_terminated = false;
        Ok(())
    }

    fn emit_pattern_test(&mut self, pattern: &hir::Pattern, val: BasicValueEnum<'ctx>, ty: &hir::Ty) -> Result<IntValue<'ctx>, Diagnostic> {
        Ok(match pattern {
            hir::Pattern::Wildcard | hir::Pattern::Binding { .. } => self.cg.context.bool_type().const_int(1, false),
            hir::Pattern::Int(v) => {
                let lhs = val.into_int_value();
                let rhs = self.cg.context.i64_type().const_int(*v as u64, true);
                self.cg.builder.build_int_compare(inkwell::IntPredicate::EQ, lhs, rhs, "pm.int").map_err(|e| diag(e.to_string()))?
            }
            hir::Pattern::Float(v) => {
                let lhs = val.into_float_value();
                let rhs = self.cg.context.f64_type().const_float(*v);
                self.cg.builder.build_float_compare(inkwell::FloatPredicate::OEQ, lhs, rhs, "pm.float").map_err(|e| diag(e.to_string()))?
            }
            hir::Pattern::Bool(v) => {
                let lhs = val.into_int_value();
                let rhs = self.cg.context.bool_type().const_int(*v as u64, false);
                self.cg.builder.build_int_compare(inkwell::IntPredicate::EQ, lhs, rhs, "pm.bool").map_err(|e| diag(e.to_string()))?
            }
            hir::Pattern::Str(s) => {
                let (lp, ll) = self.string_parts(val, ty)?;
                let (rp, rl) = self.const_string(s);
                let eq = self.cg.builder.build_call(self.cg.runtime("glitch_str_eq"), &[lp.into(), ll.into(), rp.into(), rl.into()], "pm.streq").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_int_value();
                self.cg.builder.build_int_compare(inkwell::IntPredicate::NE, eq, self.cg.context.i8_type().const_zero(), "pm.str").map_err(|e| diag(e.to_string()))?
            }
            hir::Pattern::Enum { ctor, fields } => {
                let sv = val.into_struct_value();
                let tag = self.cg.builder.build_extract_value(sv, 0, "pm.tag").unwrap().into_int_value();
                let want = self.cg.context.i32_type().const_int(ctor.tag() as u64, false);
                let mut cond = self.cg.builder.build_int_compare(inkwell::IntPredicate::EQ, tag, want, "pm.tag.eq").map_err(|e| diag(e.to_string()))?;
                if !fields.is_empty() {
                    // test nested patterns by loading payload
                    let payload = self.cg.builder.build_extract_value(sv, 1, "pm.payload").unwrap().into_pointer_value();
                    let field_tys = self.ctor_field_tys(ctor, ty);
                    let payload_ty = self.payload_struct_ty(&field_tys);
                    let typed_payload = self.cg.builder.build_pointer_cast(payload, self.cg.ptr_ty(), "pm.payload.typed").map_err(|e| diag(e.to_string()))?;
                    for (i, fpat) in fields.iter().enumerate() {
                        let fty = field_tys.get(i).cloned().unwrap_or(hir::Ty::Error);
                        let gep = self.cg.builder.build_struct_gep(payload_ty, typed_payload, i as u32, "pm.f.ptr").map_err(|e| diag(e.to_string()))?;
                        let fval = self.cg.builder.build_load(self.cg.ll_ty(&fty), gep, "pm.f").map_err(|e| diag(e.to_string()))?;
                        let fcond = self.emit_pattern_test(fpat, fval, &fty)?;
                        cond = self.cg.builder.build_and(cond, fcond, "pm.and").map_err(|e| diag(e.to_string()))?;
                    }
                }
                cond
            }
            hir::Pattern::Or(patterns) => {
                let mut cond = self.cg.context.bool_type().const_int(0, false);
                for p in patterns {
                    let c = self.emit_pattern_test(p, val, ty)?;
                    cond = self.cg.builder.build_or(cond, c, "pm.or").map_err(|e| diag(e.to_string()))?;
                }
                cond
            }
        })
    }

    fn emit_pattern_bind(&mut self, pattern: &hir::Pattern, val: BasicValueEnum<'ctx>, ty: &hir::Ty) -> Result<(), Diagnostic> {
        match pattern {
            hir::Pattern::Binding { local, .. } => {
                let slot = self.locals.get(local).ok_or_else(|| diag("missing pattern binding local"))?.clone();
                self.cg.builder.build_store(slot.ptr, val).map_err(|e| diag(e.to_string()))?;
            }
            hir::Pattern::Enum { ctor, fields } => {
                if !fields.is_empty() {
                    let sv = val.into_struct_value();
                    let payload = self.cg.builder.build_extract_value(sv, 1, "pb.payload").unwrap().into_pointer_value();
                    let field_tys = self.ctor_field_tys(ctor, ty);
                    let payload_ty = self.payload_struct_ty(&field_tys);
                    let typed_payload = self.cg.builder.build_pointer_cast(payload, self.cg.ptr_ty(), "pb.payload.typed").map_err(|e| diag(e.to_string()))?;
                    for (i, fpat) in fields.iter().enumerate() {
                        let fty = field_tys.get(i).cloned().unwrap_or(hir::Ty::Error);
                        let gep = self.cg.builder.build_struct_gep(payload_ty, typed_payload, i as u32, "pb.f.ptr").map_err(|e| diag(e.to_string()))?;
                        let fval = self.cg.builder.build_load(self.cg.ll_ty(&fty), gep, "pb.f").map_err(|e| diag(e.to_string()))?;
                        self.emit_pattern_bind(fpat, fval, &fty)?;
                    }
                }
            }
            hir::Pattern::Or(patterns) => {
                // Bind from first pattern that has bindings; conservative: bind using first.
                if let Some(first) = patterns.first() {
                    self.emit_pattern_bind(first, val, ty)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn ctor_field_tys(&self, ctor: &hir::Ctor, scrutinee_ty: &hir::Ty) -> Vec<hir::Ty> {
        match ctor {
            hir::Ctor::User { enum_id, variant } => {
                let def = &self.cg.program.enums[enum_id.0 as usize];
                def.variants.get(*variant as usize).map(|v| v.fields.iter().map(|(_, t)| t.clone()).collect()).unwrap_or_default()
            }
            hir::Ctor::OptionSome => match scrutinee_ty {
                hir::Ty::Option(inner) => vec![(**inner).clone()],
                _ => vec![hir::Ty::Any],
            },
            hir::Ctor::ResultOk => match scrutinee_ty {
                hir::Ty::Result(ok, _) => vec![(**ok).clone()],
                _ => vec![hir::Ty::Any],
            },
            hir::Ctor::ResultErr => match scrutinee_ty {
                hir::Ty::Result(_, err) => vec![(**err).clone()],
                _ => vec![hir::Ty::Any],
            },
            hir::Ctor::OptionNone => vec![],
        }
    }

    fn payload_struct_ty(&self, fields: &[hir::Ty]) -> StructType<'ctx> {
        let tys: Vec<BasicTypeEnum<'ctx>> = fields.iter().map(|t| self.cg.ll_ty(t)).collect();
        self.cg.context.struct_type(&tys, false)
    }
    fn emit_for_each(&mut self, local: hir::LocalId, iter: &hir::Expr, elem_ty: &hir::Ty, kind: hir::IterKind, body: &hir::Block) -> Result<(), Diagnostic> {
        let iter_val = self.emit_expr(iter)?.ok_or_else(|| diag("for-each iter"))?;
        let idx_ptr = self.cg.builder.build_alloca(self.cg.context.i64_type(), "fe.idx").map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_store(idx_ptr, self.cg.context.i64_type().const_zero()).map_err(|e| diag(e.to_string()))?;
        let (data_ptr, len_val) = match kind {
            hir::IterKind::Array => {
                let arr = iter_val.into_struct_value();
                let data = self.cg.builder.build_extract_value(arr, 0, "fe.data").unwrap().into_pointer_value();
                let len = self.cg.builder.build_extract_value(arr, 1, "fe.len").unwrap().into_int_value();
                (data, len)
            }
            hir::IterKind::Str | hir::IterKind::Bytes => {
                let sv = iter_val.into_struct_value();
                let data = self.cg.builder.build_extract_value(sv, 0, "fe.data").unwrap().into_pointer_value();
                let len = self.cg.builder.build_extract_value(sv, 1, "fe.len").unwrap().into_int_value();
                (data, len)
            }
        };
        let cond_bb = self.cg.context.append_basic_block(self.fn_value, "fe.cond");
        let body_bb = self.cg.context.append_basic_block(self.fn_value, "fe.body");
        let step_bb = self.cg.context.append_basic_block(self.fn_value, "fe.step");
        let end_bb = self.cg.context.append_basic_block(self.fn_value, "fe.end");
        self.cg.builder.build_unconditional_branch(cond_bb).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.position_at_end(cond_bb);
        let cur = self.cg.builder.build_load(self.cg.context.i64_type(), idx_ptr, "fe.cur").map_err(|e| diag(e.to_string()))?.into_int_value();
        let cmp = self.cg.builder.build_int_compare(inkwell::IntPredicate::SLT, cur, len_val, "fe.cmp").map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_conditional_branch(cmp, body_bb, end_bb).map_err(|e| diag(e.to_string()))?;

        self.cg.builder.position_at_end(body_bb);
        self.current_block_terminated = false;
        let elem_val = match kind {
            hir::IterKind::Array => {
                let elem_ll = self.cg.ll_ty(elem_ty);
                let gep = unsafe { self.cg.builder.build_gep(elem_ll, data_ptr, &[cur], "fe.elem.ptr").map_err(|e| diag(e.to_string()))? };
                self.cg.builder.build_load(elem_ll, gep, "fe.elem").map_err(|e| diag(e.to_string()))?
            }
            hir::IterKind::Bytes | hir::IterKind::Str => {
                let gep = unsafe { self.cg.builder.build_gep(self.cg.context.i8_type(), data_ptr, &[cur], "fe.byte.ptr").map_err(|e| diag(e.to_string()))? };
                let b = self.cg.builder.build_load(self.cg.context.i8_type(), gep, "fe.byte").map_err(|e| diag(e.to_string()))?.into_int_value();
                self.cg.builder.build_int_z_extend(b, self.cg.context.i64_type(), "fe.byte.i64").map_err(|e| diag(e.to_string()))?.into()
            }
        };
        let slot = self.locals.get(&local).ok_or_else(|| diag("missing for-each local"))?.clone();
        self.cg.builder.build_store(slot.ptr, elem_val).map_err(|e| diag(e.to_string()))?;
        self.loop_stack.push(LoopTargets { break_bb: end_bb, continue_bb: step_bb });
        self.emit_block(body)?;
        self.loop_stack.pop();
        if !self.current_block_terminated {
            self.cg.builder.build_unconditional_branch(step_bb).map_err(|e| diag(e.to_string()))?;
        }

        self.cg.builder.position_at_end(step_bb);
        let cur2 = self.cg.builder.build_load(self.cg.context.i64_type(), idx_ptr, "fe.cur2").map_err(|e| diag(e.to_string()))?.into_int_value();
        let next = self.cg.builder.build_int_add(cur2, self.cg.context.i64_type().const_int(1, false), "fe.next").map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_store(idx_ptr, next).map_err(|e| diag(e.to_string()))?;
        self.cg.builder.build_unconditional_branch(cond_bb).map_err(|e| diag(e.to_string()))?;

        self.cg.builder.position_at_end(end_bb);
        self.current_block_terminated = false;
        Ok(())
    }
    fn emit_write(&mut self, value: BasicValueEnum<'ctx>, ty: &hir::Ty) -> Result<(), Diagnostic> {
        match ty {
            hir::Ty::Int => { self.cg.builder.build_call(self.cg.runtime("glitch_write_i64"), &[value.into()], "").map_err(|e| diag(e.to_string()))?; }
            hir::Ty::Float => { self.cg.builder.build_call(self.cg.runtime("glitch_write_f64"), &[value.into()], "").map_err(|e| diag(e.to_string()))?; }
            hir::Ty::Bool => {
                let b = value.into_int_value();
                let z = self.cg.builder.build_int_z_extend(b, self.cg.context.i8_type(), "bool8").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_write_bool"), &[z.into()], "").map_err(|e| diag(e.to_string()))?;
            }
            hir::Ty::Str => {
                let sv = value.into_struct_value();
                let ptr = self.cg.builder.build_extract_value(sv, 0, "str.ptr").unwrap().into_pointer_value();
                let len = self.cg.builder.build_extract_value(sv, 1, "str.len").unwrap().into_int_value();
                self.cg.builder.build_call(self.cg.runtime("glitch_write_str"), &[ptr.into(), len.into()], "").map_err(|e| diag(e.to_string()))?;
            }
            _ => {
                // Fallback: print type name as string.
                let text = format!("<{}>", type_name(ty));
                let (p,l) = self.const_string(&text);
                self.cg.builder.build_call(self.cg.runtime("glitch_write_str"), &[p.into(), l.into()], "").map_err(|e| diag(e.to_string()))?;
            }
        }
        Ok(())
    }

    fn const_string(&self, s: &str) -> (PointerValue<'ctx>, IntValue<'ctx>) {
        let bytes = s.as_bytes();
        let i8_ty = self.cg.context.i8_type();
        let arr_ty = i8_ty.array_type(bytes.len() as u32);
        let global = self.cg.module.add_global(arr_ty, None, ".str");
        global.set_initializer(&self.cg.context.const_string(bytes, false));
        global.set_constant(true);
        let zero = self.cg.context.i32_type().const_zero();
        let ptr = unsafe {
            self.cg.builder.build_in_bounds_gep(arr_ty, global.as_pointer_value(), &[zero, zero], "str.data").unwrap()
        };
        let len = self.cg.context.i64_type().const_int(bytes.len() as u64, false);
        // cast [N x i8]* to i8* if needed? in opaque pointers it's ptr
        (ptr, len)
    }

    fn make_string_value(&self, ptr: PointerValue<'ctx>, len: IntValue<'ctx>) -> BasicValueEnum<'ctx> {
        let mut s = self.cg.string_ty.get_undef();
        s = self.cg.builder.build_insert_value(s, ptr, 0, "str.set.data").unwrap().into_struct_value();
        s = self.cg.builder.build_insert_value(s, len, 1, "str.set.len").unwrap().into_struct_value();
        s.into()
    }

    fn emit_string_value(&mut self, expr: &hir::Expr) -> Result<(PointerValue<'ctx>, IntValue<'ctx>), Diagnostic> {
        let v = self.emit_expr(expr)?.ok_or_else(|| diag("expected string value"))?;
        let sv = v.into_struct_value();
        let ptr = self.cg.builder.build_extract_value(sv, 0, "s.ptr").unwrap().into_pointer_value();
        let len = self.cg.builder.build_extract_value(sv, 1, "s.len").unwrap().into_int_value();
        Ok((ptr, len))
    }

    fn default_value(&self, ty: &hir::Ty) -> BasicValueEnum<'ctx> {
        match ty {
            hir::Ty::Int => self.cg.context.i64_type().const_zero().into(),
            hir::Ty::Float => self.cg.context.f64_type().const_zero().into(),
            hir::Ty::Bool => self.cg.context.bool_type().const_zero().into(),
            hir::Ty::Str => self.make_string_value(self.cg.ptr_ty().const_null(), self.cg.context.i64_type().const_zero()),
            hir::Ty::Bytes => {
                let mut s = self.cg.bytes_ty.get_undef();
                s = self.cg.builder.build_insert_value(s, self.cg.ptr_ty().const_null(), 0, "").unwrap().into_struct_value();
                s = self.cg.builder.build_insert_value(s, self.cg.context.i64_type().const_zero(), 1, "").unwrap().into_struct_value();
                s.into()
            }
            _ => self.cg.ll_ty(ty).const_zero(),
        }
    }

    fn load_ptr(&mut self, ptr: PointerValue<'ctx>, ty: &hir::Ty, name: &str) -> Result<BasicValueEnum<'ctx>, Diagnostic> {
        let ll = self.cg.ll_ty(ty);
        self.cg.builder.build_load(ll, ptr, name).map_err(|e| diag(e.to_string()))
    }

    fn place_ptr(&mut self, place: &hir::Place) -> Result<(PointerValue<'ctx>, hir::Ty), Diagnostic> {
        match place {
            hir::Place::Local(id) => {
                let slot = self.locals.get(id).ok_or_else(|| diag("unknown local in place"))?.clone();
                if let Some(_mutable) = slot.ref_mode {
                    let actual = self.cg.builder.build_load(self.cg.ptr_ty(), slot.ptr, "ref.load").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                    Ok((actual, slot.ty.clone()))
                } else {
                    Ok((slot.ptr, slot.ty.clone()))
                }
            }
            hir::Place::Field { base, index, ty } => {
                let (base_ptr, base_ty) = self.place_ptr(base)?;
                let struct_id = match base_ty {
                    hir::Ty::Struct(id) => id,
                    _ => return Err(diag("field base is not a struct")),
                };
                let st = self.cg.struct_types[&struct_id];
                let field_ptr = self.cg.builder.build_struct_gep(st, base_ptr, *index, "field.ptr").map_err(|e| diag(e.to_string()))?;
                Ok((field_ptr, ty.clone()))
            }
            hir::Place::Index { base, index, elem_ty } => {
                let (base_ptr, base_ty) = self.place_ptr(base)?;
                match base_ty {
                    hir::Ty::Array(_) => {
                        let arr = self.load_ptr(base_ptr, &base_ty, "arr.load")?.into_struct_value();
                        let data = self.cg.builder.build_extract_value(arr, 0, "arr.data").unwrap().into_pointer_value();
                        let idx = self.emit_expr(index)?.ok_or_else(|| diag("index expr"))?.into_int_value();
                        let elem_ll = self.cg.ll_ty(elem_ty);
                        let gep = unsafe { self.cg.builder.build_gep(elem_ll, data, &[idx], "elem.ptr").map_err(|e| diag(e.to_string()))? };
                        Ok((gep, elem_ty.clone()))
                    }
                    _ => Err(diag("indexing unsupported base type in place")),
                }
            }
        }
    }

    fn emit_expr(&mut self, expr: &hir::Expr) -> Result<Option<BasicValueEnum<'ctx>>, Diagnostic> {
        Ok(Some(match &expr.kind {
            hir::ExprKind::Int(v) => self.cg.context.i64_type().const_int(*v as u64, true).into(),
            hir::ExprKind::Float(v) => self.cg.context.f64_type().const_float(*v).into(),
            hir::ExprKind::Bool(v) => self.cg.context.bool_type().const_int(*v as u64, false).into(),
            hir::ExprKind::Str(s) => {
                let (p,l)=self.const_string(s);
                self.make_string_value(p,l)
            }
            hir::ExprKind::Bytes(b) => {
                let i8_ty = self.cg.context.i8_type();
                let arr_ty = i8_ty.array_type(b.len() as u32);
                let global = self.cg.module.add_global(arr_ty, None, ".bytes");
                global.set_initializer(&self.cg.context.const_string(b, false));
                global.set_constant(true);
                let zero = self.cg.context.i32_type().const_zero();
                let ptr = unsafe { self.cg.builder.build_in_bounds_gep(arr_ty, global.as_pointer_value(), &[zero, zero], "bytes.data").unwrap() };
                let len = self.cg.context.i64_type().const_int(b.len() as u64, false);
                let mut s = self.cg.bytes_ty.get_undef();
                s = self.cg.builder.build_insert_value(s, ptr, 0, "b.data").unwrap().into_struct_value();
                s = self.cg.builder.build_insert_value(s, len, 1, "b.len").unwrap().into_struct_value();
                s.into()
            }
            hir::ExprKind::Local(id) => {
                let slot = self.locals.get(id).ok_or_else(|| diag("unknown local"))?.clone();
                if slot.ref_mode.is_some() {
                    // loading a ref local gives the pointee pointer? for use as ref arg handled separately.
                    let p = self.cg.builder.build_load(self.cg.ptr_ty(), slot.ptr, "ref.param").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                    // Load pointee value for normal reads.
                    let ll = self.cg.ll_ty(&slot.ty);
                    self.cg.builder.build_load(ll, p, "ref.deref").map_err(|e| diag(e.to_string()))?
                } else {
                    self.load_ptr(slot.ptr, &slot.ty, "local.load")?
                }
            }
            hir::ExprKind::Const(c) => self.emit_const(c),
            hir::ExprKind::Binary { op, lhs, rhs } => {
                let l = self.emit_expr(lhs)?.ok_or_else(|| diag("lhs"))?;
                let r = self.emit_expr(rhs)?.ok_or_else(|| diag("rhs"))?;
                self.emit_binary(*op, l, r, &lhs.ty, &rhs.ty)?
            }
            hir::ExprKind::Unary { op, expr: inner } => {
                let v = self.emit_expr(inner)?.ok_or_else(|| diag("unary"))?;
                match op {
                    hir::UnaryOp::Neg => {
                        if inner.ty == hir::Ty::Float { self.cg.builder.build_float_neg(v.into_float_value(), "fneg").map_err(|e| diag(e.to_string()))?.into() }
                        else { self.cg.builder.build_int_neg(v.into_int_value(), "ineg").map_err(|e| diag(e.to_string()))?.into() }
                    }
                    hir::UnaryOp::Not => self.cg.builder.build_not(v.into_int_value(), "not").map_err(|e| diag(e.to_string()))?.into(),
                    hir::UnaryOp::BitNot => self.cg.builder.build_not(v.into_int_value(), "bnot").map_err(|e| diag(e.to_string()))?.into(),
                }
            }
            hir::ExprKind::Call { func, args } => {
                self.emit_call(*func, args)?
            }
            hir::ExprKind::Read { prompt } => {
                if let Some(p) = prompt {
                    let (ptr,len)=self.emit_string_value(p)?;
                    self.cg.builder.build_call(self.cg.runtime("glitch_write_str"), &[ptr.into(), len.into()], "").map_err(|e| diag(e.to_string()))?;
                }
                let out_data = self.cg.builder.build_alloca(self.cg.ptr_ty(), "read.data").map_err(|e| diag(e.to_string()))?;
                let out_len = self.cg.builder.build_alloca(self.cg.context.i64_type(), "read.len").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_read_line"), &[out_data.into(), out_len.into()], "").map_err(|e| diag(e.to_string()))?;
                let data = self.cg.builder.build_load(self.cg.ptr_ty(), out_data, "read.data.v").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                let len = self.cg.builder.build_load(self.cg.context.i64_type(), out_len, "read.len.v").map_err(|e| diag(e.to_string()))?.into_int_value();
                self.make_string_value(data, len)
            }
            hir::ExprKind::Cast { expr: inner } => {
                let v = self.emit_expr(inner)?.ok_or_else(|| diag("cast"))?;
                let from = &inner.ty;
                let to = &expr.ty;
                self.emit_cast(v, from, to)?
            }
            hir::ExprKind::Struct { def, fields } => {
                let st = self.cg.struct_types[def];
                let mut agg = st.get_undef();
                for (i, f) in fields.iter().enumerate() {
                    let v = self.emit_expr(f)?.ok_or_else(|| diag("struct field"))?;
                    agg = self.cg.builder.build_insert_value(agg, v, i as u32, "st").unwrap().into_struct_value();
                }
                agg.into()
            }
            hir::ExprKind::Array { elems, .. } => {
                let elem_ty = match &expr.ty {
                    hir::Ty::Array(inner) => inner.as_ref(),
                    _ => return Err(diag("array expr missing array type")),
                };
                let elem_ll = self.cg.ll_ty(elem_ty);
                let n = elems.len() as u64;
                let elem_size = elem_ll.size_of().unwrap_or(self.cg.context.i64_type().const_int(8, false));
                let count = self.cg.context.i64_type().const_int(std::cmp::max(n, 1), false);
                let size_bytes = self.cg.builder.build_int_mul(elem_size, count, "arr.bytes").map_err(|e| diag(e.to_string()))?;
                let data = self.cg.builder.build_call(self.cg.runtime("glitch_alloc"), &[size_bytes.into(), self.cg.context.i64_type().const_int(8, false).into()], "arr.alloc").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_pointer_value();
                for (i, e) in elems.iter().enumerate() {
                    let v = self.emit_expr(e)?.ok_or_else(|| diag("array elem"))?;
                    let idx = self.cg.context.i64_type().const_int(i as u64, false);
                    let gep = unsafe { self.cg.builder.build_gep(elem_ll, data, &[idx], "arr.elem.ptr").map_err(|e| diag(e.to_string()))? };
                    self.cg.builder.build_store(gep, v).map_err(|e| diag(e.to_string()))?;
                }
                let mut s = self.cg.array_ty.get_undef();
                s = self.cg.builder.build_insert_value(s, data, 0, "arr.data.set").unwrap().into_struct_value();
                s = self.cg.builder.build_insert_value(s, self.cg.context.i64_type().const_int(n, false), 1, "arr.len.set").unwrap().into_struct_value();
                s.into()
            }
            hir::ExprKind::Field { base, index } => {
                let basev = self.emit_expr(base)?.ok_or_else(|| diag("field base"))?.into_struct_value();
                self.cg.builder.build_extract_value(basev, *index, "field").unwrap()
            }
            hir::ExprKind::Index { base, index, elem_ty } => {
                let basev = self.emit_expr(base)?.ok_or_else(|| diag("index base"))?;
                let idx = self.emit_expr(index)?.ok_or_else(|| diag("index idx"))?.into_int_value();
                match &base.ty {
                    hir::Ty::Array(_) => {
                        let arr = basev.into_struct_value();
                        let data = self.cg.builder.build_extract_value(arr, 0, "arr.data").unwrap().into_pointer_value();
                        let elem_ll = self.cg.ll_ty(elem_ty);
                        let gep = unsafe { self.cg.builder.build_gep(elem_ll, data, &[idx], "idx.gep").map_err(|e| diag(e.to_string()))? };
                        self.cg.builder.build_load(elem_ll, gep, "idx.load").map_err(|e| diag(e.to_string()))?
                    }
                    hir::Ty::Bytes => {
                        let bv = basev.into_struct_value();
                        let data = self.cg.builder.build_extract_value(bv, 0, "bytes.data").unwrap().into_pointer_value();
                        let gep = unsafe { self.cg.builder.build_gep(self.cg.context.i8_type(), data, &[idx], "b.gep").map_err(|e| diag(e.to_string()))? };
                        let b = self.cg.builder.build_load(self.cg.context.i8_type(), gep, "b.load").map_err(|e| diag(e.to_string()))?.into_int_value();
                        self.cg.builder.build_int_z_extend(b, self.cg.context.i64_type(), "b2i").map_err(|e| diag(e.to_string()))?.into()
                    }
                    hir::Ty::Str => {
                        let sv = basev.into_struct_value();
                        let data = self.cg.builder.build_extract_value(sv, 0, "str.data").unwrap().into_pointer_value();
                        let gep = unsafe { self.cg.builder.build_gep(self.cg.context.i8_type(), data, &[idx], "c.gep").map_err(|e| diag(e.to_string()))? };
                        let c = self.cg.builder.build_load(self.cg.context.i8_type(), gep, "c.load").map_err(|e| diag(e.to_string()))?.into_int_value();
                        let ci = self.cg.builder.build_int_z_extend(c, self.cg.context.i64_type(), "c2i").map_err(|e| diag(e.to_string()))?;
                        ci.into()
                    }
                    _ => return Err(diag("indexing unsupported in LLVM backend for this type")),
                }
            }
            hir::ExprKind::Len(inner) => {
                let v = self.emit_expr(inner)?.ok_or_else(|| diag("len"))?;
                match &inner.ty {
                    hir::Ty::Str | hir::Ty::Bytes | hir::Ty::Array(_) => {
                        let sv = v.into_struct_value();
                        self.cg.builder.build_extract_value(sv, 1, "len").unwrap()
                    }
                    _ => self.cg.context.i64_type().const_zero().into(),
                }
            }
            hir::ExprKind::TypeOf(_) => {
                let (p,l)=self.const_string(&type_name(&expr.ty));
                self.make_string_value(p,l)
            }
            hir::ExprKind::Ctor { ctor, fields } => {
                // Tagged representation { i32 tag, ptr payload }.
                let tag = ctor.tag() as u64;
                let payload = if fields.is_empty() {
                    self.cg.ptr_ty().const_null()
                } else {
                    // store fields sequentially in heap as {field0, field1, ...}
                    let field_vals: Vec<BasicValueEnum<'ctx>> = fields.iter().map(|f| self.emit_expr(f).and_then(|v| v.ok_or_else(|| diag("ctor field")))).collect::<Result<_,_>>()?;
                    // Build a struct type for the payload.
                    let field_types: Vec<BasicTypeEnum<'ctx>> = field_vals.iter().map(|v| v.get_type()).collect();
                    let payload_ty = self.cg.context.struct_type(&field_types, false);
                    let size_bytes = payload_ty.size_of().unwrap_or(self.cg.context.i64_type().const_int((field_vals.len()*8) as u64, false));
                    let mem = self.cg.builder.build_call(self.cg.runtime("glitch_alloc"), &[size_bytes.into(), self.cg.context.i64_type().const_int(8,false).into()], "ctor.alloc").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_pointer_value();
                    let typed = self.cg.builder.build_pointer_cast(mem, self.cg.ptr_ty(), "ctor.payload").map_err(|e| diag(e.to_string()))?;
                    // store each field into a gep of struct
                    for (i, v) in field_vals.iter().enumerate() {
                        let gep = self.cg.builder.build_struct_gep(payload_ty, typed, i as u32, "ctor.f.ptr").map_err(|e| diag(e.to_string()))?;
                        self.cg.builder.build_store(gep, *v).map_err(|e| diag(e.to_string()))?;
                    }
                    typed
                };
                let mut s = self.cg.ll_ty(&expr.ty).into_struct_type().get_undef();
                s = self.cg.builder.build_insert_value(s, self.cg.context.i32_type().const_int(tag, false), 0, "ctor.tag").unwrap().into_struct_value();
                s = self.cg.builder.build_insert_value(s, payload, 1, "ctor.payload.set").unwrap().into_struct_value();
                s.into()
            }
            _ => return Err(diag(format!("unsupported expression in LLVM backend: {:?}", std::mem::discriminant(&expr.kind)))),
        }))
    }

    fn emit_const(&self, c: &hir::ConstValue) -> BasicValueEnum<'ctx> {
        match c {
            hir::ConstValue::Int(v) => self.cg.context.i64_type().const_int(*v as u64, true).into(),
            hir::ConstValue::Float(v) => self.cg.context.f64_type().const_float(*v).into(),
            hir::ConstValue::Bool(v) => self.cg.context.bool_type().const_int(*v as u64, false).into(),
            hir::ConstValue::Str(s) => { let (p,l)=self.const_string(s); self.make_string_value(p,l) }
            hir::ConstValue::Bytes(b) => {
                let (p,l)=self.const_string(&String::from_utf8_lossy(b));
                let mut s = self.cg.bytes_ty.get_undef();
                s = self.cg.builder.build_insert_value(s, p, 0, "").unwrap().into_struct_value();
                s = self.cg.builder.build_insert_value(s, l, 1, "").unwrap().into_struct_value();
                s.into()
            }
        }
    }

    fn emit_cast(&mut self, v: BasicValueEnum<'ctx>, from: &hir::Ty, to: &hir::Ty) -> Result<BasicValueEnum<'ctx>, Diagnostic> {
        Ok(match (from, to) {
            (hir::Ty::Int, hir::Ty::Float) => self.cg.builder.build_signed_int_to_float(v.into_int_value(), self.cg.context.f64_type(), "i2f").map_err(|e| diag(e.to_string()))?.into(),
            (hir::Ty::Float, hir::Ty::Int) => self.cg.builder.build_float_to_signed_int(v.into_float_value(), self.cg.context.i64_type(), "f2i").map_err(|e| diag(e.to_string()))?.into(),
            (hir::Ty::Bool, hir::Ty::Int) => self.cg.builder.build_int_z_extend(v.into_int_value(), self.cg.context.i64_type(), "b2i").map_err(|e| diag(e.to_string()))?.into(),
            (hir::Ty::Int, hir::Ty::Bool) => {
                let zero = self.cg.context.i64_type().const_zero();
                self.cg.builder.build_int_compare(inkwell::IntPredicate::NE, v.into_int_value(), zero, "i2b").map_err(|e| diag(e.to_string()))?.into()
            }
            (hir::Ty::Str, hir::Ty::Int) => {
                let sv = v.into_struct_value();
                let ptr = self.cg.builder.build_extract_value(sv, 0, "s2i.p").unwrap().into_pointer_value();
                let len = self.cg.builder.build_extract_value(sv, 1, "s2i.l").unwrap().into_int_value();
                self.cg.builder.build_call(self.cg.runtime("glitch_str_to_int"), &[ptr.into(), len.into()], "s2i").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap()
            }
            (hir::Ty::Str, hir::Ty::Float) => {
                let sv = v.into_struct_value();
                let ptr = self.cg.builder.build_extract_value(sv, 0, "s2f.p").unwrap().into_pointer_value();
                let len = self.cg.builder.build_extract_value(sv, 1, "s2f.l").unwrap().into_int_value();
                self.cg.builder.build_call(self.cg.runtime("glitch_str_to_float"), &[ptr.into(), len.into()], "s2f").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap()
            }
            _ if from == to => v,
            _ => v, // fallback
        })
    }

    fn emit_binary(&mut self, op: hir::BinaryOp, lhs: BasicValueEnum<'ctx>, rhs: BasicValueEnum<'ctx>, lty: &hir::Ty, rty: &hir::Ty) -> Result<BasicValueEnum<'ctx>, Diagnostic> {
        use hir::BinaryOp as O;
        if lty == &hir::Ty::Str || rty == &hir::Ty::Str {
            // string concat or compare
            let (lp, ll) = self.string_parts(lhs, lty)?;
            let (rp, rl) = self.string_parts(rhs, rty)?;
            return Ok(match op {
                O::Add => {
                    let out_data = self.cg.builder.build_alloca(self.cg.ptr_ty(), "cat.data").map_err(|e| diag(e.to_string()))?;
                    let out_len = self.cg.builder.build_alloca(self.cg.context.i64_type(), "cat.len").map_err(|e| diag(e.to_string()))?;
                    self.cg.builder.build_call(self.cg.runtime("glitch_str_concat"), &[lp.into(), ll.into(), rp.into(), rl.into(), out_data.into(), out_len.into()], "").map_err(|e| diag(e.to_string()))?;
                    let d = self.cg.builder.build_load(self.cg.ptr_ty(), out_data, "cat.d").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                    let l = self.cg.builder.build_load(self.cg.context.i64_type(), out_len, "cat.l").map_err(|e| diag(e.to_string()))?.into_int_value();
                    self.make_string_value(d,l)
                }
                O::Eq | O::Ne => {
                    let eq = self.cg.builder.build_call(self.cg.runtime("glitch_str_eq"), &[lp.into(), ll.into(), rp.into(), rl.into()], "streq").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_int_value();
                    let is_eq = self.cg.builder.build_int_compare(inkwell::IntPredicate::NE, eq, self.cg.context.i8_type().const_zero(), "eqbool").map_err(|e| diag(e.to_string()))?;
                    if matches!(op, O::Eq) { is_eq.into() } else { self.cg.builder.build_not(is_eq, "ne").map_err(|e| diag(e.to_string()))?.into() }
                }
                _ => return Err(diag("unsupported string operator")),
            });
        }

        let lt = if *lty == hir::Ty::Float || *rty == hir::Ty::Float { hir::Ty::Float } else { hir::Ty::Int };
        let lhs = self.coerce(lhs, lty, &lt)?;
        let rhs = self.coerce(rhs, rty, &lt)?;
        Ok(match lt {
            hir::Ty::Float => {
                let l = lhs.into_float_value(); let r = rhs.into_float_value();
                match op {
                    O::Add => self.cg.builder.build_float_add(l,r,"fadd").map_err(|e| diag(e.to_string()))?.into(),
                    O::Sub => self.cg.builder.build_float_sub(l,r,"fsub").map_err(|e| diag(e.to_string()))?.into(),
                    O::Mul => self.cg.builder.build_float_mul(l,r,"fmul").map_err(|e| diag(e.to_string()))?.into(),
                    O::Div => self.cg.builder.build_float_div(l,r,"fdiv").map_err(|e| diag(e.to_string()))?.into(),
                    O::Rem => self.cg.builder.build_float_rem(l,r,"frem").map_err(|e| diag(e.to_string()))?.into(),
                    O::Eq => self.cg.builder.build_float_compare(inkwell::FloatPredicate::OEQ,l,r,"feq").map_err(|e| diag(e.to_string()))?.into(),
                    O::Ne => self.cg.builder.build_float_compare(inkwell::FloatPredicate::ONE,l,r,"fne").map_err(|e| diag(e.to_string()))?.into(),
                    O::Lt => self.cg.builder.build_float_compare(inkwell::FloatPredicate::OLT,l,r,"flt").map_err(|e| diag(e.to_string()))?.into(),
                    O::Le => self.cg.builder.build_float_compare(inkwell::FloatPredicate::OLE,l,r,"fle").map_err(|e| diag(e.to_string()))?.into(),
                    O::Gt => self.cg.builder.build_float_compare(inkwell::FloatPredicate::OGT,l,r,"fgt").map_err(|e| diag(e.to_string()))?.into(),
                    O::Ge => self.cg.builder.build_float_compare(inkwell::FloatPredicate::OGE,l,r,"fge").map_err(|e| diag(e.to_string()))?.into(),
                    _ => return Err(diag("unsupported float operator")),
                }
            }
            _ => {
                if lty == &hir::Ty::Bool && rty == &hir::Ty::Bool {
                    let l = lhs.into_int_value(); let r = rhs.into_int_value();
                    return Ok(match op {
                        O::And => self.cg.builder.build_and(l,r,"and").map_err(|e| diag(e.to_string()))?.into(),
                        O::Or => self.cg.builder.build_or(l,r,"or").map_err(|e| diag(e.to_string()))?.into(),
                        O::Eq => self.cg.builder.build_int_compare(inkwell::IntPredicate::EQ,l,r,"beq").map_err(|e| diag(e.to_string()))?.into(),
                        O::Ne => self.cg.builder.build_int_compare(inkwell::IntPredicate::NE,l,r,"bne").map_err(|e| diag(e.to_string()))?.into(),
                        _ => return Err(diag("unsupported bool operator")),
                    });
                }
                let l = lhs.into_int_value(); let r = rhs.into_int_value();
                match op {
                    O::Add => self.cg.builder.build_int_add(l,r,"add").map_err(|e| diag(e.to_string()))?.into(),
                    O::Sub => self.cg.builder.build_int_sub(l,r,"sub").map_err(|e| diag(e.to_string()))?.into(),
                    O::Mul => self.cg.builder.build_int_mul(l,r,"mul").map_err(|e| diag(e.to_string()))?.into(),
                    O::Div => self.cg.builder.build_int_signed_div(l,r,"div").map_err(|e| diag(e.to_string()))?.into(),
                    O::Rem => self.cg.builder.build_int_signed_rem(l,r,"rem").map_err(|e| diag(e.to_string()))?.into(),
                    O::Eq => self.cg.builder.build_int_compare(inkwell::IntPredicate::EQ,l,r,"eq").map_err(|e| diag(e.to_string()))?.into(),
                    O::Ne => self.cg.builder.build_int_compare(inkwell::IntPredicate::NE,l,r,"ne").map_err(|e| diag(e.to_string()))?.into(),
                    O::Lt => self.cg.builder.build_int_compare(inkwell::IntPredicate::SLT,l,r,"lt").map_err(|e| diag(e.to_string()))?.into(),
                    O::Le => self.cg.builder.build_int_compare(inkwell::IntPredicate::SLE,l,r,"le").map_err(|e| diag(e.to_string()))?.into(),
                    O::Gt => self.cg.builder.build_int_compare(inkwell::IntPredicate::SGT,l,r,"gt").map_err(|e| diag(e.to_string()))?.into(),
                    O::Ge => self.cg.builder.build_int_compare(inkwell::IntPredicate::SGE,l,r,"ge").map_err(|e| diag(e.to_string()))?.into(),
                    O::BitAnd => self.cg.builder.build_and(l,r,"band").map_err(|e| diag(e.to_string()))?.into(),
                    O::BitOr => self.cg.builder.build_or(l,r,"bor").map_err(|e| diag(e.to_string()))?.into(),
                    O::BitXor => self.cg.builder.build_xor(l,r,"bxor").map_err(|e| diag(e.to_string()))?.into(),
                    O::Pow => return Err(diag("pow not implemented yet")),
                    O::And | O::Or => unreachable!(),
                }
            }
        })
    }

    fn string_parts(&mut self, v: BasicValueEnum<'ctx>, ty: &hir::Ty) -> Result<(PointerValue<'ctx>, IntValue<'ctx>), Diagnostic> {
        match ty {
            hir::Ty::Str => {
                let sv = v.into_struct_value();
                let p = self.cg.builder.build_extract_value(sv, 0, "sp").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(sv, 1, "sl").unwrap().into_int_value();
                Ok((p,l))
            }
            hir::Ty::Int => {
                let out_d = self.cg.builder.build_alloca(self.cg.ptr_ty(), "itos.d").map_err(|e| diag(e.to_string()))?;
                let out_l = self.cg.builder.build_alloca(self.cg.context.i64_type(), "itos.l").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_int_to_str"), &[v.into(), out_d.into(), out_l.into()], "").map_err(|e| diag(e.to_string()))?;
                Ok((self.cg.builder.build_load(self.cg.ptr_ty(), out_d, "d").map_err(|e| diag(e.to_string()))?.into_pointer_value(),
                    self.cg.builder.build_load(self.cg.context.i64_type(), out_l, "l").map_err(|e| diag(e.to_string()))?.into_int_value()))
            }
            hir::Ty::Float => {
                let out_d = self.cg.builder.build_alloca(self.cg.ptr_ty(), "ftos.d").map_err(|e| diag(e.to_string()))?;
                let out_l = self.cg.builder.build_alloca(self.cg.context.i64_type(), "ftos.l").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_float_to_str"), &[v.into(), out_d.into(), out_l.into()], "").map_err(|e| diag(e.to_string()))?;
                Ok((self.cg.builder.build_load(self.cg.ptr_ty(), out_d, "d").map_err(|e| diag(e.to_string()))?.into_pointer_value(),
                    self.cg.builder.build_load(self.cg.context.i64_type(), out_l, "l").map_err(|e| diag(e.to_string()))?.into_int_value()))
            }
            hir::Ty::Bool => {
                let b = v.into_int_value();
                let z = self.cg.builder.build_int_z_extend(b, self.cg.context.i8_type(), "b8").map_err(|e| diag(e.to_string()))?;
                let out_d = self.cg.builder.build_alloca(self.cg.ptr_ty(), "btos.d").map_err(|e| diag(e.to_string()))?;
                let out_l = self.cg.builder.build_alloca(self.cg.context.i64_type(), "btos.l").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_bool_to_str"), &[z.into(), out_d.into(), out_l.into()], "").map_err(|e| diag(e.to_string()))?;
                Ok((self.cg.builder.build_load(self.cg.ptr_ty(), out_d, "d").map_err(|e| diag(e.to_string()))?.into_pointer_value(),
                    self.cg.builder.build_load(self.cg.context.i64_type(), out_l, "l").map_err(|e| diag(e.to_string()))?.into_int_value()))
            }
            _ => {
                let (p,l)=self.const_string("<value>");
                Ok((p,l))
            }
        }
    }

    fn coerce(&mut self, v: BasicValueEnum<'ctx>, from: &hir::Ty, to: &hir::Ty) -> Result<BasicValueEnum<'ctx>, Diagnostic> {
        if from == to { return Ok(v); }
        self.emit_cast(v, from, to)
    }

    fn make_str(&mut self, data: PointerValue<'ctx>, len: IntValue<'ctx>) -> inkwell::values::StructValue<'ctx> {
        let st = self.cg.context.struct_type(&[self.cg.ptr_ty().into(), self.cg.context.i64_type().into()], false);
        let mut v = st.get_undef();
        v = self.cg.builder.build_insert_value(v, data, 0, "str.data").unwrap().into_struct_value();
        v = self.cg.builder.build_insert_value(v, len, 1, "str.len").unwrap().into_struct_value();
        v
    }

    fn emit_call(&mut self, func: hir::FuncId, args: &[hir::Arg]) -> Result<BasicValueEnum<'ctx>, Diagnostic> {
        let sig = &self.cg.program.functions[func.0 as usize].clone();
        // Intrinsics with Glitch-friendly signatures mapped to runtime out-param ABI.
        match sig.symbol.as_str() {
            "glitch_arg_str" => {
                let idx = self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_int_value();
                let out_d = self.cg.builder.build_alloca(self.cg.ptr_ty(), "arg.d").map_err(|e| diag(e.to_string()))?;
                let out_l = self.cg.builder.build_alloca(self.cg.context.i64_type(), "arg.l").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_arg"), &[idx.into(), out_d.into(), out_l.into()], "").map_err(|e| diag(e.to_string()))?;
                let d = self.cg.builder.build_load(self.cg.ptr_ty(), out_d, "d").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                let l = self.cg.builder.build_load(self.cg.context.i64_type(), out_l, "l").map_err(|e| diag(e.to_string()))?.into_int_value();
                return Ok(self.make_str(d,l).into());
            }
            "glitch_get_env_str" => {
                let (p,l) = { let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?; (self.cg.builder.build_extract_value(v.into_struct_value(),0,"p").unwrap().into_pointer_value(), self.cg.builder.build_extract_value(v.into_struct_value(),1,"l").unwrap().into_int_value()) };
                let out_d = self.cg.builder.build_alloca(self.cg.ptr_ty(), "env.d").map_err(|e| diag(e.to_string()))?;
                let out_l = self.cg.builder.build_alloca(self.cg.context.i64_type(), "env.l").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_get_env"), &[p.into(), l.into(), out_d.into(), out_l.into()], "").map_err(|e| diag(e.to_string()))?;
                let d = self.cg.builder.build_load(self.cg.ptr_ty(), out_d, "d").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                let ln = self.cg.builder.build_load(self.cg.context.i64_type(), out_l, "l").map_err(|e| diag(e.to_string()))?.into_int_value();
                return Ok(self.make_str(d,ln).into());
            }
            "glitch_read_file_str" => {
                let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let p = self.cg.builder.build_extract_value(v,0,"p").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(v,1,"l").unwrap().into_int_value();
                let out_d = self.cg.builder.build_alloca(self.cg.ptr_ty(), "rf.d").map_err(|e| diag(e.to_string()))?;
                let out_l = self.cg.builder.build_alloca(self.cg.context.i64_type(), "rf.l").map_err(|e| diag(e.to_string()))?;
                let ok = self.cg.builder.build_call(self.cg.runtime("glitch_read_file"), &[p.into(), l.into(), out_d.into(), out_l.into()], "ok").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_int_value();
                let d = self.cg.builder.build_load(self.cg.ptr_ty(), out_d, "d").map_err(|e| diag(e.to_string()))?.into_pointer_value();
                let ln = self.cg.builder.build_load(self.cg.context.i64_type(), out_l, "l").map_err(|e| diag(e.to_string()))?.into_int_value();
                let _ = ok;
                return Ok(self.make_str(d,ln).into());
            }
            "glitch_write_file_str" => {
                let pv=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let pp = self.cg.builder.build_extract_value(pv,0,"p").unwrap().into_pointer_value();
                let pl = self.cg.builder.build_extract_value(pv,1,"l").unwrap().into_int_value();
                let dv=self.emit_expr(&args[1].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let dp = self.cg.builder.build_extract_value(dv,0,"p").unwrap().into_pointer_value();
                let dl = self.cg.builder.build_extract_value(dv,1,"l").unwrap().into_int_value();
                let ok = self.cg.builder.build_call(self.cg.runtime("glitch_write_file"), &[pp.into(), pl.into(), dp.into(), dl.into()], "ok").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_int_value();
                let b = self.cg.builder.build_int_truncate(ok, self.cg.context.bool_type(), "b").map_err(|e| diag(e.to_string()))?;
                return Ok(b.into());
            }
            "glitch_file_exists_str" => {
                let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let p = self.cg.builder.build_extract_value(v,0,"p").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(v,1,"l").unwrap().into_int_value();
                let ok = self.cg.builder.build_call(self.cg.runtime("glitch_file_exists"), &[p.into(), l.into()], "ok").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap().into_int_value();
                let b = self.cg.builder.build_int_truncate(ok, self.cg.context.bool_type(), "b").map_err(|e| diag(e.to_string()))?;
                return Ok(b.into());
            }
            "glitch_exec_str" => {
                let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let p = self.cg.builder.build_extract_value(v,0,"p").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(v,1,"l").unwrap().into_int_value();
                let r = self.cg.builder.build_call(self.cg.runtime("glitch_exec"), &[p.into(), l.into()], "rc").map_err(|e| diag(e.to_string()))?.try_as_basic_value().basic().unwrap();
                return Ok(r);
            }
            "glitch_print_raw_str" => {
                let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let p = self.cg.builder.build_extract_value(v,0,"p").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(v,1,"l").unwrap().into_int_value();
                self.cg.builder.build_call(self.cg.runtime("glitch_write_str"), &[p.into(), l.into()], "").map_err(|e| diag(e.to_string()))?;
                return Ok(self.default_value(&hir::Ty::Void));
            }
            "glitch_eprint_str" => {
                let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let p = self.cg.builder.build_extract_value(v,0,"p").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(v,1,"l").unwrap().into_int_value();
                self.cg.builder.build_call(self.cg.runtime("glitch_eprint_str"), &[p.into(), l.into()], "").map_err(|e| diag(e.to_string()))?;
                return Ok(self.default_value(&hir::Ty::Void));
            }
            "glitch_eprintln_str" => {
                let v=self.emit_expr(&args[0].expr)?.ok_or_else(|| diag("arg"))?.into_struct_value();
                let p = self.cg.builder.build_extract_value(v,0,"p").unwrap().into_pointer_value();
                let l = self.cg.builder.build_extract_value(v,1,"l").unwrap().into_int_value();
                self.cg.builder.build_call(self.cg.runtime("glitch_eprint_str"), &[p.into(), l.into()], "").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_eprint_nl"), &[], "").map_err(|e| diag(e.to_string()))?;
                return Ok(self.default_value(&hir::Ty::Void));
            }
            "glitch_term_size_cols" => {
                let c = self.cg.builder.build_alloca(self.cg.context.i64_type(), "cols").map_err(|e| diag(e.to_string()))?;
                let r = self.cg.builder.build_alloca(self.cg.context.i64_type(), "rows").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_store(c, self.cg.context.i64_type().const_zero()).map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_store(r, self.cg.context.i64_type().const_zero()).map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_term_size"), &[c.into(), r.into()], "").map_err(|e| diag(e.to_string()))?;
                let cv = self.cg.builder.build_load(self.cg.context.i64_type(), c, "cv").map_err(|e| diag(e.to_string()))?;
                return Ok(cv);
            }
            "glitch_term_size_rows" => {
                let c = self.cg.builder.build_alloca(self.cg.context.i64_type(), "cols").map_err(|e| diag(e.to_string()))?;
                let r = self.cg.builder.build_alloca(self.cg.context.i64_type(), "rows").map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_store(c, self.cg.context.i64_type().const_zero()).map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_store(r, self.cg.context.i64_type().const_zero()).map_err(|e| diag(e.to_string()))?;
                self.cg.builder.build_call(self.cg.runtime("glitch_term_size"), &[c.into(), r.into()], "").map_err(|e| diag(e.to_string()))?;
                let rv = self.cg.builder.build_load(self.cg.context.i64_type(), r, "rv").map_err(|e| diag(e.to_string()))?;
                return Ok(rv);
            }
            _ => {}
        }

        let callee = self.cg.fn_values[&func];
        let mut ll_args: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let is_extern = sig.is_extern;
        for (i, arg) in args.iter().enumerate() {
            let param = &sig.params[i];
            if param.mode.is_ref() {
                let place = arg.place.as_ref().ok_or_else(|| diag("ref arg missing place"))?;
                let (ptr, _) = self.place_ptr(place)?;
                ll_args.push(ptr.into());
            } else {
                let mut v = self.emit_expr(&arg.expr)?.ok_or_else(|| diag("arg"))?;
                v = self.coerce(v, &arg.expr.ty, &param.ty)?;
                // Runtime/extern C ABI uses i8 for bools; Glitch uses i1.
                if is_extern && param.ty == hir::Ty::Bool && v.is_int_value() {
                    let iv = v.into_int_value();
                    if iv.get_type().get_bit_width() == 1 {
                        v = self.cg.builder.build_int_z_extend(iv, self.cg.context.i8_type(), "bool.arg.i8").map_err(|e| diag(e.to_string()))?.into();
                    }
                }
                ll_args.push(v.into());
            }
        }
        let call = self.cg.builder.build_call(callee, &ll_args, "call").map_err(|e| diag(e.to_string()))?;
        if sig.ret == hir::Ty::Void {
            Ok(self.default_value(&hir::Ty::Void))
        } else {
            let mut rv = call.try_as_basic_value().basic().ok_or_else(|| diag("call missing return value"))?;
            if sig.ret == hir::Ty::Bool {
                if rv.is_int_value() {
                    let iv = rv.into_int_value();
                    if iv.get_type().get_bit_width() != 1 {
                        rv = self.cg.builder.build_int_truncate(iv, self.cg.context.bool_type(), "boolret").map_err(|e| diag(e.to_string()))?.into();
                    }
                }
            }
            Ok(rv)
        }
    }
}

fn type_name(ty: &hir::Ty) -> &'static str {
    match ty {
        hir::Ty::Int => "int",
        hir::Ty::Float => "float",
        hir::Ty::Bool => "bool",
        hir::Ty::Str => "str",
        hir::Ty::Bytes => "bytes",
        hir::Ty::Void => "void",
        _ => "value",
    }
}
