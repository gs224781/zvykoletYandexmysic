$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$AndroidDir = Join-Path $Root "android"
$JniLibs = Join-Path $AndroidDir "app\src\main\jniLibs"
$JdkHome = "C:\Users\admin\AppData\Local\Programs\jdk-17-openstation"
$AndroidSdk = "C:\Users\admin\AppData\Local\Android\Sdk"
$GradleBat = "C:\Users\admin\.gradle\wrapper\dists\gradle-8.9-bin\90cnw93cvbtalezasaz0blq0a\gradle-8.9\bin\gradle.bat"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$JdkHome\bin;$env:PATH"
$env:JAVA_HOME = $JdkHome
$env:ANDROID_HOME = $AndroidSdk
$env:ANDROID_SDK_ROOT = $AndroidSdk

Push-Location $Root
try {
    Write-Host "=== 1. Compiling Rust Native Core for arm64-v8a ===" -ForegroundColor Cyan
    cargo build --release -p ym-android --target aarch64-linux-android

    Write-Host "=== 2. Compiling Rust Native Core for armeabi-v7a ===" -ForegroundColor Cyan
    cargo build --release -p ym-android --target armv7-linux-androideabi

    New-Item -ItemType Directory -Force -Path (Join-Path $JniLibs "arm64-v8a") | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $JniLibs "armeabi-v7a") | Out-Null

    Copy-Item -Force (Join-Path $Root "target\aarch64-linux-android\release\libym_liquid.so") (Join-Path $JniLibs "arm64-v8a\libym_liquid.so")
    Copy-Item -Force (Join-Path $Root "target\armv7-linux-androideabi\release\libym_liquid.so") (Join-Path $JniLibs "armeabi-v7a\libym_liquid.so")

    $Keystore = Join-Path $AndroidDir "ym-olegu621.keystore"
    if (-not (Test-Path $Keystore)) {
        Write-Host "=== 3. Generating Release Signing Keystore ===" -ForegroundColor Cyan
        & "$JdkHome\bin\keytool.exe" -genkeypair -v -keystore $Keystore -storetype PKCS12 `
            -keyalg RSA -keysize 2048 -validity 10000 -alias ymrust `
            -storepass olegu621ym2026 -keypass olegu621ym2026 `
            -dname "CN=Olegu621, OU=YandexMusicRust, O=Olegu621, L=Moscow, S=Moscow, C=RU"
    }

    Write-Host "=== 4. Building Signed Release APK with Gradle ===" -ForegroundColor Cyan
    Push-Location $AndroidDir
    try {
        & $GradleBat clean assembleRelease --no-daemon
    } finally {
        Pop-Location
    }

    $ApkSrc = Join-Path $AndroidDir "app\build\outputs\apk\release\app-release.apk"
    $ApkDst = Join-Path $Root "YandexMusic-Rust-LiquidGlass.apk"
    Copy-Item -Force $ApkSrc $ApkDst
    Write-Host "=== DONE! Signed APK ready at: $ApkDst ===" -ForegroundColor Green
} finally {
    Pop-Location
}
