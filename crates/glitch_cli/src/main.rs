use glitch_rt as _;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand};
use glitch_diag::{Diagnostic, SourceMap};

#[derive(Parser, Debug)]
#[command(name = "glitch", version, about = "Glitch compiler (LLVM backend)")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Type-check a source file or directory
    Check {
        input: PathBuf,
        /// Read source from stdin (input path is used as a module/name hint)
        #[arg(long)]
        stdin: bool,
    },
    /// Compile to a native executable
    Build {
        input: PathBuf,
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Optimization level: 0,1,2,3,s,z
        #[arg(short = 'O', long, default_value = "2")]
        opt: String,
        /// Emit LLVM IR (.ll) next to output
        #[arg(long)]
        emit_ll: bool,
        /// Emit LLVM bitcode (.bc) next to output
        #[arg(long)]
        emit_bc: bool,
        /// Emit object file (.o) next to output
        #[arg(long)]
        emit_obj: bool,
        /// Read source from stdin
        #[arg(long)]
        stdin: bool,
    },
    /// Compile and run
    Run {
        input: PathBuf,
        #[arg(short = 'O', long, default_value = "2")]
        opt: String,
        /// Read source from stdin
        #[arg(long)]
        stdin: bool,
        /// Arguments passed to the program
        #[arg(last = true)]
        args: Vec<OsString>,
    },
    /// Create a new Glitch project skeleton
    New {
        name: String,
    },
    /// Run tests (builds and runs .👾 files in tests/ or examples/)
    Test {
        #[arg(default_value = ".")]
        input: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Commands::Check { input, stdin } => cmd_check(&input, stdin),
        Commands::Build {
            input,
            out,
            opt,
            emit_ll,
            emit_bc,
            emit_obj,
            stdin,
        } => cmd_build(&input, out.as_deref(), &opt, emit_ll, emit_bc, emit_obj, stdin).map(|_| ()),
        Commands::Run { input, opt, stdin, args } => cmd_run(&input, &opt, stdin, &args),
        Commands::New { name } => cmd_new(&name),
        Commands::Test { input } => cmd_test(&input),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn cmd_new(name: &str) -> Result<(), String> {
    let root = PathBuf::from(name);
    if root.exists() {
        return Err(format!("path `{}` already exists", root.display()));
    }
    fs::create_dir_all(root.join("src")).map_err(ioe)?;
    fs::write(
        root.join("src/main.👾"),
        "mod main\n\nmake main() {\n    write \"Hello from Glitch!\"\n}\n",
    )
    .map_err(ioe)?;
    fs::write(
        root.join("glitch.toml"),
        format!("name = \"{}\"\nversion = \"0.1.0\"\n", name),
    )
    .map_err(ioe)?;
    println!("created Glitch project `{name}`");
    Ok(())
}

fn cmd_check(input: &Path, stdin: bool) -> Result<(), String> {
    let (map, program) = load_and_analyze(input, stdin)?;
    let _ = map;
    let _ = program;
    println!("ok: {}", input.display());
    Ok(())
}

fn cmd_build(
    input: &Path,
    out: Option<&Path>,
    opt: &str,
    emit_ll: bool,
    emit_bc: bool,
    emit_obj: bool,
    stdin: bool,
) -> Result<PathBuf, String> {
    let (_map, program) = load_and_analyze(input, stdin)?;

    let out_path = out
        .map(PathBuf::from)
        .unwrap_or_else(|| default_output_path(input));
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(ioe)?;
        }
    }

    let stem = out_path.clone();
    let ll = if emit_ll { Some(stem.with_extension("ll")) } else { None };
    let bc = if emit_bc { Some(stem.with_extension("bc")) } else { None };
    let obj = Some(stem.with_extension("o"));

    glitch_llvm::emit(&program, ll.as_deref(), bc.as_deref(), obj.as_deref(), opt)
        .map_err(render_diags_standalone)?;

    let obj_path = obj.unwrap();
    link_executable(&obj_path, &out_path)?;
    if !emit_obj {
        let _ = fs::remove_file(&obj_path);
    } else {
        println!("wrote {}", obj_path.display());
    }
    if let Some(ll) = ll {
        println!("wrote {}", ll.display());
    }
    if let Some(bc) = bc {
        println!("wrote {}", bc.display());
    }
    println!("built {}", out_path.display());
    Ok(out_path)
}

fn cmd_run(input: &Path, opt: &str, stdin: bool, args: &[OsString]) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!(
        "glitch-run-{}-{}",
        std::process::id(),
        input.file_stem().and_then(|s| s.to_str()).unwrap_or("prog")
    ));
    let exe = cmd_build(input, Some(&tmp), opt, false, false, false, stdin)?;
    let status = Command::new(&exe).args(args).status().map_err(ioe)?;
    let _ = fs::remove_file(&exe);
    let _ = fs::remove_file(tmp.with_extension("o"));
    if !status.success() {
        return Err(format!("program exited with {status}"));
    }
    Ok(())
}

fn cmd_test(input: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    if input.is_file() {
        files.push(input.to_path_buf());
    } else {
        let tests = input.join("tests");
        let tests_is_dir = tests.is_dir();
        let root = if tests_is_dir { tests.clone() } else { input.to_path_buf() };
        collect_glitch_files(&root, &mut files)?;
        // Avoid running interactive example programs as tests.
        files.retain(|p| {
            let s = p.to_string_lossy();
            s.contains("/tests/") || s.ends_with("_test.👾") || s.ends_with(".test.👾")
                || (!s.contains("/examples/") && input.is_dir() && !tests_is_dir)
        });
    }
    if files.is_empty() {
        println!("no .👾 test files found");
        return Ok(());
    }
    let mut passed = 0usize;
    let mut failed = 0usize;
    for file in files {
        print!("test {} ... ", file.display());
        match cmd_build(&file, None, "0", false, false, false, false).and_then(|exe| {
            let status = Command::new(&exe).status().map_err(ioe)?;
            if status.success() { Ok(()) } else { Err(format!("exited with {status}")) }
        }) {
            Ok(()) => { println!("ok"); passed += 1; }
            Err(e) => { println!("FAILED\n{e}"); failed += 1; }
        }
    }
    println!("{passed} passed, {failed} failed");
    if failed > 0 { Err("tests failed".into()) } else { Ok(()) }
}

struct LoadedProgram {
    source_map: SourceMap,
    units: Vec<glitch_sema::SourceUnit>,
}

fn load_and_analyze(input: &Path, stdin: bool) -> Result<(SourceMap, glitch_hir::Program), String> {
    let loaded = load_sources(input, stdin)?;
    let source_map = loaded.source_map;
    glitch_sema::analyze(loaded.units).map_err(|diags| render_diags(&source_map, &diags)).map(|p| (source_map, p))
}

fn load_sources(input: &Path, stdin: bool) -> Result<LoadedProgram, String> {
    let mut map = SourceMap::new();
    let mut units = Vec::new();

    // Inject embedded std modules first.
    for m in glitch_std::modules() {
        let name = m.name;
        let source = m.source;
        let path = PathBuf::from(format!("<std:{name}>.👾"));
        let file = map.add_file(path.clone(), source);
        let (program, diags) = parse_source(file, source);
        if !diags.is_empty() {
            return Err(render_diags(&map, &diags));
        }
        let program = program.ok_or_else(|| "parser returned no program".to_string())?;
        let module = module_name_from_program(&program, &path);
        units.push(glitch_sema::SourceUnit {
            file,
            path,
            module,
            program,
        });
    }

    if stdin {
        use std::io::Read;
        let mut src = String::new();
        std::io::stdin().read_to_string(&mut src).map_err(ioe)?;
        let path = if input.as_os_str().is_empty() { PathBuf::from("main.👾") } else { input.to_path_buf() };
        let file = map.add_file(path.clone(), src.clone());
        let (program, diags) = parse_source(file, &src);
        if !diags.is_empty() {
            return Err(render_diags(&map, &diags));
        }
        let program = program.ok_or_else(|| "failed to parse stdin source".to_string())?;
        let module = module_name_from_program(&program, &path);
        units.push(glitch_sema::SourceUnit { file, path, module, program });
        return Ok(LoadedProgram { source_map: map, units });
    }

    let mut files = Vec::new();
    if input.is_file() {
        if !is_glitch_source(input) {
            return Err(format!("source file `{}` must use the .👾 extension (or pass --stdin)", input.display()));
        }
        files.push(input.to_path_buf());
    } else if input.is_dir() {
        collect_glitch_files(input, &mut files)?;
    } else {
        return Err(format!("input `{}` does not exist", input.display()));
    }
    if files.is_empty() {
        return Err("no .👾 source files found".into());
    }
    files.sort();

    for path in files {
        let source = fs::read_to_string(&path).map_err(ioe)?;
        let file = map.add_file(path.clone(), source.clone());
        let (program, diags) = parse_source(file, &source);
        if !diags.is_empty() {
            return Err(render_diags(&map, &diags));
        }
        let program = program.ok_or_else(|| format!("failed to parse `{}`", path.display()))?;
        let module = module_name_from_program(&program, &path);
        units.push(glitch_sema::SourceUnit { file, path, module, program });
    }

    Ok(LoadedProgram { source_map: map, units })
}

fn parse_source(file: glitch_diag::FileId, source: &str) -> (Option<glitch_ast::Program>, Vec<Diagnostic>) {
    let (tokens, lex_diags) = glitch_lexer::Lexer::new(file, source).lex();
    if !lex_diags.is_empty() {
        return (None, lex_diags);
    }
    glitch_parser::parse_program(file, tokens)
}

fn module_name_from_program(program: &glitch_ast::Program, path: &Path) -> Vec<String> {
    if let Some(m) = &program.module_decl {
        if !m.name.is_empty() {
            return m.name.clone();
        }
    }
    // fallback: file stem, or "main"
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("main");
    stem.split('.').map(|s| s.to_string()).collect()
}

fn collect_glitch_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries = fs::read_dir(dir).map_err(ioe)?.collect::<Result<Vec<_>, _>>().map_err(ioe)?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_glitch_files(&path, out)?;
        } else if is_glitch_source(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn is_glitch_source(path: &Path) -> bool {
    path.to_str().map(|s| s.ends_with(".👾")).unwrap_or(false)
}

fn default_output_path(input: &Path) -> PathBuf {
    if input.is_dir() {
        let name = input.file_name().and_then(|s| s.to_str()).unwrap_or("a.out");
        return input.join(name);
    }
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("a.out");
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(stem)
}

fn link_executable(object: &Path, output: &Path) -> Result<(), String> {
    let runtime = find_runtime_lib()?;
    let cc = std::env::var("CC").unwrap_or_else(|_| "clang".to_string());
    // Try a minimal link first; add common Rust staticlib deps progressively.
    let attempts: &[&[&str]] = if cfg!(windows) {
        &[
            &["-lws2_32", "-luserenv", "-lbcrypt", "-lntdll", "-ladvapi32", "-lole32", "-loleaut32", "-luuid"],
            &["-lws2_32", "-luserenv", "-lbcrypt", "-lntdll", "-ladvapi32", "-lole32", "-loleaut32", "-luuid", "-lmingw32"],
        ]
    } else if cfg!(target_os = "macos") {
        &[
            &[],
            &["-lz"],
            &["-lz", "-lzstd"],
            &["-lz", "-lzstd", "-liconv"],
        ]
    } else {
        &[
            &["-no-pie", "-ldl", "-lpthread", "-lm"],
            &["-no-pie", "-ldl", "-lpthread", "-lm", "-lgcc_s"],
            &["-no-pie", "-ldl", "-lpthread", "-lm", "-lgcc_s", "-lz", "-lzstd"],
            &["-no-pie", "-ldl", "-lpthread", "-lm", "-lunwind", "-lz", "-lzstd", "-lutil", "-lgcc_s"],
        ]
    };
    let mut last_status = None;
    for extra in attempts {
        let mut cmd = Command::new(&cc);
        cmd.arg(object).arg(&runtime).arg("-o").arg(output);
        for a in *extra {
            cmd.arg(a);
        }
        let status = cmd.status().map_err(|e| format!("failed to run linker `{cc}`: {e}"))?;
        if status.success() {
            return Ok(());
        }
        last_status = Some(status);
    }
    Err(format!("linking failed (last status: {})", last_status.unwrap()))
}

fn find_runtime_lib() -> Result<PathBuf, String> {
    // Common cargo target locations relative to current exe / workspace.
    let mut candidates = Vec::new();
    let runtime_names = ["libglitch_rt.a", "glitch_rt.lib"];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in runtime_names {
                candidates.push(dir.join(name));
                candidates.push(dir.join("deps").join(name));
            }
            // Standard install layout: <prefix>/bin/glitch + <prefix>/lib/glitch/libglitch_rt.a
            for name in runtime_names {
                candidates.push(dir.join("../lib/glitch").join(name));
                candidates.push(dir.join("../lib").join(name));
            }
        }
    }
    // Walk up from cwd looking for target/*/deps/libglitch_rt.a
    if let Ok(cwd) = std::env::current_dir() {
        let mut cur = Some(cwd.as_path());
        while let Some(p) = cur {
            for profile in ["debug", "release"] {
                candidates.push(p.join("target").join(profile).join("libglitch_rt.a"));
                candidates.push(p.join("target").join(profile).join("deps").join("libglitch_rt.a"));
            }
            cur = p.parent();
        }
    }
    // Also allow env override.
    if let Ok(v) = std::env::var("GLITCH_RT_LIB") {
        candidates.insert(0, PathBuf::from(v));
    }
    for c in &candidates {
        if c.exists() {
            return Ok(c.clone());
        }
    }
    Err("could not find libglitch_rt.a; build the workspace first (`cargo build`) or set GLITCH_RT_LIB".into())
}

fn render_diags(map: &SourceMap, diags: &[Diagnostic]) -> String {
    let mut out = String::new();
    for d in diags {
        out.push_str(&map.render(d));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

fn render_diags_standalone(diags: Vec<Diagnostic>) -> String {
    diags
        .into_iter()
        .map(|d| format!("{}[{}]: {}", match d.severity { glitch_diag::Severity::Error => "error", glitch_diag::Severity::Warning => "warning", glitch_diag::Severity::Note => "note" }, d.code, d.message))
        .collect::<Vec<_>>()
        .join("\n")
}

fn ioe(e: impl std::fmt::Display) -> String {
    e.to_string()
}
