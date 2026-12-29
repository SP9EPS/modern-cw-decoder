# The layout of the three Windows packages (T44.40): their names, what lies where, the checks and the ZIP. Used by
# package-windows.ps1 and package-windows-sdr.ps1, which build and start the programs. Nothing here needs Windows:
# tools/release/tests/try-windows-layout.ps1 runs all of it under PowerShell 7 on Linux with small stand-in files.
#
# A package is a table: Kind (program, sdr, bridge), Path (its folder) and Files (path in the package -> SHA-256 of the file that was
# gathered for it). Paths inside a package have '/'. A function that finds something wrong throws.

$WindowsPackages = [ordered]@{
  program = @{
    Suffix = ''
    Programs = @('cw-app.exe', 'cw-cli.exe')
    Folders = @('data', 'docs', 'models', 'sdr')
    Docs = @('DejaVuSans-LICENSE.txt', 'LICENSE', 'README.md')
    Runtime = $false
  }
  sdr = @{
    Suffix = '-sdr'
    Programs = @('cw-app.exe', 'cw-cli.exe')
    Folders = @('data', 'docs', 'models', 'sdr')
    Docs = @('DejaVuSans-LICENSE.txt', 'LICENSE', 'README.md')
    Runtime = $true
  }
  bridge = @{
    Suffix = '-web-bridge'
    Programs = @('cw-cli.exe')
    Folders = @('docs', 'sdr')
    Docs = @('LICENSE')
    Runtime = $true
  }
}

# In every package with data: the licences of the country file and of the word list.
$DataLicenses = @('data/cty-LICENSE.txt', 'data/scowl-LICENSE.txt')

# And the callsigns of ordinary traffic (T67.68): without them the program works and says nothing, so nobody would notice.
$DataFiles = @('data/active-calls.txt')

# The folder sdr of the packages with the SDR libraries, beside the helper and SDR.md.
$SdrLibraries = @('SoapySDR.dll', 'airspy.dll', 'airspyhf.dll', 'rtlsdr.dll', 'libusb-1.0.dll', 'pthreadVC3.dll', 'fftw3f.dll',
  'vcruntime140.dll', 'msvcp140.dll')
$SdrModules = @('rtlsdrSupport.dll', 'airspySupport.dll', 'airspyhfSupport.dll', 'sdrPlaySupport.dll', 'SDDCSupport.dll')
$SdrLicenses = @('SoapySDR.txt', 'rtl-sdr-blog-GPL-2.txt', 'GPL-3.0.txt', 'libusb.txt', 'pthreads4w.txt', 'FFTW.txt', 'SDDC_Driver.txt',
  'SoapyRTLSDR.txt', 'SoapyAirspy.txt', 'SoapyAirspyHF.txt', 'SoapySDRPlay3.txt', 'libairspy.txt', 'libairspyhf.txt')
$SdrSources = @('SoapySDR.zip', 'rtl-sdr-blog.zip', 'SoapyRTLSDR.zip', 'SoapySDRPlay3.zip', 'SDDC_Driver.zip', 'windows-rx888.patch',
  'windows-sdrplay.patch', 'SoapySDR-Modules.in.cpp', 'build-windows-sdr.ps1', 'libusb-libusb-*.tar.gz', 'pthreads4w-code-v3.0.0.zip',
  'fftw-3.3.10.tar.gz', 'libusb/*', 'pthreads/*', 'fftw3/*')

# The version in the names: the one of Cargo.toml, or $Requested (a tag without its v), which may only add a trial number to it: 0.0.7-rc1.
function Get-WindowsPackageVersion([string]$CargoToml, [string]$Requested) {
  $section = ''
  $version = ''
  foreach ($line in Get-Content -LiteralPath $CargoToml) {
    if ($line -match '^\[') { $section = $line.Trim() }
    if ($section -eq '[workspace.package]' -and $line -match '^version = "(\d+\.\d+\.\d+)"') { $version = $Matches[1]; break }
  }
  if (-not $version) { throw "no version in [workspace.package] of $CargoToml" }
  if (-not $Requested) { return $version }
  if ($Requested -cnotmatch ('^' + [regex]::Escape($version) + '(-[0-9A-Za-z.]+)?$')) {
    throw "the version '$Requested' does not belong to $version of $CargoToml"
  }
  return $Requested
}

# The name of a package without .zip.
function Get-WindowsPackageName([string]$Kind, [string]$Version) {
  if (-not $WindowsPackages.Contains($Kind)) { throw "no package of the kind '$Kind'" }
  return "modern-cw-decoder-$Version-windows-x64$($WindowsPackages[$Kind].Suffix)"
}

# An empty package in a new folder.
function New-WindowsPackage([string]$Kind, [string]$Path) {
  if (-not $WindowsPackages.Contains($Kind)) { throw "no package of the kind '$Kind'" }
  if (Test-Path -LiteralPath $Path) { throw "$Path exists already" }
  $dir = New-Item -ItemType Directory -Path $Path
  return @{ Kind = $Kind; Path = $dir.FullName; Files = @{} }
}

# The package that lies in a folder.
function Open-WindowsPackage([string]$Kind, [string]$Path) {
  return @{ Kind = $Kind; Path = (Resolve-Path -LiteralPath $Path).Path; Files = (Get-FolderFiles $Path) }
}

# Reading a file may have to wait: the virus scanner of Windows can hold a new or a just started program for a few seconds, and Compress-Archive
# (as Get-FileHash) then fails with "the process cannot access the file ... because it is being used by another process". Eight tries.
function Invoke-Patiently([string]$Doing, [scriptblock]$Reading, [int]$WaitSeconds = 5) {
  for ($try = 1; $true; $try++) {
    try { return & $Reading } catch {
      if ($try -ge 8) { throw }
      Write-Host "$Doing failed ($($_.Exception.Message.Split([char]10)[0])); try $try of 8, again in $WaitSeconds s"
      Start-Sleep -Seconds $WaitSeconds
    }
  }
}

function Get-Sha256([string]$File) {
  return Invoke-Patiently "reading $File" { (Get-FileHash -LiteralPath $File -Algorithm SHA256 -ErrorAction Stop).Hash.ToLowerInvariant() }
}

# Every file of a folder: its path there -> SHA-256.
function Get-FolderFiles([string]$Path) {
  $root = (Resolve-Path -LiteralPath $Path).Path
  $files = @{}
  foreach ($file in Get-ChildItem -LiteralPath $root -Recurse -File -Force) {
    $files[[IO.Path]::GetRelativePath($root, $file.FullName).Replace('\', '/')] = Get-Sha256 $file.FullName
  }
  return $files
}

# Copies one file to $Target in the package. A second file for the same place is an error, unless it is meant to take it (-Replace).
function Add-PackageFile($Package, [string]$Source, [string]$Target, [switch]$Replace) {
  if (-not (Test-Path -LiteralPath $Source -PathType Leaf)) { throw "missing $Source" }
  if ($Package.Files.ContainsKey($Target) -and -not $Replace) { throw "two files for $Target of the package '$($Package.Kind)'" }
  $file = Join-Path $Package.Path $Target
  New-Item -ItemType Directory -Path (Split-Path $file -Parent) -Force | Out-Null
  Copy-Item -LiteralPath $Source -Destination $file -Force
  $Package.Files[$Target] = Get-Sha256 $Source
}

# Copies what is in a folder to the folder $Target of the package, without the files named in $Except.
function Add-PackageFolder($Package, [string]$Source, [string]$Target, [string[]]$Except = @()) {
  if (-not (Test-Path -LiteralPath $Source -PathType Container)) { throw "missing $Source" }
  $root = (Resolve-Path -LiteralPath $Source).Path
  foreach ($file in Get-ChildItem -LiteralPath $root -Recurse -File) {
    if ($file.Name -in $Except) { continue }
    $inside = [IO.Path]::GetRelativePath($root, $file.FullName).Replace('\', '/')
    Add-PackageFile $Package $file.FullName "$Target/$inside"
  }
}

# One of the two packages with the SDR libraries: what it shares with the program package, the runtime and the helper that loads its
# libraries only from its own folder.
function New-SdrPackage([string]$Kind, [string]$Path, $Standard, [string]$RuntimeDirectory, [string]$Helper) {
  $package = New-WindowsPackage $Kind $Path
  $shared = if ($Kind -eq 'bridge') { 'cw-cli.exe', 'docs/LICENSE', 'sdr/SDR.md' } else { @($Standard.Files.Keys) }
  foreach ($file in $shared) { Add-PackageFile $package (Join-Path $Standard.Path $file) $file }
  Add-PackageFolder $package $RuntimeDirectory 'sdr'
  Add-PackageFile $package $Helper 'sdr/cw-sdr-soapy.exe' -Replace
  return $package
}

# Two sets of files must be the same: nothing missing, nothing more, the same SHA-256.
function Assert-SameFiles([hashtable]$Want, [hashtable]$Got, [string]$What) {
  $wrong = @(
    foreach ($file in $Want.Keys) {
      if (-not $Got.ContainsKey($file)) { "missing: $file" } elseif ($Got[$file] -ne $Want[$file]) { "changed: $file" }
    }
    foreach ($file in $Got.Keys) { if (-not $Want.ContainsKey($file)) { "not gathered: $file" } }
  )
  if ($wrong) { throw "${What}: $(($wrong | Sort-Object) -join '; ')" }
}

function Assert-SameNames([string[]]$Want, [string[]]$Got, [string]$What) {
  $wrong = @(
    foreach ($name in $Want) { if ($name -cnotin $Got) { "missing: $name" } }
    foreach ($name in $Got) { if ($name -cnotin $Want) { "does not belong there: $name" } }
  )
  if ($wrong) { throw "${What}: $($wrong -join '; ')" }
}

# The folder of a package holds what the table at the top says and nothing else in its root, in docs and in sdr. -NoHelper: the program
# package of -SkipSdr. -Tested: the report of its self-tests is in it (the sdr package has the one of the program package from the start).
function Assert-PackageLayout($Package, [switch]$NoHelper, [switch]$Tested) {
  $kind = $WindowsPackages[$Package.Kind]
  $what = "the package '$($Package.Kind)'"
  $names = { param($folder, [switch]$Directory) @(Get-ChildItem -LiteralPath $folder -Force -File:(-not $Directory) -Directory:$Directory | ForEach-Object Name) }
  $docs = Join-Path $Package.Path 'docs'
  $sdr = Join-Path $Package.Path 'sdr'
  Assert-SameNames $kind.Programs (& $names $Package.Path) "$what, files in its root"
  Assert-SameNames $kind.Folders (& $names $Package.Path -Directory) "$what, folders in its root"
  $texts = $kind.Docs
  if ($Package.Kind -eq 'sdr' -or ($Package.Kind -eq 'program' -and $Tested)) { $texts += 'SELFTEST.txt' }
  Assert-SameNames $texts (& $names $docs) "$what, docs"
  Assert-SameNames @() (& $names $docs -Directory) "$what, folders in docs"

  $files = @(Get-ChildItem -LiteralPath $Package.Path -Recurse -File -Force)
  $vendor = @($files | Where-Object Name -Match '^sdrplay_api|^SDRplay_RSP_API-')
  if ($vendor) { throw "${what}: the proprietary SDRplay API must stay out: $($vendor.Name -join ', ')" }
  $empty = @($files | Where-Object { $_.Length -eq 0 -and ($_.Name -match 'LICENSE' -or $_.Directory.Name -eq 'licenses') })
  if ($empty) { throw "${what}: an empty licence: $($empty.Name -join ', ')" }
  if ('data' -in $kind.Folders) {
    foreach ($file in $DataLicenses) { if (-not $Package.Files.ContainsKey($file)) { throw "${what}: missing licence $file" } }
    foreach ($file in $DataFiles) { if (-not $Package.Files.ContainsKey($file)) { throw "${what}: missing $file" } }
  }

  $beside = @('SDR.md')
  if (-not $NoHelper) { $beside += 'cw-sdr-soapy.exe' }
  if (-not $kind.Runtime) {
    Assert-SameNames $beside (& $names $sdr) "$what, sdr"
    Assert-SameNames @() (& $names $sdr -Directory) "$what, folders in sdr"
    return
  }
  $beside += 'SDR-RUNTIME.md', 'SDR-SOURCES.txt'
  if ($Tested) { $beside += 'SDR-SELFTEST.txt' }
  Assert-SameNames $beside @(& $names $sdr | Where-Object { $_ -notlike '*.dll' }) "$what, sdr"
  Assert-SameNames 'licenses', 'sdr-runtime', 'sources' (& $names $sdr -Directory) "$what, folders in sdr"
  $wanted = @($SdrLibraries | ForEach-Object { "sdr/$_" }) +
    @($SdrModules | ForEach-Object { "sdr/sdr-runtime/lib/SoapySDR/modules0.8/$_" }) +
    @($SdrLicenses | ForEach-Object { "sdr/licenses/$_" }) + @($SdrSources | ForEach-Object { "sdr/sources/$_" })
  $missing = @($wanted | Where-Object { $pattern = $_; -not ($Package.Files.Keys | Where-Object { $_ -like $pattern }) })
  if ($missing) { throw "${what}: missing $($missing -join ', ')" }
}

# Every file of a ZIP: its path there -> SHA-256.
function Get-ZipFiles([string]$Zip) {
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $files = @{}
  $archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Zip).Path)
  try {
    foreach ($entry in $archive.Entries) {
      if ($entry.FullName -match '[\\/]$') { continue }
      $stream = $entry.Open()
      try {
        $files[$entry.FullName.Replace('\', '/')] = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash.ToLowerInvariant()
      } finally { $stream.Dispose() }
    }
  } finally { $archive.Dispose() }
  return $files
}

# Checks the folder of a package, packs it without a folder around it and checks the ZIP.
function Save-WindowsPackage($Package, [string]$Zip, [switch]$NoHelper, [switch]$Tested, [int]$WaitSeconds = 5) {
  Assert-SameFiles $Package.Files (Get-FolderFiles $Package.Path) "the folder of the package '$($Package.Kind)'"
  Assert-PackageLayout $Package -NoHelper:$NoHelper -Tested:$Tested
  Invoke-Patiently 'zipping' -WaitSeconds $WaitSeconds {
    Remove-Item -LiteralPath $Zip -Force -ErrorAction SilentlyContinue
    Compress-Archive -LiteralPath @(Get-ChildItem -LiteralPath $Package.Path | ForEach-Object FullName) -DestinationPath $Zip -ErrorAction Stop
  }
  Assert-SameFiles $Package.Files (Get-ZipFiles $Zip) $Zip
}

# Unpacks the ZIP into a new folder, as a user does, and checks that every file arrived.
function Expand-WindowsPackage($Package, [string]$Zip, [string]$Path) {
  Expand-Archive -LiteralPath $Zip -DestinationPath $Path
  Assert-SameFiles $Package.Files (Get-FolderFiles $Path) "$Zip, unpacked"
}
