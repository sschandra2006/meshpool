param(
    [switch]$UseDebugBins
)
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Stage = Join-Path $PSScriptRoot "_stage"
$OutDir = Join-Path $Root "dist-installer"
$PayloadZip = Join-Path $PSScriptRoot "payload.zip"
$SetupExe = Join-Path $OutDir "MeshPool-Setup.exe"

$Csc = Get-ChildItem "C:\Windows\Microsoft.NET\Framework64\v4.*\csc.exe" | Select-Object -Last 1 -ExpandProperty FullName
if (-not $Csc) { throw "Could not find .NET Framework 4 csc.exe" }

Write-Host "[1/6] Generating custom MeshPool icon..." -ForegroundColor Cyan
$IconPath = Join-Path $PSScriptRoot "meshpool.ico"
python (Join-Path $PSScriptRoot "gen_icon.py")
$IconArg = if (Test-Path $IconPath) { "/win32icon:$IconPath" } else { "" }

Write-Host "[2/6] Building Dashboard UI (apps/desktop)..." -ForegroundColor Cyan
Push-Location (Join-Path $Root "apps\desktop")
npm run build
Pop-Location

$BinDir = if ($UseDebugBins) { Join-Path $Root "target\debug" } else { Join-Path $Root "target\release" }
if (-not (Test-Path (Join-Path $BinDir "mesh-agent.exe"))) {
    throw "Missing binaries in $BinDir. Run 'cargo build --release --bins' first (or pass -UseDebugBins)."
}

Write-Host "[3/6] Staging payload from $BinDir..." -ForegroundColor Cyan
if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
New-Item -ItemType Directory -Path $Stage | Out-Null
New-Item -ItemType Directory -Path (Join-Path $Stage "web") | Out-Null
New-Item -ItemType Directory -Path (Join-Path $Stage "docs") | Out-Null

Copy-Item (Join-Path $BinDir "mesh-agent.exe") $Stage
Copy-Item (Join-Path $BinDir "mesh-coordinator.exe") $Stage
Copy-Item (Join-Path $Root "apps\desktop\dist\*") (Join-Path $Stage "web") -Recurse
Copy-Item (Join-Path $Root "docs\MANUAL.md") (Join-Path $Stage "docs")
Copy-Item (Join-Path $Root "docs\lab-admin-guide.md") (Join-Path $Stage "docs")

Write-Host "[4/6] Compiling MeshPool-Launcher.exe (System Tray + Built-in Web Server)..." -ForegroundColor Cyan
$LauncherOut = Join-Path $Stage "MeshPool-Launcher.exe"
$LauncherArgs = @("/nologo", "/target:winexe", "/optimize+", "/out:$LauncherOut",
    "/r:System.Windows.Forms.dll", "/r:System.Drawing.dll", "/r:System.Net.Http.dll", "/r:System.Web.Extensions.dll")
if ($IconArg) { $LauncherArgs += $IconArg }
$LauncherArgs += (Join-Path $PSScriptRoot "Launcher.cs")
& $Csc @LauncherArgs
if ($LASTEXITCODE -ne 0) { throw "Launcher compilation failed" }

Write-Host "[5/6] Packing self-contained payload.zip..." -ForegroundColor Cyan
if (Test-Path $PayloadZip) { Remove-Item $PayloadZip -Force }
Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $PayloadZip -CompressionLevel Optimal

Write-Host "[6/6] Compiling single-file MeshPool-Setup.exe..." -ForegroundColor Cyan
if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }
$SetupArgs = @("/nologo", "/target:winexe", "/optimize+", "/out:$SetupExe",
    "/r:System.Windows.Forms.dll", "/r:System.Drawing.dll", "/r:System.IO.Compression.dll",
    "/r:System.IO.Compression.FileSystem.dll", "/r:System.Web.Extensions.dll",
    "/resource:$PayloadZip,MeshPool.payload.zip")
if ($IconArg) { $SetupArgs += $IconArg }
$SetupArgs += (Join-Path $PSScriptRoot "SetupWizard.cs")
& $Csc @SetupArgs
if ($LASTEXITCODE -ne 0) { throw "SetupWizard compilation failed" }

Remove-Item $Stage -Recurse -Force
Remove-Item $PayloadZip -Force

$SizeMB = [math]::Round((Get-Item $SetupExe).Length / 1MB, 2)
Write-Host "`nSUCCESS! Single-file Windows installer built:" -ForegroundColor Green
Write-Host "  $SetupExe ($SizeMB MB)" -ForegroundColor Yellow
