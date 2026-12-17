<#
.SYNOPSIS
Builds locate64 in a container: the machine needs only Docker, no Rust, Node or C compiler.
.DESCRIPTION
Writes, for x86_64 Linux, the static musl `locate64` (CLI and Server, web app
embedded) and the glibc `locate64-gui` to the output folder, plus the Linux GUI
packages `locate64-gui-<version>-x86_64-linux.tar.gz`,
`locate64-gui-<version>-x86_64.AppImage` and `locate64-gui-<version>-x86_64.flatpak`
(version 0.0.0-<commit>, or $env:LOCATE64_VERSION if set); with -Windows, the
x86_64 Windows `locate64.exe`, `locate64-gui.exe` and the unsigned installer
`locate64-gui-<version>-x86_64-setup.exe` instead (the version is
0.0.0-<commit>, or $env:LOCATE64_VERSION if set). The commit shown by
`locate64 --version` is `git rev-parse --short HEAD`, with `-dirty` appended
when the working tree has uncommitted changes.
.PARAMETER Test
Run the test suites first (the `test` target); export nothing if one fails.
.PARAMETER Windows
Export the x86_64 Windows `locate64.exe`, `locate64-gui.exe` and the unsigned
installer (cross-built in the container with cargo-xwin; makensis) INSTEAD of
the Linux files; run the script twice to get both into one folder. The build
downloads the Microsoft CRT and Windows SDK under Microsoft's licence terms
(see the Dockerfile and README). -Test still runs only the Linux tests.
.PARAMETER Out
Output folder (default: dist\container\ at the repo root).
#>
param(
    [switch]$Test,
    [switch]$Windows,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Out) { $Out = Join-Path $root 'dist/container' }

$commit = 'unknown'
if (Get-Command git -ErrorAction SilentlyContinue) {
    $ErrorActionPreference = 'Continue'
    git -C $root rev-parse --git-dir *> $null
    if ($LASTEXITCODE -eq 0) {
        $commit = (git -C $root rev-parse --short HEAD).Trim()
        if (git -C $root status --porcelain) { $commit = "$commit-dirty" }
    }
    $ErrorActionPreference = 'Stop'
}
Write-Host "build-in-container: commit $commit"

$target = if ($Windows) { 'artifacts-windows' } else { 'artifacts' }
$common = @('--platform', 'linux/amd64', '--build-arg', "LOCATE64_COMMIT=$commit")
if ($env:LOCATE64_VERSION) { $common += @('--build-arg', "LOCATE64_VERSION=$env:LOCATE64_VERSION") }

if ($Test) {
    docker buildx build @common --target test $root
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
New-Item -ItemType Directory -Force $Out | Out-Null
docker buildx build @common --target $target --output "type=local,dest=$Out" $root
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "build-in-container: wrote $Out"
