param(
    [string]$Version = "0.1.0",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if (-not $SkipBuild) {
        $CargoArgs = @()
        cargo --version *> $null
        if ($LASTEXITCODE -ne 0) {
            $CargoArgs = @("+stable")
        }
        Write-Host "[1/4] Running workspace tests..."
        & cargo @CargoArgs test --workspace
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }

        Write-Host "[2/4] Building release binaries..."
        & cargo @CargoArgs build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    }

    $Tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
    $BundleName = "GameAuth-$Tag-windows-x64"
    $DistRoot = Join-Path $RepoRoot "dist"
    $StageDir = Join-Path $DistRoot $BundleName
    $ZipPath = Join-Path $DistRoot "$BundleName.zip"
    $ShaPath = Join-Path $DistRoot "SHA256SUMS.txt"

    Write-Host "[3/4] Staging release bundle at $StageDir..."
    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

    $Files = @(
        @{ Src = "target\release\gameauth.exe"; Dst = "gameauth.exe" },
        @{ Src = "target\release\gameauthw.exe"; Dst = "gameauthw.exe" },
        @{ Src = "scripts\GameAuth-Setup.cmd"; Dst = "GameAuth-Setup.cmd" },
        @{ Src = "scripts\GameAuth-Restore-Uninstall.cmd"; Dst = "GameAuth-Restore-Uninstall.cmd" },
        @{ Src = "README.md"; Dst = "README.md" },
        @{ Src = "LICENSE"; Dst = "LICENSE" }
    )

    foreach ($f in $Files) {
        $srcPath = Join-Path $RepoRoot $f.Src
        if (-not (Test-Path $srcPath)) {
            throw "Missing required release file: $srcPath"
        }
        Copy-Item -Path $srcPath -Destination (Join-Path $StageDir $f.Dst) -Force
    }

    Write-Host "[4/4] Creating ZIP archive & SHA-256 checksums..."
    Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal

    $HashLines = @()
    foreach ($item in @($ZipPath, (Join-Path $StageDir "gameauth.exe"), (Join-Path $StageDir "gameauthw.exe"))) {
        $h = (Get-FileHash -Algorithm SHA256 -Path $item).Hash.ToLowerInvariant()
        $name = Split-Path -Leaf $item
        $HashLines += "$h  $name"
    }
    Set-Content -Path $ShaPath -Value $HashLines -Encoding Ascii

    Write-Host ""
    Write-Host "Release package ready:"
    Write-Host "  ZIP  : $ZipPath"
    Write-Host "  SHA  : $ShaPath"
} finally {
    Pop-Location
}
