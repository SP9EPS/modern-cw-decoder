param(
  [Parameter(Mandatory)][string]$RuntimeDirectory,
  [Parameter(Mandatory)][string]$StandardDirectory,
  [Parameter(Mandatory)][string]$Helper
)

$ErrorActionPreference = 'Stop'
$work = Join-Path (Resolve-Path target).Path ("verify-windows-sdr-" + [guid]::NewGuid())
$full = 'ModernCwDecoder'
$bridge = 'ModernCwDecoder-Bridge-SDR'
$variants = [ordered]@{
  'ModernCwDecoder-With-SDR-Support-windows-x64.zip' = $full
  'ModernCwDecoder-Only-SDR-Bridge-windows-x64.zip' = $bridge
}

function Test-WebBridge([string]$Directory) {
  $origin = 'https://sp9eps.github.io'
  $start = [Diagnostics.ProcessStartInfo]::new("$Directory/cw-cli.exe")
  $start.WorkingDirectory = $Directory
  $start.UseShellExecute = $false
  $start.RedirectStandardOutput = $true
  foreach ($arg in 'bridge', '--sdr', '--port', '0', '--allow-origin', $origin) {
    $start.ArgumentList.Add($arg)
  }
  $process = [Diagnostics.Process]::Start($start)
  try {
    $read = $process.StandardOutput.ReadLineAsync()
    if (-not $read.Wait(10000)) { throw 'The packaged bridge did not start in time' }
    $address = [regex]::Match([string]$read.Result, 'http://127\.0\.0\.1:(\d+)/api/rig/')
    if (-not $address.Success) {
      throw 'The packaged bridge did not report its loopback port'
    }
    $response = Invoke-WebRequest "http://127.0.0.1:$($address.Groups[1].Value)/api/sdr/state" -Headers @{ Origin = $origin } -NoProxy -TimeoutSec 5
    $state = $response.Content | ConvertFrom-Json
    if ($state.name -ne 'Demo' -or $state.rate -ne 96000 -or $response.Headers['Access-Control-Allow-Origin'] -notcontains $origin) {
      throw 'The packaged bridge did not serve the SDR demo to the configured site origin'
    }
    'cw-cli bridge --sdr (demo over loopback HTTP): OK'
  } finally {
    if (-not $process.HasExited) { $process.Kill(); $process.WaitForExit() }
    $process.Dispose()
  }
}

New-Item -ItemType Directory -Path $work | Out-Null
try {
  Copy-Item -LiteralPath $StandardDirectory -Destination "$work/$full" -Recurse
  $bridgeDir = New-Item -ItemType Directory -Path "$work/$bridge"
  foreach ($file in 'cw-cli.exe', 'LICENSE', 'SDR.md') {
    Copy-Item -LiteralPath "$StandardDirectory/$file" -Destination $bridgeDir.FullName
  }
  foreach ($zip in $variants.Keys) {
    $name = $variants[$zip]
    $package = "$work/$name"
    Copy-Item -Path "$RuntimeDirectory/runtime/*" -Destination $package -Recurse
    Copy-Item -LiteralPath $Helper -Destination $package
    Compress-Archive -LiteralPath $package -DestinationPath "$work/$zip"
    $verified = "$work/verify-$name"
    Expand-Archive -LiteralPath "$work/$zip" -DestinationPath $verified
    $unpacked = "$verified/$name"
    if (Get-ChildItem -LiteralPath $unpacked -Recurse -File | Where-Object { $_.Name -match '^sdrplay_api|^SDRplay_RSP_API-' }) {
      throw "${zip}: the proprietary SDRplay API must stay out of the archive"
    }
    $util = "$unpacked/SoapySDRUtil.exe"
    Copy-Item -LiteralPath "$RuntimeDirectory/SoapySDRUtil.exe" -Destination $util
    $oldPath = $env:PATH
    $oldRoot = $env:SOAPY_SDR_ROOT
    $oldPlugins = $env:SOAPY_SDR_PLUGIN_PATH
    try {
      $env:PATH = "$env:SystemRoot/System32;$env:SystemRoot"
      $env:SOAPY_SDR_ROOT = "$unpacked/sdr-runtime"
      Remove-Item Env:SOAPY_SDR_PLUGIN_PATH -ErrorAction SilentlyContinue
      $version = & "$unpacked/cw-sdr-soapy.exe" --version
      if ($LASTEXITCODE -ne 0 -or ($version -join "`n") -notmatch 'with SoapySDR') { throw "${zip}: the SDR helper could not start" }
      $sdrReport = @($version)
      foreach ($driver in 'rtlsdr', 'airspy', 'airspyhf', 'sdrplay', 'SDDC') {
        $sdrReport += & $util "--check=$driver"
        if ($LASTEXITCODE -ne 0) { throw "${zip}: SoapySDR could not register $driver" }
      }
      Remove-Item Env:SOAPY_SDR_ROOT -ErrorAction SilentlyContinue
      Push-Location $unpacked
      try {
        $devices = & .\cw-cli.exe sdr list --device 'helper:./cw-sdr-soapy.exe'
        if ($LASTEXITCODE -ne 0 -or ($devices -join "`n") -notmatch 'helper: cw-sdr-soapy') {
          throw "${zip}: the CLI could not talk to the portable SDR helper"
        }
        $sdrReport += $devices
      } finally {
        Pop-Location
      }
      $sdrReport += Test-WebBridge $unpacked
    } finally {
      $env:PATH = $oldPath
      $env:SOAPY_SDR_ROOT = $oldRoot
      $env:SOAPY_SDR_PLUGIN_PATH = $oldPlugins
      Remove-Item -LiteralPath $util -Force
    }
    $sdrReport | Set-Content "$package/SDR-SELFTEST.txt"
  }
  # Publish only after both unpacked archives passed the runtime checks.
  foreach ($zip in $variants.Keys) {
    $name = $variants[$zip]
    Compress-Archive -LiteralPath "$work/$name" -DestinationPath "$work/$zip" -Force
    Move-Item -LiteralPath "$work/$zip" -Destination $zip
    Write-Host "OK: $zip is ready"
  }
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force
}
