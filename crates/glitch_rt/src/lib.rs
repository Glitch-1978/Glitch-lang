use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::ptr;

#[unsafe(no_mangle)]
pub extern "C" fn glitch_alloc(size: i64, align: i64) -> *mut c_void {
    let size = size.max(1) as usize;
    let align = align.max(1) as usize;
    let layout = std::alloc::Layout::from_size_align(size, align).unwrap_or_else(|_| {
        std::alloc::Layout::from_size_align(size, 8).unwrap()
    });
    let ptr = unsafe { std::alloc::alloc_zeroed(layout) as *mut c_void };
    if ptr.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    ptr
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_write_i64(value: i64) {
    let mut out = io::stdout().lock();
    let _ = write!(out, "{value}");
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_write_f64(value: f64) {
    let mut out = io::stdout().lock();
    if value.fract() == 0.0 {
        let _ = write!(out, "{value:.1}");
    } else {
        let _ = write!(out, "{value}");
    }
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_write_bool(value: u8) {
    let mut out = io::stdout().lock();
    let _ = write!(out, "{}", if value != 0 { "true" } else { "false" });
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_write_str(data: *const u8, len: i64) {
    if data.is_null() || len <= 0 {
        let mut out = io::stdout().lock();
        let _ = out.flush();
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    let mut out = io::stdout().lock();
    let _ = out.write_all(bytes);
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_write_nl() {
    let mut out = io::stdout().lock();
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_read_line(out_data: *mut *mut u8, out_len: *mut i64) {
    let mut input = String::new();
    // Read a line from stdin. If empty EOF, return empty string.
    let mut stdin = io::stdin().lock();
    let mut buf = [0u8; 1];
    loop {
        match stdin.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {
                let c = buf[0] as char;
                if c == '\n' {
                    break;
                }
                if c != '\r' {
                    input.push(c);
                }
            }
            Err(_) => break,
        }
    }
    let bytes = input.into_bytes();
    let len = bytes.len() as i64;
    let data = if bytes.is_empty() {
        ptr::null_mut()
    } else {
        let ptr_mem = glitch_alloc(len, 1) as *mut u8;
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), ptr_mem, bytes.len());
        }
        ptr_mem
    };
    unsafe {
        if !out_data.is_null() {
            *out_data = data;
        }
        if !out_len.is_null() {
            *out_len = len;
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_panic(data: *const u8, len: i64) -> ! {
    let msg = if data.is_null() || len <= 0 {
        "panic".to_string()
    } else {
        let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    eprintln!("glitch panic: {msg}");
    std::process::abort();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_str_eq(a: *const u8, alen: i64, b: *const u8, blen: i64) -> u8 {
    if alen != blen {
        return 0;
    }
    if alen <= 0 {
        return 1;
    }
    let a = unsafe { std::slice::from_raw_parts(a, alen as usize) };
    let b = unsafe { std::slice::from_raw_parts(b, blen as usize) };
    u8::from(a == b)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_str_concat(
    a: *const u8,
    alen: i64,
    b: *const u8,
    blen: i64,
    out_data: *mut *mut u8,
    out_len: *mut i64,
) {
    let alen = alen.max(0) as usize;
    let blen = blen.max(0) as usize;
    let total = alen + blen;
    let out = if total == 0 {
        ptr::null_mut()
    } else {
        glitch_alloc(total as i64, 1) as *mut u8
    };
    unsafe {
        if alen > 0 && !a.is_null() && !out.is_null() {
            ptr::copy_nonoverlapping(a, out, alen);
        }
        if blen > 0 && !b.is_null() && !out.is_null() {
            ptr::copy_nonoverlapping(b, out.add(alen), blen);
        }
        if !out_data.is_null() {
            *out_data = out;
        }
        if !out_len.is_null() {
            *out_len = total as i64;
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_int_to_str(value: i64, out_data: *mut *mut u8, out_len: *mut i64) {
    let s = value.to_string().into_bytes();
    unsafe { write_string_out(s, out_data, out_len) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_float_to_str(value: f64, out_data: *mut *mut u8, out_len: *mut i64) {
    let s = if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
    .into_bytes();
    unsafe { write_string_out(s, out_data, out_len) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_bool_to_str(value: u8, out_data: *mut *mut u8, out_len: *mut i64) {
    let s = if value != 0 { b"true".to_vec() } else { b"false".to_vec() };
    unsafe { write_string_out(s, out_data, out_len) };
}

unsafe fn write_string_out(bytes: Vec<u8>, out_data: *mut *mut u8, out_len: *mut i64) {
    let len = bytes.len() as i64;
    let data = if bytes.is_empty() {
        ptr::null_mut()
    } else {
        let ptr_mem = glitch_alloc(len, 1) as *mut u8;
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), ptr_mem, bytes.len()) };
        ptr_mem
    };
    unsafe {
        if !out_data.is_null() {
            *out_data = data;
        }
        if !out_len.is_null() {
            *out_len = len;
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_str_to_int(data: *const u8, len: i64) -> i64 {
    if data.is_null() || len <= 0 {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    let s = String::from_utf8_lossy(bytes);
    s.trim().parse::<i64>().unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_str_to_float(data: *const u8, len: i64) -> f64 {
    if data.is_null() || len <= 0 {
        return 0.0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    let s = String::from_utf8_lossy(bytes);
    s.trim().parse::<f64>().unwrap_or(0.0)
}

fn cstr_to_string(data: *const u8, len: i64) -> String {
    if data.is_null() || len <= 0 { return String::new(); }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    String::from_utf8_lossy(bytes).into_owned()
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_args_len() -> i64 {
    std::env::args().count() as i64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_arg(index: i64, out_data: *mut *mut u8, out_len: *mut i64) {
    let s = std::env::args().nth(index.max(0) as usize).unwrap_or_default().into_bytes();
    unsafe { write_string_out(s, out_data, out_len) };
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_exit(code: i64) -> ! {
    std::process::exit(code as i32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_get_env(name: *const u8, name_len: i64, out_data: *mut *mut u8, out_len: *mut i64) -> u8 {
    let key = cstr_to_string(name, name_len);
    match std::env::var(&key) {
        Ok(v) => { unsafe { write_string_out(v.into_bytes(), out_data, out_len) }; 1 }
        Err(_) => { unsafe { write_string_out(Vec::new(), out_data, out_len) }; 0 }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_read_file(path: *const u8, path_len: i64, out_data: *mut *mut u8, out_len: *mut i64) -> u8 {
    let path = cstr_to_string(path, path_len);
    match std::fs::read(&path) {
        Ok(bytes) => { unsafe { write_string_out(bytes, out_data, out_len) }; 1 }
        Err(_) => { unsafe { write_string_out(Vec::new(), out_data, out_len) }; 0 }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_write_file(path: *const u8, path_len: i64, data: *const u8, data_len: i64) -> u8 {
    let path = cstr_to_string(path, path_len);
    let bytes = if data.is_null() || data_len <= 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(data, data_len as usize) } };
    match std::fs::write(&path, bytes) { Ok(_) => 1, Err(_) => 0 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_file_exists(path: *const u8, path_len: i64) -> u8 {
    let path = cstr_to_string(path, path_len);
    u8::from(std::path::Path::new(&path).exists())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_exec(data: *const u8, len: i64) -> i64 {
    let cmd = cstr_to_string(data, len);
    let status = if cfg!(target_os = "windows") {
        std::process::Command::new("cmd").args(["/C", &cmd]).status()
    } else {
        std::process::Command::new("sh").args(["-lc", &cmd]).status()
    };
    match status {
        Ok(s) => s.code().unwrap_or(-1) as i64,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_eprint_str(data: *const u8, len: i64) {
    if data.is_null() || len <= 0 { let _ = io::stderr().flush(); return; }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    let mut out = io::stderr().lock();
    let _ = out.write_all(bytes);
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_eprint_nl() {
    let mut out = io::stderr().lock();
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_sleep_ms(ms: i64) {
    if ms <= 0 { return; }
    std::thread::sleep(std::time::Duration::from_millis(ms as u64));
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// Terminal primitives (POSIX). On non-unix these are harmless no-ops/defaults.
#[cfg(unix)]
static mut GLITCH_ORIG_TERMIOS: Option<libc::termios> = None;

#[unsafe(no_mangle)]
pub extern "C" fn glitch_term_is_tty() -> u8 {
    #[cfg(unix)]
    unsafe { return u8::from(libc::isatty(libc::STDIN_FILENO) == 1); }
    #[cfg(not(unix))] { 0 }
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_term_raw_mode(on: u8) -> u8 {
    #[cfg(unix)]
    unsafe {
        if on != 0 {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut t as *mut _) != 0 { return 0; }
            GLITCH_ORIG_TERMIOS = Some(t);
            let mut raw = t;
            raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);
            raw.c_iflag &= !(libc::IXON | libc::ICRNL | libc::BRKINT | libc::INPCK | libc::ISTRIP);
            raw.c_oflag &= !(libc::OPOST);
            raw.c_cflag |= libc::CS8;
            raw.c_cc[libc::VMIN] = 0;
            raw.c_cc[libc::VTIME] = 1;
            return u8::from(libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw as *const _) == 0);
        } else {
            if let Some(orig) = GLITCH_ORIG_TERMIOS {
                return u8::from(libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &orig as *const _) == 0);
            }
            return 1;
        }
    }
    #[cfg(not(unix))] { let _ = on; 0 }
}

#[unsafe(no_mangle)]
pub extern "C" fn glitch_term_read_byte() -> i64 {
    #[cfg(unix)]
    unsafe {
        let mut b: [u8; 1] = [0];
        let n = libc::read(libc::STDIN_FILENO, b.as_mut_ptr() as *mut c_void, 1);
        if n == 1 { b[0] as i64 } else { -1 }
    }
    #[cfg(not(unix))] { -1 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glitch_term_size(out_cols: *mut i64, out_rows: *mut i64) {
    let mut cols: i64 = 80;
    let mut rows: i64 = 24;
    #[cfg(unix)]
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws as *mut _) == 0 {
            if ws.ws_col > 0 { cols = ws.ws_col as i64; }
            if ws.ws_row > 0 { rows = ws.ws_row as i64; }
        }
    }
    unsafe {
        if !out_cols.is_null() { *out_cols = cols; }
        if !out_rows.is_null() { *out_rows = rows; }
    }
}
