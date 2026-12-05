# Glitch installer for Windows (PowerShell 5.1+).
#
#   irm https://raw.githubusercontent.com/Glitch-1978/Glitch-lang/main/install-windows.ps1 | iex
#
# Environment variables:
#   GLITCH_REPO, GLITCH_VERSION, GLITCH_PREFIX, GLITCH_TARGET, GLITCH_FROM
$ErrorActionPreference = "Stop"

function Show-Usage {
    @"
Glitch installer (Windows)

Usage:
  install-windows.ps1 [-Version VER] [-Prefix DIR] [-Target TRIPLE] [-From PATH] [-Repo OWNER/REPO]

Options:
  -Version VER       Release version or tag (default: latest)
  -Prefix DIR        Install prefix (default: %LOCALAPPDATA%\Glitch)
  -Target TRIPLE     Override target triple (default: x86_64-pc-windows-msvc)
  -From PATH         Install from a local .zip or staged directory
  -Repo OWNER/REPO   GitHub repository to download from

Environment:
  GLITCH_REPO, GLITCH_VERSION, GLITCH_PREFIX, GLITCH_TARGET, GLITCH_FROM

Layout:
  <prefix>\bin\glitch.exe
  <prefix>\lib\glitch\glitch_rt.lib
"@
}

$Version = if ($env:GLITCH_VERSION) { $env:GLITCH_VERSION } else { "latest" }
$Prefix = if ($env:GLITCH_PREFIX) { $env:GLITCH_PREFIX } else { Join-Path $env:LOCALAPPDATA "Glitch" }
$Target = if ($env:GLITCH_TARGET) { $env:GLITCH_TARGET } else { "x86_64-pc-windows-msvc" }
$Repo = if ($env:GLITCH_REPO) { $env:GLITCH_REPO } else { "Glitch-1978/Glitch-lang" }
$From = $env:GLITCH_FROM

$i = 0
while ($i -lt $args.Count) {
    $arg = [string]$args[$i]
    switch -Regex ($arg) {
        '^(-Version|--version)$' {
            $i++; if ($i -ge $args.Count) { throw "missing value for $arg" }
            $Version = [string]$args[$i]
        }
        '^(-Prefix|--prefix)$' {
            $i++; if ($i -ge $args.Count) { throw "missing value for $arg" }
            $Prefix = [string]$args[$i]
        }
        '^(-Target|--target)$' {
            $i++; if ($i -ge $args.Count) { throw "missing value for $arg" }
            $Target = [string]$args[$i]
        }
        '^(-From|--from)$' {
            $i++; if ($i -ge $args.Count) { throw "missing value for $arg" }
            $From = [string]$args[$i]
        }
        '^(-Repo|--repo)$' {
            $i++; if ($i -ge $args.Count) { throw "missing value for $arg" }
            $Repo = [string]$args[$i]
        }
        '^(-h|--help)$' { Show-Usage; exit 0 }
        default { throw "unknown option: $arg (try --help)" }
    }
    $i++
}

if ($Version.StartsWith("v")) { $Version = $Version.Substring(1) }

$temp = Join-Path ([System.IO.Path]::GetTempPath()) ("glitch-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $temp | Out-Null

try {
    $source = $null
    if ($From) {
        if (-not (Test-Path $From)) { throw "not found: $From" }
        if (Test-Path $From -PathType Container) {
            $source = (Resolve-Path $From).Path
        } else {
            Expand-Archive -Path $From -DestinationPath $temp -Force
            $source = $temp
        }
    } else {
        if ($Version -eq "latest") {
            $url = "https://github.com/$Repo/releases/latest/download/glitch-$Target.zip"
        } else {
            $url = "https://github.com/$Repo/releases/download/v$Version/glitch-$Target.zip"
        }
        $archive = Join-Path $temp "glitch.zip"
        Write-Host "Downloading $url"
        Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing
        Expand-Archive -Path $archive -DestinationPath $temp -Force
        $source = $temp
    }

    $bin = Get-ChildItem -Path $source -Filter "glitch.exe" -Recurse -File |
        Select-Object -First 1 -ExpandProperty FullName
    if (-not $bin) { throw "could not find glitch.exe in the package" }

    $rt = Get-ChildItem -Path $source -Recurse -File |
        Where-Object { $_.Name -in @("glitch_rt.lib", "libglitch_rt.a") } |
        Select-Object -First 1 -ExpandProperty FullName
    if (-not $rt) { throw "could not find glitch_rt.lib in the package" }

    $binDir = Join-Path $Prefix "bin"
    $libDir = Join-Path $Prefix "lib\glitch"
    New-Item -ItemType Directory -Force -Path $binDir, $libDir | Out-Null

    Copy-Item $bin (Join-Path $binDir "glitch.exe") -Force
    $rtName = Split-Path -Leaf $rt
    Copy-Item $rt (Join-Path $libDir $rtName) -Force

    Write-Host "Installed glitch to $(Join-Path $binDir 'glitch.exe')"
    Write-Host "Installed runtime to $(Join-Path $libDir $rtName)"

    $exe = Join-Path $binDir "glitch.exe"
    try {
        & $exe --version
    } catch {
        Write-Warning "The installed compiler could not start. It needs the LLVM 23.1 runtime DLLs; see docs/install.md."
    }

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $entries = @()
    if ($userPath) { $entries = $userPath -split ';' | Where-Object { $_ } }
    if ($entries -notcontains $binDir) {
        $newPath = (@($entries) + $binDir) -join ';'
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
        Write-Host ""
        Write-Host "Added $binDir to your user PATH. Restart your terminal to use it."
    }
    $env:Path = "$binDir;$env:Path"
} finally {
    Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
}
