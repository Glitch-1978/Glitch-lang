use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_glitch"))
}

fn tmp(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "glitch_e2e_{}_{}_{}",
        std::process::id(),
        name,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    p
}

#[test]
fn builds_runs_and_emits_artifacts() {
    let dir = tmp("hello");
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("main.👾");
    fs::write(
        &src,
        "mod main\n\nmake main() {\n    write \"hi\"\n    var x: int = 2\n    write x + 40\n}\n",
    )
    .unwrap();
    let out = dir.join("prog");
    let status = bin()
        .args([
            "build",
            src.to_str().unwrap(),
            "-O",
            "0",
            "--emit-ll",
            "--emit-bc",
            "--emit-obj",
            "-o",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    assert!(out.exists());
    assert!(dir.join("prog.ll").exists());
    assert!(dir.join("prog.bc").exists());
    assert!(dir.join("prog.o").exists());
    let run = Command::new(&out).output().unwrap();
    assert!(run.status.success());
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(stdout, "hi\n42\n");
}

#[test]
fn task_runner_example_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let example = root.join("examples/task_runner");
    let out = tmp("task_runner");
    let status = bin()
        .args([
            "build",
            example.to_str().unwrap(),
            "-O",
            "0",
            "-o",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let mut child = Command::new(&out)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"2\nAlpha\nBeta\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Glitch Task Runner"));
    assert!(stdout.contains("running critical task: Alpha"));
    assert!(stdout.contains("done: 2"));
}

#[test]
fn diagnostics_for_core_semantic_errors() {
    let dir = tmp("errs");
    fs::create_dir_all(&dir).unwrap();
    let bad_break = dir.join("bad_break.👾");
    fs::write(&bad_break, "mod main\nmake main() { break }\n").unwrap();
    let out = bin()
        .args(["check", bad_break.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("break"), "stderr: {stderr}");

    let bad_const = dir.join("bad_const.👾");
    fs::write(&bad_const, "mod main\nmake main() { const x = 1\n x = 2 }\n").unwrap();
    let out = bin()
        .args(["check", bad_const.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("immutable") || stderr.contains("const"), "stderr: {stderr}");

    let bad_main = dir.join("bad_main.👾");
    fs::write(&bad_main, "mod main\nmake main(x: int) { write x }\n").unwrap();
    let out = bin()
        .args(["check", bad_main.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("entry point") || stderr.contains("main"), "stderr: {stderr}");
}

#[test]
fn stdin_mode_builds() {
    let dir = tmp("stdin");
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("prog");
    let mut child = bin()
        .args([
            "build",
            "main.👾",
            "--stdin",
            "-O",
            "0",
            "-o",
            out.to_str().unwrap(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"mod main\nmake main() { write \"stdin-ok\" }\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = Command::new(&out).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "stdin-ok\n");
}

#[test]
fn llvm_only_artifacts_are_native() {
    let dir = tmp("native");
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("main.👾");
    fs::write(&src, "mod main\nmake main() { write \"native\" }\n").unwrap();
    let out = dir.join("prog");
    let status = bin()
        .args([
            "build",
            src.to_str().unwrap(),
            "-O",
            "0",
            "--emit-ll",
            "--emit-bc",
            "-o",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let ll = fs::read_to_string(dir.join("prog.ll")).unwrap();
    assert!(ll.contains("define"), "expected LLVM IR, got: {ll}");
    assert!(ll.contains("glitch_main_main") || ll.contains("define i32 @main"));
    // No C/Rust source generation: the emitted module is LLVM IR text, not C/Rust.
    assert!(!ll.contains("#include"), "unexpected C source output");
    assert!(!ll.contains("fn main()"), "unexpected Rust source output");
    let bc = fs::read(dir.join("prog.bc")).unwrap();
    assert_eq!(&bc[..4], b"BC\xc0\xde");
}

#[test]
fn cli_arguments_work() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let example = root.join("examples/echo_args");
    let out = tmp("echo_args");
    let status = bin()
        .args([
            "build",
            example.to_str().unwrap(),
            "-O",
            "0",
            "-o",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let run = Command::new(&out).args(["one", "two"]).output().unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "one\ntwo\n");
}

#[test]
fn file_io_and_exit_codes_work() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let example = root.join("examples/filecat");
    let dir = tmp("fileio");
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("filecat");
    let status = bin()
        .args([
            "build",
            example.to_str().unwrap(),
            "-O",
            "0",
            "-o",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());

    let input = dir.join("input.txt");
    fs::write(&input, "file contents\n").unwrap();
    let run = Command::new(&out)
        .args([input.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run.status.success());
    assert!(String::from_utf8_lossy(&run.stdout).contains("file contents"));

    let missing = Command::new(&out).output().unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("usage: filecat"));
}
