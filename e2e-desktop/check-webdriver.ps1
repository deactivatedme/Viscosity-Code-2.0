$ErrorActionPreference = 'Stop'
cargo install tauri-driver --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo build -p vc-platform --bin edge-driver-log
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
# edge-driver.ps1 uses exit when it reuses the installed driver.
$environmentFile = Join-Path $env:RUNNER_TEMP 'vc-smoke-edge.env'
if (Test-Path $environmentFile) { Remove-Item -LiteralPath $environmentFile }
$env:GITHUB_ENV = $environmentFile
try {
  & pwsh -NoProfile -File e2e-desktop/edge-driver.ps1
  if (Test-Path $environmentFile) {
    foreach ($line in Get-Content -LiteralPath $environmentFile) {
      if ($line -match '^(VC_WEBVIEW2_VERSION|VC_EDGE_DRIVER)=(.*)$') {
        [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2])
      }
    }
  }
  node e2e-desktop/ui-smoke.mjs
  exit $LASTEXITCODE
} finally {
  if (Test-Path $environmentFile) { Remove-Item -LiteralPath $environmentFile }
}
