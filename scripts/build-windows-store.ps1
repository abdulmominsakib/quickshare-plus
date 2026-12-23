param(
    [string]$PackageName = "momin.pro.QuickShare",
    [string]$Publisher = "CN=B975B7B4-D142-41C3-A27E-FDBE33D042D9",
    [string]$PublisherDisplayName = "momin.pro",
    [string]$OutputDir = "release",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Set-Location $RepoRoot

function Find-WinSdkTool([string]$ToolName) {
    $cmd = Get-Command $ToolName -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kitsRoot = "C:\Program Files (x86)\Windows Kits\10\bin"
    if (Test-Path $kitsRoot) {
        $versions = Get-ChildItem $kitsRoot -Directory | Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } | Sort-Object Name -Descending
        foreach ($v in $versions) {
            $candidate = Join-Path $v.FullName "x64\$ToolName"
            if (Test-Path $candidate) { return $candidate }
        }
    }
    throw "Could not locate $ToolName in PATH or Windows 10/11 SDK."
}

function Resize-IconPng([string]$SourcePng, [string]$DestPng, [int]$Width, [int]$Height) {
    $src = [System.Drawing.Image]::FromFile($SourcePng)
    try {
        $bmp = New-Object System.Drawing.Bitmap($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try {
                $g.Clear([System.Drawing.Color]::Transparent)
                $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
                $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
                $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality

                $scale = [Math]::Min($Width / $src.Width, $Height / $src.Height)
                $drawW = [int][Math]::Round($src.Width * $scale)
                $drawH = [int][Math]::Round($src.Height * $scale)
                $drawX = [int][Math]::Floor(($Width - $drawW) / 2)
                $drawY = [int][Math]::Floor(($Height - $drawH) / 2)
                $g.DrawImage($src, $drawX, $drawY, $drawW, $drawH)
            } finally {
                $g.Dispose()
            }
            $bmp.Save($DestPng, [System.Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $bmp.Dispose()
        }
    } finally {
        $src.Dispose()
    }
}

$conf = Get-Content (Join-Path $RepoRoot "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
$semver = $conf.version
$msixVersion = if ($semver -match '^\d+\.\d+\.\d+$') { "$semver.0" } else { $semver }

if (-not $SkipBuild) {
    Write-Host "Building QuickShare+ release binary..."
    pnpm tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) { throw "tauri build failed with exit code $LASTEXITCODE" }
}

$exePath = Join-Path $RepoRoot "target\release\quickshare-plus.exe"
if (-not (Test-Path $exePath)) {
    $exePath = Join-Path $RepoRoot "src-tauri\target\release\quickshare-plus.exe"
}
if (-not (Test-Path $exePath)) {
    throw "Release binary not found at target\release\quickshare-plus.exe"
}
$exeName = Split-Path $exePath -Leaf

$makeAppx = Find-WinSdkTool "makeappx.exe"
$makePri = Find-WinSdkTool "makepri.exe"

Add-Type -AssemblyName System.Drawing

$stageDir = Join-Path $RepoRoot "target\release\msix-stage"
if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
$assetsDir = Join-Path $stageDir "Assets"
$soundsDir = Join-Path $stageDir "sounds"
New-Item -ItemType Directory -Path $assetsDir -Force | Out-Null
New-Item -ItemType Directory -Path $soundsDir -Force | Out-Null

# Copy executable and bundled sound resources
Copy-Item $exePath (Join-Path $stageDir $exeName) -Force
Copy-Item (Join-Path $RepoRoot "target\release\quickshare_plus_menu.dll") $stageDir -Force
Copy-Item (Join-Path $RepoRoot "src-tauri\sounds\*.wav") $soundsDir -Force

# Render Microsoft Store visual assets from the 1024x1024 master PNG
$masterIcon = Join-Path $RepoRoot "src-tauri\icons\icon.png"
$assetSpecs = @(
    @{ Name = "StoreLogo.scale-100.png"; W = 50; H = 50 },
    @{ Name = "StoreLogo.scale-125.png"; W = 63; H = 63 },
    @{ Name = "StoreLogo.scale-150.png"; W = 75; H = 75 },
    @{ Name = "StoreLogo.scale-200.png"; W = 100; H = 100 },
    @{ Name = "Square44x44Logo.scale-100.png"; W = 44; H = 44 },
    @{ Name = "Square44x44Logo.scale-125.png"; W = 55; H = 55 },
    @{ Name = "Square44x44Logo.scale-150.png"; W = 66; H = 66 },
    @{ Name = "Square44x44Logo.scale-200.png"; W = 88; H = 88 },
    @{ Name = "Square44x44Logo.targetsize-24_altform-unplated.png"; W = 24; H = 24 },
    @{ Name = "Square44x44Logo.targetsize-48_altform-unplated.png"; W = 48; H = 48 },
    @{ Name = "Square44x44Logo.targetsize-256_altform-unplated.png"; W = 256; H = 256 },
    @{ Name = "Square71x71Logo.scale-100.png"; W = 71; H = 71 },
    @{ Name = "Square71x71Logo.scale-200.png"; W = 142; H = 142 },
    @{ Name = "Square150x150Logo.scale-100.png"; W = 150; H = 150 },
    @{ Name = "Square150x150Logo.scale-125.png"; W = 188; H = 188 },
    @{ Name = "Square150x150Logo.scale-150.png"; W = 225; H = 225 },
    @{ Name = "Square150x150Logo.scale-200.png"; W = 300; H = 300 },
    @{ Name = "Wide310x150Logo.scale-100.png"; W = 310; H = 150 },
    @{ Name = "Wide310x150Logo.scale-200.png"; W = 620; H = 300 },
    @{ Name = "Square310x310Logo.scale-100.png"; W = 310; H = 310 },
    @{ Name = "Square310x310Logo.scale-200.png"; W = 620; H = 620 }
)
foreach ($spec in $assetSpecs) {
    Resize-IconPng $masterIcon (Join-Path $assetsDir $spec.Name) $spec.W $spec.H
}

# Render AppxManifest.xml
$manifestTemplate = Get-Content (Join-Path $RepoRoot "src-tauri\windows\AppxManifest.xml") -Raw
$manifest = $manifestTemplate `
    -replace "__PACKAGE_NAME__", $PackageName `
    -replace "__PUBLISHER__", $Publisher `
    -replace "__PUBLISHER_DISPLAY_NAME__", $PublisherDisplayName `
    -replace "__VERSION__", $msixVersion `
    -replace "__EXECUTABLE__", $exeName
$manifestPath = Join-Path $stageDir "AppxManifest.xml"
[System.IO.File]::WriteAllText($manifestPath, $manifest, (New-Object System.Text.UTF8Encoding($false)))

# Generate a single unified resources.pri (disable autoResourcePackage splitting for single-MSIX Store submission)
$priConfigPath = Join-Path $RepoRoot "target\release\priconfig.xml"
& $makePri createconfig /cf $priConfigPath /dq en-US /pv 10.0.0 /o
if ($LASTEXITCODE -ne 0) { throw "makepri createconfig failed with exit code $LASTEXITCODE" }

[xml]$priXml = Get-Content $priConfigPath -Raw
$pkgNode = $priXml.SelectSingleNode("//packaging")
if ($pkgNode -and $pkgNode.ParentNode) {
    $null = $pkgNode.ParentNode.RemoveChild($pkgNode)
}
$priXml.Save($priConfigPath)

& $makePri new /pr $stageDir /cf $priConfigPath /mn $manifestPath /of (Join-Path $stageDir "resources.pri") /o
if ($LASTEXITCODE -ne 0) { throw "makepri new failed with exit code $LASTEXITCODE" }

# Pack unsigned Microsoft Store MSIX (Partner Center re-signs upon Store submission)
$outFull = if ([System.IO.Path]::IsPathRooted($OutputDir)) { $OutputDir } else { Join-Path $RepoRoot $OutputDir }
New-Item -ItemType Directory -Path $outFull -Force | Out-Null
$msixPath = Join-Path $outFull "QuickShare+_${semver}_x64_store.msix"
if (Test-Path $msixPath) { Remove-Item $msixPath -Force }

& $makeAppx pack /d $stageDir /p $msixPath /o
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed with exit code $LASTEXITCODE" }

Write-Host "Built Microsoft Store package: $msixPath"
