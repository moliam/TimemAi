[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'TimemAi\bin'),
    [string]$ResourceDir = (Join-Path $env:LOCALAPPDATA 'TimemAi\share\timem\resources'),
    [switch]$SkipPathUpdate
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$RootDir = $PSScriptRoot
$MinRustVersion = [Version]'1.89.0'
$RustHost = 'x86_64-pc-windows-msvc'

function Get-CommandPath([string]$Name) {
    $command = Get-Command $Name -ErrorAction SilentlyContinue
    if ($null -eq $command) { return $null }
    $command.Source
}

# Use exactly the same launcher for the version probes and both build steps.
function Select-RustToolchain([string]$Cargo, [string]$Rustc, [string]$Toolchain) {
    if (-not $Cargo -or -not $Rustc) { return $false }
    $cargoPrefix = @()
    $rustcPrefix = @()
    if ($Toolchain) {
        $cargoPrefix = @('run', $Toolchain, 'cargo')
        $rustcPrefix = @('run', $Toolchain, 'rustc')
    }
    $cargoInfo = & $Cargo @cargoPrefix --version 2>$null
    if ($LASTEXITCODE -ne 0 -or "$cargoInfo" -notmatch '^cargo (\d+\.\d+\.\d+)\b') { return $false }
    if ([Version]$Matches[1] -lt $MinRustVersion) { return $false }
    $rustInfo = (& $Rustc @rustcPrefix -vV 2>$null) -join "`n"
    if ($LASTEXITCODE -ne 0 -or $rustInfo -notmatch '(?m)^release: (\d+\.\d+\.\d+)\b') { return $false }
    if ([Version]$Matches[1] -lt $MinRustVersion -or ($rustInfo -split "`n") -notcontains "host: $RustHost") { return $false }
    $script:CargoPath = $Cargo
    $script:CargoPrefix = $cargoPrefix
    Write-Host "Using $cargoInfo ($RustHost)."
    return $true
}

function Initialize-RustToolchain {
    if (Select-RustToolchain (Get-CommandPath 'cargo.exe') (Get-CommandPath 'rustc.exe')) { return }
    $rustup = Get-CommandPath 'rustup.exe'
    if (-not $rustup) {
        throw "Install Rust and Cargo >= $MinRustVersion for $RustHost from https://rustup.rs/ or use the prebuilt Windows archive."
    }
    foreach ($line in (& $rustup toolchain list)) {
        if ($line -match '^(stable|\d+\.\d+\.\d+)-x86_64-pc-windows-msvc(?:\s|$)') {
            if (Select-RustToolchain $rustup $rustup "$($Matches[1])-$RustHost") { return }
        }
    }
    if ($env:TIMEM_SHELL_SKIP_RUST_INSTALL -eq '1') {
        throw "Rust and Cargo >= $MinRustVersion for $RustHost are required; automatic installation is disabled."
    }
    $toolchain = "$MinRustVersion-$RustHost"
    Write-Host "Installing Rust $toolchain for this build..."
    & $rustup toolchain install $toolchain --profile minimal --no-self-update
    if ($LASTEXITCODE -ne 0 -or -not (Select-RustToolchain $rustup $rustup $toolchain)) {
        throw "Could not prepare Rust $toolchain. Check the rustup output above."
    }
}

function Assert-WindowsPrerequisites {
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Timem requires 64-bit Windows.' }
    $previousAutoInstall = $env:RUSTUP_AUTO_INSTALL
    try {
        $env:RUSTUP_AUTO_INSTALL = '0'
        Initialize-RustToolchain
    } finally { $env:RUSTUP_AUTO_INSTALL = $previousAutoInstall }

    $script:VsDevCmdPath = $null
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path $vswhere) {
        $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
        if (-not [string]::IsNullOrWhiteSpace($installation)) {
            $candidate = Join-Path $installation 'Common7\Tools\VsDevCmd.bat'
            if (Test-Path $candidate) { $script:VsDevCmdPath = $candidate }
        }
    }
    if (-not $script:VsDevCmdPath -and -not (Get-CommandPath 'link.exe')) {
        throw 'Microsoft Visual C++ x64 Build Tools are required. Install Desktop development with C++.'
    }
}

function Invoke-Cargo([string[]]$Arguments) {
    $Arguments = $script:CargoPrefix + $Arguments
    if ($script:VsDevCmdPath) {
        $quotedCargo = '"' + $script:CargoPath + '"'
        $argumentLine = ($Arguments | ForEach-Object {
            if ($_ -match '[\s"]') { '"' + $_.Replace('"', '\"') + '"' } else { $_ }
        }) -join ' '
        $commandLine = 'call "' + $script:VsDevCmdPath + '" -arch=x64 -host_arch=x64 >nul && ' + $quotedCargo + ' ' + $argumentLine
        & cmd.exe /d /s /c $commandLine
    } else {
        & $script:CargoPath @Arguments
    }
    if ($LASTEXITCODE -ne 0) { throw "cargo command failed with exit code $LASTEXITCODE" }
}

function Copy-FileAtomically([string]$Source, [string]$Destination) {
    $directory = Split-Path -Parent $Destination
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $temporary = Join-Path $directory ('.' + [IO.Path]::GetFileName($Destination) + '.tmp.' + [Guid]::NewGuid().ToString('N'))
    try {
        Copy-Item -LiteralPath $Source -Destination $temporary -Force
        Move-Item -LiteralPath $temporary -Destination $Destination -Force
    } finally {
        Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
    }
}

function Write-TextAtomically([string]$Destination, [string]$Content) {
    $directory = Split-Path -Parent $Destination
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $temporary = Join-Path $directory ('.' + [IO.Path]::GetFileName($Destination) + '.tmp.' + [Guid]::NewGuid().ToString('N'))
    try {
        [IO.File]::WriteAllText($temporary, $Content, [Text.UTF8Encoding]::new($false))
        Move-Item -LiteralPath $temporary -Destination $Destination -Force
    } finally {
        Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
    }
}

function Install-CommandArtifacts([string]$UnifiedExecutable, [string]$Directory) {
    Copy-FileAtomically $UnifiedExecutable (Join-Path $Directory 'timem.exe')

    # Remove independently executable legacy commands before installing the
    # forwarding shim. On Windows, an old .exe would take precedence over .cmd.
    foreach ($legacyName in @('timem-web.exe', 'timem-native-rs.exe', 'timem-shell.exe')) {
        Remove-Item -LiteralPath (Join-Path $Directory $legacyName) -Force -ErrorAction SilentlyContinue
    }

    $webShim = "@echo off`r`n`"%~dp0timem.exe`" %*`r`nexit /b %ERRORLEVEL%`r`n"
    Write-TextAtomically (Join-Path $Directory 'timem-web.cmd') $webShim
}

function Add-UserPathEntry([string]$Directory) {
    $canonical = [IO.Path]::GetFullPath($Directory).TrimEnd('\')
    $current = [Environment]::GetEnvironmentVariable('Path', 'User')
    $entries = @($current -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    if ($entries | Where-Object { [IO.Path]::GetFullPath($_).TrimEnd('\') -ieq $canonical }) { return $false }
    [Environment]::SetEnvironmentVariable('Path', ((@($entries) + $canonical) -join ';'), 'User')
    if (-not (($env:Path -split ';') | Where-Object { $_.TrimEnd('\') -ieq $canonical })) {
        $env:Path = $env:Path.TrimEnd(';') + ';' + $canonical
    }
    $true
}

function Invoke-TimemInstall {
    if (-not (Test-Path (Join-Path $RootDir 'interfaces\web\dist\index.html'))) {
        throw 'Embedded Timem Web assets are missing from this source package.'
    }
    Push-Location $RootDir
    try {
        Assert-WindowsPrerequisites
        Write-Host 'Fetching locked Rust dependencies...'
        Invoke-Cargo @('fetch', '--locked', '--target', $RustHost)
        Write-Host 'Building the unified Timem CLI for Windows...'
        Invoke-Cargo @('build', '--locked', '--release', '--bin', 'timem')
    } finally { Pop-Location }

    $timem = Join-Path $RootDir 'target\release\timem.exe'
    $tips = Join-Path $RootDir 'resources\reminder_tips.json'
    $diagram = Join-Path $RootDir 'resources\capabilities\skills\timem_diagram\SKILL.md'
    foreach ($path in @($timem, $tips, $diagram)) { if (-not (Test-Path $path)) { throw "Missing output: $path" } }
    Install-CommandArtifacts $timem $InstallDir
    Copy-FileAtomically $tips (Join-Path $ResourceDir 'reminder_tips.json')
    Copy-FileAtomically $diagram (Join-Path $ResourceDir 'skills\timem_diagram\SKILL.md')
    $pathAdded = -not $SkipPathUpdate -and (Add-UserPathEntry $InstallDir)

    Write-Host ''
    Write-Host 'TimemAi installation complete.' -ForegroundColor Green
    if ($env:TIMEM_INSTALL_VERSION) { Write-Host "Version:   $($env:TIMEM_INSTALL_VERSION)" }
    Write-Host "Installed: $(Join-Path $InstallDir 'timem.exe')"
    Write-Host ''
    Write-Host 'Run Timem:  ' -NoNewline
    Write-Host 'timem' -ForegroundColor Cyan
    Write-Host 'Shell mode: ' -NoNewline
    Write-Host 'timem --shell' -ForegroundColor Cyan
    Write-Host ''
    if ($env:TIMEM_INSTALL_SOURCE_KIND -eq 'online') {
        Write-Host 'Update:    rerun the same one-line install command'
        Write-Host 'Uninstall: irm https://raw.githubusercontent.com/moliam/TimemAi/main/uninstall.ps1 | iex'
    } else {
        Write-Host 'Update:    git pull --ff-only; .\install.ps1'
        Write-Host "Uninstall: $(Join-Path $RootDir 'uninstall.ps1')"
    }
    if ($pathAdded) {
        Write-Host 'PATH was updated. Open a new terminal before running timem.' -ForegroundColor Yellow
    }

}

if ($MyInvocation.InvocationName -ne '.') { Invoke-TimemInstall }
