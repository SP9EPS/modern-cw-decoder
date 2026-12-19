# Modes and work areas

[Back to the README](../README.md) · [Feature manual with screenshots](features.md)

The top bar has two independent choices:

- **what to decode**: **One**, **All** or **RTTY** (Ctrl+M switches One/All, Ctrl+Y switches CW/RTTY);
- **what kind of operating you are doing**: **Ragchew**, **Contest**, **DX** or **Learn** (Ctrl+1, Ctrl+2, Ctrl+3,
  Ctrl+4; in the browser also Alt+1/2/3/4, because the browser may take Ctrl+1/2/3/4 for its tabs).

Each work area keeps its own settings (context, text size, side card, waterfall height). Switching areas keeps the
text you already have. The desktop app and the web version have the same areas, modes and wording.

## What to decode

### One

The decoder follows one signal: the one at the set frequency. Click a signal on the waterfall to tune to it, or use
the arrow keys (Shift with an arrow is five steps). Automatic tuning (AFC) follows small drift within a range you set
in Settings, Audio.

Use it for normal operating: one QSO, one station, best quality. This is also the only mode that sends text to
N1MM (one text stream per port).

### All

The program finds every CW signal in the audio passband and gives each its own channel, with its frequency, speed
and text. By default it shows up to 8 signals at once; you can set 1 to 16 in Settings, Decoder. Click a channel to
listen to that signal only.

All is a helper mode. On a busy band you can see duplicate or junk channels. In many contests decoding several
signals at once counts as a multi-channel decoder, which may only be allowed in some categories: the program says
so, and you should check the rules.

### RTTY

The program also receives RTTY (ITA2 / Baudot): 45.45, 50 or 75 baud, shifts of 85, 170, 200, 425 or 850 Hz,
normal or reversed mark and space, and "unshift on space" (USOS) on or off. You set the mark tone; clicking the
waterfall retunes it. The RTTY decoder is a classic demodulator, not the neural network.

RTTY has the same assistants as CW where they apply: callsign chips with the Super Check Partial marks (from the
callsign list alone), the exchange card, the own-call alarm, and the Contest Radar with the phase of each
transmission (CQ, exchange, request to repeat, probably finished). The status bar shows the speed, the shift, the
polarity (`NOR` or `REV`) and the mark tone.

## Work areas

### Ragchew

For conversations. The transcript is split into overs with UTC time and, when it can tell, who was sending. The
side card holds **QSO notes**: callsign, name, QTH, RST, rig, power, antenna, weather and age, picked out of the
text automatically. Check them: any field can be corrected by hand, and a correction is never overwritten. **Copy
note** copies the card, **New QSO** starts a new one, and earlier QSOs stay in a list.

The context uses the general language model and the callsign database.

### Contest

For contest exchanges. Pick a contest from the catalogue, or a manual exchange format: zone, serial number, any,
or a list from a file. The catalogue has nine contests: CQ World Wide DX (CW), CQ WW WPX (CW), ARRL International
DX (CW), IARU HF World Championship, SP DX Contest, JARL All Asian DX (CW) and three RTTY contests: ARRL RTTY
Roundup, CQ World Wide DX (RTTY) and CQ WW WPX (RTTY). The contest list in Settings shows the entries of the mode
you are receiving (RTTY or CW); a contest you already picked stays picked after you switch, marked `[CW]` or
`[RTTY]`. For CQ WW RTTY the exchange card has a fourth column, the second field (state or province), read after
the zone in either order.

The side card is the **exchange**: CALL, RST and the contest field (zone, serial number, or another field), for the
run station (the one calling CQ) and for the caller it worked. Repeated parts are counted, so a callsign heard
several times is more trustworthy. If the zone does not match the callsign's country (from `cty.dat`), the card
warns you. **Swap** (key X) swaps the run station and the caller when the program got the roles wrong. The context
favours the exchange fields.

For each catalogued contest the program shows a short note on what its rules say about CW decoders (for example
"enter the Assisted category"), with the date it was checked. Rules change: always read the current rules.

#### Contest Radar and the queue of next stations

Under the exchange card a **Radar** card lists the stations in the received slice (up to 40, lowest frequency first):
frequency, callsign (`?` when unsure), speed (CW) or baud and shift (RTTY), level, age of the last reading (a
shape as well as a colour: live, recent, old, stopped, gone) and the **phase** of the latest transmission: CQ,
exchange, request to repeat (`AGN`, `?`, `QRZ?`) or probably finished (`TU`, `73`, `SK`). Each phase is labelled as a
fact (read from the words) or a guess; probably finished is always a guess. With weak evidence the Radar says "no
phase recognised". It shows observations only and does not decide who answered whom.

At the top of the card is the **Next stations** queue: up to three proposals and one pinned station. Keys, active
in the Contest area only: `N` next, `F` pin or unpin, `K` skip until its next CQ, `H` listen (moves the program's
tone to that station, like a click on the waterfall; **nothing is sent to the radio**), `B` back. The compact
**Bar** window shows a line with the next station for your logger's side. In the **DX** area the queue appears
under the DX card, with buttons only and no keys.

**Smart S&P.** The collapsed **Scoring settings** row sets your own speed and a strategy (*easy contact*, *fast
contact*, *low competition*). Each rated station gets a group (possible window just after its CQ, get ready,
watch), points from 0 to 100 and the reasons. The points are your preference under the chosen strategy, **not the
chance of a contact**; with too few measurements there are no points. The **end-of-QSO forecast** (experimental,
off by default, CW only) adds a rough "closing ends in about A to B s" for a station that repeated the same cycle
at least three times in this session; with weak evidence there is no forecast.

**Magic Selection and Magnifier** (key `Z`, right click or drag on the waterfall): mark a rectangle of time and
frequency, listen to it filtered (optionally in your own tone and slower) and read it again. The second reading is
shown next to the original and never goes into the main text. It needs a live input (the last 5 minutes are kept).

Everything here is a hint for reading: the Radar and the queue change neither the decoding nor anything that
leaves the program. All measurements were made on simulated signals, none on recordings from the real band. The
queue and the Radar can be late or miss a station, so they do not replace listening.

### DX

For a DXpedition or any DX station with a pile-up. Enter the DX callsign (optional; the program can suggest it).
The context then favours that callsign, the usual fixed phrases and `UP n`.

The **DX card** follows the DX station's own signal: the stations it has worked, its rate in QSOs per hour, and where
it says it listens (`UP 2`, and how long ago it said so). It does not decode the pile-up itself, and it does not
know on which frequency the station really listens.

The DX callsign is also watched like your own callsign, so you get an alarm when it is heard.

### Learn

For learning to read CW from the live band (Ctrl+4, in the browser Alt+4). The decoder acts as an answer key:
each transmission is one row of raw text with the letters not yet revealed shown as dots. The **reveal delay**
(default one word; `[` and `]` change it) decides how far ahead of the text your ears should be; you can reveal in
words or characters, or work **blind**. `R` reveals everything. The mask is on screen only; the text sent to N1MM
and written to the session log is complete.

- **Replay and loop.** The last 5 minutes of sound are kept. `,` repeats the last 5, 10 or 20 seconds, `W` repeats
  from the last word, `P` pauses, `O` loops a fragment, `L` returns to live sound.
- **Slow-down** (`S`: 100, 75, 50, 35 %) without changing the pitch; optional **auto tempo** (off by default).
- **Own tone** (default 600 Hz): every station at the same pitch through a narrow filter. The decoder still gets
  the original audio.
- **Farnsworth** (1x, 1.5x, 2x, 3x; off by default): in replays, loops and after a pause only the gaps between
  characters and words are stretched. It starts working from the moment you switch it on, and where the gaps are
  uncertain (weak signal, very uneven keying) the sound plays unchanged.
- **Stations card** with frequency, speed, strength and a traffic light (green, yellow, red, grey) against your
  level (beginner 10, intermediate 18, advanced 28 WPM). It never shows the stations' text.
- **Helpers** under the text, each on its own switch: dots and dashes, explanations on hover, where a station is
  from, repeats, speed and strength trace, a note on the hand ("regular" or "hand-keyed", from the regularity of the
  dots, not the type of key), and the **quiz** (off by default; asks for the callsign after an exchange, answers
  `1` to `4`).

Needs a live source (a sound-card input); WAV and IQ files have no monitor. Use headphones. The answer key is the
decoder's reading and can be wrong, also where there is no `?`. The traffic-light thresholds were measured on
simulated signals, not on the real band. Live monitoring delays, the sound of the slow-down, and loop joins have
not been checked on real hardware or on Windows.

## Features in every area

- **Own-call alarm.** Enter your callsign in the top bar. A banner appears when it is heard, in three kinds: your
  callsign, possibly your callsign (one character away), and part of your callsign (e.g. `SP9?`). Optional sound
  on a separate output device, and a taskbar flash when the window is in the background. Esc dismisses it; past
  alarms are listed and clicking one scrolls the transcript there.
- **Watched callsigns.** The same alarm for any list of callsigns (e.g. `3Y0J, ZL7DX`).
- **Callsign chips.** Callsigns heard recently, with the country, a mark when the callsign is in the Super Check
  Partial database, and how many times it was heard. Click to copy (Ctrl+Shift+C copies the newest).
- **Context.** After a transmission ends, a language model and the callsign database can correct it. Corrected
  characters have an orange underline; hover to see the first reading. The raw text is never replaced silently.
  Context needs the neural decoder.
- **Uncertain characters.** Grey below a confidence threshold, `?` when unreadable, and optionally the decoder's
  second choice shown as a small raised character or in the tooltip. Transmissions with a low overall confidence
  can be dimmed.
- **Bar mode.** Ctrl+. shrinks the program to a narrow always-on-top bar with the latest text, so it fits next to
  your logger.
- **Session log and archive.** Optionally write a session log (text, UTC time, marks, alarms) and record the audio
  in the background. Ctrl+B marks the last 15 seconds as decoded wrongly (Ctrl+Shift+B lets you type what was
  really sent). The **Record** button records the input on demand.
- **Waterfall.** Ten looks (from Classic to Paper for daylight), contrast and brightness, automatic range,
  horizontal or vertical direction, span (whole band, wide CW, narrow CW), and optional animation.
- **Reception state.** The first item in the status bar is one symbol and one word: `○` stopped, `●` receiving,
  `◐` waiting for a signal (no character decoded for 10 seconds), `▲` overload (peak above −1 dBFS in the last 2
  seconds), `▶` playing a file; a recording in progress is shown next to it. Shapes differ, so colour is not the only
  cue. The compact bar has no such indicator.
- **Interface.** 16 languages; dark, light, night and high-contrast themes; a palette readable with colour vision
  deficiency; keyboard shortcuts for everything important (listed in Settings). The default **calm look** has one set
  of spacing and type sizes in both versions, with text and borders checked against WCAG 2.2 AA contrast in all four
  themes. The web version also has a layout for a phone (window up to 600 px wide; the desktop app does not).

## Decoders

- **Neural (recommended)**: the default. The model `cw-v1-s-v7` ships as `models/v7/modern-cw-model-v7.zip` (with the older `cw-v1-s-v6`).
- **Classic**: a traditional decoder, kept for comparison and as a fallback. If the model folder is missing, the
  program uses the classic decoder and says so in the status bar.

In All mode you can choose the decoder separately.
