# Installe Kaze sous Windows, sans droits administrateur.
#   .\install.ps1             installe ou met à jour
#   .\install.ps1 -Uninstall  désinstalle (les données sont conservées)
param([switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$asset = 'kaze-windows-x86_64.zip'
$url = 'https://github.com/Fischer86/ai-pet/releases/latest/download'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Kaze'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Kaze.lnk'

Get-Process ai-pet -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -like "$dir*" } | Stop-Process
Start-Sleep -Milliseconds 500

if ($Uninstall) {
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $shortcut -Force -ErrorAction SilentlyContinue
    Write-Host 'Kaze est désinstallé. Tes données sont conservées.'
    return
}

$tmp = Join-Path $env:TEMP "kaze-$PID"
New-Item $tmp -ItemType Directory -Force | Out-Null
try {
    Write-Host 'Téléchargement de Kaze...'
    Invoke-WebRequest "$url/$asset" -OutFile "$tmp\$asset" -UseBasicParsing
    Invoke-WebRequest "$url/SHA256SUMS" -OutFile "$tmp\SHA256SUMS" -UseBasicParsing
    $line = Get-Content "$tmp\SHA256SUMS" | Where-Object { $_ -match [regex]::Escape($asset) }
    $actual = (Get-FileHash "$tmp\$asset" -Algorithm SHA256).Hash
    if (-not $line -or ($line -split '\s+')[0] -ne $actual) { throw 'Archive corrompue, réessaie.' }
    New-Item $dir -ItemType Directory -Force | Out-Null
    Expand-Archive "$tmp\$asset" $dir -Force

    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = Join-Path $dir 'ai-pet.exe'
    $link.Save()
    Write-Host 'Installé. Lance Kaze depuis le menu Démarrer.'
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
