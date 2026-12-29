param(
    [string]$EngineDir = "$PSScriptRoot\..\out",
    [switch]$Smoke,
    [string]$BloodHome = "$HOME\.blood"
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$source = (Resolve-Path $EngineDir).Path
$engine = 'blood-browser-windows-x64.exe'
$digest = ((Get-Content "$source\SHA256SUMS-windows-x64" -First 1) -split '\s+')[0]
if ((Get-FileHash "$source\$engine").Hash -ne $digest) { throw 'Engine checksum mismatch' }
$target = Join-Path $root 'out\Blood Desktop'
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
if ($Smoke) {
    $result = "$root\out\desktop-smoke.txt"
    if (Test-Path $result) { Remove-Item -LiteralPath $result }
    $png = "$root\out\blood-ui-smoke.png"
    if (Test-Path $png) { Remove-Item -LiteralPath $png }
    $ui = Start-Process -FilePath "$target\blood-desktop.exe" -WorkingDirectory "$root\out" -ArgumentList '--smoke' -PassThru -Wait
    if ($ui.ExitCode -ne 0 -or !(Test-Path $png)) { throw "Blood UI test failed (exit $($ui.ExitCode))" }
    Write-Output 'PASS: Blood UI native window and page interaction'
    $proc = Start-Process -FilePath "$target\blood-egui.exe" -WorkingDirectory "$root\out" -ArgumentList '--smoke' -PassThru -Wait
    if ($proc.ExitCode -ne 0 -or !(Test-Path $result)) { throw 'Desktop test stopped without a report' }
    $report = Get-Content $result -Raw
    Write-Output $report
    if (!$report.StartsWith('PASS shared RGBA:')) { throw 'Shared frame test failed' }
}
$zip = "$root\out\blood-desktop-windows-x64.zip"
$items = @($engine, 'blood-desktop.exe', 'revision.txt', 'SHA256SUMS-windows-x64', 'LICENSE', 'THIRD-PARTY.md', 'UNICODE-LICENSE.txt', 'Desktop-dependencies.txt', 'desktop.md')
$items += @('chromium-frame.md', 'blood-egui.exe', 'blood_controller.dll', 'Blood-LICENSE', 'Blood-THIRD-PARTY-NOTICES.md', 'Blood-UNICODE-LICENSE.txt')
Compress-Archive -LiteralPath @($items | ForEach-Object {Join-Path $target $_}) -DestinationPath $zip -Force
Get-FileHash $zip
