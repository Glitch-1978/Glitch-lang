# Build a release archive for a Windows target.
#
#   scripts/package.ps1
#   scripts/package.ps1 -Target x86_64-pc-windows-msvc
#
# Output:
#   dist\glitch-<target>.zip
#   dist\glitch-<target>.zip.sha256
param(
    [string]$Target = "",
    [string]$Out = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Push-Location $Root
try {
    if (-not $Target) {
        $Target = ((rustc -vV) | Select-String '^host: ') -replace '^host: ', ''
    }
    if (-not $Out) { $Out = Join-Path $Root "dist" }

    $Version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' |
        Select-Object -First 1).Matches.Groups[1].Value
    if (-not $Version) { throw "could not read workspace version from Cargo.toml" }

    Write-Host "Building Glitch $Version for $Target"
    cargo build --release --target $Target -p glitch_cli -p glitch_rt

    $libdir = Join-Path $Root "target/$Target/release"
    $bin = Join-Path $libdir "glitch.exe"
    $rt = @(
        (Join-Path $libdir "glitch_rt.lib"),
        (Join-Path $libdir "libglitch_rt.a")
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1

    if (-not (Test-Path $bin)) { throw "missing binary: $bin" }
    if (-not $rt) { throw "missing runtime library in $libdir" }

    $stage = Join-Path $Out "glitch-$Target"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "bin"), (Join-Path $stage "lib/glitch"), (Join-Path $stage "docs") | Out-Null

    Copy-Item $bin (Join-Path $stage "bin/glitch.exe")
    Copy-Item $rt (Join-Path $stage ("lib/glitch/" + (Split-Path -Leaf $rt)))
    Copy-Item LICENSE, README.md, CHANGELOG.md $stage
    Copy-Item (Join-Path $Root "docs/*.md") (Join-Path $stage "docs")

    $archive = Join-Path $Out "glitch-$Target.zip"
    if (Test-Path $archive) { Remove-Item -Force $archive }
    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $archive -Force

    $hash = (Get-FileHash -Algorithm SHA256 $archive).Hash.ToLowerInvariant()
    "$hash  glitch-$Target.zip" | Out-File -Encoding ascii "$archive.sha256"

    Remove-Item -Recurse -Force $stage
    Write-Host "wrote $archive"
    Write-Host "wrote $archive.sha256"
} finally {
    Pop-Location
}
