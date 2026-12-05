# Glitch Language (Early Preview)

This is a short, practical reference for the current implemented subset.

## Source files

- Extension: `.👾`
- A file usually starts with a module declaration:

```glitch
mod main
```

## Entry point

Programs start at `make main()`.

```glitch
mod main

make main() {
    write "hello"
}
```

`main` may return `void` or `int` (exit code).

## Functions

```glitch
make add(a: int, b: int): int {
    return a + b
}
```

Call styles:
- `add(1, 2)` (direct call)
- `start add(1, 2)` (explicit call keyword, also supported)

## Variables and constants

```glitch
var count: int = 0
const name = "glitch"
```

- `var` is mutable
- `const` is immutable (compile-time/semantic checks enforce this)

## Types (common)

- `int`, `float`, `bool`, `str`, `void`
- arrays like `[int]`
- structs and enums

## Control flow

```glitch
if (x > 0) then {
    write "positive"
} elif (x == 0) then {
    write "zero"
} else {
    write "negative"
}
```

Loops:

```glitch
var i: int = 0
while (i < 3) {
    write i
    i = i + 1
}

for n in 1..4 {
    write n
}
```

`break` / `continue` are supported inside loops.

## Structs

```glitch
struct Task {
    name: str
    critical: bool
}

make main() {
    var t = Task { name: "build", critical: true }
    write t.name
}
```

## Enums / match (basic)

Enums and basic `match` are supported in the current compiler (preview subset). Some advanced pattern/payload combinations may be limited.

## Modules and imports

```glitch
mod main
use runner
use std::env
```

Multi-file projects are supported (see `examples/task_runner`).

## Built-ins

- `write <expr>` prints a value and a newline
- `read()` reads a line from stdin
- `read("prompt")` prints prompt (no newline) then reads a line
- `len(...)` for supported containers/strings in current backend

## Strings and casts

- `+` concatenates when either side is a string (scalar values are formatted)
- Cast syntax: `"42" as int`

## Standard library (embedded, preview)

Available modules include:
- `std::io` (`print/println/print_raw/eprint/eprintln`)
- `std::env` (`args_len/arg/get_env/exit`)
- `std::fs` (`read_file/write_file/file_exists`)
- `std::process` (`exec/shell`)
- `std::time` (`sleep_ms/now_ms`)
- `std::term` (TTY/raw mode/key byte/size/clear/cursor/raw-output helpers)
- `std::math`, `std::string` (small helpers)

These are intentionally minimal and will evolve.

## Not ready yet / limitations

- No package manager
- No full generics/trait system yet
- No full async runtime
- Limited stdlib and TUI framework abstractions
- Some edge cases are still compile-time `unsupported` errors
