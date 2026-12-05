//! Embedded Glitch standard library sources.

pub struct StdModule {
    pub name: &'static str,
    pub source: &'static str,
}

pub fn modules() -> Vec<StdModule> {
    vec![
        StdModule {
            name: "std::io",
            source: r#"mod std::io

pub make print(msg: str) {
    write msg
}

pub make println(msg: str) {
    write msg
}

pub extern make print_raw(msg: str): void = "glitch_print_raw_str"
pub extern make eprint(msg: str) = "glitch_eprint_str"
pub extern make eprintln(msg: str) = "glitch_eprintln_str"
"#,
        },
        StdModule {
            name: "std::string",
            source: r#"mod std::string

pub make len_str(s: str): int {
    return len(s)
}

pub extern make from_int(v: int): str = "glitch_int_to_str"
"#,
        },
        StdModule {
            name: "std::math",
            source: r#"mod std::math

pub make abs(x: int): int {
    if (x < 0) then {
        return 0 - x
    }
    return x
}

pub make max(a: int, b: int): int {
    if (a > b) then {
        return a
    }
    return b
}

pub make min(a: int, b: int): int {
    if (a < b) then {
        return a
    }
    return b
}
"#,
        },
        StdModule {
            name: "std::env",
            source: r#"mod std::env

pub extern make args_len(): int = "glitch_args_len"
pub extern make arg(index: int): str = "glitch_arg_str"
pub extern make get_env(name: str): str = "glitch_get_env_str"
pub extern make exit(code: int): void = "glitch_exit"
"#,
        },
        StdModule {
            name: "std::fs",
            source: r#"mod std::fs

pub extern make read_file(path: str): str = "glitch_read_file_str"
pub extern make write_file(path: str, content: str): bool = "glitch_write_file_str"
pub extern make file_exists(path: str): bool = "glitch_file_exists_str"
"#,
        },
        StdModule {
            name: "std::process",
            source: r#"mod std::process

pub extern make exec(cmd: str): int = "glitch_exec_str"
pub extern make shell(cmd: str): int = "glitch_exec_str"
"#,
        },
        StdModule {
            name: "std::time",
            source: r#"mod std::time

pub extern make sleep_ms(ms: int): void = "glitch_sleep_ms"
pub extern make now_ms(): int = "glitch_time_ms"
"#,
        },
        StdModule {
            name: "std::term",
            source: r#"mod std::term

pub extern make print_raw(msg: str): void = "glitch_print_raw_str"
pub extern make is_tty(): bool = "glitch_term_is_tty"
pub extern make raw_mode(on: bool): bool = "glitch_term_raw_mode"
pub extern make read_byte(): int = "glitch_term_read_byte"
pub extern make size_cols(): int = "glitch_term_size_cols"
pub extern make size_rows(): int = "glitch_term_size_rows"

pub make clear() {
    print_raw("\x1b[2J\x1b[H")
}

pub make move_to(col: int, row: int) {
    print_raw("\x1b[" + row + ";" + col + "H")
}

pub make reset_style() {
    print_raw("\x1b[0m")
}

pub make bold(on: bool) {
    if (on) then {
        print_raw("\x1b[1m")
    } else {
        print_raw("\x1b[22m")
    }
}

pub make hide_cursor() {
    write "\x1b[?25l"
}

pub make show_cursor() {
    write "\x1b[?25h"
}
"#,
        },
    ]
}
