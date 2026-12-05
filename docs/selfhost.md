# Self-Hosting Plan (Stage0 -> Stage1 -> Stage2)

Glitch currently has a Rust-built compiler (`stage0`) that produces real LLVM artifacts and native executables. The next major milestone is a Glitch compiler written in Glitch itself.

This document defines the path.

## What “self-independent” means

There are three different claims; this project keeps them separate:

1. **No C/Rust transpilation (current):** Glitch source is lowered to LLVM IR and native machine code. It does not generate C or Rust source.
2. **Self-hosted compiler (next):** the compiler is written in Glitch and can compile its own source.
3. **Toolchain independence (later):** fewer external dependencies (LLVM/clang/linker), eventually custom object/binary emission. This is intentionally out of scope for the early preview.

Glitch already satisfies (1). The roadmap focuses on (2).

## Bootstrap model

- `stage0`: Rust compiler in this repo.
- `stage1`: Glitch-written compiler, built by `stage0`.
- `stage2`: `stage1` compiling the `stage1` source.

Success criteria:
- `stage0` builds `stage1`.
- `stage1` builds `stage2`.
- `stage1` and `stage2` behave the same on a smoke test suite (and ideally produce equivalent normalized IR).

## Runtime/toolchain contract for stage1

To keep the first self-hosted compiler small and robust, `stage1` will:

- emit LLVM IR text (`.ll`) directly
- invoke the system linker (`clang`) to produce a native executable
- link against `libglitch_rt.a`
- use the existing `glitch_*` runtime ABI

This avoids re-implementing LLVM codegen/object emission in Glitch for v0.

## Self-host language subset (freeze list)

The compiler source should avoid features that are incomplete. Initial subset:

- modules/imports, functions, structs, enums
- `var`/`const`, `if/elif/else`, `while`, `for`
- arrays and integer/string operations
- `read`/`write`
- runtime/stdlib wrappers for args/files/process

Possible temporary restrictions:
- no advanced generics/traits
- no full async model
- concrete container types before generics

## Required compiler-grade support

Before writing stage1, close these gaps:

1. **Runtime/OS primitives** (mostly started): argv, fs read/write, process exec, exit, stderr.
2. **Collections:** growable string/byte buffers and a simple map/symbol table.
3. **Compiler-shaped codegen:** robust enum/match/struct/array handling, stable string semantics.
4. **Diagnostics:** spans and human-readable error rendering in Glitch.
5. **Packaging:** clear commands for stage0/stage1/stage2 builds and smoke tests.

## Suggested layout

```
selfhost/
  main.👾        # driver: args, file loading, pipeline
  lexer.👾
  parser.👾
  ast.👾
  diag.👾
  sema.👾
  codegen_ll.👾
```

## Milestones

- **M1:** CLI primitives + file IO + process execution usable from Glitch
- **M2:** dynamic string/list/map primitives sufficient for lexer/parser
- **M3:** minimal lexer+parser in Glitch for a hello-world subset
- **M4:** LLVM IR text emitter for that subset
- **M5:** stage1 compiles itself (stage2), fixpoint smoke tests in CI

## Non-goals for the early preview

- replacing LLVM
- removing clang/linker dependency
- package manager / registry
- full language feature parity before self-hosting
