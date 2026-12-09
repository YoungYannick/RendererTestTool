$ErrorActionPreference = 'Stop'

$root = if ($PSScriptRoot) { $PSScriptRoot } else { (Get-Location).Path }
Set-Location $root

$distDir = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$upx = Get-Command upx -ErrorAction SilentlyContinue

$hostTriple = ''
$hostMatch = & rustc -vV 2>$null | Select-String '^host:\s*(\S+)' | Select-Object -First 1
if ($hostMatch) { $hostTriple = $hostMatch.Matches[0].Groups[1].Value }

$arch = 'unknown'
if ($hostTriple -match '^x86_64') { $arch = 'x64' }
elseif ($hostTriple -match '^i686') { $arch = 'x86' }
elseif ($hostTriple -match '^aarch64') { $arch = 'arm64' }

$configs = @(
    [pscustomobject]@{ Name = 'dynamic'; RustFlags = ''; TargetDir = 'target\dynamic' },
    [pscustomobject]@{ Name = 'static';  RustFlags = '-C target-feature=+crt-static'; TargetDir = 'target\static' }
)

$savedRustFlags = $env:RUSTFLAGS
$savedEncodedRustFlags = $env:CARGO_ENCODED_RUSTFLAGS

try {
    foreach ($cfg in $configs) {
        Write-Host "==> 构建 $($cfg.Name) 版本" -ForegroundColor Cyan

        Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
        if ([string]::IsNullOrEmpty($cfg.RustFlags)) {
            Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
        } else {
            $env:RUSTFLAGS = $cfg.RustFlags
        }

        $targetDir = Join-Path $root $cfg.TargetDir
        # build.rs uses the Cargo.toml version unless APP_VERSION overrides it.
        & cargo build --release --target-dir $targetDir
        if ($LASTEXITCODE -ne 0) { throw "cargo build 失败：$($cfg.Name)" }

        $exe = Join-Path $targetDir 'release\RendererTestTool.exe'
        if (-not (Test-Path $exe)) { throw "未找到产物：$exe" }

        $dest = Join-Path $distDir "RendererTestTool-$arch-$($cfg.Name).exe"
        Copy-Item $exe $dest -Force
        Write-Host "    输出 $dest" -ForegroundColor Green

        if ($upx) {
            $upxDest = Join-Path $distDir "RendererTestTool-$arch-$($cfg.Name)-upx.exe"
            Copy-Item $dest $upxDest -Force
            Write-Host "    upx 压缩 -> $upxDest" -ForegroundColor Yellow
            & $upx.Source --best --force $upxDest
            if ($LASTEXITCODE -ne 0) {
                Write-Warning "upx 压缩失败，删除压缩副本：$upxDest"
                Remove-Item $upxDest -ErrorAction SilentlyContinue
            }
        } else {
            Write-Host "    未检测到 upx，跳过压缩" -ForegroundColor DarkYellow
        }
    }
}
finally {
    if ($null -eq $savedEncodedRustFlags) {
        Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_ENCODED_RUSTFLAGS = $savedEncodedRustFlags
    }
    if ($null -eq $savedRustFlags) {
        Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    } else {
        $env:RUSTFLAGS = $savedRustFlags
    }
}

Write-Host "完成，产物在 $distDir" -ForegroundColor Cyan
