//! Typed, fully resolved HIR produced by `glitch_sema`.
//!
//! HIR is deliberately lower-level than the AST: names are resolved to numeric
//! ids, every expression carries its type, mutable locals are explicit, and
//! calls target concrete functions. The LLVM backend turns this tree into
//! basic blocks and uses entry-block allocas plus `mem2reg` to obtain SSA.

use glitch_diag::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FuncId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StructId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EnumId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConstId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamMode {
    Value,
    Ref,
    Mut,
}

impl ParamMode {
    pub fn is_ref(self) -> bool {
        matches!(self, Self::Ref | Self::Mut)
    }

    pub fn is_mut(self) -> bool {
        self == Self::Mut
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int,
    Float,
    Bool,
    Str,
    Bytes,
    Void,
    Any,
    Never,
    Error,
    /// Inference variable. Never appears in finalized HIR.
    Var(u32),
    Array(Box<Ty>),
    Struct(StructId),
    Enum(EnumId),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
}

impl Ty {
    pub fn is_scalar(&self) -> bool {
        matches!(self, Ty::Int | Ty::Float | Ty::Bool)
    }

    pub fn is_heap(&self) -> bool {
        matches!(
            self,
            Ty::Str | Ty::Bytes | Ty::Array(_) | Ty::Option(_) | Ty::Result(_, _) | Ty::Enum(_)
        )
    }

    pub fn display(&self, program: &Program) -> String {
        match self {
            Ty::Int => "int".into(),
            Ty::Float => "float".into(),
            Ty::Bool => "bool".into(),
            Ty::Str => "str".into(),
            Ty::Bytes => "bytes".into(),
            Ty::Void => "void".into(),
            Ty::Any => "any".into(),
            Ty::Never => "never".into(),
            Ty::Error => "<error>".into(),
            Ty::Var(id) => format!("?{}", id),
            Ty::Array(inner) => format!("[{}]", inner.display(program)),
            Ty::Struct(id) => program.structs[id.0 as usize].name.clone(),
            Ty::Enum(id) => program.enums[id.0 as usize].name.clone(),
            Ty::Option(inner) => format!("Option<{}>", inner.display(program)),
            Ty::Result(ok, err) => {
                format!("Result<{}, {}>", ok.display(program), err.display(program))
            }
            Ty::Tuple(items) => {
                let parts: Vec<_> = items.iter().map(|t| t.display(program)).collect();
                format!("({})", parts.join(", "))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConstValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct Program {
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    pub functions: Vec<Function>,
    pub consts: Vec<ConstItem>,
    pub entry: Option<FuncId>,
    pub source_name: String,
}

impl Program {
    pub fn function_by_symbol(&self, symbol: &str) -> Option<FuncId> {
        self.functions
            .iter()
            .position(|f| f.symbol == symbol)
            .map(|i| FuncId(i as u32))
    }

    pub fn entry_function(&self) -> Option<&Function> {
        self.entry.map(|id| &self.functions[id.0 as usize])
    }
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub id: StructId,
    pub name: String,
    pub symbol: String,
    pub module: String,
    pub fields: Vec<FieldDef>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FieldDef {
    pub name: String,
    pub ty: Ty,
    pub public: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub id: EnumId,
    pub name: String,
    pub symbol: String,
    pub module: String,
    pub variants: Vec<VariantDef>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct VariantDef {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ConstItem {
    pub id: ConstId,
    pub name: String,
    pub module: String,
    pub ty: Ty,
    pub value: ConstValue,
    pub public: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub id: FuncId,
    pub name: String,
    pub symbol: String,
    pub module: String,
    pub params: Vec<Param>,
    pub ret: Ty,
    pub locals: Vec<Local>,
    pub body: Option<Block>,
    pub is_extern: bool,
    pub is_async: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
    pub mode: ParamMode,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Local {
    pub id: LocalId,
    pub name: String,
    pub ty: Ty,
    pub mutable: bool,
    pub storage: LocalStorage,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalStorage {
    /// An ordinary SSA-promotable stack slot.
    Value,
    /// A reference parameter: the slot contains a pointer to the caller's place.
    Ref { mutable: bool },
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Let {
        local: LocalId,
        init: Expr,
    },
    Assign {
        place: Place,
        op: AssignOp,
        value: Expr,
    },
    Write(Expr),
    If {
        branches: Vec<(Expr, Block)>,
        else_branch: Option<Block>,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<MatchArm>,
    },
    Loop {
        body: Block,
    },
    While {
        cond: Expr,
        body: Block,
    },
    ForRange {
        local: LocalId,
        start: Expr,
        end: Expr,
        inclusive: bool,
        step: Option<Expr>,
        body: Block,
    },
    ForEach {
        local: LocalId,
        iter: Expr,
        elem_ty: Ty,
        kind: IterKind,
        body: Block,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    Expr(Expr),
    Assert {
        cond: Expr,
        message: Option<Expr>,
    },
    Panic(Expr),
    Ensure {
        body: Block,
        ensure: Block,
    },
    /// A plain nested block, used for `try` bodies without handlers.
    Do(Block),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IterKind {
    Array,
    Str,
    Bytes,
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Wildcard,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Binding {
        local: LocalId,
        ty: Ty,
    },
    Enum {
        ctor: Ctor,
        fields: Vec<Pattern>,
    },
    Or(Vec<Pattern>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctor {
    User { enum_id: EnumId, variant: u32 },
    OptionSome,
    OptionNone,
    ResultOk,
    ResultErr,
}

impl Ctor {
    pub fn tag(self) -> u32 {
        match self {
            Ctor::User { variant, .. } => variant,
            Ctor::OptionSome | Ctor::ResultOk => 0,
            Ctor::OptionNone | Ctor::ResultErr => 1,
        }
    }

    pub fn enum_id(self) -> Option<EnumId> {
        match self {
            Ctor::User { enum_id, .. } => Some(enum_id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    Local(LocalId),
    Const(ConstValue),
    Call {
        func: FuncId,
        args: Vec<Arg>,
    },
    Ctor {
        ctor: Ctor,
        fields: Vec<Expr>,
    },
    Struct {
        def: StructId,
        fields: Vec<Expr>,
    },
    Array {
        elems: Vec<Expr>,
        elem_ty: Ty,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Field {
        base: Box<Expr>,
        index: u32,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
        elem_ty: Ty,
    },
    Len(Box<Expr>),
    TypeOf(Box<Expr>),
    Read {
        prompt: Option<Box<Expr>>,
    },
    Cast {
        expr: Box<Expr>,
    },
    Try(Box<Expr>),
    Await(Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct Arg {
    pub expr: Expr,
    pub place: Option<Place>,
    pub mode: ParamMode,
}

#[derive(Debug, Clone)]
pub enum Place {
    Local(LocalId),
    Field {
        base: Box<Place>,
        index: u32,
        ty: Ty,
    },
    Index {
        base: Box<Place>,
        index: Expr,
        elem_ty: Ty,
    },
}

impl Place {
    pub fn ty(&self, locals: &[Local]) -> Ty {
        match self {
            Place::Local(id) => locals[id.0 as usize].ty.clone(),
            Place::Field { ty, .. } => ty.clone(),
            Place::Index { elem_ty, .. } => elem_ty.clone(),
        }
    }

    pub fn root_local(&self) -> LocalId {
        match self {
            Place::Local(id) => *id,
            Place::Field { base, .. } | Place::Index { base, .. } => base.root_local(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}
