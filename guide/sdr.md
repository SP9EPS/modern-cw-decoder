# Receiving from an SDR

[Back to the README](../README.md) · [Feature manual](features.md)

Modern CW Decoder can decode CW live from the IQ stream of an SDR receiver. The program only **receives**; it never
transmits.

## Which Windows file

| You want | File from the [release page](https://github.com/SP9EPS/modern-cw-decoder/releases/latest) | To install yourself |
|---|---|---|
| no SDR at all | `modern-cw-decoder-<version>-windows-x64.zip` | nothing; you need not read on |
| the program with an RTL-SDR, Airspy, Airspy HF+, SDRplay or RX888 | `modern-cw-decoder-<version>-windows-x64-sdr.zip` | at most a USB driver; for an SDRplay the API of its manufacturer, for the RX888 its firmware file |
| the program with another receiver, for example a HackRF | `modern-cw-decoder-<version>-windows-x64.zip` | [SoapySDR and the driver](#installing-soapysdr-yourself-windows) |
| the web version with an RTL-SDR, Airspy, Airspy HF+, SDRplay or RX888 | `modern-cw-decoder-<version>-windows-x64-web-bridge.zip` | as in the second line |

`<version>` is the number of the release, for example 0.0.8. In every package the programs lie in the main folder and everything for the SDR in
the folder `sdr`. The names and this layout are new since 0.0.7; you can replace an old folder with the new one, because your settings are not in
it (only the firmware file of an RX888 is: [move it first](../tools/windows-sdr.md#rx888-and-rx888-mkii)).

The program with the SDR libraries has been tried on Windows with an SDRplay RSP1A. The other receivers and the bridge package have not been
tried with a real receiver yet.

## Three ways to use it

- **Receiver.** Like an SSB receiver: you set the dial to a frequency `F`, and a CW signal at `F + f` is heard as a tone `f`
  (the window is 150 to 3850 Hz above the dial). The normal decoder reads that tone, as it does for sound-card audio. It is
  cheap (a few per cent of one core) and the right choice for tuning to one station.
- **Band.** The program finds every CW signal in the receiver's bandwidth (up to a few hundred kHz) and decodes each one
  separately, up to 512 at once. By itself the program uses 32, 128 or 256 decoders, depending on the number of processor cores
  (up to 3, 4 to 7, 8 or more); by hand (Settings, **SDR**) you can set up to twice as many.
  You choose what is read: CW or RTTY. The more signals, the more it costs; when the computer cannot keep up, the program lowers the number and says so. Clicking the picture or a row of the table
  listens to that signal (a 600 Hz tone) on the selected sound output.
- **In the background**, beside your radio. You go on decoding the sound of the radio, and the SDR tells you what else is on the band:
  see [An SDR beside your radio](#an-sdr-beside-your-radio).

## Try it without hardware

In the program: **Settings, SDR**, set **Source** to **SDR receiver**, choose the receiver **Demo**, then **Start**. An SDR bar appears under the top
bar (dial, band buttons, plus and minus 1 kHz, the RF of the tone, state, overload, **Record IQ**). The demo has three stations, 700, 1200 and
1900 Hz above the dial: a CQ, a contest call and a conversation, each sent again and again. A recording is opened afterwards with **Open WAV…**. For
Band mode choose **Mode**, **Band (all signals)** in the same place, then **Start**; the frequency field and the band buttons set the centre of the
stream (about 45 kHz either side at 96 kS/s), and the demo has six stations there. The callsigns of the demo are never sent to your logger as
spots. From the command line: `cw-app --sdr` (Receiver) or `cw-app --band` (Band).
The picture of the band [zooms like the waterfall](features.md#zooming-the-waterfall), down to 1 kHz: Ctrl and the mouse wheel; Ctrl+Home shows the whole band again.

```
cw-cli sdr list
cw-cli sdr info   --device sim
cw-cli sdr watch  --device "sim:tone=400/0.5" --secs 5
cw-cli sdr record --device sim --secs 10 --out test.wav
cw-cli sdr decode --device file:test.wav --mode receiver --tune 7009700 --secs 10
cw-cli sdr decode --device file:recording.wav --mode band --secs 60
```

Devices: `sim[:noise=...,seed=...,tone=OFFSET/AMPLITUDE[/ON_MS/OFF_MS][+...],cw=OFFSET/AMPLITUDE/WPM/TEXT[+...]]` (the simulator; `cw=` is a
station that sends its text again and again, for example `cw=700/0.3/20/CQ DE DL1ABC K`; a comma ends the text and a plus starts the next
station, so the text holds neither), `file:PATH` (an IQ recording),
`helper` (the receiver of the helper `cw-sdr-soapy` that came with the program), `helper:PROGRAM [ARGUMENTS]` (another program that speaks the
helper protocol). A wrong `--label`, a helper that does
not answer or a device that cannot be opened ends the command with a message after `--open-timeout` seconds (10 by default)
and a non-zero exit code; it does not hang.

## With the SDR libraries inside (Windows)

1. Unzip the whole package and connect the receiver.
2. Windows may need the WinUSB driver for it (for an RTL-SDR it is usually set with Zadig).
3. **SDRplay only:** install the API of the manufacturer, version 3.15 or later ([SDRplay hardware API](https://sdrplay.com/hardware-api/)).
4. **RX888 only:** the package does not have the firmware file. Which folder it goes into depends on the USB port:
   see "RX888 and RX888 MkII" in [Portable Windows SDR packages](../tools/windows-sdr.md).
5. Check it: open PowerShell in the unzipped folder and run `.\sdr\cw-sdr-soapy.exe --self-check`. The last line must be `self-check: OK`.
6. Start `cw-app.exe`, open Settings, **SDR**, and choose the device. For the web version see [The web page](#the-web-page).

These packages use only their own SoapySDR, also when another one is installed on the computer. Everything else about them:
[Portable Windows SDR packages](../tools/windows-sdr.md); in the ZIP it is the file `sdr\SDR-RUNTIME.md`.

## Installing SoapySDR yourself (Windows)

This is for the standard package and a receiver that the SDR packages do not have, for example a HackRF. The
standard package contains the helper `sdr\cw-sdr-soapy.exe`. Check with `.\sdr\cw-sdr-soapy.exe --version`: it must say "with SoapySDR", not "stub".

1. Install SoapySDR for Windows (for example PothosSDR) and add its `bin` folder to `PATH`, so that `cw-sdr-soapy.exe` finds
   `SoapySDR.dll`.
2. Install the manufacturer's driver for your receiver and the SoapySDR module for it (for example SoapyHackRF for
   a HackRF).
3. Check the setup: `SoapySDRUtil --info` (the modules that are loaded) and `SoapySDRUtil --find` (your device is listed).
4. Check the helper from the program's folder: `.\sdr\cw-sdr-soapy.exe --version`, then `.\sdr\cw-sdr-soapy.exe --self-check` (see
   below); the last line must be `self-check: OK`.
5. Start `cw-app`, or run `.\cw-cli.exe sdr list --device helper`, and choose the device.

**"The SDR helper failed" in the standard package.** Without SoapySDR on the computer the helper `cw-sdr-soapy.exe` of this package does not start
at all, because `SoapySDR.dll` is missing. Install SoapySDR (steps 1 to 4), or take the package `modern-cw-decoder-<version>-windows-x64-sdr.zip`,
which has it inside.

On Linux the packages are `soapysdr-module-rtlsdr`, `soapysdr-module-airspy` and `soapysdr-module-airspyhf`, plus the udev
rules of the vendor.

## Receivers

The helper knows these families. The column **Module to install** is only for the standard package: the SDR packages have these modules inside.

| Receiver | SoapySDR driver | Module to install | Tuning | HF (160 to 10 m) |
|---|---|---|---|---|
| RTL-SDR (8 bit), plain | `driver=rtlsdr` | `soapyrtlsdr` (PothosSDR has it), WinUSB driver (Zadig) | about 24 to 1766 MHz | **no** |
| RTL-SDR Blog V3 | `driver=rtlsdr` | module and driver from the "Blog" release | tuner 24 to 1766 MHz | **yes**, through direct sampling below 24 MHz (the helper switches it) |
| RTL-SDR Blog V4 | `driver=rtlsdr` | module and librtlsdr from the "Blog" release | from 0 Hz (built-in upconverter) | **yes** |
| Airspy R2 / Mini (12 bit) | `driver=airspy` | `soapyairspy`, Airspy driver | about 24 to 1800 MHz | **no** |
| Airspy HF+ (Discovery) | `driver=airspyhf` | `SoapyAirspyHF`, Airspy HF+ driver | 9 kHz to 31 MHz and 60 to 260 MHz | **yes** |

The SDRplay RSP1A (`driver=sdrplay`, SDRplay API 3.15 or later with SoapySDRPlay3) and the RX888 (`driver=SDDC`) work through the generic SoapySDR path; they have no profile of their own yet.

- **Sample rate.** The program asks for a working rate of 96, 192 or 384 kS/s. A receiver that cannot run that slowly runs at
  its own rate (RTL-SDR 2.4 MS/s), and the helper reduces the stream by a whole divisor before it goes on, so the rest of the
  program sees an ordinary 96 to 384 kS/s stream. The rate you get can differ from the one you asked for (for example 200
  instead of 192 kS/s): it must be a multiple of 8 kHz and a divisor of the device's rate. That is intended.
- **Plain RTL-SDR and Airspy R2 / Mini cannot receive HF** (160 to 10 m) without an upconverter, and the program has no
  setting for an external converter's offset yet. Setting the dial below the tuning range gives a message that names the
  range, not silence.
- **RTL-SDR Blog V3 and V4.** The helper recognises them by the texts the driver reports about the hardware ("Blog V3" or "Blog
  V4"). For V3, below 24 MHz it turns on direct sampling (`direct_samp=2`) and turns it off again at 24 MHz and above. For V4
  the driver of the "Blog" release does the upconversion; with a generic driver V4 will not go below 24 MHz, and the refusal
  message says so. Direct sampling on V3 is not very sensitive (8 bit ADC, no preamplifier, no selectivity in front of it) and
  is open to aliases and strong broadcast stations; above about 14 MHz the bands are received in the second Nyquist zone. A
  band-pass or low-pass filter in front of it is a good idea.
- **Not done by the helper:** the frequency error of the receiver's crystal (a few to some ten ppm) is not corrected. It goes
  into spots: at 14 MHz, 10 ppm is 140 Hz. Only an SDR in the background is corrected, by comparing it with your radio.
- **Bias tee** (power for an active antenna from the antenna socket) is switched off after every start. Do not switch it on
  from this program unless you are sure of what is connected.

## The helper `cw-sdr-soapy` and its self-check

The helper is a separate program that `cw-app` and `cw-cli` start themselves; modules of the drivers load into it, not into the
program. If something does not work, run it by hand:

```
cw-sdr-soapy --version
cw-sdr-soapy --self-check                          # the first device found, about one second of reading
cw-sdr-soapy --self-check --device driver=sdrplay --rate 2000000 --seconds 5
```

The result is plain lines: the devices found, the sample format, the ranges, the values that were really set, a note that the
bias tee was switched off and read back, the number of frames, overflows and the peak. The last line is `self-check: OK` (exit
code 0) or `self-check: FAILED` (exit code 1). Open the device with a `driver=...` filter, as in the list from
`cw-cli sdr list --device helper:...`, because the full SoapySDR list does not always show everything.

The Windows packaging script runs `--version` and `--self-check` of the helper for information only (the result goes to
`SELFTEST.txt`): on a machine without SoapySDR and a device, `--self-check` always ends `FAILED`, and that is not a defect of the
package.

## The web page

The web page has no USB and no sockets, so it reads an SDR through a local bridge. Unzip the bridge package, connect the receiver and
start the bridge in PowerShell, in the folder of the package:

```powershell
.\cw-cli.exe bridge --sdr --sdr-device helper --sdr-dial 7030000 --allow-origin https://sp9eps.github.io
```

`--sdr-dial` is the frequency in Hz (7030000 needs a receiver that hears HF); there are also `--sdr-rate` and `--sdr-gain`. Without `--sdr-device` you get the simulator. If you serve the page
yourself, give its address instead (`--allow-origin http://localhost:8080`). On the page: Settings, **Audio**, **Receive from an SDR through the
bridge**, address `http://127.0.0.1:8765`. The page has the Receiver mode only; Band mode and the SDR in the background are in the desktop app.

You can put your logger or another tab in front of the page: it goes on receiving. Browsers slow down a tab that nobody sees, and
earlier versions lost 74% of the sound there. Now the sound has a path of its own: in eight minutes behind another tab none
was lost. That was measured in Chromium on Linux with the simulator. Windows, a minimised window, Firefox and a real receiver are not
measured yet; if sound is lost, the status bar says how many seconds.

## An SDR beside your radio

- **It listens in the background** (Settings, **Radio**, **SDR in the background**; off by default). You decode the sound of your radio as always,
  and the SDR reads the whole CW part of the same band. The Contest area then shows [the next stations](features.md#next-stations) outside your
  filter, and one key takes the radio there. In the Ragchew, Contest and DX areas it also finds [quiet places for your CQ](features.md#a-place-for-cq).
  - It needs a link to the radio through Hamlib or flrig, and a real receiver; the Demo does not work here.
  - The program moves the SDR to the band of the radio. It never moves the radio by itself.
  - The clock of an SDR is never exact. The first station that the radio and the SDR both hear gives the correction; until then the frequencies carry the mark
    **≈** and can be off by a few hundred Hz. If **Tune** misses the stations, press **Forget the correction** and check that RIT is off.
  - When the SDR stops, the program tries again every 15 seconds, and the decoding of your radio goes on.
  - In a contest this works like a skimmer: use it only in the Assisted category, unless the rules say otherwise.
  - It takes about 15% of one core with 16 stations (measured with simulated signals). Nobody has tried it yet with a real receiver beside a real
    radio: reports are welcome.
- **As a panadapter** (the setting **Follow the radio's frequency**, off by default): the SDR is the source of the sound, and its dial follows the radio
  (dial = the radio's signal minus 600 Hz), so what the radio is tuned to is heard at 600 Hz in the SDR.
- When the SDR receives in Receiver mode, the status bar shows `QRG ... SDR` (the dial plus the decoded tone), the
  waterfall axis is in RF kHz, and spots and the session log get the exact frequency. If a radio is connected too (`rigctld`
  or `flrig`), its PTT still mutes decoding.
- **Spots from Band mode** (desktop app): every signal has an exact RF frequency (centre of the stream plus the offset), and
  the readings of callsigns go to the spot server as in Receiver mode. Spots from your own decoder may change your category in
  a contest (Assisted); it is the same warning as when you turn spots on.

## RTTY in Band mode

In Band mode you choose what is decoded: **CW** or **RTTY** (Settings, **SDR**; CW by default; takes effect at the next Start). Earlier versions
had an option **Also decode RTTY** that read both; after the update Band mode starts with CW. With **RTTY** a pair of tones 170 Hz apart is
decoded (45.45, 50 or 75 Bd, mark is the upper tone, no automatic reverse polarity) and no CW model is needed. A spot of such a signal says
`RTTY` instead of `CW` and has no speed.

## Troubleshooting

| Symptom | What to check |
|---|---|
| `cw-sdr-soapy --version` says "stub" | A stub was built (without the `soapy` feature). It receives nothing. |
| `cw-cli sdr list --device helper:...` shows no devices | With an SDR package: does Windows have a USB driver for the receiver, and does the RX888 have its firmware file, and the SDRplay the API of its manufacturer? With SoapySDR of your own: does `SoapySDRUtil --find` see it? Is the manufacturer's driver installed? Is the module for it in the list of `SoapySDRUtil --info`? |
| "The receiver ... could not be opened" | Another program has it, or its driver refused; the words in brackets are the driver's. Close the other program and press Start again. |
| Lost frames (`lost` in `watch`) | USB 3 instead of a hub, a lower sample rate, close programs that load USB. In Band mode watch for the note "computer too slow" in the bar of the band: the program then works with fewer decoders. |
| `frequency ... is out of range (RTL-SDR tuners ...)` | A plain RTL-SDR and an Airspy R2 / Mini do not receive HF without a converter. Set the dial in the tuning range (for example 144.050 MHz), or use an RTL-SDR Blog V3 or V4, or an Airspy HF+. "not recognised as an RTL-SDR Blog V3 or V4" on a Blog dongle means the driver did not report "Blog V3/V4" about the hardware (look at the `device:` and `profile:` lines of `--self-check`; use the driver of the "Blog" release). |
| `direct sampling (direct_samp=2) was refused by the driver` | The SoapySDR module has no `direct_samp` setting (an older `soapyrtlsdr`): install the module of the "Blog" release. |
| Sample rate in the SDR bar differs from the chosen one | Intended for RTL-SDR and Airspy (see above). |
| Tracks vanish when the centre frequency changes | Intended: a new centre ends all tracks and detection starts again. |
| Receiver mode is silent | Is the signal within 150 to 3850 Hz above the dial? Is the dial on the right frequency (`--tune`)? Is the level too low? |
| The SDR in the background does not start | Is the radio connected through Hamlib or flrig? Is a real receiver chosen (**Refresh**)? Is the SDR already the main source in Settings, **SDR**? The line below the switch names the reason. |
| Memory grows after a long run | In Band mode the memory goes with the number of decoders: on a crowded band the whole program took about 0.9 GB with 128; with 256 the decoders alone took up to 1.3 GB, with 512 up to 2.3 GB (measured on Linux). Choose fewer in Settings, **SDR**, when that is too much. |
