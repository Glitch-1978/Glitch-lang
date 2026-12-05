# Glitch (early preview)

Glitch is a small, native programming language for simple **CLI** and **terminal/TUI** apps.

- Source files use the `👾` extension (for example: `main.👾`).
- The compiler is written in Rust (`stage0`) and compiles Glitch to **real LLVM IR / bitcode / object files / native executables**.
- **No C transpilation. No Rust transpilation. No interpreter/bytecode VM.**

> Status: early preview. The core language works, but the stdlib/runtime are still minimal and APIs may change.

## What works today

- Native compilation pipeline: `.👾` -> AST/HIR -> LLVM IR (`.ll`) -> LLVM bitcode (`.bc`) -> object (`.o`) -> native executable
- Functions, variables/`const`, structs, enums, imports/modules
- `if` / `then` / `elif` / `else`, `while`, `for`, ranges, arrays, basic `match`
- `read(...)` / `write ...` built-ins
- Basic std modules (embedded): `std::io`, `std::env`, `std::fs`, `std::process`, `std::time`, `std::term`, `std::math`, `std::string`
- Simple CLI examples (args, file I/O, process exit)
- Simple terminal primitives for basic TUI experiments (raw mode, key byte read, clear/cursor helpers)

## Install

Prebuilt binaries are published for Linux (x86-64/ARM64), macOS (Intel/Apple Silicon), and Windows (x86-64). The installers place `glitch` and its runtime library in one prefix and print the `PATH` line to add.

### Linux / macOS

```bash
curl -fsSL https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install.sh | sh
```

OS-specific wrappers: [`install-linux.sh`](install-linux.sh) and [`install-macos.sh`](install-macos.sh).

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install-windows.ps1 | iex
```

### Install options

```bash
# pin a release
curl -fsSL .../install.sh | sh -s -- --version 0.1.0

# choose a prefix (default: ~/.local)
curl -fsSL .../install.sh | sh -s -- --prefix "$HOME/.local"

# install from an archive you downloaded
./install.sh --from ./glitch-x86_64-unknown-linux-gnu.tar.gz
```

The same options exist on Windows via `.\install-windows.ps1 -Version 0.1.0 -Prefix C:\Tools\Glitch`.

Every release also publishes per-archive `.sha256` files and a combined `SHA256SUMS.txt`.

**Full platform matrix, manual downloads, source builds, upgrades, uninstalling, and troubleshooting: [`docs/install.md`](docs/install.md).**

### Install from source

```bash
cargo build --release -p glitch_cli -p glitch_rt
./scripts/package.sh
./install.sh --from "dist/glitch-$(rustc -vV | sed -n 's/^host: //p').tar.gz"
```

## Build requirements (from source)

- Rust toolchain (stable, via `cargo`)
- LLVM 23 development libraries (this workspace is configured for LLVM 23.1 / `llvm-sys` 231)
- A system C linker (`clang` recommended)

Linux (example): install LLVM 23 and `clang`, then make sure `llvm-config` for LLVM 23 is discoverable (or set `LLVM_SYS_231_PREFIX`).

> Building Glitch programs at runtime also needs the LLVM 23 shared runtime and a linker (`clang`). Release binaries are dynamically linked against LLVM 23.1.

## Build the compiler

```bash
cargo build --workspace
```

The CLI binary is `glitch` (from `crates/glitch_cli`):

```bash
cargo run -p glitch_cli -- --help
```

## Quick start

Create a project:

```bash
cargo run -p glitch_cli -- new hello_glitch
cargo run -p glitch_cli -- run hello_glitch/src/main.👾
```

Or run the included example:

```bash
cargo run -p glitch_cli -- run examples/hello
```

## CLI commands

```bash
glitch check <file-or-dir> [--stdin]          # type-check
glitch build <file-or-dir> [--emit-ll --emit-bc --emit-obj] [-O 2] [-o out]
glitch run <file-or-dir> [--stdin] [-- args...]
glitch test [dir]                              # builds/runs .👾 tests
glitch new <name>
```

Notes:
- `run` passes arguments after `--` to the program.
- `.👾` is the normal source extension. `--stdin` allows source from stdin (useful for quick experiments).

## Examples

### Hello

```glitch
mod main

make main() {
    write "Hello, Glitch 👾"
}
```

### CLI args

```glitch
mod main
use std::env

make main() {
    var i: int = 1
    var n: int = start env::args_len()
    while (i < n) {
        write start env::arg(i)
        i = i + 1
    }
}
```

Run:

```bash
cargo run -p glitch_cli -- run examples/echo_args -O 0 -- hello world
```

### Read a file (CLI)

```bash
cargo run -p glitch_cli -- run examples/filecat -O 0 -- ./README.md
```

### Simple TUI experiment (raw terminal mode)

```bash
cargo run -p glitch_cli -- run examples/mini_tui -O 0
```

This demo exits automatically and also quits on `q` (real TTY required).

Examples included:
- `examples/hello` — hello world
- `examples/echo_args` — argv
- `examples/filecat` — file IO + exit codes
- `examples/mini_tui` — low-level terminal primitives
- `examples/task_runner` — multi-file structs/imports/loops

## Language snapshot

```glitch
mod main

make add(a: int, b: int): int {
    return a + b
}

make main() {
    var name: str = read("name: ")
    write "hi " + name

    var i: int = 0
    while (i < 3) {
        write i
        i = i + 1
    }

    write add(20, 22)
}
```

Supported/available in the current compiler (partial list): modules/imports, functions, `var`/`const`, structs/enums, `if/elif/else`, `while`, `for`, arrays, basic pattern matching, numeric/string basics, `read`/`write`, and native calls into the runtime/std wrappers.

## How compilation works (native)

Glitch compiles to native code through LLVM:

1. Parse `.👾` source into AST
2. Type-check and lower to typed HIR
3. Generate real LLVM IR (`inkwell`/LLVM API)
4. Verify and optimize with LLVM passes (including mem2reg-capable pipeline)
5. Emit `.ll` / `.bc` / `.o`
6. Link object + `libglitch_rt.a` with the system linker (`clang`) into an executable

The runtime (`glitch_rt`) is a small native ABI library (I/O, strings, args, fs/process/term helpers) linked into produced binaries.

## Self-independence (honest status)

- ✅ Does **not** generate C or Rust source
- ✅ Generates real LLVM artifacts and native binaries
- ⚠️ Current compiler implementation is bootstrapped in Rust (`stage0`)
- ⚠️ Native linking/runtime still rely on system toolchain pieces (LLVM toolchain + `clang`/linker + Rust-built `glitch_rt`)

**Next milestone (self-hosting):** write the Glitch compiler in Glitch (`stage1`) and bootstrap it with `stage0`.

## Current limitations (early preview)

- Small stdlib (intentionally minimal)
- Some language features are incomplete/diagnostic-only (advanced generics/traits, full pattern ergonomics, richer error handling, full async model, etc.)
- Error messages and APIs will change
- Terminal/TUI support is low-level and POSIX-first
- No package manager yet

## Docs

- `CHANGELOG.md` — release history
- `docs/install.md` — installation for every supported OS, architectures, and troubleshooting
- `docs/language.md` — language quick reference
- `docs/toolchain.md` — compiler/runtime/toolchain details
- `docs/selfhost.md` — stage0/stage1/stage2 self-hosting plan

## Development

```bash
cargo test --workspace
```

## License

MIT (see `LICENSE`).
