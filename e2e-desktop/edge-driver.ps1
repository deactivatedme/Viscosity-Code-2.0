$ErrorActionPreference = 'Stop'
$client = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
$keys = @(
  "HKCU:\Software\Microsoft\EdgeUpdate\Clients\$client",
  "HKLM:\Software\WOW6432Node\Microsoft\EdgeUpdate\Clients\$client",
  "HKLM:\Software\Microsoft\EdgeUpdate\Clients\$client"
)
$version = $keys | ForEach-Object {
  (Get-ItemProperty -LiteralPath $_ -Name pv -ErrorAction SilentlyContinue).pv
} | Where-Object { $_ -match '^\d+\.\d+\.\d+\.\d+$' -and $_ -ne '0.0.0.0' } | Select-Object -First 1
if (-not $version) {
  $versions = @($env:LOCALAPPDATA, ${env:ProgramFiles(x86)}, $env:ProgramFiles) |
    Where-Object { $_ } |
    ForEach-Object {
      Get-ChildItem (Join-Path $_ 'Microsoft\EdgeWebView\Application') -Directory -ErrorAction SilentlyContinue |
        ForEach-Object {
          $exe = Join-Path $_.FullName 'msedgewebview2.exe'
          if (Test-Path -LiteralPath $exe -PathType Leaf) {
            (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
          }
        }
    } | Where-Object { $_ -match '^\d+\.\d+\.\d+\.\d+$' -and $_ -ne '0.0.0.0' }
  $version = $versions | Sort-Object { [version]$_ } -Descending | Select-Object -First 1
}
if (-not $version) { throw 'Installed WebView2 Runtime version could not be determined' }
"VC_WEBVIEW2_VERSION=$version" >> $env:GITHUB_ENV
$existing = if ($env:EDGEWEBDRIVER) { Join-Path $env:EDGEWEBDRIVER 'msedgedriver.exe' }
$build = $version.Substring(0, $version.LastIndexOf('.'))
$pattern = "(?m)^(?:Microsoft Edge WebDriver|MSEdgeDriver) " + [regex]::Escape("$build.") + "\d+\b"
if ($existing -and (Test-Path $existing) -and ((& $existing --version | Out-String) -match $pattern)) {
  "VC_EDGE_DRIVER=$existing" >> $env:GITHUB_ENV
  exit 0
}
$archive = Join-Path $env:RUNNER_TEMP 'vc-edgedriver.zip'
$directory = Join-Path $env:RUNNER_TEMP 'vc-edgedriver'
Invoke-WebRequest "https://msedgedriver.microsoft.com/$version/edgedriver_win64.zip" -OutFile $archive
Expand-Archive $archive -DestinationPath $directory -Force
$driver = Join-Path $directory 'msedgedriver.exe'
if (-not ((& $driver --version | Out-String) -match $pattern)) { throw "Driver build does not match WebView2 $version" }
"VC_EDGE_DRIVER=$driver" >> $env:GITHUB_ENV
