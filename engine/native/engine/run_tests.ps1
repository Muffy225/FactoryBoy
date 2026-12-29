# Compiles and runs the native C++ transition engine tests.
# Works from any working directory; outputs go to the gitignored build/ folder.
$ErrorActionPreference = "Stop"

$sourceDir = $PSScriptRoot
$buildDir = Join-Path $sourceDir "build"
$exePath = Join-Path $buildDir "engine_test.exe"

$gxx = Get-Command "g++" -ErrorAction SilentlyContinue
if ($null -eq $gxx) {
    $fallback = "C:\msys64\ucrt64\bin\g++.exe"
    if (Test-Path -LiteralPath $fallback) {
        $env:Path = "C:\msys64\ucrt64\bin;" + $env:Path
        $gxx = Get-Command "g++" -ErrorAction SilentlyContinue
    }
}
if ($null -eq $gxx) {
    Write-Error "g++ was not found on PATH (expected C:\msys64\ucrt64\bin\g++.exe)."
    exit 1
}

New-Item -ItemType Directory -Force -Path $buildDir | Out-Null

$compiler = $gxx.Source
$compileArgs = @(
    "-std=c++20",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-fno-exceptions",
    "-fno-rtti",
    "-I", $sourceDir,
    (Join-Path $sourceDir "engine.cpp"),
    (Join-Path $sourceDir "engine_test.cpp"),
    "-o", $exePath
)

Write-Host "Compiling native engine tests with $compiler"
& $compiler @compileArgs
if ($LASTEXITCODE -ne 0) {
    Write-Host "Native engine test compile failed with exit code $LASTEXITCODE"
    exit $LASTEXITCODE
}

Write-Host "Running $exePath"
& $exePath
$testExit = $LASTEXITCODE
if ($testExit -ne 0) {
    Write-Host "Native engine tests failed with exit code $testExit"
    exit $testExit
}

Write-Host "Native engine tests passed."
exit 0
