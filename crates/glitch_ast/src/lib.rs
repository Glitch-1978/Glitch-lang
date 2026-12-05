//! Strongly typed abstract syntax tree for Glitch.

use glitch_diag::Span;

#[derive(Debug, Clone)]
pub struct Program {
    pub span: Span,
    pub items: Vec<Item>,
    /// `mod name` declarations at the top of the file, if any.
    pub module_decl: Option<ModDecl>,
}

#[derive(Debug, Clone)]
pub struct ModDecl {
    pub name: Vec<String>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub public: bool,
    pub kind: ItemKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ItemKind {
    Fn(FnDecl),
    Const(ConstDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Impl(ImplDecl),
    Trait(TraitDecl),
    Use(UseDecl),
    Mod(ModDecl),
}

#[derive(Debug, Clone)]
pub struct UseDecl {
    pub path: Vec<String>,
    pub glob: bool,
    pub alias: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mutability {
    Immutable,
    Mutable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamMode {
    Value,
    Own,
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

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Value => "",
            Self::Own => "own ",
            Self::Ref => "ref ",
            Self::Mut => "mut ",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: Option<Block>,
    pub is_async: bool,
    pub extern_symbol: Option<String>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub mode: ParamMode,
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: String,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub public: bool,
    pub name: String,
    pub ty: TypeExpr,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: String,
    pub variants: Vec<EnumVariant>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: String,
    pub payload: VariantPayload,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum VariantPayload {
    Unit,
    Tuple(Vec<TypeExpr>),
    Struct(Vec<FieldDecl>),
}

#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub trait_path: Option<Vec<String>>,
    pub self_ty: TypeExpr,
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitDecl {
    pub name: String,
    pub methods: Vec<FnSig>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FnSig {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeExpr {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    Named(Vec<String>),
    Generic {
        path: Vec<String>,
        args: Vec<TypeExpr>,
    },
    Array(Box<TypeExpr>),
    Ref {
        mutability: Mutability,
        inner: Box<TypeExpr>,
    },
    Tuple(Vec<TypeExpr>),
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
    Var {
        mutable: bool,
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    Const {
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    Write(Expr),
    If(IfChain),
    Match(MatchStmt),
    Loop(Block),
    While {
        cond: Expr,
        body: Block,
    },
    For {
        binding: String,
        iter: ForIter,
        body: Block,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    Expr(Expr),
    Block(Block),
    Assert {
        cond: Expr,
        message: Option<Expr>,
    },
    Panic(Expr),
    Yield(Option<Expr>),
    Try {
        body: Block,
        catch: Option<(String, Block)>,
        ensure: Option<Block>,
    },
}

#[derive(Debug, Clone)]
pub struct IfChain {
    pub branches: Vec<IfBranch>,
    pub else_branch: Option<Action>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IfBranch {
    pub cond: Expr,
    pub body: Action,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Action {
    Stmt(Box<Stmt>),
    Block(Block),
}

#[derive(Debug, Clone)]
pub struct MatchStmt {
    pub scrutinee: Expr,
    pub arms: Vec<MatchArm>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Action,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum PatternKind {
    Wildcard,
    Literal(Literal),
    Binding(String),
    Enum {
        path: Vec<String>,
        fields: Vec<Pattern>,
    },
    Or(Vec<Pattern>),
}

#[derive(Debug, Clone)]
pub enum ForIter {
    Range {
        start: Expr,
        end: Expr,
        inclusive: bool,
        step: Option<Expr>,
    },
    Collection(Expr),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    Null,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Literal(Literal),
    Ident(String),
    Path(Vec<String>),
    StartCall {
        callee: Callee,
        args: Vec<CallArg>,
    },
    BuiltinCall {
        name: Builtin,
        args: Vec<Expr>,
    },
    Read {
        prompt: Option<Box<Expr>>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Assign {
        op: AssignOp,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    Field {
        base: Box<Expr>,
        name: String,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    StructLit {
        path: Vec<String>,
        fields: Vec<(String, Expr)>,
    },
    ArrayLit(Vec<Expr>),
    EnumCtor {
        path: Vec<String>,
        args: Vec<Expr>,
    },
    Len(Box<Expr>),
    TypeOf(Box<Expr>),
    Cast {
        expr: Box<Expr>,
        ty: TypeExpr,
    },
    Try(Box<Expr>),
    Await(Box<Expr>),
}

#[derive(Debug, Clone)]
pub enum Callee {
    Name(Vec<String>),
    Method { base: Box<Expr>, name: String },
}

#[derive(Debug, Clone)]
pub struct CallArg {
    pub mode: Option<ParamMode>,
    pub expr: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    Some,
    None,
    Ok,
    Err,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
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

impl BinaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
            Self::Pow => "**",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::And => "and",
            Self::Or => "or",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
        }
    }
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

impl AssignOp {
    pub fn binary(self) -> Option<BinaryOp> {
        Some(match self {
            Self::Assign => return None,
            Self::Add => BinaryOp::Add,
            Self::Sub => BinaryOp::Sub,
            Self::Mul => BinaryOp::Mul,
            Self::Div => BinaryOp::Div,
            Self::Rem => BinaryOp::Rem,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assign => "=",
            Self::Add => "+=",
            Self::Sub => "-=",
            Self::Mul => "*=",
            Self::Div => "/=",
            Self::Rem => "%=",
        }
    }
}

impl TypeExpr {
    pub fn named(name: &str, span: Span) -> Self {
        Self {
            kind: TypeKind::Named(vec![name.to_string()]),
            span,
        }
    }

    pub fn display(&self) -> String {
        match &self.kind {
            TypeKind::Named(path) => path.join("::"),
            TypeKind::Generic { path, args } => {
                let parts: Vec<_> = args.iter().map(|e| e.display()).collect();
                format!("{}<{}>", path.join("::"), parts.join(", "))
            }
            TypeKind::Array(inner) => format!("[{}]", inner.display()),
            TypeKind::Ref { mutability, inner } => {
                let m = if *mutability == Mutability::Mutable {
                    "mut "
                } else {
                    ""
                };
                format!("&{}{}", m, inner.display())
            }
            TypeKind::Tuple(elems) => {
                let parts: Vec<_> = elems.iter().map(|e| e.display()).collect();
                format!("({})", parts.join(", "))
            }
        }
    }
}
