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

All screenshots show simulated signals; the callsigns are only examples.

## Contents

| | |
|---|---|
| **Listen and decode** | [One, All and RTTY](#one-all-and-rtty) · [Tuning and AFC](#tuning-and-afc) · [Waterfall](#waterfall-views-and-looks) · [Zoom](#zooming-the-waterfall) · [Letters on the waterfall](#letters-on-the-waterfall) |
| **Understand the text** | [Context and callsign hints](#context-callsign-hints-and-alternative-readings) · [Second opinion](#second-opinion) · [Alarms](#own-call-alarm-and-watched-callsigns) · [Transcript](#transcript) |
| **Work areas** | [Ragchew, Contest, DX](#work-areas-ragchew-contest-and-dx) · [Learn](#learn-practise-reading-cw-on-the-live-band) |
| **Contests** | [Next stations](#next-stations) · [Radar and Smart S&P](#contest-radar-and-smart-sp) · [Contest rules](#contest-rules) · [A place for CQ](#a-place-for-cq) · [Magic Selection](#magic-selection-and-the-magnifier) · [RTTY contests](#rtty-contests) |
| **DX** | [Where the DX really listens](#where-the-dx-really-listens) · [Replay of the DX](#replay-of-the-dx) |
| **Logger, radio, SDR** | [N1MM and the TNC port](#n1mm-logger-and-the-tnc-port) · [Data from N1MM](#data-from-n1mm-logger) · [Check your log](#check-your-log-after-the-contest) · [Radio and spots](#spots-for-loggers-and-radio-sync) · [SDR](#sdr) · [SDR in the background](#an-sdr-in-the-background) |
| **Comfort** | [Files and recording](#files-and-recording) · [Settings](#settings) · [Languages](#16-languages) · [Themes and calm design](#themes-looks-and-the-calm-design) · [Bar mode](#bar-mode) · [Phone](#phone-layout) · [Shortcuts](#keyboard-shortcuts) · [Privacy](#privacy) |

---

## One, All and RTTY

Two independent choices sit on the top bar. First, **what to decode**: **One** signal, **All**
signals, or **RTTY**. Second, **what kind of operating you are doing**: the work area
(see [below](#work-areas-ragchew-contest-and-dx)). You can change either at any moment; the
text you already have stays.

| Mode | What it gives you |
|---|---|
| **One** | Decodes the signal at the set frequency, with the best quality. Everyday operating, one QSO at a time. The only mode that writes text to N1MM. |
| **All** | Finds every CW signal in the audio passband and gives each its own channel with frequency, speed and text: up to 16 channels by default, 1 to 32 in Settings, Decoder. A good way to watch a band segment. |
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
speed setting. It is built for 8 to 50 WPM. The RTTY decoder is a classic demodulator that follows
the level of each of the two tones, so selective fading hurts it less.

**Good to know.** **All** is a helper mode: on a busy band you may see a duplicate or junk
channel, and in many contests decoding several signals at once counts as a multi-channel
decoder (see [Contest rules](#contest-rules)). The text can be wrong even where there is no `?`.

## Tuning and AFC

**What it gives you.** You tune by looking: the waterfall shows where the signals are, a click
puts the decoder on one of them, and automatic tuning (**AFC**) follows small drift so a
drifting station does not slip away.

<p align="center"><img src="../assets/screenshots/web-wf-vertical.png" alt="The waterfall with five signals: the words that were read beside each of them and a label with the callsign of the station" width="760"></p>

**How to use**

1. Click a signal on the waterfall. The marker moves to it and snaps to the nearest track
   (within about 30 Hz).
2. Fine-tune with the **←** and **→** keys (10 Hz; with Shift, 50 Hz), the mouse wheel, or the
   **Frequency** field. The step is yours to set in Settings, Decoder.
3. Switch **AFC** (automatic tuning) on or off in Settings, Audio; there you also set the
   range it may follow (in the web version: Decoder).
4. Right-click the waterfall for a menu: listen here, copy the frequency, Magic Selection.

**Whose signal is it?** The label at a signal has the callsign of the station that is heard there now, not of the
station it is calling. A callsign that was read only once has a `?`. The station you set in the DX area has the
mark **DX**. When your radio is connected ([Radio sync](#spots-for-loggers-and-radio-sync)) and you turn its dial,
the callsigns move along with their stations.

**Good to know.** The usable tone range is 200 to 3500 Hz. A click outside it is refused with a
hint. The first reading can lose the first letter after a long silence; the [second opinion](#second-opinion)
can bring it back.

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
  <tr>
    <td width="33%"><img src="../assets/screenshots/web-look-viridis.png" alt="Waterfall look Viridis"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-paper.png" alt="Waterfall look Paper"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-ridges.png" alt="Waterfall look Ridges"></td>
  </tr>
  <tr>
    <td align="center"><b>Viridis</b></td>
    <td align="center"><b>Paper</b></td>
    <td align="center"><b>Ridges</b></td>
  </tr>
</table>

**How to use**

1. Drag the lower edge of the waterfall to make the picture higher or lower. Each work area keeps
   its own height.
2. Open Settings (Ctrl+,), **Appearance**. Choose **Waterfall direction**: vertical or horizontal.
3. Choose a **Waterfall look**. There are ten: Classic (the default), Ice, Magma, Neon, Amber CRT,
   Green phosphor, Viridis, Aurora, Paper (light background, for daylight) and Ridges.
4. Pick a ready set under **Ready sets**: **Calm**, **Lively** or **Retro CRT** (scrolling,
   fading of old rows, glow, a flash at the edge when a station keys).
5. Keep **Auto** on and the noise stays dark, the signals stand out whatever the receiver's
   gain; adjust **Waterfall contrast** and **Waterfall brightness** to taste.
6. **Waterfall span** limits the picture to the whole band, wide CW or narrow CW. The keys
   **+** and **−** change the scrolling speed.

**Good to know.** The desktop app has the same views and settings. In **All** mode the
horizontal waterfall has a card per channel.

### Zooming the waterfall

Two stations close together? Hold Ctrl and turn the mouse wheel over them (on a phone, spread two fingers) until each has a
trace of its own; the closest view is 100 Hz wide. Drag the picture to move along the band. The buttons **−** and **+**,
Ctrl+↑ / Ctrl+↓ and Ctrl+← / Ctrl+→ do the same, and **Zoom in here** in the right-click menu goes straight to 200 Hz.
The arrow at the edge brings back the station you are listening to, without tuning; Ctrl+Home or a span button ends the zoom. A click still
tunes. Up close the traces are sharper across the band but softer in time, so single dots run together.
The picture of the whole band (an SDR in Band mode, desktop app) zooms the same way, down to 1 kHz; Ctrl+Home shows the whole band there.

<p align="center"><img src="../assets/screenshots/web-zoom-light.png" alt="The same moment twice: in the whole band two stations 50 Hz apart make one bundle, at 200 Hz wide each has a trace of its own with its words beside it" width="760"></p>

<p align="center">Two stations 50 Hz apart: in the whole band (above) and after <b>Zoom in here</b> (below).</p>

Missed a callsign? Stop the picture with the pause button under it or the **T** key and look back up to about four minutes: drag it along time, or press **−16 s** and
**+16 s** (the step depends on the speed of the picture; hold one to go on). The decoder works on meanwhile. (In Band mode the picture of the whole band
cannot be stopped.) A frame and a note say that the picture is stopped; **Live**, **T**, Esc or a click in the picture brings you back to now. With radio sync on, the stopped picture keeps the kHz of its
time, and tuning from it still finds the station.

<p align="center"><img src="../assets/screenshots/web-back-light.png" alt="The stopped waterfall of five stations in a contest: a frame around the picture, a note in the corner that it ends 1:04 ago, decoded words beside each trace, and under it the buttons Live, −8 s and +8 s" width="760"></p>

<p align="center">The picture stopped and moved back by about a minute; <b>Live</b> returns.</p>

### Letters on the waterfall

**What it gives you.** You see at a glance which signal says what: the decoded letters stand on the
picture, at the signal they came from. In the horizontal view each letter lies on its own dots and
dashes. In the vertical view whole words stand beside the trace of the station. The two pictures at the top of this
chapter show both.

- Callsigns have their own colour, uncertain letters are dim and slanted, and your own callsign has a frame.
- Point at a word and click: the click works on its station, exactly as a click on the trace of its signal.
- When the [second opinion](#second-opinion) corrects the text, the letters change, too.

**How to use.** It is on by default. The switch is **Letters on the waterfall** in Settings, **Appearance**.

**Good to know.** There are no letters in the Learn area (they would give the answer away), in RTTY and in the
vertical **Ridges** look.

## Context, callsign hints and alternative readings

**What it gives you.** Experienced operators read the rhythm and the context; the decoder
does too. A few seconds after the first reading, a language model and the Super Check Partial callsign
database (SCP) can correct the text. **Changed letters and digits are underlined, and the first
reading of such a word is one hover away.** A space that was added, removed or moved has no mark.

<p align="center"><img src="../assets/screenshots/web-corrected-light.png" alt="Two callsigns and a number corrected a moment later: the corrected characters are underlined, and the first reading shows when you hover over them" width="760"></p>

- **Corrected characters** have an orange underline; hover, or tap on a phone, to see the first reading.
- **Callsign marks**: **√** means the callsign is in the SCP database, **≈** means a close
  match; the list of recent callsigns shows the country and how often each was heard.
- **Uncertain characters** are grey, unreadable ones become `?`, and the decoder's second
  choice can be shown as a small raised character or in the hint.
- **Contest zones**: in the Contest area the exchange card flags a zone that does not match the
  callsign's country. A zone that fits has no mark.
- **A callsign heard earlier**: when the card has read a callsign that is not in the database, and one that differs by a letter or two was
  heard here earlier, the card shows that one, with dots under it. What the card has read this time stands below it in small print.

**How to use**

1. Settings, **Context**: switch **Context** on and choose the contest (**Contest**) and the exchange format.
2. In the Ragchew area, leave **Revise as it goes** on: the text is corrected while the station is still
   sending (up to about 12 seconds back). It uses a model of how radio amateurs talk and a list of ordinary
   words and CW abbreviations.
3. Leave **Second opinion** on (next chapter).
4. In **Appearance** choose how uncertain characters are marked and whether alternative
   readings show as a hint or in the text, and whether low-confidence transmissions are dimmed.
5. Click a callsign in the text, in the **Callsigns** list or on a card to copy it; Ctrl+Shift+C
   copies the newest one.

**Good to know.** Context works with the neural decoder (Machine Learning model), not with the classic
one. RTTY has the callsign marks and, if you want to try it, a correction of its own (see
[RTTY contests](#rtty-contests)). The corrected text is a suggestion: check callsigns and exchanges that matter to you.

## Second opinion

**What it gives you.** When the neural network is not sure of the text, a second decoder, built in
quite a different way, reads it once more from the sound. It corrects the text a few seconds later, while the
station is still sending. On real contest recordings the callsign of the calling station then stood in the text in 64.9%
of the logged contacts instead of 58.7%. How it works, and what each part of it gave: [How it reads CW](how-it-reads.md).

<p align="center"><img src="../assets/screenshots/app-second-opinion-light.png" alt="The second opinion at work in the Contest area: changed letters underlined in the text, and on the exchange card the new serial number underlined with the first reading small and struck through beside it" width="860"></p>

**What you see**

| On the screen | What it means |
|---|---|
| **Orange underline** in the text | This letter or digit was changed or added after the first reading. Hover over it: the hint says **second opinion** and shows what stood there before (for a word that came in two pieces, only the piece that changed); on a phone, tap it. A space that was added, removed or moved has no mark. |
| The small word **noise**, or **…** inside a line | The second opinion found that nobody was sending there, and took the text away. Hover over it to see what stood there. It is not copied with the text. |
| **1st reading** beside the title of the exchange card or the DX card | Something on the card still waits for the second opinion. |
| **✓ G4XYA ≠ G4XYZ?** in place of that title, the second callsign in orange | Desktop app with [data from N1MM](#data-from-n1mm-logger): you logged G4XYA, and the second opinion reads G4XYZ. Check the entry in your log. |
| An underlined value on the card, with a small struck-through one beside it | The second opinion changed it. Struck through is what the card showed before. |
| **Dots** under a callsign on the card, in the list of channels or in the one-line form | Heard here earlier; this time the card read a callsign that differs by a letter or two. That one stands in small print below it, in the one-line form beside it; in the list of channels hover over it. **Next stations** keeps the callsign that was read, and says `card: DL1ABC` under it. |
| **waiting for the second opinion…** in the callsign list, or a pale **…** beside its title | A callsign was read that is not checked yet. |
| **(second opinion)** in the alarm banner | Only the second opinion has your exact callsign (see [Alarms](#own-call-alarm-and-watched-callsigns)). |

**What waits for it, and what does not**

| Part of the program | What it takes |
|---|---|
| Text on the screen, letters on the waterfall | the first reading at once, then the corrections in its place |
| Exchange card, cards per channel, DX card, Radar | the first reading at once, then the final text in its place |
| List of callsigns, QSO notes, spots for your logger | only the final text: a few seconds later, for a whole band up to a minute |
| Alarm for your callsign and for watched callsigns | rings with the first reading, and once more when only the second opinion has the exact callsign |
| Text for N1MM Logger+, the exercise in Learn (except the quiz), the film of the replay | only the first reading |
| Session log | both: the first reading as it came, and after it every correction |

With the second opinion on, a piece of a callsign (`DL6`, `5NT`) comes on the list only when it is heard a second time. A
piece is what has three characters or fewer and is not in the database. The exception is a letter, a digit and a letter:
a short callsign such as `K1A` is listed at once.

A copied value that is not checked yet is marked in the status bar: `copied DL1ABC (first reading)`.
So is a callsign with dots: `copied DL1ABC (heard earlier; the card read DL1ABD)`.
Only the callsign goes to the clipboard.

**How to use**

1. Nothing to do: it is on by default, in all work areas, for CW with the neural decoder and the context on.
2. To switch it off: Settings, **Context**, **Second opinion**. The list, the notes and the spots then take the
   first reading at once.

**Good to know**

- **In a conversation** it knows how radio amateurs talk. While **Revise as it goes** is on, the second decoder also
  rereads text from straight keys and bugs of which the first one was sure, because the spaces in it are often wrong. It also
  remembers the callsigns given in the conversation: a garbled copy may become one of them, a callsign cut by a slow hand is
  written as one word, and `CQCQDE` is divided.
- **Wait longer, correct better** (Settings, **Context**; off by default) makes the program wait for 2 more seconds of
  sound in a conversation with one station: fewer errors in the simulator (1.53 instead of 1.61 per 100 characters), but
  each correction comes about 1 second later. It works in the Ragchew area with **One** chosen on the bar, while
  **Revise as it goes** and **Second opinion** are on.
- It reads piece by piece, every few seconds, while the station is still sending; in a conversation mostly every 8 to 10
  seconds, sooner where the text is very uncertain. That goes for **All**, too: in simulated bands a callsign is corrected there after about 3 seconds. When the whole band is decoded at once (the **Band**
  mode, an IQ file), it reads after the end of a transmission: a station that sends without a pause is read about once a
  minute there.
- **It prefers callsigns that it knows.** A callsign that is not in the database may turn into a similar one that is. In a
  conversation a callsign may also turn into a similar one that was given before, even one that is not in the database and was
  copied wrong that time, and a callsign may be split or joined. Outside contests and DX the decoder expects only callsigns heard on
  the bands in the last year, also with your own MASTER.SCP.
  Look at the first reading before you log a callsign that you do not expect.
- **It costs processor time:** about 0.12 s of one core for a transmission of 10 seconds, and in **All** that much for each station. The desktop app gives it at
  most half of the processor; a piece whose turn does not come within half a second (3 seconds in **All**) keeps its first reading,
  and the live text does not wait. A noisy band at night costs most, because the noise is read, too. If the computer
  is slow or the fan gets loud, switch it off.
- In the web version it reads in the background, as in the desktop app: the text and the waterfall go on meanwhile. If the
  computer is too slow for it, the page leaves some corrections out and says so; no sound is lost.
- **Other languages.** In the Ragchew area, with **One** and **Revise as it goes**, it notices when the station sends Polish, German, Czech, Finnish,
  Spanish, Italian or French, and reads with a language model of these languages ([what that gave](how-it-reads.md#conversations-in-seven-more-languages)).
- **Behind the CW filter of your receiver** it reads down to about 150 Hz. Behind a narrower one there is no noise beside
  the station to compare with, so the first reading stays.
- RTTY has no second opinion. An IQ file has it in the desktop app, not in the web version. The **Band** mode of the
  SDR keeps the setting it was started with.

## Own-call alarm and watched callsigns

**What it gives you.** You do not have to stare at the screen. When your callsign is heard, a
banner appears, if you like with a sound and a flash of the taskbar icon. There are three
kinds: your callsign, possibly your callsign (one character away), and part of it (like `SP9?`).
The same alarm works for any callsigns you watch, for example a DXpedition.

<p align="center"><img src="../assets/screenshots/app-dx-light.png" alt="The DX area of the desktop app: the DX card, and the operator's own callsign highlighted in the text, on the list and among the worked stations" width="760"></p>

<p align="center"><img src="../assets/screenshots/web-alarm-light.png" alt="The own-call alarm: a banner with YOUR CALLSIGN above the waterfall and the callsign highlighted in the text; beside it the DX card with the listening frequency" width="760"></p>

**How to use**

1. Click the callsign slot on the top bar and type your callsign, or use Settings,
   **My call and alarm**.
2. There, choose which kinds of alarm you want, switch the **Alarm sound** on and try it with **Test**,
   and list other callsigns under **Watched callsigns** (for example `3Y0J, ZL7DX`).
3. When an alarm appears, press Esc to dismiss it. Past alarms are listed under **Alarms**;
   a click on one scrolls the transcript there.
4. **Replay** on the banner makes a short film of the contact ([Replay of the DX](#replay-of-the-dx)).

**When only the second opinion has your callsign.** The alarm does not wait: it rings with the first reading. If
the first reading had nothing, or only something similar, and the [second opinion](#second-opinion) finds your exact
callsign, the alarm rings once more. The banner then says **(second opinion)** and how long ago you were called
(`15 s ago`), and **Show** takes you to that place in the text. The list **Alarms** has one row for the call, not two.

<p align="center"><img src="../assets/screenshots/app-alarm-second-light.png" alt="The alarm of the second opinion: the banner YOUR CALLSIGN (second opinion) with the time that has passed since the call and the button Show" width="760"></p>

**Good to know.** Your own transmissions are never alarmed. The sound goes to a separate output
device if you choose one, and the alarm also works while the window is minimised. If there is no sound output, the
program tells you that the alarm cannot be heard.

## Transcript

**What it gives you.** A readable copy of what was received: every transmission is its own
paragraph with its UTC time, and the parts have colours: callsigns, routine words (`CQ`, `TEST`, `TU`), reports and numbers.
In CW in the Contest area every `CQ`, every `TU` and every change of the station also starts a line of its own: in **One**, and in
**All** when you have chosen one channel. (Two stations less than about 0.6 s apart may stay on one line.) While the text is still empty, it tells you how to begin, and says so when no
sound comes in.

**How to use**

1. Scroll up at any time; the view does not jump while text arrives, and a **new** counter
   brings you back (or press End).
2. Click a callsign to copy it (the status bar says `copied DL1ABC`). The **Callsigns** list above the text has the
   newest ones; it stands still while your pointer moves over it, so the callsign you aim at does not run away.
3. **Copy all** copies the whole text; **Download .txt** saves it with times.
4. **Clear** (Ctrl+Backspace) empties the transcript; **Undo** brings it back within 10 seconds.
5. Text size: Ctrl and **+** or **−**, Ctrl+0 for the default (also a slider in Settings).
6. Ctrl+B marks the last 15 seconds as decoded wrongly; Ctrl+Shift+B lets you type what was
   really sent. This is the best material for a problem report.

<p align="center"><img src="../assets/screenshots/web-click-copies.png" alt="A click on the callsign DL1ABC in the Callsigns list: the status bar shows copied DL1ABC" width="760"></p>

**Good to know.** Dimming, marks and the lines of a contest are on screen only: the copy, the file and N1MM get plain text, one
paragraph per transmission.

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
    <td colspan="2" align="center"><b>Contest</b>: exchange card, next stations, callsign chips and Radar</td>
  </tr>
</table>

| Area | What it gives you |
|---|---|
| **Ragchew** | The transcript split into overs. The **QSO notes** card picks out name, QTH, RST, rig, power, antenna, weather and age. |
| **Contest** | At the top, whom to call next ([Next stations](#next-stations)). Below it the **exchange** card with CALL, RST and zone, serial number or another field, for the run station and the caller, with the QSO steps (CQ, call, exchange) and a certainty mark at each field. Then the [Radar](#contest-radar-and-smart-sp). |
| **DX** | The **DX card**: when to call, where the DX says it listens (`UP 2`) and [where it really listens](#where-the-dx-really-listens), its rate in QSOs per hour, its report and the stations it has already worked. |

**How to use**

- **Ragchew.** Any note field can be corrected by hand and your correction is never
  overwritten. The card holds the data of one station, not of both sides mixed. **Copy note** copies the card, **New QSO** starts the next one; earlier QSOs stay
  in a list.
- **Contest.** Choose a contest in Settings, **Context** (the catalogue has 83: 69 CW and 14 RTTY),
  or a manual format. Repeated fields are voted, so a callsign heard several times is more
  trustworthy. Click a field to copy it. **Swap** (key X) swaps the run station and the caller
  when the program got the roles wrong. In a low window the card has one line per station: a callsign longer
  than seven characters ends there with `…`. Hover over it to see all of it; a click copies it whole.
- **A callsign that changes.** One wrong reading does not replace the callsign of the station that calls CQ. A similar new one
  takes its place after its second transmission; until then it stands in small print.
- **Which number you can copy.** The one beside the run station: you log it when you call that station. On real contest
  recordings it was right in 87% of the contacts (of those with both callsigns right on the card). **Do not copy the
  number beside the caller:** in fast contest traffic the card often shows the run station's number there, too (275 of
  the 359 numbers it showed). A caller's number that was read only once is orange, with `1×` under it on the large card and a small `?` beside it in one line: check it by ear. The mark goes
  when another transmission brings the same number.
- **DX.** Type the DX callsign. When a station has sent its callsign twice in one CQ, a button offers it (`ZL7DX: Set`), and one
  click is enough. The context then favours that callsign and the usual phrases, and the callsign is watched like your own.
  **Call now** lights when the DX has finished sending.

**Good to know.** The DX card follows the DX station's own signal. To see on which frequency the station really
listens, switch **Read the callers** on. The notes of the Ragchew area are a helper: check them.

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
    <td width="50%"><img src="../assets/screenshots/web-learn-light.png" alt="Learn area of the web version: the replay and speed row under the text, and the Sound card with Farnsworth"></td>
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
    <td width="50%"><img src="../assets/screenshots/web-quiz-light.png" alt="The quiz in the Learn area: which callsign was in the exchange that has just ended, with the answers to choose from"></td>
  </tr>
  <tr>
    <td align="center"><b>Operator's hand</b> under the text</td>
    <td align="center"><b>The quiz</b> after an exchange</td>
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
   Beside the light a word says why: in reach, too fast, too weak, or too fast and weak.
   It never shows the stations' text. Choose **Beginner** (10), **Intermediate** (18) or
   **Advanced** (28 WPM), or set your own limits. In a wide window the Stations card and the
   helpers stand in a column beside the text.
8. Helpers, each on its own chip: **dots and dashes**, explanations of
   abbreviations, Q-codes and prosigns on hover, where a station is from, repeats, a speed and
   strength trace, and the **Operator's hand** note (even or manual, from the regularity
   of the dots; it does not say which kind of key was used). The trace has a time axis
   (`−20 s`), and a click on it plays from that moment.
9. **Quiz** (off by default): after a finished exchange it asks for the callsign, with three or four
   answers (keys `1` to `4`); the question lies over the bottom edge of the text, so the newest line
   stays in view.

**Good to know.** The answer key is the decoder's reading and can be wrong, also where there
is no `?`; with a weak signal and high speed treat it as a hint. The traffic-light thresholds
were measured on simulated signals, not on the real band. Live monitoring delays, the sound of
the slow-down and of loop joins have not been checked on real hardware or on Windows. In the
web version the SDR receiver cannot be monitored through the bridge (the desktop app can).

## Next stations

**What it gives you.** Whom do you call next? In the Contest area a card names up to three stations, the best one
first. For each you see the callsign, the frequency, how strong you hear it and what it is doing right now. If your
radio is connected to the computer, one key takes the radio there, and another brings it back.

<p align="center"><img src="../assets/screenshots/app-next-stations-light.png" alt="The card Next stations in the Contest area: three stations with callsign, frequency, strength and state, and the buttons Next, Pin, Skip, Listen and Undo" width="860"></p>

| The card says | What it means for you |
|---|---|
| **CQ ended, waiting** | This is the moment to call. |
| **calling CQ**, **repeats its CQ** | It will listen in a moment. Get ready. |
| **contact probably ending** | A guess from `TU` or `73`: it may be free soon. |
| **in a contact** | Wait, or take the next one. |
| **not known if free** | The program has not read enough yet. |

**How to use**

1. Choose the **Contest** area (Ctrl+2) and **All**. In **One** the card knows only the station you are listening to.
2. The proposals have the marks `[1]` to `[3]`, a pinned station `[P]`. The same mark stands in the Radar list and on
   the label of the station on the waterfall.
3. Use the keys or the buttons: `N` next, `F` pin or unpin, `K` skip until its next CQ, `H` listen (moves the tone
   of the program to that station, not the radio), `B` undo.
4. A station that you skip waits under **Set aside**. A click on its callsign brings it back at once.

**With your radio** (desktop app)

1. In Settings, **Radio**, choose where the frequency comes from (Hamlib, flrig or N1MM) and tick **A click may tune the radio**.
2. Press **Ctrl+Enter**, or the button **Tune** with a callsign on it: the radio goes to that station.
3. The line **Radio:** tells you who is really there: **it is this station**, the callsign of somebody else, or **nothing read**. If
   the station has answered others in the meantime, the line names them.
4. Press **Ctrl+R**, or the button **↩**: the radio goes back to where it stood before the first jump, for example to your run
   frequency.

**Good to know**

- The radio moves only when you press a key or a button. The program does not tune it while it transmits, to a station that is no
  longer heard, or to another band, and tells you why.
- These keys work in the window of this program. In N1MM Logger+ the same Ctrl+Enter logs the contact.
- If you transmit with a key or a PTT connected to the radio and the frequency comes from N1MM, the program does not know that you
  transmit, and can tune the radio.
- Stations that are already in your log on this band have the mark **B4** and are not proposed ([Data from N1MM](#data-from-n1mm-logger)).
- With an [SDR in the background](#an-sdr-in-the-background) the card covers the whole band, not only what you hear in the radio.
- The web version has the card, but it does not tune the radio from it.

## Contest Radar and Smart S&P

**What it gives you.** In the Contest area the **Radar** shows the
stations in the received slice as pins on a frequency axis. The chosen station has a details
card: callsign (`?` when unsure), speed (CW) or baud and shift (RTTY), level, how fresh the last
reading is, and the **phase** of its latest transmission: CQ, exchange, request to repeat
(`AGN`, `?`, `QRZ?`) or probably finished (`TU`, `73`, `SK`). Below it is a list of all stations,
one line each. **Smart S&P** rates the stations for search-and-pounce, and the rating decides who comes first
under [Next stations](#next-stations). The colour of a group (**window to call**, **get ready**, **watch**)
always comes with a shape ● ◐ ○.

<p align="center"><img src="../assets/screenshots/web-radar-light.png" alt="Contest Radar: the stations on their frequencies, the marks of the next stations, and the card of the first one with its phase, speed and strength" width="860"></p>

**How to use**

1. Choose the **Contest** area (Ctrl+2). The Radar fills in as stations are heard (up to 40,
   lowest frequency first).
2. Click a pin or a line of the list to see the station's details.
3. Open **Scoring settings** (collapsed by default) to set your own speed (10, 18, 28 WPM or your
   value) and a strategy: **easy contact**, **fast contact** or **little competition**. Each
   station gets a group (window to call: right after its CQ, with the seconds left; get
   ready; watch) and the reasons; the proposals follow the score. The number of points itself is
   not shown.
4. The **End forecast** (an experiment, CW only) is off by default. Once switched on, it says, for
   a station that repeated the same cycle at least three times, in about how many seconds its
   contact will end.

**Good to know.** Each phase is labelled as a fact (read from the words, full frame) or a guess
(italics, dashed frame). The order reflects your preference under the chosen strategy, **not the
chance of a contact**. The DX area has no Radar.

### Contest rules

Using a CW decoder can change your entry category, decoding many signals at once counts as a
multi-channel decoder in some contests, and a few contests forbid decoders altogether.

The program has 83 contests in its catalogue. For 22 of the 69 CW contests it shows what the rules say about decoders, with
the date they were read. For the other CW contests and in RTTY it asks you to check. In four contests decoders are forbidden, and the
program tells you to copy by ear: Samuel Morse Memorial Contest, AGCW QRP Contest, AGCW QRP/QRP Party and EUCW QRS Activity Week.
Rules change: always read the current ones yourself.

## A place for CQ

**What it gives you.** Before you call CQ you look for a quiet spot. Press `Q`, and the program tells you how long it has
been quiet where your radio stands. With an [SDR](#sdr) the desktop app watches the whole CW part of the band
and lists up to three quiet places, each at least 400 Hz away from every signal it hears.

<p align="center"><img src="../assets/screenshots/app-cq-place-light.png" alt="A place for CQ: three quiet places with their frequency, how long it has been quiet there, and the nearest signal" width="860"></p>

**How to use**

1. Start live reception and press `Q` in the Ragchew, Contest or DX area.
2. Give the program two minutes. A shorter time cannot tell a quiet place from a station that is just listening.
3. Choose a place with **↑** and **↓** and press **Enter**: the radio goes there. **Ctrl+R** takes it back, Esc closes the card.
   (For this the radio must be connected and **A click may tune the radio** ticked.)
4. **Listen, and ask QRL? before you call.**

**Good to know**

- "Quiet" means that nothing is heard at your place. The program never says that a frequency is free.
- In a crowded contest there is often no quiet place at all. The card says so, and the list appears by itself when a place falls quiet.
- Without an SDR, and in the web version, you see only the place where the radio stands. A narrow filter of the radio
  hides the neighbours: widen it for a moment.
- It needs live sound. A recording cannot tell you whether a place is quiet now.

## Where the DX really listens

**What it gives you.** The DX sends `UP`, and hundreds of stations call over several kilohertz. Where does it listen? With
**Read the callers** on, the program reads the callers, too. It finds the one the DX has just answered and shows
where that station was calling. After a few contacts you see the pattern: `+0.9 kHz`, moving up.

<p align="center"><img src="../assets/screenshots/app-callers-light.png" alt="The DX card with the callers read: the measured place where the DX listens, how many answers were placed and where the DX is going, and triangles on the waterfall" width="860"></p>

**How to use**

1. Choose the **DX** area (Ctrl+3) and **One**. Tune to the DX station's own signal and type its callsign.
2. Open the filter of your receiver wide (about 2.5 kHz), so that you hear the DX and the callers together. Set the AGC
   to slow or switch it off; with a fast AGC the loudest caller hides the others.
3. Tick **Read the callers** on the DX card. The same switch is in Settings, **Decoder**.
4. Read the card: the measured distance from the DX, how many of its last four answers could be placed (**found: 3 of 4**),
   and where it is going (**moving up**, **moving down**, **staying**). Triangles on the waterfall mark these places; the newest is the
   brightest. In the list of worked stations each one has the distance at which it called.

**Good to know**

- It is off by default, because it takes more of the processor: up to about 10% of one core in the desktop app, about 20% in the web version.
- It reads up to 32 callers, only in **One**, in CW, with the neural decoder, and only what your receiver lets through. A split of 5 kHz is
  out of its reach.
- The places are right to about 100 Hz. In simulated pile-ups with 32 callers read, 86% of the answers got their right place, and
  of the 826 places shown one was wrong. For the rest the card says **not known**. On real pile-ups it has not been measured yet.

## Replay of the DX

**What it gives you.** You have just worked a new one. Press `V`, and you have the moment as a short film: the real sound, the
waterfall and the letters, appearing as they were read. Nice to keep, and nice to show to friends.

<p align="center"><img src="../assets/screenshots/web-replay-light.png" alt="The replay of the DX: the film with the waterfall and the letters, the two callsigns, which can be corrected, and the buttons to play and save it" width="760"></p>

**How to use**

1. Set your callsign in Settings, **My call and alarm**. Without it the program cannot tell which contact was yours.
2. After the contact press `V`, or **Replay** on the alarm banner, in the **Alarms** list or on the DX card.
3. Choose the contact. The last 10 stay in the list until you close the program.
4. In the web version the film plays in the page. Correct the callsigns if you have to, then press **Save the film** or, where your
   system has it, **Share**. In the desktop app press **Open the film in the browser**: the program saves a file in the recordings
   folder, and the film opens in your browser with the same buttons.

**Good to know**

- **The film is made on your computer, and the program sends it nowhere.** It has the sound and the callsign of the other
  station in it, so think of them before you publish it.
- The film is upright, as phones like it (1080 x 1920), and takes 12 to 30 seconds. The browser saves it as MP4 or WebM; saving
  takes as long as the film, and the tab has to stay in view meanwhile.
- **Play** uses the default sound output of the browser. If that is the sound card of your radio, the film can go on the air: choose
  another output first.
- Your callsign, or something one character away from it, must have been read in the contact; a part of it (`SP9?`) is not
  enough. The sound is kept for the last 5 minutes only. There is no replay in RTTY.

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

1. Press `Z` or right-click on the waterfall. A rectangle appears: by default the last
   6 seconds and about 150 Hz either side of the tuning.
2. Drag on the waterfall to mark another part, or move the rectangle with the arrows and resize it
   with Shift and the arrows.
3. Press Enter to read it again, Space to listen, `S` to change the speed, Esc to close.
4. The second reading appears next to the original with differing words marked.

**Good to know.** It needs the live sound of a sound card or, in the desktop app, of an SDR in Receiver mode (the last 5 minutes are kept). The second reading is
made on the raw excerpt, with no filter, and never goes into the main text, the cards or the Radar.

## RTTY contests

**What it gives you.** RTTY has the same helpers as CW where they apply: callsign chips with
the SCP marks (**√** and **≈**), the exchange card, the own-call alarm, and the Radar with the
phase of each transmission. For **CQ WW RTTY** the exchange card has a fourth column with the
second field (state or province), read after the zone in either order.

<p align="center"><img src="../assets/screenshots/web-rtty-light.png" alt="RTTY in the Contest area of the web version: mark and space on the waterfall, the transmissions as text, the next station and the exchange card with both stations" width="860"></p>

**How to use**

1. Press Ctrl+Y or the **RTTY** button on the top bar. The waterfall shows the mark and the space tone.
2. Click the waterfall to set the mark tone. Set the shift, the baud rate and the polarity
   (reversed mark and space) in Settings, **Decoder**.
3. Choose your contest in the Contest area, in Settings, **Context**. The list shows the contests of the mode you are
   receiving: 14 for RTTY, among them ARRL RTTY Roundup, CQ World Wide DX (RTTY) and CQ WW WPX (RTTY). Without a contest the
   card takes any exchange.
4. If you like, try **Correct the text after a transmission (trial)** in Settings, **Decoder**. The program then reads a finished
   transmission once more and corrects it from what it knows about the language, the callsigns and the exchange. Changed letters and digits are underlined.

**Good to know.** The RTTY decoder is a classic demodulator, not the neural network. It follows the level of each of the two tones
by itself, so it reads better when one of them fades. The correction is a trial, off by default: in simulated
contests it raised the exchanges read from 39% to 54%, but it has not been measured on the band. The callsign list, the cards and the
alarms keep the first reading, and a callsign that is not in the database may turn into a similar one that is. The status bar shows speed, shift, polarity
(`NOR` or `REV`) and the mark tone. The rules in the catalogue were read for CW decoders only: check what your contest says about RTTY.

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
4. In Settings, **Session**, you find the session log (text, UTC times, marks, alarms; the desktop app writes it from the
   start) and the session audio archive, which is off until you switch it on. Old days can be deleted automatically. In the web version the
   page never writes to disk by itself: you download the log yourself. It holds up to 60 MB, which by our estimate is about six hours of a full contest band.
5. For a problem report: Ctrl+B marks the last 15 seconds, **Record** keeps the audio.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-record-light.png" alt="The top bar while recording: the red Save WAV button with the elapsed time"></td>
    <td width="50%"><img src="../assets/screenshots/web-settings-session-light.png" alt="Settings, Session tab of the web version: the button that downloads the session log"></td>
  </tr>
  <tr>
    <td align="center"><b>Recording in the browser</b>: the red button with the time</td>
    <td align="center"><b>The session log</b>: Settings, tab Session</td>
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
3. Choose **One** and press **Start**. In the web version **Send test** checks the path first.

Full steps and troubleshooting: [N1MM Logger+](n1mm.md).

<p align="center"><img src="../assets/screenshots/web-settings-n1mm-light.png" alt="Settings, N1MM tab of the web version: the buttons that connect the TNC port and send a test, and the note that N1MM gets the first reading" width="760"></p>

**Good to know.** On this path the decoder only writes text: one line per transmission, always the first reading, because
the corrections come later. It does not key your radio. N1MM showing text
sent this way has been confirmed; a long live session together with N1MM has not been done yet.

### Data from N1MM Logger+

**What it gives you** (desktop app). N1MM can tell the decoder what it already knows, so that you do not set it twice:

- **the frequency of your radio**: the waterfall gets real kilohertz without a second connection to the radio;
- **when N1MM transmits**: your own sending is not taken for a station;
- **your callsign and the contest**;
- **the stations in your log**: on the bands where you have worked them they get the mark **B4**, and [Next stations](#next-stations) leaves them out;
- **the end of a contact**: the exchange card closes when you log it. If you logged the first reading and the [second opinion](#second-opinion), before or
  after that, reads another known callsign, one or two letters away, the heading of the card says so for a minute (`✓ G4XYA ≠ G4XYZ?`), so that you can
  still correct your log.

<p align="center"><img src="../assets/screenshots/app-settings-n1mm-light.png" alt="Settings, N1MM tab of the desktop app: the TNC port and the data from N1MM with their switches" width="760"></p>

**How to use**

1. In N1MM open Config, Config Ports, **Broadcast Data**. Tick **Radio** and **Contacts** and add the address `127.0.0.1:12060`. Leave the
   addresses that are there already.
2. In the decoder open Settings, **N1MM**, and tick **Take data from N1MM (UDP)**. The line below shows that packets arrive.
3. Below it, decide whether N1MM may set your callsign and the contest, and whether the exchange card closes when the contact is logged.
4. Press **Take the frequency from N1MM** if N1MM shall be the source of the radio's frequency.

**Good to know**

- It is off by default, and everything stays on your computer. The decoder sends N1MM only the tuning of the radio, and only
  on your command. It logs nothing and transmits nothing.
- N1MM reports only what it sends itself. It does not see a key or a PTT connected to the radio.
- N1MM names the contest with the first contact you log. The program knows nine of these names (CQ WW, CQ WPX, ARRL DX, IARU, SP DX and All Asian DX in
  CW, CQ WW, CQ WPX and ARRL Roundup in RTTY); in other contests choose it by hand.
- It was tested with recorded and simulated messages, not yet beside a running N1MM. If you try it, please
  [tell us](https://github.com/SP9EPS/modern-cw-decoder/issues).

### Check your log after the contest

**What it gives you.** One wrong letter in a callsign costs you the contact, and you do not see it. After the contest one command
compares the callsigns in your log with the ones the decoder read, and lists the entries that deserve a second look.

**How to use**

1. During the contest leave the session log on (Settings, **Session**) and take the data from N1MM (above).
2. Afterwards open a command prompt in the program's folder and type:

   ```
   cw-cli log-check "%USERPROFILE%\Documents\ModernCwDecoder\sessions"
   ```

   With `--all` it also lists the contacts whose callsign was not read.
3. Look at each entry it doubts, and decide yourself.

**Good to know.** It never changes your log. It doubts an entry only when a callsign with one mistake (another letter, one too many or too few,
or two swapped) was read well enough at the time of the contact. In simulated contacts it doubted none of 100 correct entries and found all 100
entries with a mistake, with strong signals and with weak ones (−6 dB in 2500 Hz). With very weak ones (−10 dB) it doubted 2 correct entries
and found 65 of the mistakes. It has not been tried after a real contest yet.

## Spots for loggers and radio sync

**What it gives you.** Two helpers for the shack, both off by default and both local to your
computer. **Radio sync** reads the frequency of your radio (through Hamlib `rigctld`, `flrig` or N1MM) so the
waterfall axis shows real kilohertz and the program knows when you transmit. **Spots** serve
callsigns the decoder has read to your logger through a small local telnet server, like a DX
cluster.

**How to use**

1. Settings, **Radio**: choose the **Radio frequency source**: **Off**, **Typed in**, **Hamlib (rigctld)**, **flrig** or
   **N1MM** (in the web version: off, typed in, or the radio bridge). If you like, tick **A click may tune the radio**: then the
   right-click menu of the waterfall tunes your radio, and in the desktop app also Ctrl+Enter
   ([Next stations](#next-stations)) and Enter ([A place for CQ](#a-place-for-cq)).
2. For spots, in the same tab switch on **Serve spots to a logger on this computer**
   and enter your callsign. In the logger add a DX cluster (Telnet) connection to `127.0.0.1`
   and the port shown there (7300 by default).
3. The web version needs a small helper program on your computer for both, started with
   `cw-cli bridge`; the page shows a ready command with **Copy command**.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-settings-radio-light.png" alt="Settings, Radio tab of the desktop app: the source of the radio's frequency, tuning and the SDR in the background"></td>
    <td width="50%"><img src="../assets/screenshots/web-settings-radio-light.png" alt="Settings, Radio tab of the web version: where the radio frequency comes from, and the spots for the logger"></td>
  </tr>
  <tr>
    <td align="center"><b>Desktop app</b></td>
    <td align="center"><b>Web version</b></td>
  </tr>
</table>

**Good to know.** A callsign goes to the logger only after the decoder has read it twice, and with the
[second opinion](#second-opinion) on only from the final text. The spot carries the speed and the strength of the station. The web version sends spots in time also when its tab is
hidden behind another one. Spots from your own decoder can change your category in a contest (Assisted). The decoder
does not transmit and sends nothing to the radio except the tuning you asked for.

## SDR

**What it gives you.** The program can decode IQ straight from an SDR receiver, in two modes:
**Receiver**, which works like an SSB receiver (you set the dial frequency and tune one station),
and **Band**, which finds every CW signal in the SDR's passband and decodes each one: up to 512 at once. By itself it uses 32, 128 or 256 decoders, depending on the number of processor cores; by hand (Settings, **SDR**) you can set up to twice as many.
You can also record the IQ stream.

**How to use** (desktop app)

1. Take the Windows package with SDR support: it has the libraries for RTL-SDR, Airspy, Airspy HF+, SDRplay and RX888 inside. For another
   receiver, and for the USB driver that Windows may need, see [Receiving from an SDR](sdr.md).
2. Settings, **SDR**: switch on the SDR receiver, choose the device and the mode, set the
   dial frequency in kHz, then **Start**.
3. To try it without hardware, choose the **Demo** receiver.
4. In the **Band** mode a click anywhere in a row of the table listens to that signal. When a station drifts, its frequency in the table goes with it (up to about 30 Hz behind). The spot for the logger is corrected only after a larger move or after 10 minutes. What you listen to stays where you clicked; when the tone runs away, click the row again. After Stop the table stays on the screen, marked as stopped.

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
    <td width="50%"><img src="../assets/screenshots/app-settings-sdr-light.png" alt="Settings, SDR tab of the desktop app: source, Band mode, how many signals are decoded at once, CW or RTTY, receiver, centre frequency and gain"></td>
    <td width="50%"><img src="../assets/screenshots/app-sdr-light.png" alt="The desktop app with a simulated SDR receiver: the bar with the dial, the band buttons and Record IQ, and the text of the station on the dial"></td>
  </tr>
  <tr>
    <td align="center"><b>Settings, SDR</b></td>
    <td align="center"><b>The receiver bar</b> above the text</td>
  </tr>
</table>

**Good to know.** Audio from an SDR program through
a virtual audio cable works like any other input. The web version has only the Receiver mode,
through the local bridge. The **Band** mode reads **CW** or **RTTY**, as you choose.

### An SDR in the background

**What it gives you** (desktop app). You listen to one station in the radio. An SDR beside it listens to the whole CW part of the band
and tells you what goes on outside your filter: whom to call next, with callsign, frequency and state
([Next stations](#next-stations)), and where it is quiet enough [for your own CQ](#a-place-for-cq). One key takes the radio there.

**How to use**

1. Connect the radio through Hamlib or flrig (Settings, **Radio**), and install the driver of your SDR ([Receiving from an SDR](sdr.md)).
2. In the same tab tick **The SDR listens to the whole band while you decode the audio of the radio**. If the program asks for it, press
   **Refresh** and choose the receiver.
3. Start the reception of your radio's sound as always. The SDR follows the band of the radio by itself.
4. In the Contest area, **Ctrl+Enter** tunes the radio to a station that only the SDR hears, and **Ctrl+R** brings it back.

**Good to know**

- The program moves the SDR, never the radio. The strength it shows for such a station is that of the SDR and its antenna.
- **≈** beside a frequency means that the clock of the SDR is not checked yet: it can be off by a few hundred Hz. The first station that both
  the radio and the SDR hear puts it right.
- In a contest this works like a skimmer: use it only in the Assisted category, unless the rules say otherwise.
- When the SDR stops, the card says so, the program tries again every 15 seconds, and the decoding of your radio goes on.
- It takes about 15% of one processor core with 16 stations (measured with simulated signals). It has not been tried yet with a real
  receiver beside a real radio.

## Settings

Open with Ctrl+, and close with Esc. The expert settings are in the collapsed **Advanced** section of a tab.

| Tab | What is there |
|---|---|
| **Audio** | Input device, left, right or sum channel, **Open WAV…**, AFC, output for listening |
| **Decoder** | Neural (recommended) or classic, how many channels in **All**, tuning step, **Read the callers too**, RTTY settings and its correction (trial) |
| **Context** | **Context**, **Revise as it goes**, **Second opinion**, **Wait longer, correct better**, contest and exchange, the callsign database |
| **Appearance** | Text size, theme, language, waterfall, **Letters on the waterfall**, uncertain characters, QSO notes, shortcut list |
| **My call and alarm** | Your callsign, alarms, sound, **Watched callsigns** |
| **Session** | Session log, audio archive, installing the web app |
| **N1MM** | TNC port, **Connect**; in the desktop app also **Take data from N1MM (UDP)** |
| **Radio** | Radio frequency source, tuning by click, **SDR in the background** (desktop app), spots |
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

The first start shows a short tutorial with eight steps (callsign, audio input and level check,
modes, work areas, uncertain readings, waterfall, RTTY, Learn). You can skip it and bring it back from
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
    <td width="50%"><img src="../assets/screenshots/web-lang-ja.png" alt="The web version in Japanese"></td>
  </tr>
  <tr>
    <td align="center"><b>Polski</b></td>
    <td align="center"><b>日本語</b></td>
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
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-dx-dark.png" alt="The DX area in the dark theme"></td>
    <td width="50%"><img src="../assets/screenshots/app-rtty-dark.png" alt="RTTY in the dark theme"></td>
  </tr>
  <tr>
    <td align="center"><b>Dark</b>, DX area</td>
    <td align="center"><b>Dark</b>, RTTY</td>
  </tr>
</table>

**How to use.** Settings, **Appearance**: **Theme** (dark at the start; also light, system, high contrast, night),
the colour-blind friendly palette, and the waterfall looks described [above](#waterfall-views-and-looks).

The first item of the status bar always tells you what the program is doing, in one word and
one symbol: stopped, receiving, waiting for a signal (no character decoded for 10 seconds),
overloaded (peak above −1 dBFS in the last 2 seconds) or playing a file. If sound was lost, the bar says how many
seconds, and if the decoder itself has failed, it tells you to press Stop and Start.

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
station and whether it is free. Alarms for your callsign show in the bar, too, also those of the second opinion.
When the logger has the focus, the keys do not reach the decoder.

## Phone layout

The web version has a layout for narrow windows (up to 600 px): larger touch targets (at least
44 by 44 px), the settings behind a gear button, and a status bar that wraps to a second row. The newest line of the text
stays on the screen: the callsigns stand in one row that you push sideways, the cards are folded, and the buttons to clear, copy and download
are under the text.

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
| Ctrl+T | Full window always on top (desktop app) |
| X | Swap the run station and the caller (Contest) |
| Q | A place for CQ: is it quiet where you want to call CQ |
| V | Replay of the DX: the newest film of a contact |
| Arrows ←/→ | Frequency −/+ 10 Hz |
| Shift+Arrows ←/→ | −/+ 50 Hz |
| PgUp/PgDn | SDR frequency +/− 1 kHz (Shift: 10 kHz) |
| End | To the end of the text |
| Ctrl +/−/0 | Text size |
| + / − | Waterfall speed |
| Ctrl+↑/↓ | Zoom the waterfall in / out |
| Ctrl+←/→ | Move the zoomed waterfall |
| Shift+↑/↓ | Move the waterfall a step earlier / later (on the live picture Shift+↑ stops it) |
| Ctrl+Home | Waterfall back to the chosen span (desktop app, Band mode: the whole band) |
| T | Stop the waterfall and go back in time; once more: back to now |
| Z | Magic Selection: mark a part of the waterfall, listen to it, read it again (arrows move, Shift+arrows resize, Enter, Space, S, Esc) |
| [ / ] | Reveal delay in Learn |
| R | Show all text in Learn |
| , | Repeat the last seconds of sound in Learn |
| W | Repeat from the last word in Learn |
| P | Pause or resume the sound in Learn |
| L | Back to the live sound in Learn |
| O | Loop the last fragment in Learn (end: O, Esc or L) |
| 1–4 | Answer the quiz in Learn (Esc closes it) |
| Space | Pause or resume the WAV file that plays |
| S | Speed of the replay in Learn (100, 75, 50, 35 %) |
| Ctrl+Enter | Tune the radio to the next station (Contest, desktop app) |
| Ctrl+R | Tune the radio back to where it was before Ctrl+Enter (desktop app) |
| N | Next proposal (Contest) |
| F | Pin or unpin the chosen station (Contest) |
| K | Skip the chosen station until its next CQ (Contest) |
| H | Listen to the chosen station (tone of the program, no radio) (Contest) |
| B | Undo the last choice in the list (Contest) |
| IQ file | Arrows move the view, + and − zoom the time, [ and ] the band, 0 whole file, Home start, End marker, Space play / pause |

## Privacy

- The desktop app makes **no network connections** by itself. It talks to other programs only through what
  you switch on, and on your own computer: the serial port and the data port
  for N1MM, the link to your radio, and the telnet server for a logger. Only the link to the radio reaches another computer, if you
  enter its address yourself.
- The web version loads its files once; after that it works without the internet, too, with the context and the second opinion. **Audio and text
  never leave your computer**: everything is decoded in your browser.
  The public page counts visits and decoder starts anonymously (PostHog, servers in the EU, no cookies);
  you can switch this off in Settings, Session.
- Nothing is learned from your recordings. If you want to help, send a short recording with an
  [issue report](https://github.com/SP9EPS/modern-cw-decoder/issues).
- Session files stay on your disk and contain other stations' callsigns. The film of the [replay](#replay-of-the-dx) is made on
  your computer, too, and goes nowhere by itself.

---

[Back to the README](../README.md) · [How it reads CW](how-it-reads.md) · [Modes and work areas](modes.md) · [N1MM Logger+](n1mm.md) · [SDR](sdr.md) · [FAQ](faq.md)
