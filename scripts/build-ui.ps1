param(
    [string]$Controller = "$PSScriptRoot\..\desktop\target\release",
    [string]$Blood = "$HOME\.blood\bin\blood.exe",
    [switch]$StockUi
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$uiDir = Join-Path $root 'desktop\ui'
$uiWork = Join-Path $root 'work\ui-build'
$uiApp = Join-Path $uiWork 'app'
$uiCache = Join-Path $uiWork 'cache'
$bin = (Resolve-Path $Controller).Path
if (!$env:VCToolsInstallDir) {
    $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64' | Out-Null
}
function Get-VendorFingerprint {
    $lines = [Collections.Generic.List[string]]::new()
    $lock = Join-Path $uiDir 'package.lock'
    $lines.Add("package.lock  $((Get-FileHash -LiteralPath $lock -Algorithm SHA256).Hash.ToLowerInvariant())")
    $pkgs = Join-Path $uiDir '.blood\pkgs'
    if (Test-Path -LiteralPath $pkgs) {
        foreach ($file in Get-ChildItem -LiteralPath $pkgs -Recurse -File | Sort-Object FullName) {
            $rel = $file.FullName.Substring($uiDir.Length + 1).Replace('\', '/')
            $lines.Add("$rel  $((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant())")
        }
    }
    return ($lines -join "`n")
}
Push-Location $uiDir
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
    if ($StockUi) {
        & $Blood check --all-errors
        if ($LASTEXITCODE) { throw 'Blood UI check failed' }
        & $Blood build blood_desktop.main -o blood-ui.exe
        if ($LASTEXITCODE) { throw 'Blood UI link failed' }
        # Keep Blood's entry point, but don't open a separate console on launch.
        editbin.exe /NOLOGO /SUBSYSTEM:WINDOWS blood-ui.exe
        if ($LASTEXITCODE) { throw 'Cannot set Windows GUI subsystem' }
        & $Blood test
        if ($LASTEXITCODE) { throw 'Blood UI tests failed' }
    } else {
        $vendorBefore = Get-VendorFingerprint
        & python "$PSScriptRoot\prepare-ui.py" --blood $Blood
        if ($LASTEXITCODE) { throw 'Blood UI patched workspace preparation failed' }
        New-Item (Join-Path $uiApp 'lib') -ItemType Directory -Force | Out-Null
        Copy-Item "$bin\blood_controller.dll.lib" (Join-Path $uiApp 'lib\blood_controller.lib') -Force
        $savedAllow = $env:BLOOD_PKG_ALLOW_LOCAL
        $savedCache = $env:BLOOD_PKG_CACHE
        Push-Location $uiApp
        try {
            # BLOOD_PKG_ALLOW_LOCAL and the isolated cache apply only to the generated build.
            $env:BLOOD_PKG_ALLOW_LOCAL = '1'
            $env:BLOOD_PKG_CACHE = $uiCache
            $generatedLocked = (Get-FileHash -LiteralPath package.lock).Hash
            & $Blood pkg fetch --frozen --offline
            if ($LASTEXITCODE) { throw 'Blood UI patched lock verification failed' }
            if ((Get-FileHash -LiteralPath package.lock).Hash -ne $generatedLocked) {
                throw 'Blood UI patched fetch changed the generated package.lock'
            }
            & $Blood check --all-errors
            if ($LASTEXITCODE) { throw 'Blood UI check failed' }
            & $Blood build blood_desktop.main -o blood-ui.exe
            if ($LASTEXITCODE) { throw 'Blood UI link failed' }
            # Keep Blood's entry point, but don't open a separate console on launch.
            editbin.exe /NOLOGO /SUBSYSTEM:WINDOWS blood-ui.exe
            if ($LASTEXITCODE) { throw 'Cannot set Windows GUI subsystem' }
            & $Blood test
            if ($LASTEXITCODE) { throw 'Blood UI tests failed' }
        } finally {
            Pop-Location
            if ($null -eq $savedAllow) { Remove-Item Env:BLOOD_PKG_ALLOW_LOCAL -ErrorAction SilentlyContinue } else { $env:BLOOD_PKG_ALLOW_LOCAL = $savedAllow }
            if ($null -eq $savedCache) { Remove-Item Env:BLOOD_PKG_CACHE -ErrorAction SilentlyContinue } else { $env:BLOOD_PKG_CACHE = $savedCache }
        }
        if ((Get-VendorFingerprint) -ne $vendorBefore) {
            throw 'Mounted vendor or desktop/ui/package.lock changed during the patched build'
        }
        Copy-Item -LiteralPath (Join-Path $uiApp 'blood-ui.exe') -Destination (Join-Path $uiDir 'blood-ui.exe') -Force
    }
} finally { Pop-Location }
