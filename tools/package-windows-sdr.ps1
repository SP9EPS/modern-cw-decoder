# Makes the two packages with the SDR libraries from the program package (package-windows.ps1 calls it): the program and the bridge for the
# web page. Each ZIP is unpacked and started before both are put next to the first.
param(
  [Parameter(Mandatory)][string]$RuntimeDirectory,
  [Parameter(Mandatory)][string]$StandardDirectory,
  [Parameter(Mandatory)][string]$Helper,
  [Parameter(Mandatory)][string]$Version
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/windows-layout.ps1"
$work = Join-Path (Resolve-Path target).Path ("verify-windows-sdr-" + [guid]::NewGuid())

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
  $standard = Open-WindowsPackage program $StandardDirectory
  $packages = foreach ($kind in 'sdr', 'bridge') {
    New-SdrPackage $kind "$work/$kind" $standard "$RuntimeDirectory/runtime" $Helper
  }
  foreach ($package in $packages) {
    $zip = "$(Get-WindowsPackageName $package.Kind $Version).zip"
    Save-WindowsPackage $package "$work/$zip"
    $unpacked = "$work/verify-$($package.Kind)"
    Expand-WindowsPackage $package "$work/$zip" $unpacked
    # it needs the libraries of the helper, so it lies beside them for the test; it is not in the ZIP
    $util = "$unpacked/sdr/SoapySDRUtil.exe"
    Copy-Item -LiteralPath "$RuntimeDirectory/SoapySDRUtil.exe" -Destination $util
    $oldPath = $env:PATH
    $oldRoot = $env:SOAPY_SDR_ROOT
    $oldPlugins = $env:SOAPY_SDR_PLUGIN_PATH
    try {
      $env:PATH = "$env:SystemRoot/System32;$env:SystemRoot"
      $env:SOAPY_SDR_ROOT = "$unpacked/sdr/sdr-runtime"
      Remove-Item Env:SOAPY_SDR_PLUGIN_PATH -ErrorAction SilentlyContinue
      $helperVersion = & "$unpacked/sdr/cw-sdr-soapy.exe" --version
      if ($LASTEXITCODE -ne 0 -or ($helperVersion -join "`n") -notmatch 'with SoapySDR') { throw "${zip}: the SDR helper could not start" }
      $sdrReport = @($helperVersion)
      foreach ($driver in 'rtlsdr', 'airspy', 'airspyhf', 'sdrplay', 'SDDC') {
        $sdrReport += & $util "--check=$driver"
        if ($LASTEXITCODE -ne 0) { throw "${zip}: SoapySDR could not register $driver" }
      }
      Remove-Item Env:SOAPY_SDR_ROOT -ErrorAction SilentlyContinue
      Push-Location $unpacked
      try {
        $devices = & .\cw-cli.exe sdr list --device helper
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
    $sdrReport | Set-Content "$work/SDR-SELFTEST.txt"
    Add-PackageFile $package "$work/SDR-SELFTEST.txt" sdr/SDR-SELFTEST.txt
  }
  # Publish only after both unpacked archives passed the runtime checks.
  foreach ($package in $packages) {
    $zip = "$(Get-WindowsPackageName $package.Kind $Version).zip"
    Save-WindowsPackage $package "$work/$zip" -Tested
    Move-Item -LiteralPath "$work/$zip" -Destination $zip
    Write-Host "OK: $zip is ready"
  }
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force
}
