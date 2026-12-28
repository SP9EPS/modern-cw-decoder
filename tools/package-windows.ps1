# Assembles and verifies the Windows packages locally or in the release workflow. Run from the repository
# root after: cargo build --profile dist -p cw-app -p cw-cli --features cw-cli/audio
# Builds the standard ZIP and two portable SDR ZIPs. -SkipSdr builds the standard ZIP without the helper.
# Whatever goes wrong throws; the script ends with exit code 0 only when the package is ready.
param([switch]$SkipSdr)

Remove-Item ModernCwDecoder -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item ModernCwDecoder-windows-x64.zip -Force -ErrorAction SilentlyContinue
Remove-Item ModernCwDecoder-With-SDR-Support-windows-x64.zip, ModernCwDecoder-Only-SDR-Bridge-windows-x64.zip -Force -ErrorAction SilentlyContinue
Remove-Item selfcheck.txt -Force -ErrorAction SilentlyContinue

# --- assemble ---
$ErrorActionPreference = "Stop"
$d = "ModernCwDecoder"
New-Item -ItemType Directory -Path $d | Out-Null
foreach ($exe in "cw-app.exe", "cw-cli.exe") {
  if (-not (Test-Path "target/dist/$exe")) { throw "missing target/dist/$exe" }
  Copy-Item "target/dist/$exe" $d
}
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
    Copy-Item -LiteralPath $helper -Destination $d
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
    New-Item -ItemType Directory -Path "$d/models" -Force | Out-Null
    Copy-Item "models/$m" "$d/models" -Recurse
    # CARD.md describes how the model was trained (private, not in the public tree); MODEL.md is the public note
    Remove-Item "$d/models/$m/CARD.md" -Force -ErrorAction SilentlyContinue
  } else {
    Write-Host "models/$m not found, leaving it out"
  }
}
# context (the "Kontekst" switch) and the second opinion, on by default (T67.7): n-gram language model and the callsign
# book, in the places the program looks for them (models\lm-v1.json, data\MASTER.SCP). Without the model neither works, and only the Context tab would say so
if (-not (Test-Path "models/lm-v1.json")) { throw "models/lm-v1.json (the language model of the context and of the second opinion, both on by default) is missing: it is part of the repository and of the model zip" }
New-Item -ItemType Directory -Path "$d/models" -Force | Out-Null
Copy-Item "models/lm-v1.json" "$d/models"
# without it the program would revise with the standard model, and only its Context tab would say so
if (-not (Test-Path $rollingLm)) { throw "$rollingLm (the language model of 'Revise as it goes', on by default) is missing: it is part of the repository, or of the model zip since T48.13 (an older zip does not have it)" }
New-Item -ItemType Directory -Path "$d/models" -Force | Out-Null
Copy-Item $rollingLm "$d/models"
# the conversations that are not in English (T74.5): the program works without it, and reads them as English ones then
$foreignLm = "models/lm-ragchew-foreign-v2.json"
if (Test-Path $foreignLm) {
  Copy-Item $foreignLm "$d/models"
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
New-Item -ItemType Directory -Path "$d/data" -Force | Out-Null
Copy-Item $scpBook "$d/data/MASTER.SCP"
# contest catalogue (T10.7): data\contests.json with its lists next to it (data\lists)
New-Item -ItemType Directory -Path "$d/data" -Force | Out-Null
Copy-Item contests/contests.json "$d/data"
Copy-Item contests/lists "$d/data" -Recurse
# country file for the zone check (T10.4) with its licence (AD1C, MIT-style)
Copy-Item databases/cty.dat "$d/data"
Copy-Item databases/cty-LICENSE.txt "$d/data"
# the word lists of "Revise as it goes" (T48.10): the English list (SCOWL) with its licence, and the CW abbreviations
Copy-Item databases/scowl-60.txt "$d/data"
Copy-Item databases/scowl-LICENSE.txt "$d/data"
Copy-Item databases/cw-abbrev.txt "$d/data"
Copy-Item LICENSE $d
# the licence of the font embedded in cw-app.exe (DejaVu Sans, T24.9) must travel with the program
Copy-Item crates/cw-app/assets/fonts/DejaVuSans-LICENSE.txt $d
Copy-Item README.md $d
# the SDR guide the program names in its messages (SDR.md): the private docs/sdr.md, or guide/sdr.md of the public tree (docs/ is not exported)
if (Test-Path "docs/sdr.md") {
  Copy-Item docs/sdr.md "$d/SDR.md"
} elseif (Test-Path "guide/sdr.md") {
  Copy-Item guide/sdr.md "$d/SDR.md"
} else {
  Write-Warning "neither docs/sdr.md nor guide/sdr.md exists: the package has no SDR.md, which the SDR messages of the program name"
}
Compress-Archive -Path $d -DestinationPath ModernCwDecoder-windows-x64.zip

# --- verify from a clean directory ---
$ErrorActionPreference = "Stop"
# unpack the zip into an empty folder, so only what a user gets is tested
Remove-Item verify -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive ModernCwDecoder-windows-x64.zip -DestinationPath verify
# models that must be in the package: those present in the repository (the default model must be there)
if (-not (Test-Path "models/cw-v1-s-v7")) { throw "models/cw-v1-s-v7 (the default model) is missing: the package would fall back to the classic decoder" }
$models = @()
foreach ($m in "cw-v1-s-v7") { if (Test-Path "models/$m") { $models += $m } }
$selftest = @("selftest")
# the report goes to the repository root (the program runs two folders below it)
$selfcheck = @("--self-check", "--models-dir", "models", "--out", "..\..\selfcheck.txt")
foreach ($m in $models) {
  $selftest += @("--model", "models\$m")
  $selfcheck += @("--expect-model", $m)
}
Push-Location verify/ModernCwDecoder
$out1 = (& .\cw-cli.exe @selftest 2>&1 | Out-String)
$code1 = $LASTEXITCODE
# cw-app is a GUI program: it has no console, so it writes its report to a file
$p = Start-Process -FilePath .\cw-app.exe -ArgumentList $selfcheck -Wait -PassThru
# the SDR helper (M44), when it is in the package: informational only, never fails the package.
# --version needs no device (it does show the "stub" build); --self-check needs SoapySDR.dll on PATH and a connected
# SDR, so on a machine without them it reports FAIL and ends with exit code 1 (a GitHub runner does), or does not start at
# all. That is expected and is not a package defect (docs/sdr.md).
$sdrReport = ""
if (Test-Path .\cw-sdr-soapy.exe) {
  try {
    $v = (& .\cw-sdr-soapy.exe --version 2>&1 | Out-String)
    $c = (& .\cw-sdr-soapy.exe --self-check 2>&1 | Out-String)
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
# the published package is the verified tree plus the result
Copy-Item SELFTEST.txt verify/ModernCwDecoder/
# the programs of verify/ were just started: the virus scanner of Windows can hold them for a few seconds, and Compress-Archive
# then fails with "the process cannot access the file ... because it is being used by another process"; try again
for ($try = 1; $try -le 8; $try++) {
  Remove-Item ModernCwDecoder-windows-x64.zip -Force -ErrorAction SilentlyContinue
  try {
    Compress-Archive -Path verify/ModernCwDecoder -DestinationPath ModernCwDecoder-windows-x64.zip -ErrorAction Stop
    break
  } catch {
    if ($try -eq 8) { throw }
    Write-Host "zipping failed ($($_.Exception.Message.Split([char]10)[0])); try $try of 8, again in 5 s"
    Start-Sleep -Seconds 5
  }
}

# keep the verified tree next to the zip for direct use
Remove-Item ModernCwDecoder -Recurse -Force
Copy-Item verify/ModernCwDecoder ModernCwDecoder -Recurse
if (-not $SkipSdr) {
  & "$PSScriptRoot/package-windows-sdr.ps1" -RuntimeDirectory $sdrRuntimeDirectory -StandardDirectory "$PWD/ModernCwDecoder" -Helper $helper
}
Write-Host "OK: ModernCwDecoder\ and ModernCwDecoder-windows-x64.zip are ready"
# GitHub ends a PowerShell step with the exit code of the last program that ran. Here that is the informational check of the SDR
# helper, 1 without a receiver: the release v0.0.3 stopped on it with a package that was ready.
$global:LASTEXITCODE = 0
