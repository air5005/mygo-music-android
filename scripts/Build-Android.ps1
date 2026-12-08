[CmdletBinding()]
param(
    [string]$SdkDirectory = $env:ANDROID_HOME,
    [string]$NdkDirectory = $env:ANDROID_NDK_HOME,
    [string]$BuildToolsVersion = '35.0.0',
    [ValidateRange(35, 100)]
    [int]$CompileSdk = 36,
    [ValidateRange(1, 2100000000)]
    [int]$VersionCode,
    [ValidateSet('arm64-v8a', 'armeabi-v7a', 'x86_64')]
    [string[]]$Abi = @('arm64-v8a', 'armeabi-v7a', 'x86_64'),
    [ValidateSet('debug', 'release')]
    [string]$BuildProfile = 'release',
    [string]$Keystore,
    [string]$SigningAlias,
    [string]$OutputFile,
    [string]$BaselineApk
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $PSBoundParameters.ContainsKey('VersionCode')) {
    $text = (Get-Content -Raw -LiteralPath (Join-Path $root 'build-number.txt')).Trim()
    if (-not [int]::TryParse($text, [ref]$VersionCode) -or $VersionCode -lt 1 -or $VersionCode -gt 2100000000) {
        throw 'Invalid Android build number in build-number.txt.'
    }
}
$minSdk = 26
$targetSdk = 35
$library = 'libmygo_music_rust.so'
$packageName = 'io.github.air5005.mygomusic.rust'

function Invoke-Tool {
    param([string]$File, [string[]]$Arguments)
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File exited with code $LASTEXITCODE" }
}

function Read-PackageMetadata {
    param([string[]]$Badging)
    $line = $Badging | Where-Object { $_ -like 'package: *' } | Select-Object -First 1
    $fields = [regex]::Match($line, "^package: name='([^']+)' versionCode='(\d+)' versionName='([^']+)'")
    if (-not $fields.Success) { throw 'Cannot determine the APK package and version.' }
    [pscustomobject]@{
        Package = $fields.Groups[1].Value
        Code = [int]$fields.Groups[2].Value
        Version = $fields.Groups[3].Value
    }
}

function Read-Signers {
    param([string[]]$Verification)
    $fingerprints = @($Verification | Select-String -Pattern '^Signer #\d+ certificate SHA-256 digest: ([0-9a-f]{64})$' | ForEach-Object {
        $_.Matches[0].Groups[1].Value
    })
    if (-not $fingerprints) { throw 'Cannot determine the APK signing certificates.' }
    $fingerprints
}

if (-not $SdkDirectory) {
    $SdkDirectory = if ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT } else { Join-Path $env:LOCALAPPDATA 'Android/Sdk' }
}
$sdk = (Resolve-Path -LiteralPath $SdkDirectory).Path
if (-not $NdkDirectory) {
    $ndkRoot = Join-Path $sdk 'ndk'
    $NdkDirectory = Get-ChildItem -LiteralPath $ndkRoot -Directory -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $NdkDirectory) { throw 'Set ANDROID_NDK_HOME to Android NDK r28 or later.' }
$ndk = (Resolve-Path -LiteralPath $NdkDirectory).Path
$ndkTools = Join-Path $ndk 'toolchains/llvm/prebuilt/windows-x86_64/bin'
$sdkTools = Join-Path $sdk "build-tools/$BuildToolsVersion"
$aapt2 = Join-Path $sdkTools 'aapt2.exe'
$aapt = Join-Path $sdkTools 'aapt.exe'
$zipalign = Join-Path $sdkTools 'zipalign.exe'
$apksigner = Join-Path $sdkTools 'apksigner.bat'
$androidJar = Join-Path $sdk "platforms/android-$CompileSdk/android.jar"
$objdump = Join-Path $ndkTools 'llvm-objdump.exe'
$readelf = Join-Path $ndkTools 'llvm-readelf.exe'
$archiver = Join-Path $ndkTools 'llvm-ar.exe'
foreach ($file in @($aapt2, $aapt, $zipalign, $apksigner, $androidJar, $objdump, $readelf, $archiver)) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing build dependency $file" }
}

$cargoCommand = Get-Command cargo.exe -ErrorAction SilentlyContinue
$cargo = if ($cargoCommand) { $cargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
if (-not (Test-Path -LiteralPath $cargo -PathType Leaf)) { throw 'Install Rust and add cargo.exe to PATH.' }

$distribution = Join-Path $root 'dist'
New-Item -ItemType Directory -Path $distribution -Force | Out-Null
if (-not $OutputFile) { $OutputFile = Join-Path $distribution 'mygo-music-rust.apk' }
$OutputFile = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputFile)
New-Item -ItemType Directory -Path (Split-Path -Parent $OutputFile) -Force | Out-Null

if ($Keystore) {
    $Keystore = (Resolve-Path -LiteralPath $Keystore).Path
    if (-not $SigningAlias -or -not $env:MYGO_ANDROID_STORE_PASSWORD) {
        throw 'Supply SigningAlias and MYGO_ANDROID_STORE_PASSWORD for an existing keystore.'
    }
    $keyPassword = if ($env:MYGO_ANDROID_KEY_PASSWORD) { 'env:MYGO_ANDROID_KEY_PASSWORD' } else { 'env:MYGO_ANDROID_STORE_PASSWORD' }
    $signing = @('--ks', $Keystore, '--ks-key-alias', $SigningAlias, '--ks-pass', 'env:MYGO_ANDROID_STORE_PASSWORD', '--key-pass', $keyPassword)
} else {
    $Keystore = Join-Path $distribution 'android-debug.keystore'
    if (-not (Test-Path -LiteralPath $Keystore -PathType Leaf)) {
        $keytool = if ($env:JAVA_HOME) { Join-Path $env:JAVA_HOME 'bin/keytool.exe' } else { (Get-Command keytool.exe).Source }
        Invoke-Tool $keytool @('-genkeypair', '-noprompt', '-keystore', $Keystore, '-alias', 'androiddebugkey',
            '-storepass', 'android', '-keypass', 'android', '-keyalg', 'RSA', '-keysize', '2048', '-validity', '10000',
            '-dname', 'CN=Android Debug,O=Android,C=US')
    }
    $signing = @('--ks', $Keystore, '--ks-key-alias', 'androiddebugkey', '--ks-pass', 'pass:android', '--key-pass', 'pass:android')
}

# Stage the sources on an ASCII path for NDK and SDK tools on Windows.
$tempRoot = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path.TrimEnd([char[]]@('/', '\'))
if ($tempRoot -match '[^\x00-\x7F]') { throw 'Set TEMP to an ASCII path for the Android build tools.' }
$sha = [Security.Cryptography.SHA256]::Create()
try {
    $rootId = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($root))).Replace('-', '').Substring(0, 12)
} finally {
    $sha.Dispose()
}
$stage = Join-Path $tempRoot ('mygo-rust-android-' + [guid]::NewGuid().ToString('N'))
$targetDir = Join-Path $tempRoot "mygo-rust-android-target-$rootId"
$targets = @{
    'arm64-v8a' = @('aarch64-linux-android', 'aarch64-linux-android')
    'armeabi-v7a' = @('armv7-linux-androideabi', 'armv7a-linux-androideabi')
    'x86_64' = @('x86_64-linux-android', 'x86_64-linux-android')
}

$previous = @{}
function Set-BuildEnvironment {
    param([string]$Name, [string]$Value)
    if (-not $previous.ContainsKey($Name)) { $previous[$Name] = [Environment]::GetEnvironmentVariable($Name, 'Process') }
    [Environment]::SetEnvironmentVariable($Name, $Value, 'Process')
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    foreach ($item in @('Cargo.toml', 'Cargo.lock', 'build-number.txt', 'src', 'assets', 'android', '.cargo')) {
        $src = Join-Path $root $item
        if (Test-Path -LiteralPath $src) { Copy-Item -LiteralPath $src -Destination $stage -Recurse }
    }
    $cargoManifest = Get-Content -Raw -LiteralPath (Join-Path $stage 'Cargo.toml')
    $version = [regex]::Match($cargoManifest, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if (-not $version) { throw 'Cannot determine APK version from Cargo.toml.' }

    $android = Join-Path $stage 'android'
    $resources = Join-Path $stage 'resources.zip'
    $unsigned = Join-Path $stage 'unsigned.apk'
    $aligned = Join-Path $stage 'aligned.apk'
    $signed = Join-Path $stage 'signed.apk'
    Invoke-Tool $aapt2 @('compile', '--dir', (Join-Path $android 'res'), '-o', $resources)
    Invoke-Tool $aapt2 @('link', '--manifest', (Join-Path $android 'AndroidManifest.xml'), '-I', $androidJar,
        '--min-sdk-version', "$minSdk", '--target-sdk-version', "$targetSdk", '--version-name', $version,
        '--version-code', "$versionCode", '-o', $unsigned, $resources)

    $baselineSigners = @()
    if ($BaselineApk) {
        $baseline = Join-Path $stage 'baseline.apk'
        Copy-Item -LiteralPath (Resolve-Path -LiteralPath $BaselineApk).Path -Destination $baseline
        $previousPackage = Read-PackageMetadata (Invoke-Tool $aapt @('dump', 'badging', $baseline))
        if ($previousPackage.Package -ne $packageName -or $VersionCode -le $previousPackage.Code) {
            throw "Expected package $packageName and a version code higher than the baseline's $($previousPackage.Code)."
        }
        $baselineSigners = @(Read-Signers (Invoke-Tool $apksigner @('verify', '--print-certs', $baseline)))
    }

    $stagedKey = Join-Path $stage 'signing.keystore'
    Copy-Item -LiteralPath $Keystore -Destination $stagedKey
    $signing[1] = $stagedKey
    Set-BuildEnvironment 'ANDROID_NDK_HOME' $ndk
    $built = @{}
    foreach ($name in $Abi | Select-Object -Unique) {
        $target, $clangTarget = $targets[$name]
        $abiCache = Join-Path $targetDir "abi-$name"
        if (-not (Test-Path -LiteralPath $abiCache) -and (Test-Path -LiteralPath (Join-Path $targetDir $target))) {
            $abiCache = $targetDir
        }
        Set-BuildEnvironment 'CARGO_TARGET_DIR' $abiCache
        $clang = Join-Path $ndkTools "$clangTarget$minSdk-clang.cmd"
        $clangxx = Join-Path $ndkTools "$clangTarget$minSdk-clang++.cmd"
        if (-not (Test-Path -LiteralPath $clang -PathType Leaf)) { throw "Missing compiler for $name in $ndk." }
        $suffix = $target.Replace('-', '_')
        Set-BuildEnvironment "CARGO_TARGET_$($suffix.ToUpperInvariant())_LINKER" $clang
        Set-BuildEnvironment "CC_$suffix" $clang
        Set-BuildEnvironment "CXX_$suffix" $clangxx
        Set-BuildEnvironment "AR_$suffix" $archiver
        $build = @('rustc', '--manifest-path', (Join-Path $stage 'Cargo.toml'), '--lib', '--locked', '--target', $target)
        if ($BuildProfile -eq 'release') { $build += '--release' }
        Invoke-Tool $cargo ($build + @('--', '-C', 'link-arg=-Wl,-z,max-page-size=16384'))
        $binary = Join-Path $abiCache "$target/$BuildProfile/$library"
        if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "Missing native library for $name." }
        $segments = @(Invoke-Tool $objdump @('-p', $binary) | Select-String '^\s*LOAD.*align 2\*\*(\d+)')
        if (-not $segments -or ($segments | Where-Object { [int]$_.Matches[0].Groups[1].Value -lt 14 })) {
            throw "Invalid ELF load alignment for $name. Use NDK r28 or later."
        }
        $symbols = Invoke-Tool $readelf @('--wide', '--dyn-syms', $binary)
        if (-not ($symbols -match '\bANativeActivity_onCreate$')) { throw "Missing NativeActivity entry point for $name." }
        $built[$name] = $binary
    }

    $apk = [IO.Compression.ZipFile]::Open($unsigned, [IO.Compression.ZipArchiveMode]::Update)
    try {
        foreach ($name in $built.Keys | Sort-Object) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($apk, $built[$name], "lib/$name/$library", [IO.Compression.CompressionLevel]::NoCompression)
        }
    } finally {
        $apk.Dispose()
    }
    Invoke-Tool $zipalign @('-P', '16', '-f', '4', $unsigned, $aligned)
    Invoke-Tool $apksigner (@('sign') + $signing + @('--out', $signed, $aligned))
    Invoke-Tool $zipalign @('-c', '-P', '16', '4', $signed)
    $verification = Invoke-Tool $apksigner @('verify', '--print-certs', $signed)
    $verification
    $signers = @(Read-Signers $verification)
    if ($baselineSigners -and (Compare-Object $baselineSigners $signers)) {
        throw 'This APK cannot update the baseline because the app signing certificates differ.'
    }
    $badging = Invoke-Tool $aapt @('dump', 'badging', $signed)
    $builtPackage = Read-PackageMetadata $badging
    if ($builtPackage.Package -ne $packageName -or $builtPackage.Code -ne $VersionCode -or $builtPackage.Version -ne $version) {
        throw 'The signed APK package or version does not match the requested build.'
    }
    if (-not ($badging -match '^launchable-activity:') -or -not ($badging -match '^leanback-launchable-activity:')) {
        throw 'The APK must contain both phone and TV launcher entries.'
    }
    $badging | Select-String '^(package|sdkVersion|targetSdkVersion|native-code|launchable-activity|leanback-launchable-activity):'
    Copy-Item -LiteralPath $signed -Destination $OutputFile -Force
    Get-FileHash -Algorithm SHA256 -LiteralPath $OutputFile
} finally {
    foreach ($name in $previous.Keys) { [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process') }
    $resolvedStage = (Resolve-Path -LiteralPath $stage -ErrorAction SilentlyContinue).Path
    if ($resolvedStage -and (Split-Path -Parent $resolvedStage) -eq $tempRoot -and (Split-Path -Leaf $resolvedStage) -match '^mygo-rust-android-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $resolvedStage -Recurse -Force
    }
}
