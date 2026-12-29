# Portable Windows SDR packages

| ZIP | Contents |
|---|---|
| `modern-cw-decoder-<version>-windows-x64.zip` | Desktop app, CLI, models and data. For USB SDRs it uses a separately installed SoapySDR environment. |
| `modern-cw-decoder-<version>-windows-x64-sdr.zip` | Desktop app, CLI, models and data, plus the portable SDR runtime. |
| `modern-cw-decoder-<version>-windows-x64-web-bridge.zip` | Local `cw-cli` bridge for the web decoder, plus the same portable SDR runtime. |

`<version>` is the number of the release. The programs lie in the main folder. The folder `sdr` has everything for the receiver: the helper
`cw-sdr-soapy.exe`, its libraries, `sdr-runtime`, `licenses` and `sources`. The names of the ZIP files and this layout are new since 0.0.7. You can
replace an old folder with the new one: your settings are in `%APPDATA%\ModernCwDecoder`. Only the firmware file of an RX888 is in the old folder:
[move it first](#rx888-and-rx888-mkii).

Extract the complete ZIP. The portable packages contain SoapySDR 0.8.1 x64, ABI 0.8 modules for RTL-SDR (including the Blog driver), Airspy, Airspy HF+, SDRplay and RX888 (SDDC), their redistributable user-space DLLs and the x64 Visual C++ runtime. Modules are loaded from `sdr-runtime/lib/SoapySDR/modules0.8` beside the helper. The helper uses this private module root even if you have another SoapySDR installation on the computer.

Windows USB driver setup may still be necessary. The portable ZIPs do not install USB drivers or modify your system `PATH`.

## SDRplay

Both portable ZIPs include `SoapySDRPlay3` 0.5.2 (`sdrPlaySupport.dll`). Install SDRplay API 3.15 or later for Windows x64 from the manufacturer before connecting. The module locates the installed API through the vendor's machine registry entry. The standard ZIP also needs a separately installed SoapySDR module. [SDRplay hardware API](https://sdrplay.com/hardware-api/) (button **Hardware API Windows**)

```powershell
.\sdr\cw-sdr-soapy.exe --self-check --device driver=sdrplay
```

## Start the web bridge

In PowerShell, change to the extracted folder and run:

```powershell
.\cw-cli.exe bridge --sdr --sdr-device helper --allow-origin https://sp9eps.github.io
```

This opens the first receiver reported by the helper. Attach the receiver you want to use before starting the bridge. Add `--sdr-dial` with the frequency in Hz, for example `--sdr-dial 7030000` for an HF receiver. For a different website, replace `https://sp9eps.github.io` with that site's exact origin. In the web decoder, under **Audio → Receive from an SDR through the bridge**, enter `http://127.0.0.1:8765` as the bridge address. Use Ctrl+C in PowerShell to stop the bridge. Omit `--sdr-device` to try the simulator.

## RX888 and RX888 MkII

The included `SDDCSupport.dll` uses the libusb backend of RenardSpark's `SDDC_Driver`, a fork of `ik1xpv/ExtIO_sddc`. Set up Windows WinUSB for both the FX3 bootloader and the receiver after firmware loading. The bootloader can appear as **WestBridge** in Windows Device Manager. [Upstream USB setup](https://github.com/renardspark/SDDC_Driver/blob/33183cfcc851e9a1e061b19d9017d990d419b605/Windows_driver_setup.md)

Connect the RX888 and list the receivers with `.\cw-cli.exe sdr list --device helper`. The bootloader's `serial=usb-…` label identifies its physical USB port. In the folder `sdr` create `sdr-runtime/rx888/<port-label>/` and place the authorized firmware for your model there as `SDDC_FX3.img`. For example, `serial=usb-1-3` uses `sdr/sdr-runtime/rx888/usb-1-3/SDDC_FX3.img`. If you had it working with a package before 0.0.7, move the folder `sdr-runtime/rx888` from the old package to `sdr/sdr-runtime/rx888` in the new one. If you move the receiver to a different USB port, list it again and move the firmware to the corresponding directory. The helper loads firmware into RAM only when it opens a bootloader at the configured port.

With its firmware loaded the receiver is listed under its own serial number instead, until it loses power. With one RX888 connected, a receiver chosen under either name keeps working. With two or more, list them again and choose anew.

```powershell
.\sdr\cw-sdr-soapy.exe --self-check --device 'driver=SDDC,serial=usb-1-3' --rate 96000
```

In the desktop app select the SDDC device in **Settings → SDR**. For the bridge, run the command above with the RX888 connected and a dial frequency in its range. Package checks exercise driver registration without hardware. The RX888 USB setup and live IQ still need a Windows hardware test.

## Components and source

In the folder `sdr`, `licenses` contains license texts and notices. `SDR-SOURCES.txt` records the upstream repositories and commits. `sources` contains the corresponding source of the GPL/LGPL SDR components, their Windows build and installation scripts, the vcpkg recipes and patches, and the portable-loader and RX888 changes. For the combined RTL-SDR and RX888 host modules with their GPL dependencies, the applicable GPL version for this distribution is GPLv3. Individual source files retain their upstream license notices. The decoder communicates with the separate `cw-sdr-soapy.exe` over CWIQ/1, and its own code remains Apache-2.0. The libraries are shared DLLs. You may replace the LGPL library with an interface-compatible build and reverse engineer for the purpose of debugging modifications to that library.

The Microsoft Visual C++ app-local DLLs are redistributable runtime files from the Windows build toolchain and are subject to Microsoft's separate license terms. [Microsoft's Visual C++ redistribution documentation](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files)

`SoapySDRPlay3` is MIT-licensed. The build obtains the headers and import library from the pinned SDRplay installer without running it. The installer, SDK and runtime API remain outside the distributed ZIPs.

The RX888 build uses libusb and WinUSB for host communication. Its module and source archive omit Cypress CyAPI, Cypress driver packages, the Infineon SDK and its firmware. Obtain the device firmware from an authorized source under the terms for that specific version.
