<#
.SYNOPSIS
Builds locate64 in a container: the machine needs only Docker, no Rust, Node or C compiler.
.DESCRIPTION
Writes, for x86_64 Linux, the static musl `locate64` (CLI and Server, web app
embedded) and the glibc `locate64-gui` to the output folder. The commit shown by
`locate64 --version` is `git rev-parse --short HEAD`, with `-dirty` appended when
the working tree has uncommitted changes.
.PARAMETER Test
Run the test suites first (the `test` target); export nothing if one fails.
.PARAMETER Out
Output folder (default: dist\container\ at the repo root).
#>
param(
    [switch]$Test,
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

$common = @('--platform', 'linux/amd64', '--build-arg', "LOCATE64_COMMIT=$commit")

if ($Test) {
    docker buildx build @common --target test $root
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
New-Item -ItemType Directory -Force $Out | Out-Null
docker buildx build @common --target artifacts --output "type=local,dest=$Out" $root
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "build-in-container: wrote $Out"
