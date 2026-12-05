# Installing Glitch

Glitch ships as a small toolchain:

- the `glitch` compiler executable
- `libglitch_rt.a` (or `glitch_rt.lib` on Windows), the native runtime linked into programs you build

The installers put those in a single prefix:

```
<prefix>/bin/glitch
<prefix>/lib/glitch/libglitch_rt.a   # glitch_rt.lib on Windows
```

The compiler looks for the runtime next to itself and in `../lib/glitch`, so this layout works out of the box.

## Supported platforms

| OS | Architecture | Target triple | Archive |
| --- | --- | --- | --- |
| Linux | x86-64 | `x86_64-unknown-linux-gnu` | `.tar.gz` |
| Linux | ARM64 | `aarch64-unknown-linux-gnu` | `.tar.gz` |
| macOS | Intel | `x86_64-apple-darwin` | `.tar.gz` |
| macOS | Apple Silicon | `aarch64-apple-darwin` | `.tar.gz` |
| Windows | x86-64 | `x86_64-pc-windows-msvc` | `.zip` |

Release archives are produced by [`.github/workflows/release.yml`](../.github/workflows/release.yml) whenever a `v*` tag is pushed.

## Prebuilt binaries

### Linux and macOS

```bash
curl -fsSL https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install.sh | sh
```

The same script works on both operating systems and detects the architecture. OS-specific wrappers are also available:

```bash
curl -fsSL https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install-linux.sh | sh
curl -fsSL https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install-macos.sh | sh
```

Options (pass them after `sh -s --` when piping):

```bash
# install a specific release
curl -fsSL .../install.sh | sh -s -- --version 0.1.0

# install somewhere else
curl -fsSL .../install.sh | sh -s -- --prefix "$HOME/.local"

# force a target triple
curl -fsSL .../install.sh | sh -s -- --target aarch64-unknown-linux-gnu
```

Environment variables `GLITCH_VERSION`, `GLITCH_PREFIX`, `GLITCH_TARGET`, `GLITCH_REPO`, and `GLITCH_FROM` are also supported.

### Windows

PowerShell 5.1 or newer:

```powershell
irm https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install-windows.ps1 | iex
```

With options:

```powershell
# specific version and custom prefix
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install-windows.ps1))) -Version 0.1.0 -Prefix C:\Tools\Glitch
```

Or download `install-windows.ps1` and run it directly:

```powershell
.\install-windows.ps1 -Version 0.1.0 -Prefix C:\Tools\Glitch
```

The default Windows prefix is `%LOCALAPPDATA%\Glitch`, and the installer adds `<prefix>\bin` to your user `PATH`.

### Manual download

1. Open the [releases page](https://github.com/Glitch-1978/Glitch-lang/releases).
2. Download `glitch-<target>.tar.gz` (Linux/macOS) or `glitch-<target>.zip` (Windows).
3. Extract it anywhere.
4. Either move the contents into a prefix, or install the archive with the installer:

```bash
./install.sh --from ./glitch-x86_64-unknown-linux-gnu.tar.gz --prefix "$HOME/.local"
```

```powershell
.\install-windows.ps1 -From .\glitch-x86_64-pc-windows-msvc.zip -Prefix C:\Tools\Glitch
```

## Install from source

### Requirements

- Rust stable (`cargo`)
- LLVM 23 development libraries
- `clang` or another compatible system linker

The workspace uses `inkwell`/`llvm-sys` 231 and expects LLVM 23.1. Point the build at your LLVM install if it is not on the default path:

```bash
export LLVM_SYS_231_PREFIX=/path/to/llvm-23
```

### Build and install

```bash
cargo build --release -p glitch_cli -p glitch_rt
./scripts/package.sh
./install.sh --from "dist/glitch-$(rustc -vV | sed -n 's/^host: //p').tar.gz"
```

On Windows:

```powershell
cargo build --release -p glitch_cli -p glitch_rt
.\scripts\package.ps1
.\install-windows.ps1 -From .\dist\glitch-x86_64-pc-windows-msvc.zip
```

You can skip packaging and point at a Cargo build output directly:

```bash
./install.sh --from ./target/release --prefix "$HOME/.local"
```

The staged directory must contain `bin/glitch` (or `glitch.exe`) and `lib/glitch/libglitch_rt.a`. The Cargo output does not have that layout, so packaging is recommended.

## Verify

```bash
glitch --version
glitch run examples/hello
```

If you installed into a non-standard prefix, make sure `<prefix>/bin` is on `PATH`:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

## Requirements to build Glitch programs

The installed `glitch` compiler is itself a native binary. Compiling a Glitch program additionally needs:

- The LLVM 23 shared runtime (`libLLVM.so.23.1`, `libLLVM.dylib`, or the LLVM DLLs on Windows)
- A C linker. `clang` is the default; override with `CC`.
- The bundled runtime library in `<prefix>/lib/glitch`.

If the compiler cannot locate its runtime library, set:

```bash
export GLITCH_RT_LIB=/path/to/libglitch_rt.a
```

## Upgrade

Re-run the installer. It replaces the compiler and runtime in place.

```bash
curl -fsSL .../install.sh | sh
```

To upgrade to a specific version, pass `--version` / `-Version`.

## Uninstall

The installer only writes to the prefix you choose.

```bash
# Linux/macOS
rm -rf "$HOME/.local/bin/glitch" "$HOME/.local/lib/glitch"
```

```powershell
# Windows
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\Glitch"
```

Then remove `<prefix>/bin` from `PATH` if you added it manually.

## Troubleshooting

### `libLLVM.so.23.1: cannot open shared object file`

The release compiler was built against LLVM 23.1. Install the LLVM 23 runtime for your OS, or build Glitch from source against your local LLVM.

On Linux, a typical fix is installing the LLVM 23 runtime package from your distribution (for example `llvm23-libs`). On macOS, `brew install llvm@23` and add its `lib` directory to `DYLD_LIBRARY_PATH` if needed.

### `could not find libglitch_rt.a`

The runtime was not installed next to the compiler or in `../lib/glitch`. Reinstall, or set `GLITCH_RT_LIB` to the full path of the runtime archive.

### `failed to run linker 'clang'`

Installing Glitch does not install a linker. Install `clang` (or set `CC` to a compatible compiler driver) to build programs.

### `unsupported architecture`

Prebuilt binaries exist only for the platforms in the table above. Build from source on other targets.

## For maintainers

Cut a release by pushing a tag:

```bash
git tag v0.1.0
git push origin v0.1.0
```

The workflow builds all five targets, packages them, generates `SHA256SUMS.txt`, and publishes a GitHub release. You can also trigger it manually from the Actions tab; manual runs build artifacts but do not publish a release.
