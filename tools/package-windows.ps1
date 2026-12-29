# Assembles and verifies the Windows packages locally or in the release workflow. Run from the repository
# root after: cargo build --profile dist -p cw-app -p cw-cli --features cw-cli/audio
# Builds the standard ZIP and two portable SDR ZIPs. -SkipSdr builds the standard ZIP without the helper.
# Whatever goes wrong throws; the script ends with exit code 0 only when the package is ready.
# The names, the places of the files and the checks are in windows-layout.ps1. -Version: the number in the names, for a trial release
# (0.0.7-rc1); without it the version of Cargo.toml.
param([switch]$SkipSdr, [string]$Version)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot/windows-layout.ps1"
$Version = Get-WindowsPackageVersion Cargo.toml $Version
$name = Get-WindowsPackageName program $Version
foreach ($kind in $WindowsPackages.Keys) { Remove-Item "$(Get-WindowsPackageName $kind $Version).zip" -Force -ErrorAction SilentlyContinue }
Remove-Item $name -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item selfcheck.txt -Force -ErrorAction SilentlyContinue

# --- assemble ---
$package = New-WindowsPackage program $name
foreach ($exe in "cw-app.exe", "cw-cli.exe") { Add-PackageFile $package "target/dist/$exe" $exe }
# The standard ZIP includes the helper. The runtime goes into the two portable SDR ZIPs below.
if (-not $SkipSdr) {
  $sdrRuntimeDirectory = "target/windows-sdr-$([guid]::NewGuid())"
  & "$PSScriptRoot/build-windows-sdr.ps1" -OutputDirectory $sdrRuntimeDirectory
  $sdrRuntimeDirectory = (Resolve-Path -LiteralPath $sdrRuntimeDirectory).Path
  $oldSoapyRoot = $env:SOAPY_SDR_ROOT
  $oldTargetDir = $env:CARGO_TARGET_DIR
  $helper = "$sdrRuntimeDirectory/cargo/dist/cw-sdr-soapy.exe"
  try {
    $env:SOAPY_SDR_ROOT = "$sdrRuntimeDirectory/sdk"
    $env:CARGO_TARGET_DIR = "$sdrRuntimeDirectory/cargo"
    & cargo build --profile dist --locked -p cw-sdr-soapy --features soapy
    if ($LASTEXITCODE -ne 0) { throw 'cargo build of cw-sdr-soapy failed' }
    Add-PackageFile $package $helper 'sdr/cw-sdr-soapy.exe'
    # This helper has its dependencies next to it. Exclude PATH and the working directory from its initial DLL search.
    & cargo rustc --profile dist --locked -p cw-sdr-soapy --features soapy --bin cw-sdr-soapy -- -C link-arg=/DEPENDENTLOADFLAG:0xA00
    if ($LASTEXITCODE -ne 0) { throw 'cargo rustc of the portable cw-sdr-soapy failed' }
  } finally {
    $env:SOAPY_SDR_ROOT = $oldSoapyRoot
    $env:CARGO_TARGET_DIR = $oldTargetDir
  }
}
# the language model of "Revise as it goes", on by default (T48.10, T48.13); the word lists are copied with the data below
$rollingLm = "models/lm-ragchew-open-v2.json"
# the models from the zip of the public repository (cw-v1-s-v7, cw-v1-s-v6 and the language models), when models/ lacks one of them
# (a copy unpacked from a zip of before T48.13 has no $rollingLm); only v7 goes into the package below
if (((-not (Test-Path "models/cw-v1-s-v7")) -or (-not (Test-Path "models/cw-v1-s-v6")) -or (-not (Test-Path $rollingLm)) -or (-not (Test-Path "models/lm-v1.json"))) -and (Test-Path "models/v7/modern-cw-model-v7.zip")) {
  $zip = "models/v7/modern-cw-model-v7.zip"
  $sumsFile = "models/v7/SHA256SUMS.txt"
  $sumLines = @(Get-Content $sumsFile | Where-Object { $_ -match '^[0-9a-fA-F]{64}  modern-cw-model-v7\.zip$' })
  if ($sumLines.Count -ne 1) { throw "${sumsFile}: expected exactly one line for modern-cw-model-v7.zip" }
  $wantZip = $sumLines[0].Substring(0, 64).ToLower()
  $gotZip = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
  if ($gotZip -ne $wantZip) { throw "SHA-256 of $zip does not match $sumsFile" }
  # refuse absolute paths, drive letters, backslashes and ".." before anything is extracted
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zipRead = [System.IO.Compression.ZipFile]::OpenRead((Resolve-Path $zip))
  try {
    # same limits as tools/models/unpack.py (64 entries, 256 MiB per file, 512 MiB in total, no duplicates)
    if ($zipRead.Entries.Count -gt 64) { throw "too many entries in ${zip}: $($zipRead.Entries.Count)" }
    $seen = @{}
    $declared = [int64]0
    foreach ($e in $zipRead.Entries) {
      if ($e.FullName.EndsWith("/")) { throw "directory entry in ${zip}: $($e.FullName)" }
      if ($seen.ContainsKey($e.FullName.ToLower())) { throw "duplicate entry in ${zip}: $($e.FullName)" }
      $seen[$e.FullName.ToLower()] = $true
      $declared += $e.Length
      if ($e.Length -gt 268435456 -or $declared -gt 536870912) { throw "entry too large in ${zip}: $($e.FullName)" }
      if ($e.FullName -match '[\\:]' -or $e.FullName.StartsWith("/") -or ($e.FullName -split "/") -contains "..") {
        throw "unsafe entry name in ${zip}: $($e.FullName)"
      }
    }
  } finally { $zipRead.Dispose() }
  $unpackDir = Join-Path ([IO.Path]::GetTempPath()) ("cwmodel-" + [guid]::NewGuid())
  New-Item -ItemType Directory -Path $unpackDir | Out-Null
  Expand-Archive $zip -DestinationPath $unpackDir
  # every file must match the inner SHA256SUMS.txt, and the set of files must be the same
  $innerSums = Join-Path $unpackDir "SHA256SUMS.txt"
  $listed = @{}
  foreach ($line in Get-Content $innerSums) {
    if ($line -match '^([0-9a-fA-F]{64})  (.+)$') {
      $listed[$matches[2]] = $matches[1].ToLower()
    } else {
      throw "SHA256SUMS.txt: bad line: $line"
    }
  }
  $present = @{}
  foreach ($f in Get-ChildItem -Path $unpackDir -Recurse -File) {
    $rel = $f.FullName.Substring($unpackDir.Length + 1).Replace("\", "/")
    if ($rel -ne "SHA256SUMS.txt") { $present[$rel] = $true }
  }
  foreach ($rel in $present.Keys) {
    if (-not $listed.ContainsKey($rel)) { throw "not listed in SHA256SUMS.txt: $rel" }
    $got = (Get-FileHash (Join-Path $unpackDir $rel) -Algorithm SHA256).Hash.ToLower()
    if ($got -ne $listed[$rel]) { throw "SHA-256 mismatch: $rel" }
  }
  foreach ($rel in $listed.Keys) {
    if (-not $present.ContainsKey($rel)) { throw "listed but missing from the zip: $rel" }
  }
  # LICENSE and SHA256SUMS.txt stay out of models\; the other files go to their places
  foreach ($rel in $present.Keys) {
    if ($rel -eq "LICENSE") { continue }
    $dst = Join-Path "models" ($rel.Replace("/", "\"))
    New-Item -ItemType Directory -Path (Split-Path $dst -Parent) -Force | Out-Null
    Copy-Item (Join-Path $unpackDir $rel) $dst -Force
  }
  Remove-Item $unpackDir -Recurse -Force
  Write-Host "unpacked $zip into models/"
}
# the package carries one model only: v7 (the default). v6 is in the zip for the tests of the repository, not for users.
foreach ($m in "cw-v1-s-v7") {
  if (Test-Path "models/$m") {
    # CARD.md describes how the model was trained (private, not in the public tree); MODEL.md is the public note
    Add-PackageFolder $package "models/$m" "models/$m" -Except CARD.md
  } else {
    Write-Host "models/$m not found, leaving it out"
  }
}
# context (the "Kontekst" switch) and the second opinion, on by default (T67.7): n-gram language model and the callsign
# book, in the places the program looks for them (models\lm-v1.json, data\MASTER.SCP). Without the model neither works, and only the Context tab would say so
if (-not (Test-Path "models/lm-v1.json")) { throw "models/lm-v1.json (the language model of the context and of the second opinion, both on by default) is missing: it is part of the repository and of the model zip" }
Add-PackageFile $package "models/lm-v1.json" "models/lm-v1.json"
# without it the program would revise with the standard model, and only its Context tab would say so
if (-not (Test-Path $rollingLm)) { throw "$rollingLm (the language model of 'Revise as it goes', on by default) is missing: it is part of the repository, or of the model zip since T48.13 (an older zip does not have it)" }
Add-PackageFile $package $rollingLm $rollingLm
# the conversations that are not in English (T74.5): the program works without it, and reads them as English ones then
$foreignLm = "models/lm-ragchew-foreign-v2.json"
if (Test-Path $foreignLm) {
  Add-PackageFile $package $foreignLm $foreignLm
} else {
  Write-Warning "$foreignLm is missing (a model zip from before T74.5 does not have it): every conversation will be read as an English one"
}
# the callsign book: the pinned copy in databases/ (a private repository), else the copy of an earlier
# download in data/scp/, else a download with tools/scp/update.py
$scpBook = "data/scp/MASTER.SCP"
if (Test-Path "databases/MASTER.SCP") {
  $scpBook = "databases/MASTER.SCP"
} elseif (-not (Test-Path $scpBook)) {
  New-Item -ItemType Directory -Path "data/scp" -Force | Out-Null
  # try `python`, then `py -3`; the Microsoft Store stub of python exits with an error, so a failed
  # attempt falls through to the next candidate instead of ending the search
  $fetched = $false
  $tried = $false
  foreach ($cmd in @(@("python"), @("py", "-3"))) {
    if (-not (Get-Command $cmd[0] -ErrorAction SilentlyContinue)) { continue }
    $tried = $true
    $global:LASTEXITCODE = 0
    $rest = @($cmd | Select-Object -Skip 1)
    & $cmd[0] @rest tools/scp/update.py fetch --name MASTER.SCP --out $scpBook
    if ($LASTEXITCODE -eq 0 -and (Test-Path $scpBook)) { $fetched = $true; break }
  }
  if (-not $tried) {
    throw "no callsign book: databases/MASTER.SCP and data/scp/MASTER.SCP are missing and Python is not installed. Place the file at data/scp/MASTER.SCP, or install Python 3 and run: python tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP"
  }
  if (-not $fetched) { throw "downloading MASTER.SCP failed. Check the network, then run: python tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP (or py -3 tools/scp/update.py ...; or place the file at data/scp/MASTER.SCP)" }
}
Add-PackageFile $package $scpBook data/MASTER.SCP
# the callsigns of ordinary traffic with their weights (T67.68), beside the book: part of the repository, private and public
Add-PackageFile $package databases/active-calls.txt data/active-calls.txt
# contest catalogue (T10.7): data\contests.json with its lists next to it (data\lists)
Add-PackageFile $package contests/contests.json data/contests.json
Add-PackageFolder $package contests/lists data/lists
# the country file for the zone check (T10.4) with its licence (AD1C, MIT-style), and the word lists of "Revise as it goes" (T48.10): the
# English list (SCOWL) with its licence, and the CW abbreviations
foreach ($file in "cty.dat", "cty-LICENSE.txt", "scowl-60.txt", "scowl-LICENSE.txt", "cw-abbrev.txt") {
  Add-PackageFile $package "databases/$file" "data/$file"
}
Add-PackageFile $package LICENSE docs/LICENSE
# the licence of the font embedded in cw-app.exe (DejaVu Sans, T24.9) must travel with the program
Add-PackageFile $package crates/cw-app/assets/fonts/DejaVuSans-LICENSE.txt docs/DejaVuSans-LICENSE.txt
Add-PackageFile $package README.md docs/README.md
# the SDR guide the program names in its messages (sdr\SDR.md): the private docs/sdr.md, or guide/sdr.md of the public tree (docs/ is not exported)
$guide = @("docs/sdr.md", "guide/sdr.md" | Where-Object { Test-Path $_ })
if (-not $guide) { throw "neither docs/sdr.md nor guide/sdr.md exists: the SDR messages of the program name sdr\SDR.md" }
Add-PackageFile $package $guide[0] sdr/SDR.md
Save-WindowsPackage $package "$name.zip" -NoHelper:$SkipSdr

# --- verify from a clean directory ---
# unpack the zip into an empty folder, so only what a user gets is tested
Remove-Item verify -Recurse -Force -ErrorAction SilentlyContinue
Expand-WindowsPackage $package "$name.zip" verify
# models that must be in the package: those present in the repository (the default model must be there)
if (-not (Test-Path "models/cw-v1-s-v7")) { throw "models/cw-v1-s-v7 (the default model) is missing: the package would fall back to the classic decoder" }
$models = @()
foreach ($m in "cw-v1-s-v7") { if (Test-Path "models/$m") { $models += $m } }
$selftest = @("selftest")
# the report goes to the repository root (the program runs in verify\, one folder below it)
$selfcheck = @("--self-check", "--models-dir", "models", "--out", "..\selfcheck.txt")
foreach ($m in $models) {
  $selftest += @("--model", "models\$m")
  $selfcheck += @("--expect-model", $m)
}
Push-Location verify
$out1 = (& .\cw-cli.exe @selftest 2>&1 | Out-String)
$code1 = $LASTEXITCODE
# cw-app is a GUI program: it has no console, so it writes its report to a file
$p = Start-Process -FilePath .\cw-app.exe -ArgumentList $selfcheck -Wait -PassThru
# the SDR helper (M44), when it is in the package: informational only, never fails the package.
# --version needs no device (it does show the "stub" build); --self-check needs SoapySDR.dll on PATH and a connected
# SDR, so on a machine without them it reports FAIL and ends with exit code 1 (a GitHub runner does), or does not start at
# all. That is expected and is not a package defect (docs/sdr.md).
$sdrReport = ""
if (Test-Path .\sdr\cw-sdr-soapy.exe) {
  try {
    $v = (& .\sdr\cw-sdr-soapy.exe --version 2>&1 | Out-String)
    $c = (& .\sdr\cw-sdr-soapy.exe --self-check 2>&1 | Out-String)
    $sdrReport = "`n== cw-sdr-soapy.exe --version / --self-check (informational, needs SoapySDR and a device) ==`n$v`n$c"
  } catch {
    $sdrReport = "`n== cw-sdr-soapy.exe did not start (SoapySDR.dll missing?): $($_.Exception.Message) ==`n"
  }
} else {
  $sdrReport = "`n== cw-sdr-soapy.exe not in the package (built without it) ==`n"
}
Pop-Location
$out2 = ""
if (Test-Path selfcheck.txt) { $out2 = Get-Content selfcheck.txt -Raw }
$report = "== cw-cli.exe $($selftest -join ' ') (exit $code1) ==`n$out1`n== cw-app.exe $($selfcheck -join ' ') (exit $($p.ExitCode)) ==`n$out2$sdrReport"
Set-Content -Path SELFTEST.txt -Value $report
Write-Host $report
if ($code1 -ne 0 -or $p.ExitCode -ne 0) { throw "package self-test failed" }
# the published package is the tree whose ZIP was just tested, plus the result; it stays next to the ZIP for direct use
Add-PackageFile $package SELFTEST.txt docs/SELFTEST.txt
Save-WindowsPackage $package "$name.zip" -NoHelper:$SkipSdr -Tested
if (-not $SkipSdr) {
  & "$PSScriptRoot/package-windows-sdr.ps1" -RuntimeDirectory $sdrRuntimeDirectory -StandardDirectory $package.Path -Helper $helper -Version $Version
}
Write-Host "OK: $name\ and $name.zip are ready"
# GitHub ends a PowerShell step with the exit code of the last program that ran. Here that is the informational check of the SDR
# helper, 1 without a receiver: the release v0.0.3 stopped on it with a package that was ready.
$global:LASTEXITCODE = 0
