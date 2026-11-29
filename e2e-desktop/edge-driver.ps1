$ErrorActionPreference = 'Stop'
$installations = @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:LOCALAPPDATA) |
  Where-Object { $_ } |
  ForEach-Object {
    Get-ChildItem (Join-Path $_ 'Microsoft\EdgeWebView\Application') -Directory -ErrorAction SilentlyContinue
  } |
  Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' -and (Test-Path (Join-Path $_.FullName 'msedgewebview2.exe')) } |
  Sort-Object { [version]$_.Name } -Descending
if (-not $installations) { throw 'Installed WebView2 Runtime could not be located' }
$version = @($installations)[0].Name
"VC_WEBVIEW2_VERSION=$version" >> $env:GITHUB_ENV
$existing = if ($env:EDGEWEBDRIVER) { Join-Path $env:EDGEWEBDRIVER 'msedgedriver.exe' }
$build = $version.Substring(0, $version.LastIndexOf('.'))
if ($existing -and (Test-Path $existing) -and ((& $existing --version | Out-String) -match ([regex]::Escape("$build.")))) {
  "VC_EDGE_DRIVER=$existing" >> $env:GITHUB_ENV
  exit 0
}
$archive = Join-Path $env:RUNNER_TEMP 'vc-edgedriver.zip'
$directory = Join-Path $env:RUNNER_TEMP 'vc-edgedriver'
Invoke-WebRequest "https://msedgedriver.microsoft.com/$version/edgedriver_win64.zip" -OutFile $archive
Expand-Archive $archive -DestinationPath $directory -Force
$driver = Join-Path $directory 'msedgedriver.exe'
if (-not ((& $driver --version | Out-String) -match ([regex]::Escape("$build.")))) { throw "Driver build does not match WebView2 $version" }
"VC_EDGE_DRIVER=$driver" >> $env:GITHUB_ENV
