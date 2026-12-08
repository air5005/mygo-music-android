[CmdletBinding()]
param(
    [ValidateSet('All', 'Windows', 'Android')]
    [string]$Platform = 'All',
    [string]$SdkDirectory = $env:ANDROID_HOME,
    [string]$NdkDirectory = $env:ANDROID_NDK_HOME,
    [ValidateRange(1, 2100000000)]
    [int]$VersionCode,
    [string]$BaselineApk,
    [string]$Keystore,
    [string]$SigningAlias
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -Raw -LiteralPath (Join-Path $root 'Cargo.toml')
$version = [regex]::Match($manifest, '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)"\s*$').Groups[1].Value
if (!$version) { throw 'Cannot read the release version from Cargo.toml.' }

$dist = Join-Path $root 'dist'
$release = Join-Path $dist "releases/v$version"
New-Item -ItemType Directory -Path $release -Force | Out-Null

if ($Platform -in @('All', 'Windows')) {
    $cargoCommand = Get-Command cargo.exe -ErrorAction SilentlyContinue
    $cargo = if ($cargoCommand) { $cargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
    $targetDirectory = Join-Path $root 'target'
    $previousBuild = $env:MYGO_UPDATE_BUILD
    try {
        if ($PSBoundParameters.ContainsKey('VersionCode')) { $env:MYGO_UPDATE_BUILD = "$VersionCode" }
        else { Remove-Item Env:MYGO_UPDATE_BUILD -ErrorAction SilentlyContinue }
        & $cargo build --manifest-path (Join-Path $root 'Cargo.toml') --target-dir $targetDirectory --locked --release --target x86_64-pc-windows-msvc --bin MyGoMusic
        if ($LASTEXITCODE -ne 0) { throw "Windows build exited with code $LASTEXITCODE" }
    } finally {
        $env:MYGO_UPDATE_BUILD = $previousBuild
    }
    $exe = Join-Path $targetDirectory 'x86_64-pc-windows-msvc/release/MyGoMusic.exe'
    $asset = Join-Path $release "mygo-music-rust-$version-windows-x64.exe"
    Copy-Item -LiteralPath $exe -Destination $asset -Force
    Copy-Item -LiteralPath $exe -Destination (Join-Path $dist 'MyGoMusic.exe') -Force
    Get-FileHash -Algorithm SHA256 -LiteralPath $asset
}

if ($Platform -in @('All', 'Android')) {
    $asset = Join-Path $release "mygo-music-rust-$version-android.apk"
    $androidArguments = @{ SdkDirectory = $SdkDirectory; NdkDirectory = $NdkDirectory; OutputFile = $asset }
    if ($PSBoundParameters.ContainsKey('VersionCode')) { $androidArguments.VersionCode = $VersionCode }
    if ($BaselineApk) { $androidArguments.BaselineApk = $BaselineApk }
    if ($Keystore) {
        $androidArguments.Keystore = $Keystore
        $androidArguments.SigningAlias = $SigningAlias
    }
    & (Join-Path $PSScriptRoot 'Build-Android.ps1') @androidArguments
    Copy-Item -LiteralPath $asset -Destination (Join-Path $dist 'mygo-music-rust.apk') -Force
}
