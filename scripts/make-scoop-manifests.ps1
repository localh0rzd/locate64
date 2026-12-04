# Writes the Scoop manifests of a release from its SHA256SUMS:
#   locate64.json      the CLI (the Windows zip)
#   locate64-gui.json  the GUI zip, which carries locate64.exe beside locate64-gui.exe
#
#   scripts/make-scoop-manifests.ps1 -Tag v1.2.3 -Checksums SHA256SUMS -Repo OWNER/locate64 -OutDir bucket [-BaseUrl URL]
#
# -BaseUrl replaces the release download location (https://github.com/<Repo>/releases/download/<Tag>),
# for installing from a local server in CI; the autoupdate URLs always name GitHub.
# Nothing is written when a checksum is missing. Works in Windows PowerShell 5.1 and pwsh.
param(
    [Parameter(Mandatory)][string]$Tag,
    [Parameter(Mandatory)][string]$Checksums,
    [Parameter(Mandatory)][string]$Repo,
    [Parameter(Mandatory)][string]$OutDir,
    [string]$BaseUrl
)
$ErrorActionPreference = 'Stop'

# pr-<run id> names the artifacts of a pull request's dry run (CI installs from them).
if ($Tag -notmatch '^(v\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?|pr-\d+)$') { throw "not a release tag: $Tag" }
$version = $Tag -replace '^v', ''
$homepage = "https://github.com/$Repo"
$download = if ($BaseUrl) { $BaseUrl.TrimEnd('/') } else { "$homepage/releases/download/$Tag" }

$sums = @{}
foreach ($line in Get-Content -LiteralPath $Checksums) {
    if ($line -match '^([0-9a-fA-F]{64}) [ *](.+)$') { $sums[$Matches[2]] = $Matches[1].ToLower() }
}

# One manifest per zip: $autoZip is the file name with the tag as "v$version", the
# form Scoop's autoupdate substitutes.
function Manifest($description, $zipTemplate, $extra) {
    $zip = $zipTemplate.Replace('{tag}', $Tag)
    if (-not $sums.ContainsKey($zip)) { throw "no checksum for $zip in $Checksums" }
    $autoBase = "$homepage/releases/download/v`$version"
    $autoZip = $zipTemplate.Replace('{tag}', 'v$version')
    $m = [ordered]@{
        version      = $version
        description  = $description
        homepage     = $homepage
        license      = 'MIT|Apache-2.0'
        architecture = [ordered]@{ '64bit' = [ordered]@{ url = "$download/$zip"; hash = $sums[$zip] } }
    }
    foreach ($k in $extra.Keys) { $m[$k] = $extra[$k] }
    $m['checkver'] = [ordered]@{ github = $homepage }
    $m['autoupdate'] = [ordered]@{ architecture = [ordered]@{ '64bit' = [ordered]@{
        url  = "$autoBase/$autoZip"
        hash = [ordered]@{ url = "$autoBase/SHA256SUMS"; regex = '$sha256\s+\*?' + [regex]::Escape($autoZip).Replace('\$', '$') }
    } } }
    return $m
}

$manifests = [ordered]@{
    'locate64' = Manifest 'Fast file search for your disks: the locate64 command line' `
        'locate64-{tag}-x86_64-pc-windows-msvc.zip' ([ordered]@{ bin = 'locate64.exe' })
    # The GUI runs every local Update with locate64.exe beside it. Only the GUI is
    # put on PATH here, so installing both apps does not make two locate64 shims.
    'locate64-gui' = Manifest 'Fast file search for your disks: the locate64 desktop app (with the CLI beside it)' `
        'locate64-gui-{tag}-x86_64-windows.zip' ([ordered]@{
            bin       = 'locate64-gui.exe'
            shortcuts = @(, @('locate64-gui.exe', 'locate64'))
        })
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
foreach ($app in $manifests.Keys) {
    $path = Join-Path $OutDir "$app.json"
    # No BOM: Scoop reads manifests as UTF-8.
    [IO.File]::WriteAllText($path, ($manifests[$app] | ConvertTo-Json -Depth 10) + "`n", (New-Object Text.UTF8Encoding $false))
    Write-Host $path
}
