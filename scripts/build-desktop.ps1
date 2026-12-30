param(
    [string]$EngineDir = "$PSScriptRoot\..\out",
    [switch]$Smoke,
    [string]$BloodHome = "$HOME\.blood",
    [string]$OutputDir = "$PSScriptRoot\..\out"
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$source = (Resolve-Path $EngineDir).Path
$engine = 'blood-browser-windows-x64.exe'
$digest = ((Get-Content "$source\SHA256SUMS-windows-x64" -First 1) -split '\s+')[0]
if ((Get-FileHash "$source\$engine").Hash -ne $digest) { throw 'Engine checksum mismatch' }
# Relative -OutputDir paths are resolved against the repository root so side-by-side builds stay inside it.
$output = if ([IO.Path]::IsPathRooted($OutputDir)) { [IO.Path]::GetFullPath($OutputDir) } else { [IO.Path]::GetFullPath((Join-Path $root $OutputDir)) }
$target = Join-Path $output 'Blood Desktop'
New-Item $output -ItemType Directory -Force | Out-Null
New-Item $target -ItemType Directory -Force | Out-Null
foreach ($file in @($engine, 'revision.txt', 'SHA256SUMS-windows-x64', 'LICENSE', 'THIRD-PARTY.md', 'UNICODE-LICENSE.txt')) {
    Copy-Item -LiteralPath "$source\$file" -Destination $target -Force
}
Push-Location "$root\desktop"
try {
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Desktop build failed' }
    cargo test --release --locked
    if ($LASTEXITCODE) { throw 'Desktop tests failed' }
    $meta = cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $bin = "$($meta.target_directory)\release"
    & "$PSScriptRoot\build-ui.ps1" -Controller $bin -Blood "$BloodHome\bin\blood.exe"
    Copy-Item "$bin\blood-desktop.exe" "$target\blood-egui.exe" -Force
    Copy-Item "$bin\blood_controller.dll" $target -Force
    Copy-Item "$root\desktop\ui\blood-ui.exe" "$target\blood-desktop.exe" -Force
    Copy-Item "$BloodHome\LICENSE" "$target\Blood-LICENSE" -Force
    Copy-Item "$BloodHome\THIRD-PARTY-NOTICES.md" "$target\Blood-THIRD-PARTY-NOTICES.md" -Force
    Copy-Item "$BloodHome\UNICODE-LICENSE.txt" "$target\Blood-UNICODE-LICENSE.txt" -Force
    $notices = [Text.StringBuilder]::new()
    $devtools = Join-Path $target 'DevTools'
    if ($output -eq (Join-Path $root 'out')) {
        python "$PSScriptRoot\devtools.py" --build $devtools
        if ($LASTEXITCODE) { throw 'DevTools build failed' }
    } else {
        # devtools.py only packages into the default release folder or its isolated test folder.
        $isolated = Join-Path $root 'out\devtools-test\DevTools'
        python "$PSScriptRoot\devtools.py" --build $isolated
        if ($LASTEXITCODE) { throw 'DevTools build failed' }
        New-Item $devtools -ItemType Directory -Force | Out-Null
        Copy-Item -Path (Join-Path $isolated '*') -Destination $devtools -Recurse -Force
    }
    [void]$notices.AppendLine('Chrome DevTools frontend and Microsoft WebView2 SDK: see DevTools\ for DevTools-LICENSE, DevTools-THIRD-PARTY.txt, WebView2-LICENSE.txt and WebView2-NOTICE.txt.')
    [void]$notices.AppendLine([IO.File]::ReadAllText("$root\desktop\Spicy-Red-LICENSE.txt"))
    [void]$notices.AppendLine("Chromium 159.0.8154.113 - Windows frame and vector icons")
    foreach ($license in Get-ChildItem "$root\desktop\chromium\*LICENSE*" -File) {
        [void]$notices.AppendLine([IO.File]::ReadAllText($license.FullName))
    }
    [void]$notices.AppendLine()
    $texts = @{}
    foreach ($dep in $meta.packages) {
        if (!$dep.source) { continue }
        $name = "$($dep.name) $($dep.version)"
        [void]$notices.AppendLine("$name - $($dep.license) - https://crates.io/crates/$($dep.name)/$($dep.version)")
        [void]$notices.AppendLine("  $($dep.authors -join ', ')  $($dep.repository)")
        $dir = Split-Path $dep.manifest_path
        $licenses = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(license|licence|copying|unlicense|notice)')
        # Some workspace crates omit their repository's license file from the
        # registry package. Include the same license from another bundled crate.
        if (!$licenses.Count) {
            $spdx = if ($dep.license -eq 'BSL-1.0') { 'BSL-1.0' } elseif ($dep.license -match 'Apache-2.0') { 'Apache-2.0' } else { throw "Missing license: $name" }
            [void]$notices.AppendLine("  $spdx (see shared license texts below)")
        }
        if ($dep.name -eq 'epaint_default_fonts') { $licenses += @(Get-ChildItem "$dir\fonts\*.txt") }
        foreach ($license in $licenses) {
            $text = [IO.File]::ReadAllText($license.FullName).Trim()
            $texts[$text] += "$name ($($license.Name))`r`n"
        }
    }
    if (!($texts.Keys -match 'Boost Software License') -or !($texts.Keys -match 'Apache License')) {
        throw 'Missing shared Boost or Apache license text'
    }
    foreach ($item in $texts.GetEnumerator() | Sort-Object Value) {
        [void]$notices.AppendLine("`r`n$($item.Value)`r`n$($item.Key)")
    }
    [IO.File]::WriteAllText("$target\Desktop-dependencies.txt", $notices.ToString())
} finally { Pop-Location }
Copy-Item "$root\docs\desktop.md" $target -Force
Copy-Item "$root\docs\chromium-frame.md" $target -Force
Copy-Item "$root\docs\chromium-loading.md" $target -Force
Copy-Item "$root\docs\chromium-tab-drag.md" $target -Force
if ($Smoke) {
    $result = Join-Path $output 'desktop-smoke.txt'
    if (Test-Path $result) { Remove-Item -LiteralPath $result }
    $png = Join-Path $output 'blood-ui-smoke.png'
    if (Test-Path $png) { Remove-Item -LiteralPath $png }
    $ui = Start-Process -FilePath "$target\blood-desktop.exe" -WorkingDirectory $output -ArgumentList '--smoke' -PassThru -Wait
    if ($ui.ExitCode -ne 0 -or !(Test-Path $png)) { throw "Blood UI test failed (exit $($ui.ExitCode))" }
    Write-Output 'PASS: Blood UI native window and page interaction'
    $proc = Start-Process -FilePath "$target\blood-egui.exe" -WorkingDirectory $output -ArgumentList '--smoke' -PassThru -Wait
    if ($proc.ExitCode -ne 0 -or !(Test-Path $result)) { throw 'Desktop test stopped without a report' }
    $report = Get-Content $result -Raw
    Write-Output $report
    if (!$report.StartsWith('PASS shared RGBA:')) { throw 'Shared frame test failed' }
}
$zip = Join-Path $output 'blood-desktop-windows-x64.zip'
$items = @($engine, 'blood-desktop.exe', 'revision.txt', 'SHA256SUMS-windows-x64', 'LICENSE', 'THIRD-PARTY.md', 'UNICODE-LICENSE.txt', 'Desktop-dependencies.txt', 'desktop.md')
$items += @('chromium-frame.md', 'chromium-loading.md', 'chromium-tab-drag.md', 'blood-egui.exe', 'blood_controller.dll', 'Blood-LICENSE', 'Blood-THIRD-PARTY-NOTICES.md', 'Blood-UNICODE-LICENSE.txt')
$items += 'DevTools'
Compress-Archive -LiteralPath @($items | ForEach-Object {Join-Path $target $_}) -DestinationPath $zip -Force
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    $entries = @{}
    foreach ($entry in $archive.Entries) { $entries[$entry.FullName.Replace('\', '/').TrimStart('/')] = $true }
} finally { $archive.Dispose() }
$required = @(
    'DevTools/blood-devtools.exe',
    'DevTools/Microsoft.Web.WebView2.Core.dll',
    'DevTools/Microsoft.Web.WebView2.WinForms.dll',
    'DevTools/WebView2Loader.dll',
    'DevTools/frontend/devtools_app.html',
    'DevTools/frontend/blood.js',
    'DevTools/DevTools-LICENSE',
    'DevTools/DevTools-THIRD-PARTY.txt',
    'DevTools/WebView2-LICENSE.txt',
    'DevTools/WebView2-NOTICE.txt'
)
$locked = (Get-Content -Raw "$root\desktop\devtools\resources.json") | ConvertFrom-Json
$required += @($locked.PSObject.Properties.Name | Where-Object { $_ -ne 'webview2.nupkg' -and $_ -ne 'LICENSE' } | ForEach-Object { "DevTools/frontend/$_" })
$missing = @($required | Where-Object { !$entries.ContainsKey($_.Replace('\', '/')) } | Sort-Object -Unique)
if ($missing.Count) { throw "Desktop archive is missing: $($missing -join ', ')" }
Get-FileHash $zip
