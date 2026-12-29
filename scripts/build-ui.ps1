param(
    [string]$Controller = "$PSScriptRoot\..\desktop\target\release",
    [string]$Blood = "$HOME\.blood\bin\blood.exe"
)
$ErrorActionPreference = 'Stop'
$bin = (Resolve-Path $Controller).Path
if (!$env:VCToolsInstallDir) {
    $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64' | Out-Null
}
Push-Location "$PSScriptRoot\..\desktop\ui"
try {
    New-Item lib -ItemType Directory -Force | Out-Null
    Copy-Item "$bin\blood_controller.dll.lib" lib\blood_controller.lib -Force
    # --frozen requires local provenance receipts, absent on a clean checkout.
    $locked = (Get-FileHash -LiteralPath package.lock).Hash
    & $Blood pkg fetch
    if ($LASTEXITCODE) { throw 'Blood UI fetch failed' }
    if ((Get-FileHash -LiteralPath package.lock).Hash -ne $locked) {
        throw 'Blood UI fetch changed package.lock; review the dependency changes'
    }
    & $Blood pkg fetch --frozen --offline
    if ($LASTEXITCODE) { throw 'Blood UI lock verification failed' }
    & $Blood check --all-errors
    if ($LASTEXITCODE) { throw 'Blood UI check failed' }
    & $Blood build blood_desktop.main -o blood-ui.exe
    if ($LASTEXITCODE) { throw 'Blood UI link failed' }
    # Keep Blood's entry point, but don't open a separate console on launch.
    editbin.exe /NOLOGO /SUBSYSTEM:WINDOWS blood-ui.exe
    if ($LASTEXITCODE) { throw 'Cannot set Windows GUI subsystem' }
    & $Blood test
    if ($LASTEXITCODE) { throw 'Blood UI tests failed' }
} finally { Pop-Location }
