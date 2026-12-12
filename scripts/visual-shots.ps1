# Renders the visual-comparison screens of `--mock` to PNG (software renderer,
# no account, no network). Usage:
#   scripts\visual-shots.ps1 -Exe path\to\ferrocord.exe -Out shots\before
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Out = "shots",
    [string[]]$Screens = @("visual", "visual-few", "visual-dm")
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force $Out | Out-Null
$env:ICED_BACKEND = "tiny-skia"
foreach ($s in $Screens) {
    $png = Join-Path $Out "$s.png"
    & $Exe --mock --screenshot $s $png
    Write-Host "$s -> $png"
}
