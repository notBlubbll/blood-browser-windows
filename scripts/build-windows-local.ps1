<#
.SYNOPSIS
Build the native Windows x64 Blood Browser on Windows from the prepared work/source tree.

.DESCRIPTION
Native Windows equivalent of scripts/build-windows.sh. The prepared source tree must be a
Git checkout (or worktree) whose HEAD and staged tree exactly match work/prepared.txt and
which has no unstaged or untracked changes. Only that verified tree is exported with
`git archive`.

A unique, git-ignored build directory is created under out/ by default. An explicit
-BuildDir must also be inside out/ and is never deleted by this script. With -BuildDir
and -SkipEmit, an earlier IR emission is resumed only after its saved provenance and
source/IR digests are verified.

The finished executable, checksums, revision and license notices are staged in
out/local-engine, matching the staging step of .github/workflows/windows.yml.

.PARAMETER Source
Prepared Git source tree. Defaults to work/source in this repository.

.PARAMETER BuildDir
Explicit build directory inside the repository's ignored out/ directory. Required with
-SkipEmit. Relative paths are resolved against the repository root.

.PARAMETER Blood
The installed Blood compiler executable. Defaults to $HOME\.blood\bin\blood.exe, like
scripts/build-ui.ps1.

.PARAMETER Jobs
Parallelism for IR emission and linking. Defaults to 2.

.PARAMETER SkipEmit
Reuse the verified IR already emitted in an explicit -BuildDir instead of fetching
dependencies and emitting IR again.
#>
[CmdletBinding()]
param(
    [string]$Source = '',
    [string]$BuildDir = '',
    [string]$Blood = "$HOME\.blood\bin\blood.exe",
    [ValidateRange(1, 64)]
    [int]$Jobs = 2,
    [switch]$SkipEmit
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot\..").Path
# Load the x64 VS developer environment into this process only, like scripts/build-ui.ps1.
if (!$env:VCToolsInstallDir) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (!(Test-Path -LiteralPath $vswhere -PathType Leaf)) {
        throw 'Missing dependency: Visual Studio Developer Shell (vswhere.exe).'
    }
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace(($vs -join ''))) {
        throw 'Missing dependency: Visual Studio x64 C++ build tools.'
    }
    $vs = ($vs | Select-Object -First 1).Trim()
    Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64' | Out-Null
}
$outRoot = Join-Path $root 'out'
$stageDir = Join-Path $outRoot 'local-engine'
$stagePrefix = $stageDir.TrimEnd('\', '/') + '\'
$exeName = 'blood-browser-windows-x64.exe'
$target = 'x86_64-pc-windows-msvc'
if ([string]::IsNullOrWhiteSpace($Source)) {
    $Source = Join-Path $root 'work\source'
}
$preparedFile = Join-Path $root 'work\prepared.txt'
$linkScript = Join-Path $root 'scripts\link-windows-local.py'
$provenanceName = 'build-provenance.json'
$notices = @('LICENSE', 'THIRD-PARTY.md', 'UNICODE-LICENSE.txt')

function Normalize-FullPath {
    param([string]$Path)
    if ([IO.Path]::IsPathRooted($Path)) {
        $full = [IO.Path]::GetFullPath($Path)
    } else {
        $full = [IO.Path]::GetFullPath((Join-Path $root $Path))
    }
    if ($full.Length -gt 3) { return $full.TrimEnd('\', '/') }
    return $full
}

function Assert-GitIgnored {
    param([string]$Path)
    $full = [IO.Path]::GetFullPath($Path)
    $rootPrefix = $root.TrimEnd('\', '/') + '\'
    if (!$full.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to write outside the repository: $full"
    }
    $rel = $full.Substring($rootPrefix.Length).Replace('\', '/')
    & git -C $root check-ignore -q -- $rel
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        throw "Refusing to write to a path that is not ignored by Git: $rel"
    }
}

function Invoke-GitLines {
    param(
        [string]$Repository,
        [string[]]$Arguments
    )
    $output = & git -C $Repository @Arguments
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        throw "git $($Arguments -join ' ') failed (exit $code)."
    }
    if ($null -eq $output) { return @() }
    return @($output | ForEach-Object { [string]$_ })
}

function Get-TreeDigest {
    param([string]$Directory)
    $dirFull = (Resolve-Path -LiteralPath $Directory).Path
    if ($dirFull.Length -gt 3) { $dirFull = $dirFull.TrimEnd('\', '/') }
    $entries = @{}
    foreach ($file in @(Get-ChildItem -LiteralPath $dirFull -Recurse -File -Force)) {
        $rel = $file.FullName.Substring($dirFull.Length).TrimStart('\', '/').Replace('\', '/')
        $entries[$rel] = $file.FullName
    }
    $paths = [string[]]@($entries.Keys)
    [Array]::Sort($paths, [StringComparer]::Ordinal)
    $builder = New-Object System.Text.StringBuilder
    foreach ($rel in $paths) {
        $hash = (Get-FileHash -LiteralPath $entries[$rel] -Algorithm SHA256).Hash.ToLowerInvariant()
        [void]$builder.Append($hash).Append('  ').Append($rel).Append("`n")
    }
    $bytes = [Text.Encoding]::UTF8.GetBytes($builder.ToString())
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Assert-IrTarget {
    param([string]$IrDir)
    $manifestPath = Join-Path $IrDir 'MANIFEST.txt'
    if (!(Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        throw "Missing IR manifest: $manifestPath"
    }
    $text = [IO.File]::ReadAllText($manifestPath)
    if ($text -notmatch '(?m)^target: x86_64-pc-windows-msvc\r?$') {
        throw "IR target is not $target ($manifestPath)."
    }
}

function Assert-SourceFiles {
    param([string]$SourceDir)
    foreach ($rel in @('workspace.blood', 'packaging/windows/build-x64.sh', 'pkg/app/main.blood') + $notices) {
        $path = Join-Path $SourceDir ($rel.Replace('/', '\'))
        if (!(Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Prepared source is missing $rel."
        }
    }
    foreach ($name in $notices) {
        $path = Join-Path $SourceDir $name
        if ((Get-Item -LiteralPath $path).Length -le 0) {
            throw "Prepared source notice is empty: $name"
        }
    }
}

function Read-WorkspacePin {
    param([string]$SourceDir)
    $workspace = Join-Path $SourceDir 'workspace.blood'
    if (!(Test-Path -LiteralPath $workspace -PathType Leaf)) {
        throw "Prepared source is missing workspace.blood."
    }
    $text = [IO.File]::ReadAllText($workspace)
    $pinMatches = [regex]::Matches($text, 'toolchain:\s*"([^"]+)"')
    if ($pinMatches.Count -ne 1) {
        throw "workspace.blood must declare exactly one toolchain pin."
    }
    $pin = $pinMatches[0].Groups[1].Value
    if ($pin -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
        throw "Invalid Blood toolchain pin in workspace.blood: '$pin'"
    }
    return $pin
}

function Resolve-BloodExecutable {
    param([string]$Candidate)
    if (Test-Path -LiteralPath $Candidate -PathType Leaf) {
        return (Resolve-Path -LiteralPath $Candidate).Path
    }
    $command = Get-Command $Candidate -ErrorAction SilentlyContinue
    if ($command -and $command.Source) { return $command.Source }
    throw "Missing dependency: Blood compiler ($Candidate)."
}

function Get-BloodVersion {
    param([string]$Executable)
    $output = & $Executable --version
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        throw "Blood --version failed (exit $code)."
    }
    if ($null -eq $output) { return '' }
    return ((@($output) | ForEach-Object { ([string]$_).Trim() }) -join "`n").Trim()
}

function Assert-BloodPin {
    param([string]$BloodVersion, [string]$Pin)
    $pattern = '(^|\s)blood\s+' + [regex]::Escape($Pin) + '(\s|$)'
    if ($BloodVersion -notmatch $pattern) {
        throw "Install Blood $Pin as specified by workspace.blood (found: '$BloodVersion')."
    }
}

function Export-GitTree {
    param(
        [string]$Repository,
        [string]$Tree,
        [string]$Destination
    )
    $tar = Get-Command tar.exe -ErrorAction SilentlyContinue
    if (!$tar) { $tar = Get-Command tar -ErrorAction SilentlyContinue }
    if ($tar -and $tar.Source) {
        $tarPath = Join-Path $Destination '..\source.tar'
        $tarPath = [IO.Path]::GetFullPath($tarPath)
        & git -C $Repository -c core.autocrlf=false archive --format=tar "--output=$tarPath" $Tree
        if ($LASTEXITCODE -ne 0) {
            throw "git archive failed (exit $LASTEXITCODE)."
        }
        try {
            & $tar.Source -xf $tarPath -C $Destination
            if ($LASTEXITCODE -ne 0) {
                throw "Extracting the prepared source archive failed (exit $LASTEXITCODE)."
            }
        } finally {
            if (Test-Path -LiteralPath $tarPath -PathType Leaf) {
                Remove-Item -LiteralPath $tarPath -Force
            }
        }
    } else {
        $zipPath = [IO.Path]::GetFullPath((Join-Path $Destination '..\source.zip'))
        & git -C $Repository -c core.autocrlf=false archive --format=zip "--output=$zipPath" $Tree
        if ($LASTEXITCODE -ne 0) {
            throw "git archive failed (exit $LASTEXITCODE)."
        }
        try {
            Expand-Archive -LiteralPath $zipPath -DestinationPath $Destination -Force
        } finally {
            if (Test-Path -LiteralPath $zipPath -PathType Leaf) {
                Remove-Item -LiteralPath $zipPath -Force
            }
        }
    }
}

function Assert-ManifestField {
    param($Manifest, [string]$Name, [string]$Expected)
    $actual = ''
    if ($null -ne $Manifest -and $null -ne $Manifest.PSObject.Properties[$Name]) {
        $actual = [string]$Manifest.$Name
    }
    if ($actual -ne $Expected) {
        throw "Saved build provenance does not match the current source ($Name expected '$Expected', found '$actual'). Use a new -BuildDir without -SkipEmit."
    }
}

$explicitBuildDir = $PSBoundParameters.ContainsKey('BuildDir') -and -not [string]::IsNullOrWhiteSpace($BuildDir)
if ($SkipEmit -and !$explicitBuildDir) {
    throw '-SkipEmit requires an explicit -BuildDir.'
}

# Verify the prepared Git tree before writing anything.
$sourceFull = Normalize-FullPath $Source
if (!(Test-Path -LiteralPath $sourceFull -PathType Container)) {
    throw "Prepared source tree not found: $sourceFull"
}
if (!(Test-Path -LiteralPath (Join-Path $sourceFull '.git'))) {
    throw 'Expected a Git checkout or worktree.'
}
if (!(Test-Path -LiteralPath $preparedFile -PathType Leaf)) {
    throw "Missing work/prepared.txt: $preparedFile"
}
$preparedLines = @(Get-Content -LiteralPath $preparedFile | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne '' })
if ($preparedLines.Count -ne 2 -or
    $preparedLines[0] -notmatch '^[0-9a-f]{40}$' -or
    $preparedLines[1] -notmatch '^[0-9a-f]{40}$') {
    throw 'work/prepared.txt must contain the upstream SHA and patched Git tree ID.'
}
$expectedRevision = $preparedLines[0]
$expectedTree = $preparedLines[1]

& git -C $sourceFull diff --quiet
$diffCode = $LASTEXITCODE
if ($diffCode -eq 1) {
    throw 'Stage or save unstaged source edits first.'
}
if ($diffCode -ne 0) {
    throw "git diff failed (exit $diffCode)."
}
$untracked = @(Invoke-GitLines -Repository $sourceFull -Arguments @('ls-files', '--others', '--exclude-standard'))
if (@($untracked | Where-Object { $_.Trim() -ne '' }).Count -gt 0) {
    throw 'Stage or move untracked source files first.'
}
$revision = (@(Invoke-GitLines -Repository $sourceFull -Arguments @('rev-parse', 'HEAD')) -join "`n").Trim()
$tree = (@(Invoke-GitLines -Repository $sourceFull -Arguments @('write-tree')) -join "`n").Trim()
if ($revision -ne $expectedRevision -or $tree -ne $expectedTree) {
    throw "Prepared tree does not match work/prepared.txt (expected $expectedRevision/$expectedTree, found $revision/$tree). Re-run scripts/prepare.py or save local edits first."
}

# Select a safe, git-ignored build directory. Never delete an existing directory.
$outPrefix = $outRoot.TrimEnd('\', '/') + '\'
if ($explicitBuildDir) {
    $buildFull = Normalize-FullPath $BuildDir
    if (!$buildFull.StartsWith($outPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Explicit -BuildDir must be inside the ignored out directory: $outRoot"
    }
    if ($buildFull.Equals($stageDir, [StringComparison]::OrdinalIgnoreCase) -or
        $buildFull.StartsWith($stagePrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Explicit -BuildDir must not overlap the staging directory: $stageDir"
    }
    if (Test-Path -LiteralPath $buildFull -PathType Leaf) {
        throw "-BuildDir points to a file: $buildFull"
    }
    Assert-GitIgnored $buildFull
    if ($SkipEmit) {
        if (!(Test-Path -LiteralPath $buildFull -PathType Container)) {
            throw "Cannot resume: build directory does not exist: $buildFull"
        }
    } else {
        if ((Test-Path -LiteralPath $buildFull -PathType Container) -and
            (@(Get-ChildItem -LiteralPath $buildFull -Force | Select-Object -First 1).Count -gt 0)) {
            throw "Refusing to reuse non-empty -BuildDir without -SkipEmit: $buildFull"
        }
        New-Item -ItemType Directory -Path $buildFull -Force | Out-Null
    }
} else {
    New-Item -ItemType Directory -Path $outRoot -Force | Out-Null
    do {
        $name = 'local-engine-build-{0}-{1}' -f [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss'), [Guid]::NewGuid().ToString('N').Substring(0, 8)
        $candidate = Join-Path $outRoot $name
    } while (Test-Path -LiteralPath $candidate)
    Assert-GitIgnored $candidate
    New-Item -ItemType Directory -Path $candidate | Out-Null
    $buildFull = $candidate
}
Assert-GitIgnored $stageDir
if (!(Test-Path -LiteralPath $linkScript -PathType Leaf)) {
    throw "Missing dependency: scripts/link-windows-local.py"
}
if (!(Get-Command python -ErrorAction SilentlyContinue)) {
    throw 'Missing dependency: python'
}
Write-Output "Build directory: $buildFull"

$sourceDir = Join-Path $buildFull 'src'
$winIr = Join-Path $buildFull 'win-ir'
$exePath = Join-Path $buildFull $exeName
$provenancePath = Join-Path $buildFull $provenanceName

$bloodExe = Resolve-BloodExecutable $Blood

if (!$SkipEmit) {
    New-Item -ItemType Directory -Path $sourceDir | Out-Null
    New-Item -ItemType Directory -Path $winIr | Out-Null
    Write-Output "Exporting prepared tree $tree"
    Export-GitTree -Repository $sourceFull -Tree $tree -Destination $sourceDir
}
if (!(Test-Path -LiteralPath $sourceDir -PathType Container)) {
    throw "Build directory is missing the exported source: $sourceDir"
}
if (!(Test-Path -LiteralPath $winIr -PathType Container)) {
    throw "Build directory is missing the Windows IR directory: $winIr"
}
Assert-SourceFiles $sourceDir

$pin = Read-WorkspacePin $sourceDir
$bloodVersion = Get-BloodVersion $bloodExe
Assert-BloodPin -BloodVersion $bloodVersion -Pin $pin

if (!$SkipEmit) {
    Push-Location -LiteralPath $sourceDir
    try {
        Write-Output 'Fetching Blood dependencies'
        & $bloodExe pkg fetch
        if ($LASTEXITCODE -ne 0) {
            throw "Blood dependency fetch failed (exit $LASTEXITCODE)."
        }
        $savedEnv = @{}
        foreach ($envName in @('BLOOD_QUERY_V2_COLD', 'BLOOD_THREADS', 'BLOOD_JOBS', 'RAYON_NUM_THREADS')) {
            $item = Get-Item -LiteralPath "Env:$envName" -ErrorAction SilentlyContinue
            $savedEnv[$envName] = if ($item) { $item.Value } else { $null }
        }
        try {
            $env:BLOOD_QUERY_V2_COLD = '1'
            $env:BLOOD_THREADS = "$Jobs"
            $env:BLOOD_JOBS = "$Jobs"
            $env:RAYON_NUM_THREADS = "$Jobs"
            Write-Output 'Emitting Windows x64 IR'
            $timer = [System.Diagnostics.Stopwatch]::StartNew()
            & $bloodExe build app.main --emit-ir --target $target -o $winIr
            $emitCode = $LASTEXITCODE
            $timer.Stop()
            if ($emitCode -ne 0) {
                throw "Blood IR emission failed (exit $emitCode)."
            }
            Write-Output ("Windows x64 IR emitted in {0:N1}s" -f $timer.Elapsed.TotalSeconds)
        } finally {
            foreach ($envName in $savedEnv.Keys) {
                if ($null -eq $savedEnv[$envName]) {
                    Remove-Item -Path "Env:$envName" -ErrorAction SilentlyContinue
                } else {
                    Set-Item -Path "Env:$envName" -Value $savedEnv[$envName]
                }
            }
        }
    } finally {
        Pop-Location
    }
    Assert-IrTarget $winIr
    $sourceDigest = Get-TreeDigest $sourceDir
    $irDigest = Get-TreeDigest $winIr
    $provenance = [ordered]@{
        schema = 1
        revision = $revision
        tree = $tree
        blood = $pin
        bloodVersion = $bloodVersion
        target = $target
        jobs = $Jobs
        sourceDigest = $sourceDigest
        irDigest = $irDigest
        createdUtc = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
    }
    $json = ($provenance | ConvertTo-Json -Depth 5) + "`n"
    $tmpProvenance = "$provenancePath.tmp"
    [IO.File]::WriteAllText($tmpProvenance, $json, (New-Object System.Text.UTF8Encoding($false)))
    Move-Item -LiteralPath $tmpProvenance -Destination $provenancePath -Force
} else {
    if (!(Test-Path -LiteralPath $provenancePath -PathType Leaf)) {
        throw "Cannot resume: saved build provenance is missing: $provenancePath"
    }
    try {
        $savedProvenance = Get-Content -LiteralPath $provenancePath -Raw | ConvertFrom-Json
    } catch {
        throw "Cannot resume: saved build provenance is unreadable: $provenancePath"
    }
    Assert-ManifestField -Manifest $savedProvenance -Name 'schema' -Expected '1'
    Assert-ManifestField -Manifest $savedProvenance -Name 'revision' -Expected $revision
    Assert-ManifestField -Manifest $savedProvenance -Name 'tree' -Expected $tree
    Assert-ManifestField -Manifest $savedProvenance -Name 'blood' -Expected $pin
    Assert-ManifestField -Manifest $savedProvenance -Name 'bloodVersion' -Expected $bloodVersion
    Assert-ManifestField -Manifest $savedProvenance -Name 'target' -Expected $target
    Assert-ManifestField -Manifest $savedProvenance -Name 'jobs' -Expected "$Jobs"
    Assert-IrTarget $winIr
    $sourceDigest = Get-TreeDigest $sourceDir
    if ([string]$savedProvenance.sourceDigest -ne $sourceDigest) {
        throw 'Cannot resume: exported source in -BuildDir does not match its saved provenance digest.'
    }
    $irDigest = Get-TreeDigest $winIr
    if ([string]$savedProvenance.irDigest -ne $irDigest) {
        throw 'Cannot resume: Windows IR in -BuildDir does not match its saved provenance digest (stale or modified IR).'
    }
    Write-Output "Resuming verified Windows IR in $winIr"
}

# Link only from the verified archived source and IR.
Write-Output 'Linking the Windows x64 executable'
& python $linkScript --src $sourceDir --ir $winIr --out $exePath --jobs $Jobs
if ($LASTEXITCODE -ne 0) {
    throw "Linking failed (exit $LASTEXITCODE)."
}
if (!(Test-Path -LiteralPath $exePath -PathType Leaf) -or (Get-Item -LiteralPath $exePath).Length -le 0) {
    throw 'Linker produced no executable.'
}

# Stage the executable, notices, checksum and revision like windows.yml.
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
$stagedExe = Join-Path $stageDir $exeName
Copy-Item -LiteralPath $exePath -Destination $stagedExe -Force
foreach ($name in $notices) {
    Copy-Item -LiteralPath (Join-Path $sourceDir $name) -Destination (Join-Path $stageDir $name) -Force
}
$digest = (Get-FileHash -LiteralPath $stagedExe -Algorithm SHA256).Hash.ToLowerInvariant()
$checksumText = "$digest  $exeName`n"
[IO.File]::WriteAllText((Join-Path $stageDir 'SHA256SUMS-windows-x64'), $checksumText, [Text.Encoding]::ASCII)
$revisionText = "Upstream: $revision`nPatched tree: $tree`nBlood: $pin`n"
[IO.File]::WriteAllText((Join-Path $stageDir 'revision.txt'), $revisionText, [Text.Encoding]::ASCII)
Write-Output ($revisionText.TrimEnd("`n"))
Write-Output ($checksumText.TrimEnd("`n"))
Write-Output "Staged Windows engine in $stageDir"
