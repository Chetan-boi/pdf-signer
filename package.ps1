# Build a standalone Windows distribution with PDFium next to the executable.
#
#   .\package.ps1                                   # x64 (default)
#   .\package.ps1 -Target aarch64-pc-windows-msvc   # ARM64
#
# Output (in dist\):
#   PDF-Signer-<version>-windows-<arch>\PDF Signer.exe   GUI application
#   PDF-Signer-<version>-windows-<arch>\pdf-signer.exe   command-line tool
#   PDF-Signer-<version>-windows-<arch>\pdfium.dll       PDFium, loaded from the exe directory
#   PDF-Signer-<version>-windows-<arch>.zip              the folder above, zipped

[CmdletBinding()]
param(
    [string]$Target = "x86_64-pc-windows-msvc",
    [string]$PdfiumVersion = $(if ($env:PDFIUM_VERSION) { $env:PDFIUM_VERSION } else { "8125" })
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
Set-Location $PSScriptRoot

$version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$arch = if ($Target -like "aarch64*") { "arm64" } else { "x64" }
$libDir = Join-Path "libs" "windows-$arch"
$dll = Join-Path $libDir "pdfium.dll"

# 1. PDFium
if (-not (Test-Path $dll) -or -not (Test-Path (Join-Path $libDir "licenses"))) {
    Write-Host "==> Downloading PDFium chromium/$PdfiumVersion (win-$arch)"
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("pdfium-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        $tgz = Join-Path $tmp "pdfium.tgz"
        $url = "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/$PdfiumVersion/pdfium-win-$arch.tgz"
        Invoke-WebRequest -Uri $url -OutFile $tgz -UseBasicParsing
        tar -xzf $tgz -C $tmp
        if ($LASTEXITCODE -ne 0) { throw "failed to extract $tgz" }
        New-Item -ItemType Directory -Force -Path $libDir | Out-Null
        Copy-Item (Join-Path $tmp "bin\pdfium.dll") $dll
        Copy-Item -Recurse (Join-Path $tmp "licenses") (Join-Path $libDir "licenses")
        if (Test-Path (Join-Path $tmp "LICENSE")) { Copy-Item (Join-Path $tmp "LICENSE") (Join-Path $libDir "licenses\pdfium-binaries.txt") }
    }
    finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}
else {
    Write-Host "==> Using $dll"
}

# 2. Build
Write-Host "==> Building release binaries ($Target)"
rustup target add $Target | Out-Null
cargo build --release --locked --target $Target -p signer-gui -p signer-cli
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

# 3. Assemble
$name = "PDF-Signer-$version-windows-$arch"
$out = Join-Path "dist" $name
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force -Path $out | Out-Null

$bin = Join-Path "target" "$Target\release"
Copy-Item (Join-Path $bin "pdf-signer-gui.exe") (Join-Path $out "PDF Signer.exe")
Copy-Item (Join-Path $bin "pdf-signer.exe") (Join-Path $out "pdf-signer.exe")
Copy-Item $dll $out
Copy-Item "LICENSE" (Join-Path $out "LICENSE.txt")
New-Item -ItemType Directory -Force -Path (Join-Path $out "licenses") | Out-Null
Copy-Item -Recurse (Join-Path $libDir "licenses") (Join-Path $out "licenses\pdfium")
# Organisation logos from branding\ (gitignored) make an internal build with
# the logos preinstalled; public builds have none.
$logos = @(Get-ChildItem -Path "branding" -File -ErrorAction SilentlyContinue |
    Where-Object { @(".png", ".jpg", ".jpeg", ".tif", ".tiff") -contains $_.Extension.ToLowerInvariant() })
if ($logos.Count -gt 0) {
    $brandOut = Join-Path $out "branding"
    New-Item -ItemType Directory -Force -Path $brandOut | Out-Null
    $logos | ForEach-Object { Copy-Item $_.FullName $brandOut }
    Write-Host "==> Bundled $($logos.Count) logo(s) from branding\"
}

@"
PDF Signer $version

PDF Signer.exe   Desktop application. Keep pdfium.dll in the same folder.
pdf-signer.exe   Command-line tool: pdf-signer --help

Source code and documentation: https://github.com/Chetan-boi/pdf-signer
"@ | Set-Content -Encoding UTF8 (Join-Path $out "README.txt")

# 4. Smoke test the CLI, then zip
& (Join-Path $out "pdf-signer.exe") --version
if ($LASTEXITCODE -ne 0) { throw "pdf-signer.exe did not run" }

$zip = "$out.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $out "*") -DestinationPath $zip
Write-Host ""
Write-Host "Built $out"
Get-Item $zip | Format-Table Name, Length -AutoSize
