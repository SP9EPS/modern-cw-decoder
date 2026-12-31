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
in Settings, Audio (in the web version: Decoder).

Use it for normal operating: one QSO, one station, best quality. This is also the only mode that sends text to
N1MM (one text stream per port).

### All

The program finds every CW signal in the audio passband and gives each its own channel, with its frequency, speed
and text. By default it shows up to 16 signals at once; you can set 1 to 32 in Settings, Decoder. Click a channel to
listen to that signal only.

All is a helper mode. On a busy band you can see duplicate or junk channels. In many contests decoding several
signals at once counts as a multi-channel decoder, which may only be allowed in some categories: the program says
so, and you should check the rules.

### RTTY

The program also receives RTTY (ITA2 / Baudot): 45.45, 50 or 75 baud, shifts of 85, 170, 200, 425 or 850 Hz,
normal or reversed mark and space, and "unshift on space" (USOS) on or off. You set the mark tone; clicking the
waterfall retunes it. The RTTY decoder is a classic demodulator, not the neural network. It follows the level of each of the
two tones, so it reads better when one of them fades. **Correct the text after a transmission (trial)** in Settings, Decoder, has it
read a finished transmission once more; it is off by default.

RTTY has the same assistants as CW where they apply: callsign chips with the Super Check Partial marks (from the
callsign list alone), the exchange card, the own-call alarm, and the Contest Radar with the phase of each
transmission (CQ, exchange, request to repeat, probably finished). The status bar shows the speed, the shift, the
polarity (`NOR` or `REV`) and the mark tone.

## Work areas

### Ragchew

For conversations. The transcript is split into overs with UTC time and, when it can tell, who was sending. The
side card holds **QSO notes**: callsign, name, QTH, RST, rig, power, antenna, weather and age, picked out of the
text automatically, for one station and not for both sides mixed. Check them: any field can be corrected by hand, and a correction is never overwritten. **Copy
note** copies the card, **New QSO** starts a new one, and earlier QSOs stay in a list.

The context uses a language model of conversation and the callsign database. **Revise as it goes** (on by default)
corrects the text while the station is still sending. **Second opinion** (on by default, in every area) has a second decoder
read again, from the sound, the text the neural network was not sure of. The correction comes a few seconds later, while the
station is still sending. To switch it off: Settings, tab **Context**.
While **Revise as it goes** is on, it also rereads text from straight keys and bugs of which the first decoder was sure, because
the spaces in it are often wrong. With **One** it also notices seven languages besides English
([which ones](how-it-reads.md#conversations-in-seven-more-languages)). **Wait longer, correct better** (off by default) gives it 2 more seconds of
sound: a few errors fewer, and each correction about a second later.

### Contest

For contest exchanges. In the CW text of one frequency every `CQ`, every `TU` and every change of the station starts a line of its own. Pick a contest from the catalogue, or a manual exchange format: zone, serial number, any,
or a list from a file (desktop app). The catalogue has 83 contests, 69 in CW and 14 in RTTY, from CQ World Wide DX and the ARRL contests
to state and country QSO parties. The contest list in Settings shows the entries of the mode
you are receiving (RTTY or CW); a contest you already picked stays picked after you switch, marked `[CW]` or
`[RTTY]`. For CQ WW RTTY the exchange card has a fourth column, the second field (state or province), read after
the zone in either order.

The side card is the **exchange**: CALL, RST and the contest field (zone, serial number, or another field), for the
run station (the one calling CQ) and for the caller it worked. Repeated parts are counted, so a callsign heard
several times is more trustworthy. A caller's number that was read only once is orange (`1×` or a small `?`): check it by ear. Before you copy a number from it into your log, read in the manual
[which of the two you can copy](features.md#work-areas-ragchew-contest-and-dx). If the zone does not match the
callsign's country (from `cty.dat`), the card warns you. **Swap** (key X) swaps the run station and the caller when the
program got the roles wrong. The context favours the exchange fields.

For 22 of the 69 CW contests the program shows what the rules say about decoders (for example "enter the Assisted
category", or that decoders are forbidden), with the date they were read. For the other CW contests and in RTTY it asks you to
check. Rules change: always read the current ones.

#### Next stations

The card **Next stations** names up to three stations to call, the best one first, with callsign, frequency, strength and what each one is
doing: `CQ ended, waiting`, `calling CQ`, `in a contact`. Keys, active in the Contest area only: `N` next, `F` pin or unpin, `K` skip until
its next CQ, `H` listen (moves the program's tone to that station, like a click on the waterfall), `B` undo. In the desktop app, with
the radio connected and **A click may tune the radio** ticked, **Ctrl+Enter** takes the radio to the station and **Ctrl+R** takes it back; the radio
moves only when you press such a key or button. The compact **Bar** window shows a line with the next station for your logger's side. More:
[Next stations](features.md#next-stations) in the manual.

#### Contest Radar and Smart S&P

The **Radar** card shows the stations in the received slice (up to 40) as pins on a frequency
axis, with a details card for the chosen station and a one-line list of all of them: frequency, callsign (`?` when unsure), speed (CW) or baud and shift (RTTY), level, age of the last reading (a
shape as well as a colour: live, recent, old, stopped, gone) and the **phase** of the latest transmission: CQ,
exchange, request to repeat (`AGN`, `?`, `QRZ?`) or probably finished (`TU`, `73`, `SK`). Each phase is labelled as a
fact (read from the words) or a guess; probably finished is always a guess. With weak evidence the Radar says "no
phase recognised". It shows observations only and does not decide who answered whom.

The **DX** area has no Radar.

**Smart S&P.** The collapsed **Scoring settings** row sets your own speed and a strategy (*easy contact*, *fast
contact*, *little competition*). Each rated station gets a group (window to call: just after its CQ; get ready;
watch) and the reasons, and the proposals follow the score; the number of points itself is not shown. Their order is
your preference under the chosen strategy, **not the chance of a contact**; with too few measurements a station is
not rated. The **End forecast** (an experiment,
off by default, CW only) adds a rough "closing ends in about A to B s" for a station that repeated the same cycle
at least three times in this session; with weak evidence there is no forecast.

**Magic Selection and Magnifier** (key `Z` or right click on the waterfall): mark a rectangle of time and
frequency, listen to it filtered (optionally in your own tone and slower) and read it again. The second reading is
shown next to the original and never goes into the main text. It needs the live sound of a sound card or, in the desktop app, of an SDR in
Receiver mode (the last 5 minutes are kept).

Everything here is a hint for reading: the Radar and the proposals do not change the decoding.

### DX

For a DXpedition or any DX station with a pile-up. Enter the DX callsign (optional; when a station has sent its callsign twice in one CQ,
a button offers it).
The context then favours that callsign, the usual fixed phrases and `UP n`.

The **DX card** follows the DX station's own signal: the stations it has worked, its rate in QSOs per hour, and where
it says it listens (`UP 2`, and how long ago it said so).

Where does it really listen? With **Read the callers** (off by default; only in **One**, with a wide receiver filter) the program reads up to
32 callers, too, finds the one the DX has answered and shows where that station was calling, for example `+0.9 kHz`, and whether the DX is
moving up or down. More: [Where the DX really listens](features.md#where-the-dx-really-listens).

The DX callsign is also watched like your own callsign, so you get an alarm when it is heard.

### Learn

For learning to read CW from the live band (Ctrl+4, in the browser Alt+4). The decoder acts as an answer key:
each transmission is one row of raw text with the letters not yet revealed shown as dots. The **reveal delay**
(default one word; `[` and `]` change it) decides how far ahead of the text your ears should be; you can reveal in
words or characters, or work **blind**. `R` reveals everything. The mask is on screen only; the text sent to N1MM
and written to the session log is complete.

- **Replay and loop.** The last 5 minutes of sound are kept. `,` repeats the last 5, 10 or 20 seconds, `W` repeats
  from the last word, `P` pauses, `O` loops a fragment, `L` returns to live sound.
- **Slow-down** (`S`: 100, 75, 50, 35 %) without changing the pitch; optional **auto pace** (off by default).
- **Own tone** (default 600 Hz): every station at the same pitch through a narrow filter. The decoder still gets
  the original audio.
- **Farnsworth** (1x, 1.5x, 2x, 3x; off by default): in replays, loops and after a pause only the gaps between
  characters and words are stretched. It starts working from the moment you switch it on, and where the gaps are
  uncertain (weak signal, very uneven keying) the sound plays unchanged.
- **Stations card** with frequency, speed, strength and a traffic light (green, yellow, red, grey) against your
  level (beginner 10, intermediate 18, advanced 28 WPM). It never shows the stations' text.
- **Helpers** under the text, each on its own switch: dots and dashes, explanations on hover, where a station is
  from, repeats, speed and strength trace, a note on the hand ("even" or "manual", from the regularity of the
  dots, not the type of key), and the **quiz** (off by default; asks for the callsign after an exchange, with three or
  four answers, keys `1` to `4`).

Needs a live source (a sound-card input); WAV and IQ files have no monitor. Use headphones. The answer key is the
decoder's reading and can be wrong, also where there is no `?`. The traffic-light thresholds were measured on
simulated signals, not on the real band. Live monitoring delays, the sound of the slow-down, and loop joins have
not been checked on real hardware or on Windows.

## Features in every area

- **Own-call alarm.** Enter your callsign in the top bar. A banner appears when it is heard, in three kinds: your
  callsign, possibly your callsign (one character away), and part of your callsign (e.g. `SP9?`). Optional sound
  on a separate output device, and a taskbar flash when the window is in the background. It rings with the first reading, and once more
  when only the second opinion has your exact callsign. Esc dismisses it; past
  alarms are listed and clicking one scrolls the transcript there.
- **Replay of the DX** (`V`). A short film of a contact in which your callsign was read: sound, waterfall and letters. It is made on your
  computer and sent nowhere.
- **A place for CQ** (`Q`; not in Learn). How long it has been quiet where your radio stands, and with an SDR in the desktop app up to three quiet places
  on the band. Quiet does not mean free: listen and ask `QRL?`.
- **Watched callsigns.** The same alarm for any list of callsigns (e.g. `3Y0J, ZL7DX`).
- **Callsign chips.** Callsigns heard recently, with the country, a mark when the callsign is in the Super Check
  Partial database, and how many times it was heard. Click to copy (Ctrl+Shift+C copies the newest). The list stands still while your
  pointer moves over it. With the second opinion on, a callsign joins it when that has judged the text.
- **Context.** A few seconds after the first reading a language model and the callsign database can correct the text. Changed
  letters and digits have an orange underline; hover to see the first reading. A space that was added, removed or moved has no mark. A small, faint `noise`
  (or `…` inside a line) stands where the second opinion took a text away because nobody was sending. Context needs the neural decoder.
- **Uncertain characters.** Grey below a confidence threshold, `?` when unreadable, and optionally the decoder's
  second choice shown as a small raised character or in the tooltip. Transmissions with a low overall confidence
  can be dimmed.
- **Bar mode.** Ctrl+. shrinks the program to a narrow always-on-top bar with the latest text, so it fits next to
  your logger.
- **Session log and archive.** The desktop app writes a session log (text, UTC time, marks, alarms) unless you switch it off, and can record the
  audio in the background. In the web version you download the log yourself (up to 60 MB). Ctrl+B marks the last 15 seconds as decoded wrongly (Ctrl+Shift+B lets you type what was
  really sent). The **Record** button records the input on demand.
- **Waterfall.** Ten looks (from Classic to Paper for daylight), contrast and brightness, automatic range,
  horizontal or vertical direction, span (whole band, wide CW, narrow CW), and optional animation. The decoded letters stand on the
  picture, at the signal they came from (not in Learn and not in RTTY).
- **Reception state.** The first item in the status bar is one symbol and one word: `○` stopped, `●` receiving,
  `◐` waiting for a signal (no character decoded for 10 seconds), `▲` overload (peak above −1 dBFS in the last 2
  seconds), `▶` playing a file; a recording in progress is shown next to it. Shapes differ, so colour is not the only
  cue. The small bar says it in words when reception is stopped or the input is silent.
- **Interface.** 16 languages; dark, light, night and high-contrast themes; a palette readable with colour vision
  deficiency; keyboard shortcuts for everything important (listed in Settings). The default **calm look** has one set
  of spacing and type sizes in both versions, with text and borders checked against WCAG 2.2 AA contrast in all four
  themes. The web version also has a layout for a phone (window up to 600 px wide; the desktop app does not).

## Decoders

- **Neural (recommended)**: the default. The model `cw-v1-s-v7` ships as `models/v7/modern-cw-model-v7.zip` (with the older `cw-v1-s-v6`).
- **Classic**: a traditional decoder, kept for comparison and as a fallback. If the model folder is missing, the
  program uses the classic decoder and says so in the status bar.

In the desktop app you can choose the decoder of All mode separately.
