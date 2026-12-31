# One-click build + publish.
#   Source stays in this repo; the runnable program goes to C:\Toolx\FeishuTauriApp.
# Usage:
#   .\publish.ps1                      build release and publish
#   .\publish.ps1 -OutDir D:\FeishuApp custom output directory
#   .\publish.ps1 -SkipBuild           publish the existing binary without rebuilding

param(
    [string]$OutDir = 'C:\Toolx\FeishuTauriApp',
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

# Stop a running instance first, otherwise the exe is locked.
# Its event-listener children (lark-cli) exit on their own once stdin closes.
Get-Process feishu-tauri -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 600

Push-Location $PSScriptRoot
try {
    if (-not $SkipBuild) {
        cargo build --release --offline
        if ($LASTEXITCODE -ne 0) { throw ("build failed, exit " + $LASTEXITCODE) }
    }

    $srcDir = Join-Path $PSScriptRoot 'target\x86_64-pc-windows-gnu\release'
    $src = Join-Path $srcDir 'feishu-tauri.exe'
    if (-not (Test-Path $src)) { throw ("missing binary: " + $src) }

    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $dst = Join-Path $OutDir 'FeishuTauri.exe'
    Copy-Item $src $dst -Force
    # tauri 依赖的 WebView2Loader.dll 必须随 exe 一起发布，缺了会在启动时报
    # "error while loading shared libraries: WebView2Loader.dll"
    Copy-Item (Join-Path $srcDir 'WebView2Loader.dll') (Join-Path $OutDir 'WebView2Loader.dll') -Force
    Copy-Item (Join-Path $PSScriptRoot 'readme.md') (Join-Path $OutDir 'readme.md') -Force

    $size = [math]::Round((Get-Item $dst).Length / 1MB, 2)
    Write-Output ("PUBLISH OK -> " + $OutDir + "  (FeishuTauri.exe " + $size + " MB)")
}
finally {
    Pop-Location
}
