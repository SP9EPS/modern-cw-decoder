<div align="center">

**English** · [Polski](README.pl.md)

# Modern CW Decoder

**A Machine Learning Morse (CW) decoder for radio amateurs: in your web browser with nothing to install, and as a Windows desktop version for better integration with third-party tools and CAT control (soon).**

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Download for Windows](https://img.shields.io/badge/download-Windows%20x64-0078D6.svg)](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)
[![Try it in the browser](https://img.shields.io/badge/try%20it-in%20the%20browser-2ea44f.svg)](https://sp9eps.github.io/modern-cw-decoder/)
[![Made with Rust](https://img.shields.io/badge/made%20with-Rust-orange.svg)](https://www.rust-lang.org)
[![WebAssembly](https://img.shields.io/badge/runs%20on-WebAssembly-654FF0.svg)](https://sp9eps.github.io/modern-cw-decoder/)

**[Open in your browser](https://sp9eps.github.io/modern-cw-decoder/)** &nbsp;·&nbsp; **[Download for Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**

<img src="assets/screenshots/app-contest-light.png" alt="Modern CW Decoder in the Contest area, light theme: decoded exchanges, callsign chips and the exchange card" width="860">

</div>

**[Feature manual with screenshots](guide/features.md)**: every feature, step by step.

---

## Why another CW decoder?

Experienced operators do not read CW by timing dots; they recognise the rhythm and the
context. Classic decoders cannot do that. A **Machine Learning** model can learn it: instead
of fixed timing rules, it learns from millions of examples what CW sounds like, much as you
learned it by ear. Small models now run comfortably on an ordinary PC, and the same program
runs natively on Windows and inside a browser tab. Modern CW Decoder is built on that idea,
for ragchew, contests and DX pile-ups.

**New: Learn mode teaches you on the live band, not on a simulation.** Typical learning apps
play generated text. Learn mode (the fourth work area) lets you practise on real stations
that are on the air right now, with real noise, fading and real fists, and the decoder acts
as your answer key: you read by ear first, and the text appears only after a delay you set.
See [Learn](#learn-practise-reading-cw-on-the-live-band).

**The goal is human level performance**: decoding at the level of a skilled human operator.
It is a goal, not a result we can claim yet. Here is what has been measured so far.
On real contest recordings the decoder found the callsign of 55.1% of the calling stations
and 77.3% of the run stations in the logs (see [How well it works](#how-well-it-works)).
On simulated audio it makes 0.0% to 2.1% character errors in the tests listed there.
What has **not** been measured: a head-to-head comparison with human operators copying the
same recordings, and results for signals at the edge of readability on the real band.
Until we do, treat the text as help and check what matters to you.

## Learn mode: copy CW from real stations, with an answer key

Learn is the fourth work area (Ctrl+4; Alt+4 in the browser). It trains your ear on **real stations on the air right
now**, not on generated text, and the decoder is your answer key. It has **three ways to practise**, set with the reveal
delay (`[` and `]`):

1. **Words.** The text of a station appears one word behind your ears: you read first, then check.
2. **Characters.** The same, but only a few characters behind: for a faster, tighter check.
3. **Blind.** Nothing shows until you press `R`: copy on paper or in your head, then reveal everything.

What makes it more than a trainer:

- **Replay and loop** of the last 5 minutes (5, 10 or 20 seconds, from the last word, loop a fragment), with the text following the sound.
- **Slow-down** to 75, 50 or 35 % **without changing the pitch**, and **Farnsworth** spacing.
- **Own tone:** every station at the same comfortable pitch through a narrow filter.
- **Stations card** with a traffic light (green, yellow, red) against your level (beginner 10, intermediate 18, advanced 28 WPM); it never shows the text.
- **Helpers** on separate switches: dots and dashes, hover explanations of abbreviations and Q-codes, and a **callsign quiz**.

See [Learn](#learn-practise-reading-cw-on-the-live-band) for the full list and the honest limits.

## Highlights

- **A Machine Learning model, not a set of timing rules.** A small neural network
  (about 0.57 million parameters; think of it as a very compact ear trained on many examples) turns the audio spectrum into
  characters. It needs no manual speed setting and is built for 8 to 50 WPM, hand
  keying, fading, static crashes and neighbouring stations. On our hardest simulated
  test set it makes about 10% character errors, where a classic timing decoder makes
  about 73%. See [How well it works](#how-well-it-works).
- **Checked on the real band.** The model was chosen on hours of real recordings from
  CW contests, scored against Reverse Beacon Network spots.
- **Ragchew, Contest, DX and Learn work areas.** Each area has a side card for that kind of
  operating: QSO notes, the contest exchange, the DX station's rhythm, or the list of
  stations you can practise on.
- **Learn: practise reading CW on the live band.** The decoder is the answer key: you
  listen and try to read, and the text appears only after a delay you set. Replay,
  loop, slow-down without changing the pitch, a tone of your own, Farnsworth spacing
  and a callsign quiz are included. See [Learn](#learn-practise-reading-cw-on-the-live-band).
- **Contest Radar.** In contests (CW and RTTY) a card lists the stations in the received
  slice with their phase of the transmission (CQ, exchange, request to repeat, probably
  finished), and a short "Next stations" queue suggests whom to listen to next. The
  suggestions are hints for reading; nothing is sent to the radio or to your logger.
  See [Contest Radar](#contest-radar-and-next-stations).
- **One signal, all signals, or RTTY.** Decode the signal you tuned to, every signal
  in the audio passband at once, or switch to RTTY.
- **Own-call alarm.** A banner (and an optional sound) when your callsign, something one
  character away from it, or a fragment like `SP9?` is heard. You can also watch for
  other callsigns, for example a DXpedition.
- **Context that never hides the raw copy.** After each transmission a language model and
  the Super Check Partial callsign database can correct the text. Corrected characters
  are underlined, and the original reading is always one hover away.
- **Shows how sure it is.** Uncertain characters are grey, unreadable ones become `?`,
  and the decoder's second choice can be shown next to a character.
- **Text for N1MM Logger+.** Decoded text goes to N1MM's CW Reader window over a virtual
  serial port (TNC engine).
- **Light on your PC.** No GPU needed: the neural decoder uses under 1% of one CPU core
  per signal.
- **Private by design.** The desktop app makes no network connections; the web version
  processes audio in your browser and never sends it anywhere.
- **Always know what it is doing.** The first item in the status bar says in one word and
  one symbol whether it is stopped, receiving, waiting for a signal, overloaded or
  playing a file.
- **16 interface languages**, dark, light, night and high-contrast themes (the calm look
  is the default), a colour-vision-friendly palette, ten waterfall looks, and full
  keyboard control.

<p align="center"><img src="assets/screenshots/web-status-light.png" alt="The status bar shows in one word and one symbol whether the program is receiving, waiting for a signal or overloaded" width="860"><br><sub>Receiving, waiting for a signal, overload: the first item of the status bar.</sub></p>

## How well it works

### On real contest recordings

We played four real recordings from CW contests (20 m, 10 m and 40 m) to Modern CW Decoder
and scored them against the contest logs: 20,268 logged contacts. For each contact we
checked whether the callsign appeared in the contact's time window, near the run
station's frequency. Modern CW Decoder shows every word it decodes, so a callsign counts
as found when it appears among those words.

| Real contest recordings, 20,268 logged contacts | Modern CW Decoder (model v6) |
|---|---:|
| Callsign of the **calling station** found | **55.1%** |
| Callsign of the **run station** found | **77.3%** |

### On simulated and recorded audio

The decoder was told the signal's frequency and used its default settings.

| Test | Modern CW Decoder (model v6) |
|---|---:|
| Short contest-style transmissions, simulated (150 clips, −6 to +20 dB, 12 to 45 WPM): character errors | **2.1%** |
| Long hand-keyed transmissions, simulated (6 × about 5 min, 0 to +20 dB): character errors | **1.7%** |
| Long machine-sent transmissions, simulated (6 × about 5 min, 0 to +20 dB): character errors | **0.0%** |
| Band noise with no signal: false characters per minute | **0.5** |
| Real recording of a pile-up (4 stations, 3.5 min): callsigns copied exactly | **12** |

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-dx-light.png" alt="DX area in the light theme: the DX card with the listening frequency, rate and worked stations, and the own-call alarm"></td>
    <td width="50%"><img src="assets/screenshots/app-ragchew-light.png" alt="Ragchew area in the light theme: transcript and automatic QSO notes"></td>
  </tr>
  <tr>
    <td align="center"><b>DX</b>: who the DX station works, where it listens, and the own-call alarm</td>
    <td align="center"><b>Ragchew</b>: a readable transcript and QSO notes filled in for you</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-rtty-light.png" alt="RTTY mode in the light theme: mark and space tones on the waterfall and the decoded text"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-light.png" alt="The web version in the Contest area, light theme"></td>
  </tr>
  <tr>
    <td align="center"><b>RTTY</b>: the same window for teleprinter signals</td>
    <td align="center"><b>Web version</b>: the same interface in a browser tab</td>
  </tr>
</table>

All screenshots show simulated signals with made-up callsigns.

**Prefer a dark screen?** Every area also comes in a dark theme (Settings, Appearance):

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-contest-dark.png" alt="Contest area in the dark theme"></td>
    <td width="50%"><img src="assets/screenshots/app-dx-dark.png" alt="DX area in the dark theme"></td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-rtty-dark.png" alt="RTTY mode in the dark theme"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-dark.png" alt="The web version in the dark theme"></td>
  </tr>
</table>

## Try it in your browser

The web version is the same decoder (Rust compiled to WebAssembly) with the same
interface as the desktop app. Nothing is installed and nothing is uploaded: the audio
stays in your browser. After the first visit it also works offline.

<p align="center"><img src="assets/screenshots/web-ragchew-light.png" alt="The web version in the Ragchew area, light theme" width="760"></p>

**[Open Modern CW Decoder in your browser](https://sp9eps.github.io/modern-cw-decoder/)**

Use Chrome or Edge on a computer. Feed it from the microphone input (your radio's audio)
or open a WAV file. Sending text to N1MM from the browser uses Web Serial, which only
Chrome and Edge have.

The page also has a layout for a phone (window up to 600 px wide): larger touch targets
(at least 44 by 44 px), the settings behind a gear button, and a status bar that wraps to
a second row. The desktop app has no phone layout; its window is never that narrow.

<p align="center"><img src="assets/screenshots/web-phone-light.png" alt="The web version on a phone (390 by 844 px): large buttons, the areas, the waterfall and the decoded text" width="300"></p>

## Desktop app for Windows

The desktop app (`cw-app.exe`) is a native program for 64-bit Windows. It
listens to any sound card input (your radio's audio, a USB codec, or a virtual audio
cable) and can also decode WAV files: drag one onto the window.

**[Download for Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**: unzip the archive and start `cw-app.exe`. The
archive contains the app, the command-line tool `cw-cli.exe`, the model and the data
files. You can also [build it yourself](guide/building.md).

### Quick start

1. [Download](https://github.com/SP9EPS/modern-cw-decoder/releases/latest), unzip and start `cw-app.exe`.
2. The first-start tutorial asks for your callsign (for the alarm; you can skip it) and
   the audio input. Press **Check level** and keep peaks below −6 dBFS.
3. Choose a work area on the top bar: **Ragchew**, **Contest**, **DX** or **Learn** (Ctrl+1/2/3/4).
4. Press **Start** (Ctrl+Shift+Enter). In **One** mode, click a signal on the waterfall
   to tune to it.
5. Read the transcript. Click a callsign to copy it.

Radio tips: a CW filter of roughly 500 Hz to 2.4 kHz, fast AGC or AGC off, and no
overload. The status bar tells you if the level is too quiet or too loud.

## Modes and work areas

Two independent choices on the top bar: **what to decode** (One / All / RTTY) and
**what kind of operating you are doing** (Ragchew / Contest / DX / Learn). In short:

| | What it does | Good for |
|---|---|---|
| **One** | Decodes the signal at the set frequency. Click the waterfall or use the arrow keys to tune; automatic tuning (AFC) follows small drift. | Everyday operating, one QSO at a time |
| **All** | Finds every CW signal in the passband and gives each its own channel (up to 8 by default, 16 max), with frequency, speed and text. | Watching a band segment; a helper mode |
| **RTTY** | Receives RTTY (ITA2): 45.45, 50 or 75 baud, shifts from 85 to 850 Hz, normal or reversed. | RTTY contests and listening |
| **Ragchew** | Transcript split into overs; QSO notes (name, QTH, RST, rig, power, antenna, weather, age) picked out of the text. | Conversations |
| **Contest** | Exchange card with CALL, RST and zone, serial number or other field; repeats are voted; zone checked against the callsign's country. Contest Radar and a queue of next stations. Catalogue of 9 contests (CW and RTTY) with rule notes. | Contests, next to your logger |
| **DX** | DX card: the stations the DX has worked, its rate in QSOs per hour, and where it listens (`UP 2`); the DX callsign is watched like your own. | DXpeditions and pile-ups |
| **Learn** | The decoder as an answer key: text is hidden until a delay you set, with replay, loop, slow-down and a quiz. Needs a live input. | Learning to read CW from the band |

<p align="center"><img src="assets/screenshots/web-rtty-light.png" alt="RTTY in the Contest area of the web version: the exchange card, callsign chips and the Radar row with the phase of the QSO" width="860"></p>

Details, settings and what each option is for: [Modes and work areas](guide/modes.md). Every feature step by step, with screenshots: [Feature manual](guide/features.md).

**Contest rules.** Using a CW decoder can change your entry category, and decoding many
signals at once counts as a multi-channel decoder in some contests. The program shows a
note for each contest in its catalogue, but always check the current rules yourself.

## Learn: practise reading CW on the live band

The fourth work area (Ctrl+4; Alt+4 in the browser) is for learning to copy CW from real
transmissions. You listen and try to read on your own; the decoder's text shows up only
after a short delay (default one word), so it works as an answer key. Nothing is typed in
and no statistics are kept. It needs a live source (a sound-card input); WAV files have no
monitor. Use headphones: with speakers the microphone hears the sound and feeds it back.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-learn-light.png" alt="Learn area of the desktop app: reveal delay, aids, replay row with Farnsworth and the keying strip"></td>
    <td width="50%"><img src="assets/screenshots/web-learn-light.png" alt="Learn area of the web version with the replay, speed and Farnsworth row"></td>
  </tr>
  <tr>
    <td align="center"><b>Desktop app</b>: the replay, speed and Farnsworth row</td>
    <td align="center"><b>Web version</b>: the same row in the browser</td>
  </tr>
</table>

- **Reveal delay.** Letters not yet revealed show as dots. Set the delay in words or
  characters, or go **blind** (nothing shows until you press `R`).
- **Replay and loop.** The last 5 minutes of sound are kept: repeat the last 5, 10 or 20
  seconds, or from the last word, pause, loop a fragment, and jump back to live. The text
  follows the sound.
- **Slow down** the replay to 75, 50 or 35 % **without changing the pitch**, or let
  **auto tempo** (off by default) keep a station below the speed you can read.
- **Own tone.** Play every station at the same comfortable pitch (default 600 Hz),
  through a narrow filter. The decoder still gets the original audio.
- **Farnsworth.** In replays, loops and after a pause, only the gaps between characters
  and words are stretched; the characters keep their speed and pitch.
- **Stations card.** It lists the open channels with frequency, speed and strength, plus a
  traffic light: green (within your speed limit and strong enough), yellow (borderline),
  red (too hard: too fast or too weak, so the answer key is uncertain) or grey (not
  enough characters yet). It does not show the stations' text, so it does not give the
  answer away. Pick a level (beginner 10, intermediate 18, advanced 28 WPM) or set your
  own limits.
- **Helpers under the text,** each on its own switch: a strip with the real dots and
  dashes, explanations of abbreviations, Q-codes and prosigns on hover, where a station
  is from, a "this is the Nth repeat" note, and a speed and strength trace.
- **Quiz** (off by default): after a finished exchange it asks for the callsign, with
  four answers (`1` to `4`).

Honest limits: **the answer key is the decoder's reading and can be wrong**, even where
there is no `?`; with a weak signal and high speed treat it as a hint. The traffic-light
thresholds were measured on simulated signals, not on the real band. Live monitoring
delays, the sound of the slow-down and of the pitch change, and loop joins have not been
checked on real hardware or on Windows. In the web version the SDR receiver cannot be
monitored through the bridge (the desktop app can).

## Contest Radar and next stations

In the **Contest** area a **Radar** card sits under the exchange card. It lists the
stations in the received slice (up to 40, lowest frequency first): frequency, callsign
(`?` when unsure), speed (CW) or baud and shift (RTTY), level, age of the last reading, and
the **phase** of the latest transmission: CQ, exchange, request to repeat (`AGN`, `?`,
`QRZ?`) or probably finished (`TU`, `73`, `SK`). Each phase says whether it is a fact
(read from the words) or a guess. When the evidence is weak the Radar says "no phase
recognised". It only shows what was heard: it does not decide who answered whom.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-radar-light.png" alt="Contest Radar: stations with frequency, callsign, speed, level and phase, the queue of next stations and the end-of-QSO forecast"></td>
    <td width="50%"><img src="assets/screenshots/app-radar-light.png" alt="The Radar card in the desktop app in the All mode"></td>
  </tr>
  <tr>
    <td align="center"><b>Web version</b>: the Radar with the queue and the forecast</td>
    <td align="center"><b>Desktop app</b>: the Radar card in the All mode</td>
  </tr>
</table>

- **Next stations.** At the top of the card: up to three proposals, and one you can pin.
  Keys (Contest area only): `N` next, `F` pin or unpin, `K` skip until its next CQ, `H`
  listen (sets the program's tone to that station, **nothing goes to the radio**), `B`
  back. In the DX area the queue is on the DX card, with buttons only.
- **Smart S&P scoring.** Under "Scoring settings" (collapsed by default) you set your own
  speed and a strategy: *easy contact*, *fast contact* or *low competition*. Each station
  gets a group (a possible window right after its CQ, get ready, watch), 0 to 100 points
  and the reasons. Points show your preference under the chosen strategy, **not the
  chance of a contact**.
- **End-of-QSO forecast** (experimental, off by default, CW only). For a station that
  repeated the same cycle at least three times in this session, it shows roughly how many
  seconds the closing will last. A guess from that station's earlier cycles; none when
  the evidence is weak.
- **Magic Selection and Magnifier** (key `Z`, or the right mouse button or a drag on the
  waterfall). Mark a rectangle of time and frequency (by default the last 6 seconds, about
  150 Hz either side of the tuning), listen to it filtered, optionally in your own tone and
  slower, and read it again. The second reading appears next to the original, with
  differing words marked, and never goes into the main text. It needs a live input.
- **RTTY too.** The Radar, the phase of the transmission and the callsign marks (√ and ≈
  from the Super Check Partial list) work for RTTY, and for **CQ WW RTTY** the exchange
  card reads the second field (state or province) after the zone.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-magnify-light.png" alt="Magic Selection in the web version: a rectangle on the waterfall and the original and second reading side by side"></td>
    <td width="50%"><img src="assets/screenshots/app-magnify-light.png" alt="Magic Selection in the desktop app: the Magnifier panel with both readings"></td>
  </tr>
  <tr>
    <td align="center"><b>Web version</b>: the Magnifier panel</td>
    <td align="center"><b>Desktop app</b>: the Magnifier panel</td>
  </tr>
</table>

Honest limits: **every measurement of the Radar and the queue was made on simulated
signals; nothing was measured on recordings from the real band.** The queue and the Radar
can be late or can miss a station, so they do not replace your ears. The forecast met its
thresholds only on two evaluation seeds and is sensitive to the seed, which is why it is
off by default. Magic Selection's second reading is on the raw excerpt, with no filter.
The decoder's reading can be wrong even without a `?`. Working with N1MM during a real
contest has not been tried.

## Waterfall views

The waterfall can run in either direction, and its looks are a matter of taste, not of
decoding: the picture is display only and never changes what is decoded.

- **Vertical or horizontal.** Vertical is the classic waterfall: frequency across, time
  running down. Horizontal turns it by 90 degrees: time runs from right to left, as in a
  strip chart, frequency is on the vertical axis, and a callsign label sits at the tone of
  each signal (with a card per channel in **All** mode). Choose it with **Waterfall
  direction**.
- **Ten looks** on the **Waterfall** button (below the picture, on the right): **Classic**
  (the default), **Ice**, **Magma**, **Neon**, **Amber CRT**, **Green phosphor**,
  **Viridis**, **Aurora**, **Paper** (light background, dark ink) and **Ridges** (a profile
  line per row instead of pixels).
- **Ready sets** (**Calm**, **Lively**, **Retro CRT**) set the animation in one click:
  smooth or stepped scrolling, fading of old rows, glow, and a flash at the edge when a
  station keys. The speed of the picture is set separately for each direction.
- **Auto scale.** With **Auto** on (the default) the picture keeps its own range: the noise
  stays dark, the signals stand out and never wash out to white, whatever the receiver's
  gain. **Contrast** and **brightness** are still yours to adjust.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-wf-vertical.png" alt="Vertical waterfall: frequency across, time down"></td>
    <td width="50%"><img src="assets/screenshots/web-wf-horizontal.png" alt="Horizontal waterfall: time from right to left, frequency on the vertical axis, a label at the tone"></td>
  </tr>
  <tr>
    <td align="center"><b>Vertical</b>: frequency across, time down</td>
    <td align="center"><b>Horizontal</b>: time from right to left, labels at the tones</td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%"><img src="assets/screenshots/web-look-ice.png" alt="Waterfall look Ice"></td>
    <td width="33%"><img src="assets/screenshots/web-look-magma.png" alt="Waterfall look Magma"></td>
    <td width="33%"><img src="assets/screenshots/web-look-amber.png" alt="Waterfall look Amber CRT"></td>
  </tr>
  <tr>
    <td align="center"><b>Ice</b></td>
    <td align="center"><b>Magma</b></td>
    <td align="center"><b>Amber CRT</b></td>
  </tr>
  <tr>
    <td width="33%"><img src="assets/screenshots/web-look-viridis.png" alt="Waterfall look Viridis"></td>
    <td width="33%"><img src="assets/screenshots/web-look-paper.png" alt="Waterfall look Paper"></td>
    <td width="33%"><img src="assets/screenshots/web-look-ridges.png" alt="Waterfall look Ridges"></td>
  </tr>
  <tr>
    <td align="center"><b>Viridis</b></td>
    <td align="center"><b>Paper</b></td>
    <td align="center"><b>Ridges</b></td>
  </tr>
</table>

The desktop app has the same views and settings, here with the horizontal waterfall in
the Contest area:

<p align="center"><img src="assets/screenshots/app-wf-horizontal.png" alt="The desktop app with the horizontal waterfall in the Contest area, All mode with a card per channel" width="860"></p>

## Bar mode

Press **Bar** (Ctrl+.) to shrink the program to a narrow bar with the newest decoded words,
the speed and the signal level. Put it just above or below your logger's entry window and
keep operating; the same shortcut (Ctrl+.) or the button on the bar (**Window** in the desktop app) brings the full window back.

- **Desktop app:** the bar is always on top of other windows. The full window can also be
  kept on top with **On top** (Ctrl+T).
- **Web version:** in Chrome and Edge the bar opens as its own small window that stays on
  top of other windows; in browsers without that feature the page folds into a bar in
  place.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-bar.png" alt="The desktop app as a narrow always-on-top bar"></td>
    <td width="50%"><img src="assets/screenshots/web-bar.png" alt="The web version as a bar"></td>
  </tr>
  <tr>
    <td align="center"><b>Desktop app</b>: always on top</td>
    <td align="center"><b>Web version</b>: the same bar</td>
  </tr>
</table>

## Friendly to your logger

Decoding is only half of the work: the callsign still has to get into the log. So the
callsigns are made easy to grab.

- **Click a callsign to copy it.** A click on a callsign in the text, in the **Callsigns**
  list or on a card puts it on the clipboard, and the status bar says `copied DL1ABC`.
  Then paste it into your logger's callsign field.
- **Ctrl+Shift+C** copies the newest callsign without the mouse. In the Contest area it
  takes the station from the exchange card first. Your own callsign is never copied.
- **The exchange card** keeps the run station and the caller apart, with CALL, RST and the
  zone or serial number in large type; click a field to copy it. A zone that does not
  match the callsign's country is flagged.

<table>
  <tr>
    <td width="65%"><img src="assets/screenshots/web-click-copies.png" alt="A click on the callsign DL1ABC in the Callsigns list: the status bar shows copied DL1ABC"></td>
    <td width="35%"><img src="assets/screenshots/web-card-exchange.png" alt="The exchange card: run station and caller, with CALL, RST and zone"></td>
  </tr>
  <tr>
    <td align="center"><b>One click</b> and the callsign is on the clipboard</td>
    <td align="center"><b>Exchange card</b>: ready to log</td>
  </tr>
</table>

## 16 languages

The whole interface, including the tutorial and the tips, comes in 16 languages: English,
Polish, German, French, Spanish, Italian, Portuguese (Portugal and Brazil), Dutch,
Swedish, Czech, Ukrainian, Russian, Chinese, Japanese and Korean. Choose one in Settings,
**Appearance**; the desktop app also starts in the language of your system. Both versions
have the same texts.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-settings-light.png" alt="The Settings window of the web version, Context tab: the catalogue of contests with the rule note"></td>
    <td width="50%"><img src="assets/screenshots/app-settings-light.png" alt="The Settings window of the desktop app, Context tab"></td>
  </tr>
  <tr>
    <td align="center"><b>Web version</b></td>
    <td align="center"><b>Desktop app</b></td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-lang-pl.png" alt="The web version in Polish"></td>
    <td width="50%"><img src="assets/screenshots/web-lang-de.png" alt="The web version in German"></td>
  </tr>
  <tr>
    <td align="center"><b>Polski</b></td>
    <td align="center"><b>Deutsch</b></td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-lang-ja.png" alt="The web version in Japanese"></td>
    <td width="50%"><img src="assets/screenshots/web-lang-ru.png" alt="The web version in Russian"></td>
  </tr>
  <tr>
    <td align="center"><b>日本語</b></td>
    <td align="center"><b>Русский</b></td>
  </tr>
</table>

## N1MM Logger+ integration

Modern CW Decoder can write the decoded text to a serial port that N1MM Logger+ reads as a
TNC, so the text appears in N1MM's **CW Reader** window. You need a pair of virtual serial
ports (for example com0com): one end for the decoder, the other for N1MM.

- Desktop app: Settings, **N1MM** tab, TNC port (e.g. `COM16`), **Connect**.
- Web version: Settings, **N1MM** tab, **Connect TNC port** (Chrome or Edge, Web Serial).
- Works in **One** mode (one text stream per port).
- The decoder only writes text. It does not key your radio, does not read anything from
  N1MM, and does not send spots.

Step by step: [N1MM Logger+](guide/n1mm.md).

## How it was built

The decoder is written in Rust: digital signal processing, the neural network runtime
(ONNX through `tract`, so no Python and no GPU), the language model and callsign logic
for context, and the desktop interface. The same core runs in the Windows app and,
compiled to WebAssembly, in the browser, where the page itself is plain JavaScript.

The Machine Learning model learns from a **CW simulator** that produces millions of varied clips:
machine and hand keying (straight key, bug, paddle), 8 to 50 WPM, noise, fading, static
crashes, neighbouring stations, and the receiver's filter and AGC. Every clip comes with
a perfect transcript, so the model learns from the truth, never from its own guesses.

The proof is on the real band. The author recorded a CW contest
weekend on several bands with a wideband SDR receiver, and model
candidates are scored on those recordings automatically against Reverse Beacon Network
spots: tens of thousands of spotted transmissions on the contest Sunday alone. The
current model, `cw-v1-s-v6`, became the default because it copied more of the spotted
callsigns than the model before it.

Every change to the code must also pass frozen test sets and quality gates before it is
accepted.

Like any decoder, it reads clear signals best: check the callsigns and exchanges that
matter to you.

## FAQ

<details>
<summary><b>Does it transmit or key my radio?</b></summary>

No. It only receives. The serial port is used only to write decoded text for N1MM.
</details>

<details>
<summary><b>Which radios work?</b></summary>

Any radio whose audio reaches your computer: a sound card input, a built-in USB audio
codec, or a virtual audio cable. Receiving an SDR directly (via SoapySDR) is
**experimental**: it works on a simulated receiver and on files, but has not yet been
tried on a real device, so do not count on it. See [SDR](guide/sdr.md).
</details>

<details>
<summary><b>Does it send spots to a cluster?</b></summary>

No. It is an assistant for one operator at the radio. The **All** mode decodes every
signal in your audio passband, but it makes no connection to the cluster network. There
is an optional local telnet server on your own computer for your logger (off by default);
spots from your own decoder can affect your category in a contest (Assisted).
</details>

<details>
<summary><b>Do I need a GPU or a fast PC?</b></summary>

No. A normal 4-core PC runs it with a lot of headroom.
</details>

<details>
<summary><b>Does it learn from my recordings?</b></summary>

No, nothing is learned automatically and nothing leaves your computer. You can choose to
send a recording with an issue report (see below).
</details>

<details>
<summary><b>Can I use it in a contest?</b></summary>

That depends on the contest rules. In many contests a CW decoder means an Assisted entry,
and decoding many signals at once can be forbidden outside the Unlimited category. The
program shows a note for each catalogued contest, but the current rules are what count.
</details>

<details>
<summary><b>Where are my files?</b></summary>

Optional session logs and audio go to `Documents\ModernCwDecoder\sessions`. They contain
other stations' callsigns, so do not publish them without consent.
</details>

More: [FAQ](guide/faq.md).

## Report a problem

Bad decoding is the most useful report you can send. Please
[open an issue](https://github.com/SP9EPS/modern-cw-decoder/issues) and include:

- **a short recording** (a WAV, 10 to 60 seconds) of the signal that was decoded wrongly,
  and what was really sent if you know it. Tip: **Ctrl+B** marks the last 15 seconds as
  decoded wrongly in the session log, and the **Record** button saves the input audio;
- the **version** (Settings, About; or `cw-cli --version`) and whether it was the desktop
  app or the web version (and which browser);
- your **settings**: work area, One / All / RTTY, decoder, context on or off;
- the radio, filter and AGC settings, and the band and mode of operating.

Recordings of other stations are their transmissions: share only short snippets, and
only what you are comfortable sharing.

## Contributing

Ideas, bug reports and pull requests are welcome. Before a larger change, open an issue
so we can talk about it. The checks to run before a pull request are listed in
[Building](guide/building.md#checks).
See also [CONTRIBUTING.md](CONTRIBUTING.md), including how to fix a translation.

## Credits

- **Super Check Partial** ([supercheckpartial.com](https://supercheckpartial.com)): the
  callsign database (`MASTER.SCP`) used for context and callsign checks. It is downloaded
  when the program is built and is not part of this repository.
- **Reverse Beacon Network** ([reversebeacon.net](https://www.reversebeacon.net)): RBN
  data was used in developing the decoder, for evaluating and tuning it on real band
  recordings.
- **cty.dat** country files by AD1C (licence in `databases/cty-LICENSE.txt`).
- **SCOWL** English word list (levels up to 60; Kevin Atkinson and the sources named in the licence; modified, see the header) for the word bonus of "Revise as it goes" (licence in `databases/scowl-LICENSE.txt`, shipped next to the list).
- Built with [Rust](https://www.rust-lang.org), [tract](https://github.com/sonos/tract),
  [egui/eframe](https://github.com/emilk/egui) and [cpal](https://github.com/RustAudio/cpal),
  among many other open-source crates.

Author: **SP9EPS** ([QRZ.com](https://www.qrz.com/db/SP9EPS)).

## License

Code and model: [Apache License 2.0](LICENSE). The model is distributed as
`models/v7/modern-cw-model-v7.zip` under the same licence. `MASTER.SCP` and `cty.dat`
have their own terms.

<div align="center">

**73 and good copy!**

</div>
