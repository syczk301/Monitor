param(
    [Parameter(Mandatory)][string]$FFmpeg,
    [switch]$Desktop # Accepted for compatibility. Both roles now use the desktop build.
)
$ErrorActionPreference = 'Stop'
$codec = (Resolve-Path -LiteralPath $FFmpeg).Path
Push-Location (Join-Path $PSScriptRoot '..')
try {
    & cargo build -p monitor-app -p monitor-ai --release --locked --features desktop
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    $out = "target/rust-gpui-layout"
    New-Item -ItemType Directory -Path $out -Force | Out-Null
    Copy-Item -LiteralPath 'target/release/CameraMonitor.exe' -Destination $out
    Copy-Item -LiteralPath $codec -Destination "$out/ffmpeg.exe"
    Copy-Item -LiteralPath 'scripts/H264-README.txt' -Destination "$out/README.txt"
    Copy-Item -LiteralPath 'assets/lucide/LICENSE' -Destination "$out/Lucide-LICENSE.txt"
    $files = @("$out/CameraMonitor.exe", "$out/ffmpeg.exe", "$out/README.txt", "$out/Lucide-LICENSE.txt")
    $files += & "$PSScriptRoot/Stage-AI.ps1" -OutputDirectory $out
    Get-FileHash -LiteralPath $files | ForEach-Object {
        "$($_.Hash)  $([IO.Path]::GetFileName($_.Path))"
    } | Set-Content "$out/SHA256SUMS.txt" -Encoding ascii
    Compress-Archive -LiteralPath ($files + "$out/SHA256SUMS.txt") -DestinationPath "target/CameraMonitor-Rust-GPUI-Layout.zip" -Force
} finally {
    Pop-Location
}
