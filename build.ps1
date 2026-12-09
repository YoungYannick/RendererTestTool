$ErrorActionPreference = 'Stop'

$root = if ($PSScriptRoot) { $PSScriptRoot } else { (Get-Location).Path }
Set-Location $root

$distDir = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

# UPX 打包暂时停用
# $upx = Get-Command upx -CommandType Application -ErrorAction SilentlyContinue

function New-RendererZip([string]$exePath, [string]$zipPath) {
    Compress-Archive -LiteralPath $exePath -DestinationPath $zipPath -Force
    Write-Host "    输出 $zipPath" -ForegroundColor Green
}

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

        $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion
        if ([string]::IsNullOrWhiteSpace($version) -or $version.IndexOfAny([IO.Path]::GetInvalidFileNameChars()) -ge 0) {
            throw "无法用 exe 产品版本生成 ZIP 文件名：'$version'"
        }
        $package = "RendererTestTool-$arch-$($cfg.Name)"
        New-RendererZip $exe (Join-Path $distDir "$package-$version.zip")

        <#
        $upxZip = Join-Path $distDir "$package-upx-$version.zip"
        # An optional package from a previous build must not pass release validation.
        if (Test-Path -LiteralPath $upxZip -PathType Leaf) {
            Remove-Item -LiteralPath $upxZip
        }
        if (-not $upx) {
            Write-Host "    未检测到 upx，跳过压缩" -ForegroundColor DarkYellow
            continue
        }

        $upxDir = Join-Path $targetDir 'upx'
        New-Item -ItemType Directory -Force -Path $upxDir | Out-Null
        $packedExe = Join-Path $upxDir 'RendererTestTool.exe'
        Copy-Item -LiteralPath $exe -Destination $packedExe -Force
        try {
            & $upx.Source --best --force $packedExe
            if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $packedExe -PathType Leaf)) {
                Write-Warning "UPX 未生成可打包的程序，跳过 $upxZip"
                continue
            }
            New-RendererZip $packedExe $upxZip
        } finally {
            Remove-Item -LiteralPath $packedExe -ErrorAction SilentlyContinue
        }
        #>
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
