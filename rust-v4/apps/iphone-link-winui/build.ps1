<#
.SYNOPSIS
  Builds iPhone Link's WinUI 3 app: the Rust engine DLL, then the C# app,
  into a folder that runs as is.

.EXAMPLE
  ./build.ps1                      # x64, Release
  ./build.ps1 -Platform ARM64
  ./build.ps1 -Zip                 # also dist/iPhone-Link-WinUI-<platform>-v<version>.zip

.NOTES
  Needs Rust (rustup), the .NET 10 SDK and Visual Studio's C++ build tools.
  The output is bin/publish/<platform>: iPhoneLink.exe, the engine,
  zlaac.dll and playfair.dll (AirPlay sound), and web/ (the MCP and
  Shortcuts pages).
#>
param(
    [ValidateSet('x64', 'ARM64')] [string] $Platform = 'x64',
    [ValidateSet('Debug', 'Release')] [string] $Configuration = 'Release',
    [switch] $Zip
)

$ErrorActionPreference = 'Stop'
$app = $PSScriptRoot
$rust = (Resolve-Path (Join-Path $app '..\..')).Path
$repo = (Resolve-Path (Join-Path $rust '..')).Path
$triple = if ($Platform -eq 'ARM64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$rid = if ($Platform -eq 'ARM64') { 'win-arm64' } else { 'win-x64' }

Write-Host "Engine ($triple)..."
rustup target add $triple | Out-Null
$cargoArgs = @('build', '--locked', '-p', 'iphone-link-win-core', '--target', $triple, '--manifest-path', (Join-Path $rust 'Cargo.toml'))
if ($Configuration -eq 'Release') { $cargoArgs += '--release' }
cargo @cargoArgs
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

$profileDir = if ($Configuration -eq 'Release') { 'release' } else { 'debug' }
$native = Join-Path $app "native\$Platform"
New-Item -ItemType Directory -Force -Path $native | Out-Null
Copy-Item (Join-Path $rust "target\$triple\$profileDir\iphone_link_win_core.dll") $native -Force
foreach ($dll in 'zlaac.dll', 'playfair.dll') {
    $src = Join-Path $rust "bins\$dll"
    if (Test-Path $src) { Copy-Item $src $native -Force }
}

Write-Host "App ($Platform, $Configuration)..."
$out = Join-Path $app "bin\publish\$Platform"
dotnet publish (Join-Path $app 'IPhoneLink.WinUI.csproj') -c $Configuration -r $rid -p:Platform=$Platform -o $out
if ($LASTEXITCODE -ne 0) { throw 'dotnet publish failed' }

# The engine serves these pages (MCP setup, Shortcuts) from web/ next to the exe.
$web = Join-Path $repo 'handset\web'
if (Test-Path $web) {
    $dest = Join-Path $out 'web'
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    Copy-Item -Recurse $web $dest
}
Copy-Item (Join-Path $repo 'LICENSE') $out -ErrorAction SilentlyContinue

Write-Host "Built $out"

if ($Zip) {
    $version = ([xml](Get-Content (Join-Path $app 'IPhoneLink.WinUI.csproj'))).Project.PropertyGroup.Version | Select-Object -First 1
    $dist = Join-Path $repo 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $zipPath = Join-Path $dist "iPhone-Link-WinUI-$Platform-v$version.zip"
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zipPath
    Write-Host "Zipped $zipPath"
}
