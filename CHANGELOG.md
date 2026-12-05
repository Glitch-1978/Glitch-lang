# Changelog

All notable changes to Glitch are documented here.

## [0.1.0] - 2026-12-05

Initial early-preview release.

### Added

- Native compilation pipeline: `.👾` source -> lexer/parser -> AST/HIR -> LLVM IR -> bitcode -> object -> native executable.
- LLVM-backed compiler (`stage0`, written in Rust) with no C or Rust source transpilation.
- CLI commands: `check`, `build`, `run`, `test`, and `new`.
- Artifact emission with `--emit-ll`, `--emit-bc`, and `--emit-obj`.
- Functions, variables/`const`, structs, enums, modules/imports, arrays, `if`/`elif`/`else`, `while`, `for`, ranges, and basic `match`.
- `read` / `write` built-ins.
- Embedded standard modules: `std::io`, `std::env`, `std::fs`, `std::process`, `std::time`, `std::term`, `std::math`, and `std::string`.
- Native runtime (`glitch_rt`) with allocation, I/O, strings, argv/env, filesystem, process, time, and terminal helpers.
- Linux, macOS, and Windows release workflow with installers and checksummed archives.
- Documentation for installation, the language, the toolchain, and the self-hosting roadmap.

### Known limitations

- The compiler is bootstrapped in Rust; full self-hosting is not implemented yet.
- The stdlib is intentionally small and APIs may change.
- Release binaries require the LLVM 23.1 shared runtime and a linker such as `clang`.
- Terminal/TUI support is low-level and POSIX-first.
- No package manager yet.

[0.1.0]: https://github.com/Glitch-1978/Glitch-lang/releases/tag/v0.1.0
