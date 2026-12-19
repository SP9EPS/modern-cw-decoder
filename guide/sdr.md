# Receiving from an SDR

[Back to the README](../README.md)

Modern CW Decoder can decode CW live from the IQ stream of an SDR receiver. The program only **receives**; it never
transmits. The SoapySDR runtime and the drivers of your receiver are **not** shipped with the program: you install them
yourself (see below).

## Two modes

- **Receiver.** Like an SSB receiver: you set a frequency (the dot) `F`, and a CW signal at `F + f` is heard as a tone `f`
  (the window is 150 to 3850 Hz above the dot). The normal decoder reads that tone, as it does for sound-card audio. It is
  cheap (a few per cent of one core) and the right choice for tuning to one station.
- **Band.** The program finds every CW signal in the receiver's bandwidth (up to a few hundred kHz) and decodes each one
  separately, up to 32 at once. At 96 kS/s it costs about 20 % of one core. Clicking the picture or a row of the table
  listens to that signal (a 600 Hz tone) on the selected sound output.

## Try it without hardware

In the program: **Settings, SDR, SDR receiver**, choose the receiver **Demo**, **Start**. An SDR bar appears under the top
bar (dot, band buttons, plus and minus 1 kHz, the RF of the tone, state, overload, "Record IQ"). The demo sends three keyed
tones at 700, 1200 and 1900 Hz above the dot. A recording is opened afterwards with "Open WAV...". For Band mode choose
**Settings, SDR, Mode, Band (all signals)**, then Start; the "Centre (kHz)" field and the band buttons set the centre of the
stream (about 45 kHz either side at 96 kS/s). From the command line: `cw-app --sdr` (Receiver) or `cw-app --band` (Band).

```
cw-cli sdr list
cw-cli sdr info   --device sim
cw-cli sdr watch  --device "sim:tone=400/0.5" --secs 5
cw-cli sdr record --device sim --secs 10 --out test.wav
cw-cli sdr decode --device file:test.wav --mode receiver --tune 7009700 --secs 10
cw-cli sdr decode --device file:recording.wav --mode band --secs 60
```

Devices: `sim[:noise=...,seed=...,tone=OFFSET/AMPLITUDE[/ON_MS/OFF_MS][+...]]` (the simulator), `file:PATH` (an IQ
recording), `helper:PROGRAM [ARGUMENTS]` (a program that speaks the helper protocol). A wrong `--label`, a helper that does
not answer or a device that cannot be opened ends the command with a message after `--open-timeout` seconds (10 by default)
and a non-zero exit code; it does not hang.

## Installing SoapySDR and the drivers (Windows)

The Windows package contains `cw-sdr-soapy.exe` only when it was built with the `soapy` feature; otherwise it is a stub or
absent. Check with `cw-sdr-soapy.exe --version`: it must say "with SoapySDR", not "stub".

1. Install SoapySDR for Windows (for example PothosSDR) and add its `bin` folder to `PATH`, so that `cw-sdr-soapy.exe` finds
   `SoapySDR.dll`.
2. Install the manufacturer's driver for your receiver and the SoapySDR module for it (for example SDRplay API and
   SoapySDRPlay3 for an RSP1A).
3. Check the setup: `SoapySDRUtil --info` (the modules that are loaded) and `SoapySDRUtil --find` (your device is listed).
4. Check the helper from the program's folder: `cw-sdr-soapy.exe --version`, then `cw-sdr-soapy.exe --self-check` (see
   below); the last line must be `self-check: OK`.
5. Start `cw-app`, or run `cw-cli sdr list --device helper:cw-sdr-soapy`, and choose the device.

On Linux the packages are `soapysdr-module-rtlsdr`, `soapysdr-module-airspy` and `soapysdr-module-airspyhf`, plus the udev
rules of the vendor.

## Receivers

The helper knows these families.

| Receiver | SoapySDR driver | Module to install | Tuning | HF (160 to 10 m) |
|---|---|---|---|---|
| RTL-SDR (8 bit), plain | `driver=rtlsdr` | `soapyrtlsdr` (PothosSDR has it), WinUSB driver (Zadig) | about 24 to 1766 MHz | **no** |
| RTL-SDR Blog V3 | `driver=rtlsdr` | module and driver from the "Blog" release | tuner 24 to 1766 MHz | **yes**, through direct sampling below 24 MHz (the helper switches it) |
| RTL-SDR Blog V4 | `driver=rtlsdr` | module and librtlsdr from the "Blog" release | from 0 Hz (built-in upconverter) | **yes** |
| Airspy R2 / Mini (12 bit) | `driver=airspy` | `soapyairspy`, Airspy driver | about 24 to 1800 MHz | **no** |
| Airspy HF+ (Discovery) | `driver=airspyhf` | `SoapyAirspyHF`, Airspy HF+ driver | 9 kHz to 31 MHz and 60 to 260 MHz | **yes** |

The SDRplay RSP1A (`driver=sdrplay`, SDRplay API 3.x with SoapySDRPlay3) and the RX888 (`driver=SDDC`) work through the generic SoapySDR path; they have no profile of their own yet.

- **Sample rate.** The program asks for a working rate of 96, 192 or 384 kS/s. A receiver that cannot run that slowly runs at
  its own rate (RTL-SDR 2.4 MS/s), and the helper reduces the stream by a whole divisor before it goes on, so the rest of the
  program sees an ordinary 96 to 384 kS/s stream. The rate you get can differ from the one you asked for (for example 200
  instead of 192 kS/s): it must be a multiple of 8 kHz and a divisor of the device's rate. That is intended.
- **Plain RTL-SDR and Airspy R2 / Mini cannot receive HF** (160 to 10 m) without an upconverter, and the program has no
  setting for an external converter's offset yet. Setting the dot below the tuning range gives a message that names the
  range, not silence.
- **RTL-SDR Blog V3 and V4.** The helper recognises them by the texts the driver reports about the hardware ("Blog V3" or "Blog
  V4"). For V3, below 24 MHz it turns on direct sampling (`direct_samp=2`) and turns it off again at 24 MHz and above. For V4
  the driver of the "Blog" release does the upconversion; with a generic driver V4 will not go below 24 MHz, and the refusal
  message says so. Direct sampling on V3 is not very sensitive (8 bit ADC, no preamplifier, no selectivity in front of it) and
  is open to aliases and strong broadcast stations; above about 14 MHz the bands are received in the second Nyquist zone. A
  band-pass or low-pass filter in front of it is a good idea.
- **Not done by the helper:** the frequency error of the receiver's crystal (a few to some ten ppm) is not corrected. It goes
  into spots: at 14 MHz, 10 ppm is 140 Hz.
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

The web page has no USB and no sockets, so it reads an SDR through a local bridge:
`cw-cli bridge --sdr --allow-origin http://localhost:8080` (the simulator by default; for your own hardware add
`--sdr-device`, `--sdr-dial`, `--sdr-rate` and `--sdr-gain`). On the page: the Sound card, "Receive from SDR through the
bridge". The page has the Receiver mode only; Band mode is in the program.

## SDR together with a radio

- When the SDR receives in Receiver mode, the status bar shows `QRG ... SDR` (the dot plus the 600 Hz listening tone), the
  waterfall axis is in RF kHz, and spots and the session log get the exact frequency. If a radio is connected too (`rigctld`
  or `flrig`), its PTT still mutes decoding.
- **Panadapter behind the radio** (the setting "Follow the radio's frequency", off by default): the SDR dot follows the radio
  (dot = the radio's signal minus 600 Hz), so what the radio is tuned to is heard at 600 Hz in the SDR.
- **Spots from Band mode** (program only): every signal has an exact RF frequency (centre of the stream plus the offset), and
  the readings of callsigns go to the spot server as in Receiver mode. Spots from your own decoder may change your category in
  a contest (Assisted); it is the same warning as when you turn spots on.

## RTTY in Band mode

The option "Decode RTTY too" (Band mode, SDR card; off by default; takes effect at the next Start) adds RTTY tracks beside CW. A
pair of tones 170 Hz apart is decoded as RTTY (45.45, 50 or 75 Bd, mark is the lower tone, no automatic reverse polarity)
instead of as CW. A spot of such a track says `RTTY` instead of `CW` and has no speed.

## Troubleshooting

| Symptom | What to check |
|---|---|
| `cw-sdr-soapy --version` says "stub" | A stub was built (without the `soapy` feature). It receives nothing. |
| `cw-cli sdr list --device helper:...` shows no devices | Does `SoapySDRUtil --find` see it? Is the manufacturer's driver installed? Is the module for it in the list of `SoapySDRUtil --info`? |
| Lost frames (`lost` in `watch`) | USB 3 instead of a hub, a lower sample rate, close programs that load USB. In Band mode watch for the message that the weakest tracks are being closed. |
| `frequency ... is out of range (RTL-SDR tuners ...)` | A plain RTL-SDR and an Airspy R2 / Mini do not receive HF without a converter. Set the dot in the tuning range (for example 144.050 MHz), or use an RTL-SDR Blog V3 or V4, or an Airspy HF+. "not recognised as an RTL-SDR Blog V3 or V4" on a Blog dongle means the driver did not report "Blog V3/V4" about the hardware (look at the `device:` and `profile:` lines of `--self-check`; use the driver of the "Blog" release). |
| `direct sampling (direct_samp=2) was refused by the driver` | The SoapySDR module has no `direct_samp` setting (an older `soapyrtlsdr`): install the module of the "Blog" release. |
| Sample rate in the SDR bar differs from the chosen one | Intended for RTL-SDR and Airspy (see above). |
| Tracks vanish when the centre frequency changes | Intended: a new centre ends all tracks and detection starts again. |
| Receiver mode is silent | Is the signal within 150 to 3850 Hz above the dot? Is the dot on the right frequency (`--tune`)? Is the level too low? |
| Memory grows after a long run | In Band mode tracks are decoded in pieces of 300 seconds; a 30 minute run stayed under 147 MB with 32 tracks. |
