# Feature manual

[Back to the README](../README.md) · **English** · [Polski](features.pl.md)

Everything Modern CW Decoder can do, for the operator at the radio: what each feature gives
you, how to use it, and where its limits are. The desktop app for Windows and the web version
in your browser have the same layout, the same buttons and the same shortcuts; where one of
them differs, the text says so.

> **The big idea: Learn teaches you on the live band, not on a simulation.** Most CW trainers
> play generated text. Here you practise on the stations that are on the air right now, with
> real noise, fading and real fists, and the decoder is your answer key. Details in
> [Learn](#learn-practise-reading-cw-on-the-live-band).
>
> **The goal is human level performance**: reading CW as well as a skilled operator. It is a
> goal, not a result we can claim yet. What has been measured, and what has not, is on the
> README page [How well it works](../README.md#how-well-it-works).

All screenshots show simulated signals and made-up callsigns.

## Contents

| | |
|---|---|
| **Listen and decode** | [One, All and RTTY](#one-all-and-rtty) · [Tuning and AFC](#tuning-and-afc) · [Waterfall](#waterfall-views-and-looks) |
| **Understand the text** | [Context and callsign hints](#context-callsign-hints-and-alternative-readings) · [Alarms](#own-call-alarm-and-watched-callsigns) · [Transcript](#transcript) |
| **Work areas** | [Ragchew, Contest, DX](#work-areas-ragchew-contest-and-dx) · [Learn](#learn-practise-reading-cw-on-the-live-band) |
| **Contests** | [Radar, Smart S&P, queue](#contest-radar-smart-sp-and-the-queue-of-next-stations) · [Magic Selection](#magic-selection-and-the-magnifier) · [RTTY contests](#rtty-contests) |
| **Files and logging** | [Files and recording](#files-and-recording) · [N1MM and TNC](#n1mm-logger-and-the-tnc-port) · [Spots and radio](#spots-for-loggers-and-radio-sync) · [SDR](#sdr-experimental) |
| **Comfort** | [Settings](#settings) · [Languages](#16-languages) · [Themes and calm design](#themes-looks-and-the-calm-design) · [Bar mode](#bar-mode) · [Phone](#phone-layout) · [Shortcuts](#keyboard-shortcuts) · [Privacy](#privacy) |

---

## One, All and RTTY

Two independent choices sit on the top bar. First, **what to decode**: **One** signal, **All**
signals, or **RTTY**. Second, **what kind of operating you are doing**: the work area
(see [below](#work-areas-ragchew-contest-and-dx)). You can change either at any moment; the
text you already have stays.

| Mode | What it gives you |
|---|---|
| **One** | Decodes the signal at the set frequency, with the best quality. Everyday operating, one QSO at a time. The only mode that writes text to N1MM. |
| **All** | Finds every CW signal in the audio passband and gives each its own channel with frequency, speed and text: 8 channels by default, 1 to 16 in Settings, Decoder. A good way to watch a band segment. |
| **RTTY** | Receives RTTY (ITA2): 45.45, 50 or 75 baud, shifts of 85, 170, 200, 425 or 850 Hz, normal or reversed, USOS on or off. |

<p align="center"><img src="../assets/screenshots/web-ragchew-light.png" alt="The web version in the Ragchew area: the waterfall, the decoded text and the side card" width="760"></p>

**How to use**

1. Press **Start** (Ctrl+Shift+Enter). Check that the level meter peaks below −6 dBFS.
2. Choose **One**, **All** or **RTTY** on the top bar (Ctrl+M switches One/All, Ctrl+Y switches CW/RTTY).
3. In **One**, click a signal on the waterfall to tune to it. In **All**, click a channel to
   listen to that signal only.
4. In **RTTY**, click the waterfall to set the mark tone; the shift, the baud rate and the
   polarity are in Settings, Decoder.

The decoder is a Machine Learning model, not a set of timing rules: it learned CW from millions of
varied examples (hand keying, fading, static crashes, neighbouring stations) and needs no
speed setting. It is built for 8 to 50 WPM. The RTTY decoder is a classic demodulator.

**Good to know.** **All** is a helper mode: on a busy band you may see a duplicate or junk
channel, and in many contests decoding several signals at once counts as a multi-channel
decoder (see [Contest rules](#contest-rules)). The text can be wrong even where there is no `?`.

## Tuning and AFC

**What it gives you.** You tune by looking: the waterfall shows where the signals are, a click
puts the decoder on one of them, and automatic tuning (**AFC**) follows small drift so a
drifting station does not slip away.

<p align="center"><img src="../assets/screenshots/web-wf-vertical.png" alt="The waterfall with a tuning marker on a signal and its label showing frequency and speed" width="760"></p>

**How to use**

1. Click a signal on the waterfall. The marker moves to it and snaps to the nearest track
   (within about 30 Hz).
2. Fine-tune with the **←** and **→** keys (10 Hz; with Shift, 50 Hz), the mouse wheel, or the
   **Frequency** field. The step is yours to set in Settings, Decoder.
3. Switch **AFC** (automatic tuning) on or off in Settings, Audio; there you also set the
   range it may follow.
4. Right-click the waterfall for a menu: listen here, copy the frequency, Magic Selection.

**Good to know.** The usable tone range is 200 to 3500 Hz. A click outside it is refused with a
hint. The model can lose the first character after a long silence.

## Waterfall: views and looks

**What it gives you.** A waterfall that suits your eyes and your shack. The picture is
display only: it never changes what is decoded.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-wf-vertical.png" alt="Vertical waterfall: frequency across, time running down"></td>
    <td width="50%"><img src="../assets/screenshots/web-wf-horizontal.png" alt="Horizontal waterfall: time running from right to left, frequency on the vertical axis, a label at each tone"></td>
  </tr>
  <tr>
    <td align="center"><b>Vertical</b>: frequency across, time down</td>
    <td align="center"><b>Horizontal</b>: time right to left, a label at each tone</td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%"><img src="../assets/screenshots/web-look-ice.png" alt="Waterfall look Ice"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-magma.png" alt="Waterfall look Magma"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-amber.png" alt="Waterfall look Amber CRT"></td>
  </tr>
  <tr>
    <td align="center"><b>Ice</b></td>
    <td align="center"><b>Magma</b></td>
    <td align="center"><b>Amber CRT</b></td>
  </tr>
</table>

**How to use**

1. Open Settings (Ctrl+,), **Appearance**. Choose **Waterfall direction**: vertical or horizontal.
2. Choose a **Waterfall look**. There are ten: Classic (the default), Ice, Magma, Neon, Amber CRT,
   Green phosphor, Viridis, Aurora, Paper (light background, for daylight) and Ridges.
3. Pick a ready set under **Ready sets**: **Calm**, **Lively** or **Retro CRT** (scrolling,
   fading of old rows, glow, a flash at the edge when a station keys).
4. Keep **Auto** on and the noise stays dark, the signals stand out whatever the receiver's
   gain; adjust **Waterfall contrast** and **Waterfall brightness** to taste.
5. **Waterfall span** limits the picture to the whole band, wide CW or narrow CW. The keys
   **+** and **−** change the scrolling speed.

**Good to know.** The desktop app has the same views and settings. In **All** mode the
horizontal waterfall has a card per channel.

## Context, callsign hints and alternative readings

**What it gives you.** Experienced operators read the rhythm and the context; the decoder
does too. After a transmission ends, a language model and the Super Check Partial callsign
database (SCP) can correct the text. **The raw copy is never hidden.**

<p align="center"><img src="../assets/screenshots/web-click-copies.png" alt="A click on the callsign DL1ABC in the Callsigns list: the status bar shows copied DL1ABC" width="760"></p>

- **Corrected characters** have an orange underline; hover to see the first reading.
- **Callsign marks**: **√** means the callsign is in the SCP database, **≈** means a close
  match; the list of recent callsigns shows the country and how often each was heard.
- **Uncertain characters** are grey, unreadable ones become `?`, and the decoder's second
  choice can be shown as a small raised character or in the hint.
- **Contest zones**: in the Contest area the exchange card flags a zone that does not match the
  callsign's country.

<p align="center"><img src="../assets/screenshots/web-corrected-light.png" alt="A callsign corrected by the context: the corrected character is underlined, and the first reading shows when you hover over it" width="760"></p>

**How to use**

1. Settings, **Context**: switch **Context** on and choose the contest (**Contest**) and the exchange format.
2. In the Ragchew area, leave **Revise as it goes** on to have the text corrected while a
   station is still sending (up to about 12 seconds back).
3. In **Appearance** choose how uncertain characters are marked and whether alternative
   readings show as a hint or in the text, and whether low-confidence transmissions are dimmed.
4. Click a callsign in the text, in the **Callsigns** list or on a card to copy it; Ctrl+Shift+C
   copies the newest one.

**Good to know.** Context works with the neural decoder (Machine Learning model), not with the classic
one. For RTTY only the callsign marks work. The corrected text is a suggestion: check callsigns
and exchanges that matter to you.

## Own-call alarm and watched callsigns

**What it gives you.** You do not have to stare at the screen. When your callsign is heard, a
banner appears, optionally with a sound and a flash of the taskbar icon. There are three
kinds: your callsign, possibly your callsign (one character away), and part of it (like `SP9?`).
The same alarm works for any callsigns you watch, for example a DXpedition.

<p align="center"><img src="../assets/screenshots/app-dx-light.png" alt="The DX area of the desktop app: the DX card and the own-call alarm banner" width="760"></p>

<p align="center"><img src="../assets/screenshots/web-alarm-light.png" alt="The own-call alarm: a banner with YOUR CALLSIGN over the waterfall, the callsign highlighted in the text and the alarm in the Radar queue" width="760"></p>

**How to use**

1. Click the callsign slot on the top bar and type your callsign, or use Settings,
   **My call and alarm**.
2. There, choose which kinds of alarm you want, switch the **Alarm sound** on and try it with **Test**,
   and list other callsigns under **Watched callsigns** (for example `3Y0J, ZL7DX`).
3. When an alarm appears, press Esc to dismiss it. Past alarms are listed under **Alarms**;
   a click on one scrolls the transcript there.

**Good to know.** Your own transmissions are never alarmed. The sound goes to a separate output
device if you choose one.

## Transcript

**What it gives you.** A readable copy of what was received: every transmission is its own
paragraph with its UTC time, and the parts have colours: callsigns, procedure words (`CQ`, `DE`,
`K`), reports and numbers.

**How to use**

1. Scroll up at any time; the view does not jump while text arrives, and a **new** counter
   brings you back (or press End).
2. Click a callsign to copy it (the status bar says `copied DL1ABC`).
3. **Copy all** copies the whole text; **Download .txt** saves it with times.
4. **Clear** (Ctrl+Backspace) empties the transcript; **Undo** brings it back within 10 seconds.
5. Text size: Ctrl and **+** or **−**, Ctrl+0 for the default (also a slider in Settings).
6. Ctrl+B marks the last 15 seconds as decoded wrongly; Ctrl+Shift+B lets you type what was
   really sent. This is the best material for a problem report.

**Good to know.** Dimming and marks are on screen only: the copy and the file contain plain text.

## Work areas: Ragchew, Contest and DX

Each area has its own settings (context, text size, side card, waterfall height). Switch with
Ctrl+1, Ctrl+2, Ctrl+3 and Ctrl+4 (in the browser also Alt+1 to Alt+4, because the browser may
keep Ctrl+digit for its tabs).

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-ragchew-light.png" alt="Ragchew area: the transcript split into overs and the QSO notes card"></td>
    <td width="50%"><img src="../assets/screenshots/app-dx-light.png" alt="DX area: the DX card with listening frequency, rate and worked stations"></td>
  </tr>
  <tr>
    <td align="center"><b>Ragchew</b>: overs and QSO notes</td>
    <td align="center"><b>DX</b>: who is worked and where the DX listens</td>
  </tr>
  <tr>
    <td colspan="2"><img src="../assets/screenshots/app-contest-light.png" alt="Contest area: decoded exchanges, callsign chips and the exchange card"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><b>Contest</b>: exchange card, callsign chips and Radar</td>
  </tr>
</table>

| Area | What it gives you |
|---|---|
| **Ragchew** | The transcript split into overs. The **QSO notes** card picks out name, QTH, RST, rig, power, antenna, weather and age. |
| **Contest** | The **exchange** card with CALL, RST and zone, serial number or another field, for the run station and the caller. |
| **DX** | The **DX card**: the stations the DX has worked, its rate in QSOs per hour and where it listens (`UP 2`). |

**How to use**

- **Ragchew.** Any note field can be corrected by hand and your correction is never
  overwritten. **Copy note** copies the card, **New QSO** starts the next one; earlier QSOs stay
  in a list.
- **Contest.** Choose a contest in Settings, **Context** (the catalogue has nine: six CW and three RTTY),
  or a manual format. Repeated fields are voted, so a callsign heard several times is more
  trustworthy. Click a field to copy it. **Swap** (key X) swaps the run station and the caller
  when the program got the roles wrong.
- **DX.** Type the DX callsign (the program may suggest it). The context then favours that
  callsign and the usual phrases, and the callsign is watched like your own.

**Good to know.** The DX card follows the DX station's own signal; it does not decode the
pile-up and does not know on which frequency the station really listens. The notes of the
Ragchew area are a helper: check them.

## Learn: practise reading CW on the live band

**What it gives you.** This is where Modern CW Decoder is different. **Learn works on real
stations that are on the air right now**, not on generated text: real noise, real fading, real
fists. You listen and try to read by ear. The decoder is the answer key: its text appears only
after a delay you set (by default one word), so you always know whether you read it right.
Nothing is typed in and no statistics are kept. It needs a live input (a sound card);
files have no monitor.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-learn-light.png" alt="Learn area of the desktop app: reveal delay, aids, the replay row with speed and Farnsworth, and the dots-and-dashes strip"></td>
    <td width="50%"><img src="../assets/screenshots/web-learn-light.png" alt="Learn area of the web version with the replay, speed and Farnsworth row"></td>
  </tr>
  <tr>
    <td align="center"><b>Desktop app</b></td>
    <td align="center"><b>Web version</b></td>
  </tr>
</table>

<p align="center"><img src="../assets/screenshots/web-stations-light.png" alt="The Stations card in the Learn area: a traffic light for each station with its frequency, speed and strength, and the level buttons" width="760"></p>

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-hand-light.png" alt="The Learn area with the Operator's hand note under the text"></td>
    <td width="50%"><img src="../assets/screenshots/web-quiz-light.png" alt="The quiz in the Learn area: four answers for the callsign of the exchange that has just ended"></td>
  </tr>
</table>

**How to use**

1. Use headphones (with speakers the microphone hears the sound and feeds it back), start a
   live input and press Ctrl+4 (Alt+4 in the browser).
2. Set the **reveal delay** with `[` and `]`: how far ahead of the text your ears should be.
   Unrevealed letters show as dots. Choose **Words**, **Characters** or **Blind** (nothing
   shows until you press `R`, **Show all**).
3. Missed something? Press `,` to repeat the last 5, 10 or 20 seconds, `W` to repeat from the
   last word, `P` to pause, `O` to loop a fragment (end with `O`, Esc or `L`), and `L` (**Live**)
   to jump back to the live sound. The last 5 minutes are kept, and the text follows the sound.
4. **Speed** (`S`): 100, 75, 50 or 35 percent, **without changing the pitch**. **Auto pace**
   (off by default) keeps a station below the speed you can read.
5. **Own tone**: every station at the same comfortable pitch (default 600 Hz) through a narrow
   filter. The decoder still gets the original audio.
6. **Farnsworth** (1x, 1.5x, 2x, 3x; off by default): in replays, loops and after a pause only
   the gaps between characters and words are stretched; the characters keep their speed.
7. The **Stations** card lists the open channels with frequency, speed and strength, and a
   traffic light: green (within your speed limit and strong enough), yellow (borderline),
   red (too fast or too weak; the answer key is uncertain), grey (not enough characters yet).
   It never shows the stations' text. Choose **Beginner** (10), **Intermediate** (18) or
   **Advanced** (28 WPM), or set your own limits.
8. Helpers under the text, each on its own switch: **dots and dashes**, explanations of
   abbreviations, Q-codes and prosigns on hover, where a station is from, repeats, a speed and
   strength trace, and the **Operator's hand** note (regular or hand-keyed, from the regularity
   of the dots; it does not say which kind of key was used).
9. **Quiz** (off by default): after a finished exchange it asks for the callsign, with four
   answers (`1` to `4`).

**Good to know.** The answer key is the decoder's reading and can be wrong, also where there
is no `?`; with a weak signal and high speed treat it as a hint. The traffic-light thresholds
were measured on simulated signals, not on the real band. Live monitoring delays, the sound of
the slow-down and of loop joins have not been checked on real hardware or on Windows. In the
web version the SDR receiver cannot be monitored through the bridge (the desktop app can).

## Contest Radar, Smart S&P and the queue of next stations

**What it gives you.** In the Contest area, under the exchange card, the **Radar** lists the
stations in the received slice: frequency, callsign (`?` when unsure), speed (CW) or baud and
shift (RTTY), level, and how fresh the last reading is. It also shows the **phase** of the
latest transmission: CQ, exchange, request to repeat (`AGN`, `?`, `QRZ?`) or probably finished
(`TU`, `73`, `SK`). **Smart S&P** rates the stations for search-and-pounce, and the **Next
stations** queue proposes whom to listen to next.

<p align="center"><img src="../assets/screenshots/web-radar-light.png" alt="Contest Radar: stations with frequency, callsign, speed, level and phase, the queue of next stations and the end-of-QSO forecast" width="860"></p>

**How to use**

1. Choose the **Contest** area (Ctrl+2). The Radar fills in as stations are heard (up to 40,
   lowest frequency first).
2. Look at the top of the card: **Next stations** shows up to three proposals and one pinned station.
3. Use the keys (Contest area only): `N` next, `F` pin or unpin, `K` skip until its next CQ,
   `H` listen (moves the program's tone to that station; **nothing goes to the radio**), `B` back.
   In the DX area the queue is on the DX card, with buttons only.
4. Open **Scoring settings** (collapsed by default) to set your own speed (10, 18, 28 WPM or your
   value) and a strategy: **easy contact**, **fast contact** or **little competition**. Each
   station gets a group (a possible window right after its CQ, get ready, watch), points from
   0 to 100 and the reasons.
5. The **end-of-QSO forecast** is off by default (experimental, CW only). Once switched on, for
   a station that repeated the same cycle at least three times it shows roughly how many
   seconds the closing will last.

**Good to know.** Each phase is labelled as a fact (read from the words) or a guess. The
points show your preference under the chosen strategy, **not the chance of a contact**. **All
measurements of the Radar and the queue were made on simulated signals, none on recordings
from the real band.** They can be late or miss a station, so they do not replace your ears.
The forecast met its thresholds only on two evaluation seeds, which is why it is off by default.

### Contest rules

Using a CW decoder can change your entry category, and decoding many signals at once counts as a
multi-channel decoder in some contests. The program shows a note for each contest in its
catalogue, with the date it was checked. Always read the current rules yourself.

## Magic Selection and the Magnifier

**What it gives you.** Something was lost in the QRM? Mark it on the waterfall, listen to just
that part, filtered, and have the decoder read it again.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-magnify-light.png" alt="Magic Selection in the web version: a rectangle on the waterfall and the original and second reading side by side"></td>
    <td width="50%"><img src="../assets/screenshots/app-magnify-light.png" alt="Magic Selection in the desktop app: the Magnifier panel with both readings"></td>
  </tr>
  <tr>
    <td align="center"><b>Web version</b></td>
    <td align="center"><b>Desktop app</b></td>
  </tr>
</table>

**How to use**

1. Press `Z`, or right-click, or drag on the waterfall. A rectangle appears: by default the last
   6 seconds and about 150 Hz either side of the tuning.
2. Move it with the arrows, resize it with Shift and the arrows.
3. Press Enter to read it again, Space to listen, `S` to change the speed, Esc to close.
4. The second reading appears next to the original with differing words marked.

**Good to know.** It needs a live input (the last 5 minutes are kept). The second reading is
made on the raw excerpt, with no filter, and never goes into the main text, the cards or the Radar.

## RTTY contests

**What it gives you.** RTTY has the same helpers as CW where they apply: callsign chips with
the SCP marks (**√** and **≈**), the exchange card, the own-call alarm, and the Radar with the
phase of each transmission. For **CQ WW RTTY** the exchange card has a fourth column with the
second field (state or province), read after the zone in either order.

<p align="center"><img src="../assets/screenshots/web-rtty-light.png" alt="RTTY in the Contest area of the web version: the exchange card, callsign chips and the Radar row with the phase of the QSO" width="860"></p>

**How to use**

1. Press Ctrl+Y or the **RTTY** button on the top bar. The waterfall shows the mark and the space tone.
2. Click the waterfall to set the mark tone. Set the shift, the baud rate and the polarity
   (reversed mark and space) in Settings, **Decoder**.
3. In Settings, **Context**, choose an RTTY contest: ARRL RTTY Roundup, CQ World Wide DX (RTTY) or
   CQ WW WPX (RTTY). The list shows the contests of the mode you are receiving.

**Good to know.** The RTTY decoder is a classic demodulator, not the neural network, and RTTY has no
language-model context, only the callsign marks. The status bar shows speed, shift, polarity
(`NOR` or `REV`) and the mark tone.

## Files and recording

**What it gives you.** Decode a recording as if it were live, look inside a wideband IQ file, and
record your own material.

<p align="center"><img src="../assets/screenshots/web-iq-light.png" alt="An IQ recording in the web version: the wide waterfall in RF kilohertz, a rectangle chosen with Shift and drag, and the Decode selection button" width="860"></p>

**How to use**

1. **Open WAV…** (or drag a file onto the window) plays a WAV file in real time through the same
   path as live input, with a progress bar. The file never leaves your computer.
2. An IQ recording (wideband, from an SDR) opens in a dedicated panel with the file's data
   (centre frequency, sample rate, start time) and a wide waterfall in RF kilohertz. Zoom with
   `+` and `−` (time) and `[` and `]` (band), `0` shows the whole file, Space plays or pauses.
   Hold Shift and drag to select a time and band, then **Decode selection**; click a track to
   listen to it.
3. **Record** saves the input audio to a WAV file on demand (desktop app: in
   `Documents\ModernCwDecoder`; web version: the file downloads when you stop).
4. In Settings, **Session**, switch on the session log (text, UTC times, marks, alarms) and, if you
   like, the session audio archive. Old days can be deleted automatically. In the web version the
   page never writes to disk by itself: you download the log yourself.
5. For a problem report: Ctrl+B marks the last 15 seconds, **Record** keeps the audio.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-record-light.png" alt="The top bar while recording: the red Save WAV button with the elapsed time"></td>
    <td width="50%"><img src="../assets/screenshots/web-settings-session-light.png" alt="Settings, Session tab: the session log and the audio archive"></td>
  </tr>
</table>

**Good to know.** Session files contain other stations' callsigns: do not publish them without
consent. The web version reads only the beginning of files larger than 256 MiB.
The command-line tool `cw-cli` (in the Windows archive) decodes files and records audio, too.

## N1MM Logger+ and the TNC port

**What it gives you.** The decoded text appears in the **CW Reader** window of N1MM Logger+. It
uses the simplest way N1MM offers: a **TNC** engine reading a serial port, with the decoder
writing to the other end of a virtual port pair (for example com0com).

**How to use**

1. Create a virtual port pair, for example `COM15` and `COM16`. In N1MM set the CW Reader to the
   **TNC** engine on `COM15` (9600 baud, 8N1, no flow control, empty initialization string).
2. In the decoder, Settings, **N1MM** tab: desktop app, type or pick `COM16` and press
   **Connect**; web version (Chrome or Edge), press **Connect TNC port** and choose the port.
3. Use **Send test** to check the path, choose **One** and press **Start**.

Full steps and troubleshooting: [N1MM Logger+](n1mm.md).

<p align="center"><img src="../assets/screenshots/web-settings-n1mm-light.png" alt="Settings, N1MM tab: connecting the TNC port and the test line" width="760"></p>

**Good to know.** The decoder only writes text (raw decoder output, one line per
transmission). It does not read anything from N1MM and does not key your radio. N1MM showing text
sent this way has been confirmed; a long live session together with N1MM has not been done yet.

## Spots for loggers and radio sync

**What it gives you.** Two helpers for the shack, both off by default and both local to your
computer. **Radio sync** reads the frequency of your radio (through `rigctld` or `flrig`) so the
waterfall axis shows real kilohertz and the program knows when you transmit. **Spots** serve
callsigns the decoder has read to your logger through a small local telnet server, like a DX
cluster.

**How to use**

1. Settings, **Radio**: choose the **Radio frequency source**: off, typed in, or `rigctld` /
   the radio bridge. Optionally switch on **A click may tune the radio**; then the right-click
   menu of the waterfall can tune your radio.
2. For spots, in the same tab switch on **Serve spots to a logger on this computer**
   and enter your callsign. In the logger add a DX cluster (Telnet) connection to `127.0.0.1`
   and the port shown there (7300 by default).
3. The web version needs a small helper program on your computer for both, started with
   `cw-cli bridge`; the page shows a ready command with **Copy command**.

<p align="center"><img src="../assets/screenshots/web-settings-radio-light.png" alt="Settings, Radio tab: the source of the radio frequency, tuning from the waterfall and the spots server" width="760"></p>

**Good to know.** A callsign goes to the logger only after the decoder has read it twice. Spots
from your own decoder can change your category in a contest (Assisted). The decoder
does not transmit and sends nothing to the radio except the tuning you asked for. The radio
sync and spots have not yet been tried with a real radio and logger in a long session.

## SDR (experimental)

**What it gives you.** The program can decode IQ straight from an SDR receiver, in two modes:
**Receiver**, which works like an SSB receiver (you set the dial frequency and tune one station),
and **Band**, which finds every CW signal in the SDR's passband and decodes each (up to 32 at once).
You can also record the IQ stream.

**How to use** (desktop app)

1. Install SoapySDR and your receiver's driver; the program does not ship them (steps in the
   project documentation).
2. Settings, **SDR**: switch on the SDR receiver, choose the device and the mode, set the
   dial frequency in kHz, then **Start**.
3. To try it without hardware, choose the **Demo** receiver.

**Receivers the helper knows.** For **RTL-SDR**, **Airspy R2 / Mini** and **Airspy HF+** (through their SoapySDR
modules) the helper has a profile: it runs the receiver at a rate the receiver can do (for example 2.4 MS/s for an
RTL-SDR) and brings the stream down to the working rate before the program sees it, and it sets a moderate gain
when you set none. A plain RTL-SDR and the Airspy R2 / Mini do not receive HF (below about 24 MHz) without an
upconverter, which the program does not drive; the Airspy HF+ does. The **RTL-SDR Blog V3 and V4** are recognised
from the driver's hardware strings: the V3 receives HF by direct sampling, which the helper switches on below 24 MHz
(and off again for VHF), and the V4 through its built-in upconverter, which the driver of the RTL-SDR Blog handles
(use that driver build). Direct sampling has low sensitivity and is prone to aliasing and to strong out-of-band
stations, so a band-pass or low-pass filter in front of the dongle is advisable. None of this has been run on a real
device yet.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-settings-sdr-light.png" alt="Settings, SDR tab of the desktop app: source, mode, receiver, dial frequency and gain"></td>
    <td width="50%"><img src="../assets/screenshots/app-sdr-light.png" alt="The desktop app with the demo SDR receiver: the bar with the dial, the band buttons and Record IQ"></td>
  </tr>
</table>

**Good to know.** **This is experimental.** It works on a simulated receiver and on files, but
has not yet been run on a real device. Do not count on it yet. Audio from an SDR program through
a virtual audio cable works like any other input. The web version has only the Receiver mode,
through the local bridge.

## Settings

Open with Ctrl+, and close with Esc. Every tab has a collapsed **Advanced** section.

| Tab | What is there |
|---|---|
| **Audio** | Input device, left, right or sum channel, **Open WAV…**, AFC, output for listening |
| **Decoder** | Neural (recommended) or classic, how many channels in **All**, tuning step, RTTY settings |
| **Context** | **Context**, **Revise as it goes**, contest and exchange, the callsign database |
| **Appearance** | Text size, theme, language, waterfall, uncertain characters, QSO notes, shortcut list |
| **My call and alarm** | Your callsign, alarms, sound, **Watched callsigns** |
| **Session** | Session log, audio archive, installing the web app |
| **N1MM** | TNC port, **Connect**, **Send test** |
| **Radio** | Radio frequency source, tuning by click, spots |
| **SDR** | (desktop app) receiver, mode, dial, gain |

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-settings-light.png" alt="The Settings window of the web version, Context tab: the catalogue of contests with the rule note"></td>
    <td width="50%"><img src="../assets/screenshots/app-settings-light.png" alt="The Settings window of the desktop app, Context tab"></td>
  </tr>
  <tr>
    <td align="center"><b>Web version</b></td>
    <td align="center"><b>Desktop app</b></td>
  </tr>
</table>

The first start shows a short tutorial with seven steps (callsign, audio input and level check,
modes, work areas, uncertain readings, waterfall, RTTY). You can skip it and bring it back from
the **About** tab.

## 16 languages

The whole interface, including the tutorial and the hints, comes in 16 languages: English,
Polish, German, French, Spanish, Italian, Portuguese (Portugal and Brazil), Dutch, Swedish,
Czech, Ukrainian, Russian, Chinese, Japanese and Korean. Choose one in Settings,
**Appearance**; the desktop app starts in the language of your system, and both versions have
the same texts.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-lang-pl.png" alt="The web version in Polish"></td>
    <td width="50%"><img src="../assets/screenshots/web-lang-de.png" alt="The web version in German"></td>
  </tr>
  <tr>
    <td align="center"><b>Polski</b></td>
    <td align="center"><b>Deutsch</b></td>
  </tr>
</table>

## Themes, looks and the calm design

**What it gives you.** A screen you can live with through a long contest or a night session:
dark, light, night and high-contrast themes, a palette readable with colour vision deficiency,
and a **calm look** (the default) with one consistent set of spacing and type sizes in both
versions. Text and borders were checked against WCAG 2.2 AA contrast in all four themes.
Shapes, not only colours, carry the meaning (for example in the status indicator).

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-contest-light.png" alt="The Contest area in the light theme"></td>
    <td width="50%"><img src="../assets/screenshots/app-contest-dark.png" alt="The Contest area in the dark theme"></td>
  </tr>
  <tr>
    <td align="center"><b>Light</b></td>
    <td align="center"><b>Dark</b></td>
  </tr>
</table>

**How to use.** Settings, **Appearance**: **Theme** (dark, light, system, high contrast, night),
the colour-blind friendly palette, and the waterfall looks described [above](#waterfall-views-and-looks).

The first item of the status bar always tells you what the program is doing, in one word and
one symbol: stopped, receiving, waiting for a signal (no character decoded for 10 seconds),
overloaded (peak above −1 dBFS in the last 2 seconds) or playing a file.

<p align="center"><img src="../assets/screenshots/web-status-light.png" alt="The status bar shows in one word and one symbol whether the program is receiving, waiting for a signal or overloaded" width="760"></p>

## Bar mode

**What it gives you.** Shrinks the program to a narrow bar with the newest decoded words, the
speed and the level, so it fits just above or below your logger's entry window.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-bar.png" alt="The desktop app as a narrow always-on-top bar"></td>
    <td width="50%"><img src="../assets/screenshots/web-bar.png" alt="The web version as a bar"></td>
  </tr>
  <tr>
    <td align="center"><b>Desktop app</b>: always on top</td>
    <td align="center"><b>Web version</b>: the same bar</td>
  </tr>
</table>

**How to use**

1. Press **Bar** (Ctrl+.) and put the bar next to your logger.
2. To go back, press Ctrl+. again or the button on the bar.
3. Desktop app: the full window can also be kept on top with **On top** (Ctrl+T).

**Good to know.** In Chrome and Edge the web bar opens as its own small window that stays on top;
other browsers fold the page into a bar in place. In the Contest area the bar shows the next
station from the queue. When the logger has the focus, the queue keys do not reach the decoder.

## Phone layout

The web version has a layout for narrow windows (up to 600 px): larger touch targets (at least
44 by 44 px), the settings behind a gear button, and a status bar that wraps to a second row.

<p align="center"><img src="../assets/screenshots/web-phone-light.png" alt="The web version on a phone: large buttons, the areas, the waterfall and the decoded text" width="300"></p>

**Good to know.** It was measured in a browser at phone sizes; use on real phones has not been
tested, and the supported browsers remain Chrome and Edge on a computer. The desktop app has no
phone layout.

## Keyboard shortcuts

Shortcuts do not fire while a text field has the focus. The list is also in Settings,
**Appearance**.

| Key | What it does |
|---|---|
| Ctrl+Shift+Enter | Start / Stop |
| Ctrl+F1 | About |
| Ctrl+Backspace | Clear the text |
| Ctrl+, | Settings |
| Ctrl+1/2/3/4 or Alt+1/2/3/4 | Work area: Ragchew / Contest / DX / Learn |
| Ctrl+. | Bar (small window, on top where the system allows) |
| Ctrl+M | One signal / all signals |
| Ctrl+Y | CW / RTTY |
| Ctrl+B | Mark the last 15 s as decoded wrongly |
| Ctrl+Shift+B | The same, typing the real text |
| Ctrl+Shift+C | Copy the newest callsign |
| X | Swap the run station and the caller |
| Arrows ←/→ | Frequency −/+ 10 Hz |
| Shift+Arrows ←/→ | −/+ 50 Hz |
| PgUp/PgDn | SDR frequency +/− 1 kHz (Shift: 10 kHz) |
| End | To the end of the text |
| Ctrl +/−/0 | Text size |
| + / − | Waterfall speed |
| Z | Magic Selection: mark a part of the waterfall, listen to it, read it again (arrows move, Shift+arrows resize, Enter, Space, S, Esc) |
| [ / ] | Reveal delay in Learn |
| R | Show all text in Learn |
| , | Repeat the last seconds of sound in Learn |
| W | Repeat from the last word in Learn |
| P | Pause or resume the sound in Learn |
| L | Back to the live sound in Learn |
| O | Loop the last fragment in Learn (end: O, Esc or L) |
| 1–4 | Answer the quiz in Learn (Esc closes it) |
| S | Speed of the replay in Learn (100, 75, 50, 35 %) |
| N | Next proposal (Contest) |
| F | Pin or unpin the chosen station (Contest) |
| K | Skip the chosen station until its next CQ (Contest) |
| H | Listen to the chosen station (tone of the program, no radio) (Contest) |
| B | Back to the previous choice (Contest) |
| IQ file | Arrows move the view, + and − zoom the time, [ and ] the band, 0 whole file, Home start, End marker, Space play / pause |

## Privacy

- The desktop app makes **no network connections** by itself. The only things that talk to
  other programs are the ones you switch on: the serial port for N1MM, the local radio link,
  and the local telnet server for a logger (listening on your own computer only, off by default).
- The web version loads its files once; after that it also works offline. **Audio and text
  never leave your computer**: everything is decoded in your browser.
- Nothing is learned from your recordings. If you want to help, send a short recording with an
  [issue report](https://github.com/SP9EPS/modern-cw-decoder/issues).
- Session files stay on your disk and contain other stations' callsigns.

---

[Back to the README](../README.md) · [Modes and work areas](modes.md) · [N1MM Logger+](n1mm.md) · [FAQ](faq.md)
