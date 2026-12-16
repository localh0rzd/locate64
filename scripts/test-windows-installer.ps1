# Silent install and uninstall of the Windows GUI installer, checking what it
# registers: the locate64:// handler, the Start-menu entry and the Update
# schedule. Nothing is left registered when it ends (a failure included). The
# upgrade from the earlier installer is not covered here: check it by hand.
#
#   scripts\test-windows-installer.ps1 -Installer locate64-gui-1.2.3-x86_64-setup.exe [-InstallDir C:\scratch\locate64]
#
# This changes the current user's HKCU\Software\Classes\locate64, Task
# Scheduler and Start menu for the duration, so run it on a CI runner or a
# machine where that is fine.
param(
    [Parameter(Mandatory)][string]$Installer,
    [string]$InstallDir = (Join-Path ([IO.Path]::GetTempPath()) 'locate64-installer-test\app')
)
$ErrorActionPreference = 'Stop'

$Installer = (Resolve-Path $Installer).Path
$gui = Join-Path $InstallDir 'locate64-gui.exe'
$cli = Join-Path $InstallDir 'locate64.exe'
$uninstaller = Join-Path $InstallDir 'uninstall.exe'
$classKey = 'HKCU:\Software\Classes\locate64'
$commandKey = "$classKey\shell\open\command"
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\locate64.lnk'
# Copies that outlive the uninstall, to look at the schedule afterwards and to
# clean up after a failure.
$spare = Join-Path ([IO.Path]::GetTempPath()) 'locate64-installer-test\spare'

function Check($ok, $what) {
    if (-not $ok) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}
function Run($exe, $argumentList) {
    $p = Start-Process -FilePath $exe -ArgumentList $argumentList -Wait -PassThru
    return $p.ExitCode
}
function ScheduleStatus {
    $out = & (Join-Path $spare 'locate64.exe') schedule status
    return ($out | Select-Object -First 1)
}
function ProtocolCommand {
    if (Test-Path $classKey) { return (Get-ItemProperty $commandKey).'(default)' }
    return $null
}
function Install([string[]]$extra) {
    # NSIS: /D=<dir> must be the last argument and is not quoted. One prebuilt
    # argument string keeps PowerShell from quoting it (the folder may then
    # hold spaces). /SCHEDULE is the installer's own switch for the optional
    # nightly Update schedule (a silent run has no component list).
    $code = Run $Installer "/S $($extra -join ' ') /D=$InstallDir"
    Check ($code -eq 0) "installer exits 0 ($extra)"
}
function Uninstall([string[]]$extra) {
    $code = RunUninstaller $extra
    Check ($code -eq 0) "uninstaller exits 0 ($extra)"
}
# The NSIS uninstaller copies itself to a temp directory and returns at once,
# unless it is given _?=<dir> (last, unquoted): then it runs in place and the
# exit code is its own. It cannot delete itself then: remove only that file and
# the (then empty) folder, so a program left behind still fails the checks.
function RunUninstaller([string[]]$extra) {
    $code = Run $uninstaller "/S $($extra -join ' ') _?=$InstallDir"
    Remove-Item -Force $uninstaller -ErrorAction SilentlyContinue
    Remove-Item $InstallDir -ErrorAction SilentlyContinue
    return $code
}

if ((Test-Path $classKey) -or (Test-Path $InstallDir)) {
    throw "locate64 is already installed or registered here; refusing to touch it"
}
New-Item -ItemType Directory -Force $spare | Out-Null
try {
    # 1. Install with the schedule task.
    Install @('/SCHEDULE')
    Check (Test-Path $gui) 'locate64-gui.exe is installed'
    Check (Test-Path $cli) 'locate64.exe is installed next to it'
    Check (Test-Path $shortcut) 'the Start-menu entry exists'
    Check ((ProtocolCommand) -like "*$gui*") 'locate64:// is registered to the installed GUI'
    Copy-Item $gui, $cli $spare -Force
    Check ((ScheduleStatus) -eq 'installed') 'the Update schedule is installed'

    # 2. Uninstall without the cleanup option: the user keeps the registrations.
    Uninstall @()
    Check (-not (Test-Path $gui)) 'the program is removed'
    Check (-not (Test-Path $shortcut)) 'the Start-menu entry is removed'
    Check ((ProtocolCommand) -like "*$gui*") 'locate64:// is kept without /CLEANUP'
    Check ((ScheduleStatus) -eq 'installed') 'the schedule is kept without /CLEANUP'

    # 3. Install again without the schedule, uninstall with the cleanup option.
    Run (Join-Path $spare 'locate64.exe') @('schedule', 'remove') | Out-Null
    Install @()
    Check ((ScheduleStatus) -eq 'not installed') 'no schedule without the task'
    Run $cli @('schedule', 'install', '--daily', '03:00') | Out-Null
    Check ((ScheduleStatus) -eq 'installed') 'schedule installed by hand'
    Uninstall @('/CLEANUP')
    Check ((ProtocolCommand) -eq $null) 'locate64:// is removed with /CLEANUP'
    Check ((ScheduleStatus) -eq 'not installed') 'the schedule is removed with /CLEANUP'
    Check (-not (Test-Path $gui)) 'the program is removed (cleanup)'
    Write-Host 'windows installer test passed'
}
finally {
    # Whatever happened, leave nothing registered.
    if (Test-Path (Join-Path $spare 'locate64-gui.exe')) {
        & (Join-Path $spare 'locate64-gui.exe') --unregister-protocol | Out-Null
        & (Join-Path $spare 'locate64.exe') schedule remove | Out-Null
    }
    if (Test-Path $uninstaller) { RunUninstaller @('/CLEANUP') | Out-Null }
    Remove-Item -Recurse -Force $InstallDir -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force (Split-Path $spare -Parent) -ErrorAction SilentlyContinue
}
