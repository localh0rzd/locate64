# Tests scripts/make-scoop-manifests.ps1: the Scoop manifests it generates from a
# fake SHA256SUMS. Expected values are written out by hand from the release file
# names in docs/deployment.md ("Releases"). Runs anywhere PowerShell does.
#
#   scripts\test-scoop-manifests.ps1
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$gen = Join-Path $here 'make-scoop-manifests.ps1'
$work = Join-Path ([IO.Path]::GetTempPath()) ("locate64-scoop-test-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work *> $null
$script:failed = 0

function Check($ok, $what) {
    if ($ok) { Write-Host "ok: $what" } else { Write-Host "FAIL: $what" -ForegroundColor Red; $script:failed++ }
}
function Json($path) { Get-Content -Raw -LiteralPath $path | ConvertFrom-Json }
function Fails([scriptblock]$block) {
    try { & $block *> $null; return $false } catch { return $true }
}

try {
    $h = @{ cli = 'a' * 64; gui = 'b' * 64; other = 'c' * 64 }
    $sums = Join-Path $work 'SHA256SUMS'
    # sha256sum format: hash, two spaces, name. Other platforms' files are noise.
    @(
        "$($h.other)  locate64-v1.2.3-x86_64-unknown-linux-musl.tar.gz",
        "$($h.cli)  locate64-v1.2.3-x86_64-pc-windows-msvc.zip",
        "$($h.gui)  locate64-gui-v1.2.3-x86_64-windows.zip",
        "$($h.other)  locate64-gui-v1.2.3-x86_64-setup.exe"
    ) | Set-Content -Encoding ascii $sums

    $out = Join-Path $work 'bucket'
    & $gen -Tag v1.2.3 -Checksums $sums -Repo acme/locate64 -OutDir $out *> $null
    $base = 'https://github.com/acme/locate64/releases/download/v1.2.3'

    $cli = Json (Join-Path $out 'locate64.json')
    Check ($cli.version -eq '1.2.3') 'cli: version is the tag without the v'
    Check ($cli.architecture.'64bit'.url -eq "$base/locate64-v1.2.3-x86_64-pc-windows-msvc.zip") 'cli: url is the Windows zip of the release'
    Check ($cli.architecture.'64bit'.hash -eq $h.cli) 'cli: hash is the zip''s checksum'
    Check ($cli.bin -eq 'locate64.exe') 'cli: bin is locate64.exe'
    Check ($cli.homepage -eq 'https://github.com/acme/locate64') 'cli: homepage is the repository'
    Check ($cli.checkver.github -eq 'https://github.com/acme/locate64') 'cli: checkver reads the GitHub releases'
    $au = $cli.autoupdate.architecture.'64bit'
    Check ($au.url -eq 'https://github.com/acme/locate64/releases/download/v$version/locate64-v$version-x86_64-pc-windows-msvc.zip') 'cli: autoupdate url'
    Check ($au.hash.url -eq 'https://github.com/acme/locate64/releases/download/v$version/SHA256SUMS') 'cli: autoupdate hash comes from SHA256SUMS'
    Check ($au.hash.regex -like '*$sha256*locate64-v$version-x86_64-pc-windows-msvc*') 'cli: autoupdate hash regex names the zip'

    $gui = Json (Join-Path $out 'locate64-gui.json')
    Check ($gui.version -eq '1.2.3') 'gui: version'
    Check ($gui.architecture.'64bit'.url -eq "$base/locate64-gui-v1.2.3-x86_64-windows.zip") 'gui: url is the GUI zip'
    Check ($gui.architecture.'64bit'.hash -eq $h.gui) 'gui: hash is the GUI zip''s checksum'
    Check ($gui.bin -eq 'locate64-gui.exe') 'gui: bin does not shadow the cli''s locate64.exe shim'
    Check (@($gui.shortcuts).Count -eq 1 -and $gui.shortcuts[0][0] -eq 'locate64-gui.exe' -and $gui.shortcuts[0][1] -eq 'locate64') 'gui: Start-menu shortcut'
    Check ($gui.autoupdate.architecture.'64bit'.url -eq 'https://github.com/acme/locate64/releases/download/v$version/locate64-gui-v$version-x86_64-windows.zip') 'gui: autoupdate url'
    Check ($gui.checkver.github -eq 'https://github.com/acme/locate64') 'gui: checkver'

    # A pre-release tag keeps its suffix in the version.
    $rcOut = Join-Path $work 'rc'
    (Get-Content $sums) -replace 'v1\.2\.3', 'v1.3.0-rc1' | Set-Content -Encoding ascii $sums
    & $gen -Tag v1.3.0-rc1 -Checksums $sums -Repo acme/locate64 -OutDir $rcOut *> $null
    Check ((Json (Join-Path $rcOut 'locate64.json')).version -eq '1.3.0-rc1') 'a pre-release tag keeps its suffix'

    # A test base URL replaces the GitHub download location (installing from a local server).
    $baseOut = Join-Path $work 'base'
    & $gen -Tag v1.3.0-rc1 -Checksums $sums -Repo acme/locate64 -OutDir $baseOut -BaseUrl 'http://127.0.0.1:8000' *> $null
    Check ((Json (Join-Path $baseOut 'locate64.json')).architecture.'64bit'.url -eq 'http://127.0.0.1:8000/locate64-v1.3.0-rc1-x86_64-pc-windows-msvc.zip') 'BaseUrl overrides the download location'

    # A pull request's dry-run artifacts are named pr-<run id>.
    $prOut = Join-Path $work 'pr'
    $prSums = Join-Path $work 'pr-sums'
    @("$($h.cli)  locate64-pr-77-x86_64-pc-windows-msvc.zip", "$($h.gui)  locate64-gui-pr-77-x86_64-windows.zip") | Set-Content -Encoding ascii $prSums
    & $gen -Tag pr-77 -Checksums $prSums -Repo acme/locate64 -OutDir $prOut *> $null
    Check ((Json (Join-Path $prOut 'locate64.json')).version -eq 'pr-77') 'a dry-run tag is accepted as the version'

    # Failures leave no manifest behind.
    $badOut = Join-Path $work 'bad'
    (Get-Content $sums) | Where-Object { $_ -notlike '*msvc.zip' } | Set-Content -Encoding ascii $sums
    Check (Fails { & $gen -Tag v1.3.0-rc1 -Checksums $sums -Repo acme/locate64 -OutDir $badOut }) 'a missing checksum is an error'
    Check (-not (Test-Path (Join-Path $badOut '*.json'))) 'a missing checksum writes no manifest'
    Check (Fails { & $gen -Tag 1.3.0 -Checksums $sums -Repo acme/locate64 -OutDir $badOut }) 'a tag without the v is rejected'
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
if ($script:failed) { Write-Host "$script:failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all scoop manifest checks passed'
