# Contributing

Thanks for helping shape Glitch! This is an early preview; small, focused contributions are very welcome.

## Development setup

Requirements:
- Rust toolchain (stable)
- LLVM 23 development libraries
- `clang` (or a compatible linker)

```bash
cargo build --workspace
cargo test --workspace
```

## Trying changes

```bash
cargo run -p glitch_cli -- check examples/task_runner
cargo run -p glitch_cli -- run examples/echo_args -O 0 -- one two
cargo run -p glitch_cli -- build examples/task_runner -O 0 --emit-ll --emit-bc --emit-obj -o /tmp/task_runner
```

## Adding examples/tests

- Put runnable Glitch examples under `examples/<name>/main.👾`.
- Put CLI integration tests under `crates/glitch_cli/tests/`.
- Keep tests deterministic and non-interactive (terminal/TUI smoke tests should be gated or non-TTY safe).

## Style

- Rust code: follow `cargo fmt` defaults.
- Glitch code: keep examples small and readable.

## Scope for early preview

Prefer work on:
- CLI/terminal usability
- semantic/codegen hardening for documented features
- small stdlib helpers
- diagnostics and docs

Larger work (self-hosting compiler, generics, package ecosystem) should be discussed first.
