# Glitch Toolchain (Early Preview)

## Native compilation model

Glitch is compiled, not interpreted. There is no C or Rust source-generation step.

Pipeline:

1. `glitch_lexer` tokenizes `.👾` sources.
2. `glitch_parser` produces ASTs.
3. `glitch_sema` resolves modules/imports, checks types, and lowers to typed HIR.
4. `glitch_llvm` lowers HIR to real LLVM IR using `inkwell`/LLVM.
5. LLVM verifies the module and runs optimization passes (`mem2reg`-capable).
6. The backend emits:
   - `.ll` text LLVM IR
   - `.bc` LLVM bitcode
   - `.o` native object
7. `glitch_cli` links the object with `libglitch_rt.a` using `clang` (overridable via `CC`) into a native executable.

## Required host pieces

- LLVM 23 development libraries
- `clang` or compatible system linker
- Rust toolchain to build the compiler and runtime

## Runtime ABI (`glitch_rt`)

`libglitch_rt.a` is a small native library linked into Glitch programs. Exported C-ABI helpers include:

- allocation: `glitch_alloc`
- stdout: `glitch_write_i64`, `glitch_write_f64`, `glitch_write_bool`, `glitch_write_str`, `glitch_write_newline`
- stdin: `glitch_read_line`
- strings/conversion: `glitch_str_eq`, `glitch_str_concat`, `glitch_int_to_str`, `glitch_float_to_str`, `glitch_bool_to_str`, `glitch_str_to_int`, `glitch_str_to_float`
- process/environment: `glitch_args_len`, `glitch_arg`, `glitch_get_env`, `glitch_exit`, `glitch_exec`
- filesystem: `glitch_read_file`, `glitch_write_file`, `glitch_file_exists`
- time/terminal: `glitch_sleep_ms`, `glitch_time_ms`, `glitch_term_is_tty`, `glitch_term_raw_mode`, `glitch_term_read_byte`, `glitch_term_size`
- stderr: `glitch_eprint_str`, `glitch_eprint_nl`

## Emitted artifacts

Example:

```bash
glitch build examples/task_runner -O 0 \
  --emit-ll --emit-bc --emit-obj -o /tmp/task_runner
```

Produces:

- `/tmp/task_runner` (native executable)
- `/tmp/task_runner.ll` (LLVM IR text)
- `/tmp/task_runner.bc` (LLVM bitcode)
- `/tmp/task_runner.o` (native object)

Inspect bitcode:

```bash
llvm-dis-23 /tmp/task_runner.bc -o /tmp/task_runner.from_bc.ll
```

## Runtime library discovery

When linking, `glitch_cli` looks for `libglitch_rt.a` in:

1. `GLITCH_RT_LIB` (full path override)
2. executable directory
3. Cargo target/debug and target/release paths

Set `GLITCH_RT_LIB` explicitly if you move the compiler binary separately:

```bash
GLITCH_RT_LIB=/path/to/libglitch_rt.a glitch build ...
```

## Self-hosting roadmap

The current compiler is Rust-built (`stage0`) but generates native LLVM artifacts for Glitch programs. The next milestone is a Glitch-written compiler (`stage1`) that can compile its own source (`stage2`).

Planned direction:
- keep no C/Rust transpilation
- `stage1` emits LLVM IR text and invokes the system linker/runtime ABI
- freeze a “self-host subset” of the language
- add compiler-grade collections and richer stdlib as needed
