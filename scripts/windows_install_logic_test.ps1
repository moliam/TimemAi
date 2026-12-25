$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot -Parent
. (Join-Path $root 'install.ps1') -SkipPathUpdate
. (Join-Path $root 'install-online.ps1') -SkipPathUpdate

# Use command doubles for version probes and install actions. Exercise the
# native launcher path without downloading toolchains or changing defaults.
& {
    $script:VsDevCmdPath = $null
    $script:ProbeCalls = @()
    function Get-CommandPath([string]$Name) { 'Test-' + $Name }
    function Test-cargo.exe { $script:LASTEXITCODE = 0; 'cargo 1.89.0' }
    function Test-rustc.exe { $script:LASTEXITCODE = 0; "host: $RustHost"; "release: $compiler" }
    function Test-rustup.exe {
        $script:LASTEXITCODE = 0
        $call = $args -join ' '
        switch ($call) {
            'toolchain list' { 'stable-x86_64-pc-windows-gnu'; $available; return }
            "run $candidate cargo --version" { 'cargo 1.100.1'; return }
            "run $candidate rustc -vV" { "host: $RustHost"; 'release: 1.100.1'; return }
            default { $script:ProbeCalls += $call }
        }
    }
    $previousSkip = $env:TIMEM_SHELL_SKIP_RUST_INSTALL
    try {
        $env:TIMEM_SHELL_SKIP_RUST_INSTALL = '1'
        $compiler = '1.89.0'
        Initialize-RustToolchain
        if ($script:CargoPath -ne 'Test-cargo.exe' -or $script:CargoPrefix.Count) { throw 'compatible default not used' }
        $compiler = '1.83.0'
        $candidate = "1.100.1-$RustHost"
        $available = "$candidate (installed)"
        Initialize-RustToolchain
        Invoke-Cargo @('fetch', '--locked', '--target', $RustHost)
        Invoke-Cargo @('build', '--locked', '--release', '--bin', 'timem')
        $expected = "run $candidate cargo fetch --locked --target $RustHost;run $candidate cargo build --locked --release --bin timem"
        if (($script:ProbeCalls -join ';') -ne $expected) { throw 'unexpected Rust launcher or Cargo arguments' }
        $available = ''
        try { Initialize-RustToolchain; throw 'skip was ignored' } catch {
            if ($_.Exception.Message -notlike '*automatic installation is disabled*') { throw }
        }
        $env:TIMEM_SHELL_SKIP_RUST_INSTALL = '0'
        $candidate = "$MinRustVersion-$RustHost"
        Initialize-RustToolchain
        if ($script:ProbeCalls.Count -ne 3 -or $script:ProbeCalls[-1] -ne "toolchain install $candidate --profile minimal --no-self-update") {
            throw 'missing or unexpected Rust installation'
        }
    } finally { $env:TIMEM_SHELL_SKIP_RUST_INSTALL = $previousSkip }
}

$temp = Join-Path ([IO.Path]::GetTempPath()) ('timem-install-test-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temp | Out-Null
try {
    $source = Join-Path $temp 'source.bin'
    $destination = Join-Path $temp 'nested\destination.bin'
    [IO.File]::WriteAllText($source, 'new binary')
    Copy-FileAtomically $source $destination
    if ([IO.File]::ReadAllText($destination) -ne 'new binary') { throw 'atomic copy content mismatch' }
    if (Get-ChildItem (Split-Path $destination -Parent) -Filter '*.tmp.*') { throw 'atomic copy left temporary files' }

    $shim = Join-Path $temp 'nested\timem-web.cmd'
    Write-TextAtomically $shim "@echo off`r`n`"%~dp0timem.exe`" %*`r`nexit /b %ERRORLEVEL%`r`n"
    $shimText = [IO.File]::ReadAllText($shim)
    if (-not $shimText.Contains('"%~dp0timem.exe" %*')) { throw 'compatibility shim must forward every argument to timem.exe' }

    $legacyDir = Join-Path $temp 'legacy-bin'
    New-Item -ItemType Directory -Path $legacyDir | Out-Null
    $unified = Join-Path $temp 'timem.exe'
    [IO.File]::WriteAllText($unified, 'unified executable')
    foreach ($legacyName in @('timem-web.exe', 'timem-native-rs.exe', 'timem-shell.exe')) {
        [IO.File]::WriteAllText((Join-Path $legacyDir $legacyName), 'legacy executable')
    }
    Install-CommandArtifacts $unified $legacyDir
    if ([IO.File]::ReadAllText((Join-Path $legacyDir 'timem.exe')) -ne 'unified executable') {
        throw 'upgrade did not install the unified executable'
    }
    foreach ($legacyName in @('timem-web.exe', 'timem-native-rs.exe', 'timem-shell.exe')) {
        if (Test-Path (Join-Path $legacyDir $legacyName)) { throw "upgrade retained legacy executable: $legacyName" }
    }
    if (-not (Test-Path (Join-Path $legacyDir 'timem-web.cmd'))) { throw 'upgrade did not install compatibility shim' }

    $installText = [IO.File]::ReadAllText((Join-Path $root 'install.ps1'))
    $uninstallText = [IO.File]::ReadAllText((Join-Path $root 'uninstall.ps1'))
    foreach ($required in @(
        "Invoke-Cargo @('fetch', '--locked', '--target', `$RustHost)",
        "Invoke-Cargo @('build', '--locked', '--release', '--bin', 'timem')",
        "target\release\timem.exe",
        'Install-CommandArtifacts $timem $InstallDir',
        "Write-TextAtomically (Join-Path `$Directory 'timem-web.cmd')",
        'Copy-FileAtomically',
        "SetEnvironmentVariable('Path'",
        'x86_64-pc-windows-msvc'
    )) {
        if (-not $installText.Contains($required)) { throw "install.ps1 missing contract: $required" }
    }
    foreach ($forbidden in @("'-p', 'timem_shell'", 'target\release\timem-web.exe')) {
        if ($installText.Contains($forbidden)) { throw "install.ps1 must not install a second executable: $forbidden" }
    }
    foreach ($required in @(
        "Write-Host 'TimemAi installation complete.' -ForegroundColor Green",
        "Write-Host 'timem' -ForegroundColor Cyan",
        "Write-Host 'Update:    rerun the same one-line install command'",
        "Write-Host 'Update:    git pull --ff-only; .\install.ps1'"
    )) {
        if (-not $installText.Contains($required)) { throw "install.ps1 missing completion UX contract: $required" }
    }
    foreach ($protected in @('MEM workspaces', 'API credentials', 'user configuration')) {
        if (-not $uninstallText.Contains($protected)) { throw "uninstall.ps1 missing preservation notice: $protected" }
    }

    if ((Resolve-TimemVersion 'v9.8.7' 'moliam/TimemAi') -ne 'v9.8.7') {
        throw 'online installer did not preserve an explicit release version'
    }
    foreach ($invalidVersion in @('../main', 'bad/version', '')) {
        try {
            Resolve-TimemVersion $invalidVersion 'moliam/TimemAi' | Out-Null
            throw "unsafe release version was accepted: $invalidVersion"
        } catch {
            if ($_.Exception.Message -like 'unsafe release version was accepted:*') { throw }
        }
    }
    $onlineText = [IO.File]::ReadAllText((Join-Path $root 'install-online.ps1'))
    foreach ($required in @(
        'https://github.com/$Repository/archive/refs/tags/$resolvedVersion.zip',
        "Join-Path `$_.FullName 'Cargo.lock'",
        "Join-Path `$_.FullName 'interfaces\web\dist\index.html'",
        '$sourceCandidates.Count -ne 1',
        'https://raw.githubusercontent.com/$Repository/main/install.ps1',
        "`$env:TIMEM_INSTALL_SOURCE_KIND = 'online'",
        '$env:TIMEM_INSTALL_VERSION = $resolvedVersion',
        '& powershell.exe @arguments',
        '$installerExitCode = $LASTEXITCODE',
        'Remove-Item -LiteralPath $temporary -Recurse -Force'
    )) {
        if (-not $onlineText.Contains($required)) { throw "install-online.ps1 missing contract: $required" }
    }
    $upgradeText = [IO.File]::ReadAllText((Join-Path $root 'upgrade-online.ps1'))
    foreach ($required in @(
        'x86_64-pc-windows-msvc.zip',
        'releases/download/$resolvedVersion',
        'Get-FileHash $archive -Algorithm SHA256',
        'Malformed checksum sidecar',
        'Stop-TimemProcesses',
        'timem.exe.bak.$stamp',
        'Move-Item $pending $exe -Force',
        '[IO.File]::WriteAllText((Join-Path $bin ''timem-web.cmd''), $shim)',
        'rolled back to the previous version',
        'PROCESSOR_ARCHITECTURE'
    )) {
        if (-not $upgradeText.Contains($required)) { throw "upgrade-online.ps1 missing contract: $required" }
    }
    . (Join-Path $root 'upgrade-online.ps1')
    if ((Resolve-UpgradeVersion 'v9.8.7' 'moliam/TimemAi') -ne 'v9.8.7') {
        throw 'upgrade script did not preserve an explicit release version'
    }
    foreach ($invalidVersion in @('../main', 'bad/version', '')) {
        try {
            Resolve-UpgradeVersion $invalidVersion 'moliam/TimemAi' | Out-Null
            throw "unsafe upgrade release version was accepted: $invalidVersion"
        } catch {
            if ($_.Exception.Message -like 'unsafe upgrade release version was accepted:*') { throw }
        }
    }

    Write-Output 'windows_install_logic_test: ok'
} finally {
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}
