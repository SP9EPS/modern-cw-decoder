# Build the allowlisted x64 SDR runtime for both portable ZIPs. Run from the repository root.
param([string]$OutputDirectory = 'target/windows-sdr')

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7 -or -not $IsWindows) { throw 'Use PowerShell 7 on Windows' }
$OutputDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $OutputDirectory) { throw "Output already exists: $OutputDirectory" }
$work = Join-Path (Split-Path $OutputDirectory -Parent) ("windows-sdr-build-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
  & $Program @Arguments | Out-Host
  if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE ($($Arguments -join ' '))" }
}

function Get-Source([string]$Name, [string]$Repository, [string]$Commit) {
  $dir = Join-Path $work $Name
  Invoke-Checked git @('init', '--quiet', $dir)
  Invoke-Checked git @('-C', $dir, 'fetch', '--quiet', '--depth=1', "https://github.com/$Repository.git", $Commit)
  Invoke-Checked git @('-C', $dir, '-c', 'core.autocrlf=false', '-c', 'advice.detachedHead=false', 'checkout', '--quiet', '--detach', 'FETCH_HEAD')
  $head = & git -C $dir rev-parse HEAD
  if ($LASTEXITCODE -ne 0 -or $head -ne $Commit) { throw "Unexpected revision of $Repository" }
  "$Name $Commit https://github.com/$Repository" | Add-Content "$staging/SDR-SOURCES.txt"
  return $dir
}

# A checkout on Windows may give the patch the line ends of Windows, and git then calls it corrupt: the sources have LF.
function Invoke-Patch([string]$Source, [string]$Patch) {
  $lf = "$work/$(Split-Path $Patch -Leaf)"
  [IO.File]::WriteAllText($lf, [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Patch).Path).Replace("`r`n", "`n"))
  Invoke-Checked git @('-C', $Source, '-c', 'core.autocrlf=false', 'apply', $lf)
  return $lf
}

function Build-CMake([string]$Name, [string]$Source, [string[]]$Options) {
  $build = Join-Path $work "$Name-build"
  Invoke-Checked cmake (@('-S', $Source, '-B', $build, '-G', 'Visual Studio 17 2022', '-A', 'x64',
      '-DCMAKE_POLICY_VERSION_MINIMUM=3.5', "-DCMAKE_INSTALL_PREFIX=$prefix") + $Options)
  Invoke-Checked cmake @('--build', $build, '--config', 'Release', '--parallel')
  Invoke-Checked cmake @('--install', $build, '--config', 'Release')
}

# Takes the first address that gives the file with this SHA-256.
function Get-VerifiedDownload([string[]]$Urls, [string]$File, [string]$Sha256) {
  foreach ($url in $Urls) {
    try {
      Invoke-WebRequest -Uri $url -OutFile $File -MaximumRetryCount 3 -RetryIntervalSec 5
    } catch {
      Write-Host "$($url): $($_.Exception.Message)"
      continue
    }
    if ((Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash -eq $Sha256) { return }
    Write-Host "$($url): SHA-256 mismatch"
  }
  throw "No address gave the file with SHA-256 $($Sha256): $($Urls -join ' ')"
}

function Write-AirspyNotices([string]$Source, [string]$Library) {
  $notices = foreach ($file in Get-ChildItem "$Source/$Library/src" -File -Include '*.c','*.h' -Recurse) {
    $contents = Get-Content -LiteralPath $file.FullName -Raw
    if ($contents -match '(?s)\A\s*/\*(.*?)\*/' -and $Matches[1] -match 'Redistribution and use in source and binary forms') {
      $header = [regex]::Match($contents, '(?s)\A\s*/\*(.*?)\*/').Groups[1].Value.Trim()
      "$($file.Name)`n$header`n"
    }
  }
  if (-not $notices) { throw "No BSD notices found for $Library" }
  $notices | Set-Content "$staging/SDR-LICENSES/$Library.txt"
}

$staging = "$work/runtime"
$prefix = "$work/install"
$modules = 'lib/SoapySDR/modules0.8'
New-Item -ItemType Directory -Path "$staging/SDR-LICENSES", "$staging/SDR-SOURCES", "$staging/sdr-runtime/$modules" | Out-Null
try {
  # What can fail without a compiler comes first, before the long builds: the patches and the downloads.
  $sdrplay = Get-Source SoapySDRPlay3 pothosware/SoapySDRPlay3 8ef31b232a904ac3061edaa70d96f0155c0bba45
  $sdrplayPatch = Invoke-Patch $sdrplay tools/windows-sdrplay.patch
  $rx888 = Get-Source SDDC_Driver renardspark/SDDC_Driver 33183cfcc851e9a1e061b19d9017d990d419b605
  $rxPatch = Invoke-Patch $rx888 tools/windows-rx888.patch
  # Extract only the build headers and import library. The vendor installer is not executed and its files stay in $work.
  # The first address is the button "Hardware API Windows" of https://sdrplay.com/hardware-api/ and gives the current version.
  # The address of 3.15 itself answered 403 to every script on 2026-12-28.
  $sdrplayInstaller = "$work/SDRplay_RSP_API-Windows-3.15.exe"
  Get-VerifiedDownload @('https://sdrplay.com/download/hardware-api-windows/?wpdmdl=1905',
    'https://www.sdrplay.com/software/SDRplay_RSP_API-Windows-3.15.exe') $sdrplayInstaller `
    '8ad5c36f1ca26cf7a61010c3f3c80dae69d4468ef5e59f7a0d42fb135a1c7326'
  $extractorZip = "$work/innoextract.zip"
  Get-VerifiedDownload 'https://github.com/dscharrer/innoextract/releases/download/1.9/innoextract-1.9-windows.zip' $extractorZip `
    '6989342c9b026a00a72a38f23b62a8e6a22cc5de69805cf47d68ac2fec993065'
  Expand-Archive -LiteralPath $extractorZip -DestinationPath "$work/innoextract"
  # innoextract for Windows compares the paths with backslashes: with '/' it finds nothing, says "Done." and ends with 0.
  Invoke-Checked "$work/innoextract/innoextract.exe" @('--include', 'app\API\inc', '--include', 'app\API\x64\sdrplay_api.lib',
    '--output-dir', "$work/sdrplay-sdk", $sdrplayInstaller)
  $sdrplaySdk = "$work/sdrplay-sdk/app/API"
  foreach ($sdkFile in 'inc/sdrplay_api.h', 'x64/sdrplay_api.lib') {
    if (-not (Test-Path -LiteralPath "$sdrplaySdk/$sdkFile" -PathType Leaf)) { throw "SDRplay SDK lacks $sdkFile" }
  }

  # The vcpkg recipes pin and hash the libusb, pthreads4w and FFTW source archives.
  $vcpkg = Get-Source vcpkg microsoft/vcpkg 74e6536215718009aae747d86d84b78376bf9e09
  # Match scripts/vcpkg-tool-metadata.txt at the port revision and verify the Windows executable before running it.
  Get-VerifiedDownload 'https://github.com/microsoft/vcpkg-tool/releases/download/2025-10-16/vcpkg.exe' "$vcpkg/vcpkg.exe" `
    '30430c3d3f58f9710c4e0671db5cf4ebe8445760fe8452ac8f9365ac990beae0'
  $deps = "$vcpkg/installed/x64-windows"
  Invoke-Checked "$vcpkg/vcpkg.exe" @('install', '--classic', '--disable-metrics', '--binarysource=clear',
    "--vcpkg-root=$vcpkg", "--downloads-root=$vcpkg/downloads", 'libusb:x64-windows', 'pthreads:x64-windows', 'fftw3:x64-windows')
  $usbInclude = "$deps/include/libusb-1.0"
  $usbLibrary = "$deps/lib/libusb-1.0.lib"
  $threadsLibrary = "$deps/lib/pthreadVC3.lib"

  $soapy = Get-Source SoapySDR pothosware/SoapySDR 1cf5a539a21414ff509ff7d0eedfc5fa8edb90c6
  # In the portable runtime, dynamic driver dependencies come from the application and system directories.
  $loader = "$soapy/lib/Modules.in.cpp"
  $code = Get-Content -LiteralPath $loader -Raw
  $oldLoad = 'HMODULE handle = LoadLibrary(path.c_str());'
  if (-not $code.Contains($oldLoad)) { throw 'SoapySDR module loader changed' }
  # SoapySDR puts '/' into the path, and Windows documents only '\' for LoadLibraryEx.
  $newLoad = "std::string file(path);`n    for (char &c : file) if (c == '/') c = '\\';`n" +
    '    HMODULE handle = LoadLibraryExA(file.c_str(), NULL, LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);'
  $code.Replace($oldLoad, $newLoad) |
    Set-Content -LiteralPath $loader -Encoding utf8NoBOM -NoNewline
  Build-CMake SoapySDR $soapy @('-DENABLE_APPS=ON', '-DENABLE_DOCS=OFF', '-DENABLE_PYTHON=OFF', '-DENABLE_PYTHON3=OFF')

  # The two modules with a patch of ours come before the others: they are the likeliest to fail.
  $soapyOptions = @("-DSoapySDR_DIR=$prefix/cmake")
  Build-CMake SoapySDRPlay3 $sdrplay ($soapyOptions + @("-DLIBSDRPLAY_INCLUDE_DIRS=$sdrplaySdk/inc",
    "-DLIBSDRPLAY_LIBRARIES=$sdrplaySdk/x64/sdrplay_api.lib"))
  Build-CMake SDDC_Driver $rx888 ($soapyOptions + @("-DLIBUSB_INCLUDE_DIRS=$usbInclude", "-DLIBUSB_LIBRARIES=$usbLibrary",
    "-DLIBFFTW_INCLUDE_DIRS=$deps/include", "-DLIBFFTW_LIBRARIES=$deps/lib/fftw3f.lib"))

  $airspy = Get-Source airspyone_host airspy/airspyone_host fc61ab6be57ed61f0e2bdd9c6dfae74cacef57d0
  $airspyhf = Get-Source airspyhf airspy/airspyhf 2e2bf92e989fea791f5065caaa1d0a5b9e2c2919
  $airspyOptions = @("-DLIBUSB_INCLUDE_DIR=$usbInclude", "-DLIBUSB_LIBRARIES=$usbLibrary",
    "-DTHREADS_PTHREADS_INCLUDE_DIR=$deps/include", "-DTHREADS_PTHREADS_WIN32_LIBRARY=$threadsLibrary")
  Build-CMake airspy $airspy $airspyOptions
  Build-CMake airspyhf $airspyhf $airspyOptions

  $rtl = Get-Source rtl-sdr-blog rtlsdrblog/rtl-sdr-blog 81c394da3c97542734d16899d8b34c2fb62d76ba
  Build-CMake rtl-sdr-blog $rtl @('-DCMAKE_DISABLE_FIND_PACKAGE_PkgConfig=ON', "-DLIBUSB_LIBRARIES=$usbLibrary",
    "-DLIBUSB_INCLUDE_DIRS=$usbInclude", "-DTHREADS_PTHREADS_INCLUDE_DIR=$deps/include", "-DTHREADS_PTHREADS_LIBRARY=$threadsLibrary")

  $rtlModule = Get-Source SoapyRTLSDR pothosware/SoapyRTLSDR 2085cbd7de97a04f7b0fff218df4dc97d9609ca1
  $airspyModule = Get-Source SoapyAirspy pothosware/SoapyAirspy 9a906cac218bf07a7acd31efa1f2954c3a44ea4b
  $airspyhfModule = Get-Source SoapyAirspyHF pothosware/SoapyAirspyHF 0b3daf0b47c3c1d0857c873bb184f6a86a37333c
  Build-CMake SoapyRTLSDR $rtlModule ($soapyOptions + @("-DRTLSDR_INCLUDE_DIR=$prefix/include",
    "-DRTLSDR_LIBRARY=$prefix/lib/rtlsdr.lib", '-DHAVE_CXX_ATOMICS_WITHOUT_LIB=ON', '-DHAVE_CXX_ATOMICS64_WITHOUT_LIB=ON'))
  Build-CMake SoapyAirspy $airspyModule ($soapyOptions + @("-DLibAIRSPY_INCLUDE_DIRS=$prefix/include", "-DLibAIRSPY_LIBRARIES=$prefix/bin/airspy.lib"))
  Build-CMake SoapyAirspyHF $airspyhfModule ($soapyOptions + @("-DLibAIRSPYHF_INCLUDE_DIRS=$prefix/include",
    "-DLibAIRSPYHF_LIBRARIES=$prefix/bin/airspyhf.lib", '-DHAVE_GAIN_API=1'))

  foreach ($dll in 'SoapySDR.dll', 'airspy.dll', 'airspyhf.dll', 'rtlsdr.dll') {
    Copy-Item -LiteralPath "$prefix/bin/$dll" -Destination $staging
  }
  foreach ($dll in 'libusb-1.0.dll', 'pthreadVC3.dll', 'fftw3f.dll') {
    Copy-Item -LiteralPath "$deps/bin/$dll" -Destination $staging
  }
  foreach ($dll in 'rtlsdrSupport.dll', 'airspySupport.dll', 'airspyhfSupport.dll', 'sdrPlaySupport.dll', 'SDDCSupport.dll') {
    Copy-Item -LiteralPath "$prefix/$modules/$dll" -Destination "$staging/sdr-runtime/$modules"
  }

  # Only the official x64 CRT app-local redistributables from the selected compiler installation.
  $vswhere = "${env:ProgramFiles(x86)}/Microsoft Visual Studio/Installer/vswhere.exe"
  $crt = (& $vswhere -version '[17.0,18.0)' -latest -products '*' -find 'VC\Redist\MSVC\*\x64\Microsoft.VC143.CRT\vcruntime140.dll' |
    Sort-Object { [version](Split-Path (Split-Path (Split-Path (Split-Path $_ -Parent) -Parent) -Parent) -Leaf) } -Descending | Select-Object -First 1)
  if (-not $crt) { throw 'Visual Studio 2022 x64 app-local CRT was not found' }
  Copy-Item -Path "$(Split-Path $crt -Parent)/*.dll" -Destination $staging

  Copy-Item "$soapy/LICENSE_1_0.txt" "$staging/SDR-LICENSES/SoapySDR.txt"
  Copy-Item "$rtl/COPYING" "$staging/SDR-LICENSES/rtl-sdr-blog-GPL-2.txt"
  Copy-Item tools/licenses/GPL-3.0.txt "$staging/SDR-LICENSES/"
  Copy-Item "$deps/share/libusb/copyright" "$staging/SDR-LICENSES/libusb.txt"
  Copy-Item "$deps/share/pthreads/copyright" "$staging/SDR-LICENSES/pthreads4w.txt"
  Copy-Item "$deps/share/fftw3/copyright" "$staging/SDR-LICENSES/FFTW.txt"
  Copy-Item "$rx888/LICENSE.txt" "$staging/SDR-LICENSES/SDDC_Driver.txt"
  foreach ($source in $rtlModule, $airspyModule, $airspyhfModule, $sdrplay) {
    Copy-Item "$source/LICENSE.txt" "$staging/SDR-LICENSES/$(Split-Path $source -Leaf).txt"
  }
  Write-AirspyNotices $airspy libairspy
  Write-AirspyNotices $airspyhf libairspyhf
  Copy-Item tools/windows-sdr.md "$staging/SDR-RUNTIME.md"
  Copy-Item $PSCommandPath "$staging/SDR-SOURCES/"
  Copy-Item "$vcpkg/ports/libusb", "$vcpkg/ports/pthreads", "$vcpkg/ports/fftw3" "$staging/SDR-SOURCES/" -Recurse
  foreach ($source in $soapy, $rtl, $rtlModule, $sdrplay) {
    $name = Split-Path $source -Leaf
    Invoke-Checked git @('-C', $source, 'archive', '--format=zip', "--prefix=$name/", "--output=$staging/SDR-SOURCES/$name.zip", 'HEAD')
  }
  $rxPaths = @('CMakeLists.txt', 'Core', 'Interface.h', 'LICENSE.txt', 'SoapySDDC')
  $rxFiles = & git -C $rx888 ls-tree --name-only -r HEAD -- @rxPaths
  if ($LASTEXITCODE -ne 0 -or $rxFiles -match '(?i)CyAPI|CyUSB|(^|/)SDDC_FX3|\.(dll|sys|exe|img|lib|inf|cat)$') {
    throw 'The RX888 source selection contains firmware, SDK or driver files'
  }
  Invoke-Checked git (@('-C', $rx888, 'archive', '--format=zip', '--prefix=SDDC_Driver/',
    "--output=$staging/SDR-SOURCES/SDDC_Driver.zip", 'HEAD', '--') + $rxPaths)
  Copy-Item $rxPatch "$staging/SDR-SOURCES/"
  Copy-Item $sdrplayPatch "$staging/SDR-SOURCES/"
  Copy-Item $loader "$staging/SDR-SOURCES/SoapySDR-Modules.in.cpp"
  $usbArchives = @(Get-ChildItem "$vcpkg/downloads/libusb-libusb-*.tar.gz" -File)
  if ($usbArchives.Count -ne 1) { throw 'The exact libusb source archive used by vcpkg was not found' }
  Copy-Item $usbArchives[0].FullName "$staging/SDR-SOURCES/"
  Copy-Item "$vcpkg/downloads/pthreads4w-code-v3.0.0.zip" "$staging/SDR-SOURCES/"
  Copy-Item "$vcpkg/downloads/fftw-3.3.10.tar.gz" "$staging/SDR-SOURCES/"

  # Keep build inputs separate from the exact tree copied to users.
  New-Item -ItemType Directory -Path "$work/result" | Out-Null
  Move-Item $staging "$work/result/runtime"
  Copy-Item "$prefix/bin/SoapySDRUtil.exe" "$work/result/"
  New-Item -ItemType Directory -Path "$work/result/sdk/lib" | Out-Null
  Copy-Item "$prefix/include" "$work/result/sdk/" -Recurse
  # soapysdr-sys probes SOAPY_SDR_ROOT/lib for the Windows dynamic library and links its import library there.
  Copy-Item "$prefix/lib/SoapySDR.lib", "$prefix/bin/SoapySDR.dll" "$work/result/sdk/lib/"
  Move-Item "$work/result" $OutputDirectory
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force
}
