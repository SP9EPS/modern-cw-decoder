<div align="center">

**English** · [Polski](README.pl.md)

# Modern CW Decoder

**A Machine Learning Morse (CW) decoder for radio amateurs: in your web browser with nothing to install, and as a Windows program that also works with your radio, your SDR and N1MM Logger+.**

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Download for Windows](https://img.shields.io/badge/download-Windows%20x64-0078D6.svg)](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)
[![Try it in the browser](https://img.shields.io/badge/try%20it-in%20the%20browser-2ea44f.svg)](https://sp9eps.github.io/modern-cw-decoder/)
[![Made with Rust](https://img.shields.io/badge/made%20with-Rust-orange.svg)](https://www.rust-lang.org)
[![WebAssembly](https://img.shields.io/badge/runs%20on-WebAssembly-654FF0.svg)](https://sp9eps.github.io/modern-cw-decoder/)

**[Open in your browser](https://sp9eps.github.io/modern-cw-decoder/)** &nbsp;·&nbsp; **[Download for Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**

<img src="assets/screenshots/app-contest-light.png" alt="Modern CW Decoder in the Contest area, light theme: decoded letters on the waterfall, the stations of the band as text, the next stations to call and the exchange card" width="860">

</div>

**[What it does](#what-it-does)** · **[Quick start](#quick-start)** · **[What is new](#what-is-new)** ·
**[How well it works](#how-well-it-works)** ·
**[Feature manual with screenshots](guide/features.md)**: every feature, step by step.

---

## Why another CW decoder?

Experienced operators do not read CW by timing dots; they recognise the rhythm and the
context. Classic decoders cannot do that. A **Machine Learning** model can learn it: it
learns from millions of examples what CW sounds like, much as you learned it by ear. And
like you, the program does not stop at the first try. When it is not sure of a
transmission, it goes over the whole of it once more.

It runs on an ordinary PC, natively on Windows and inside a browser tab, and it is built
for ragchew, contests and DX pile-ups.

**Learn mode teaches you on the live band, not on a simulation.** Typical learning apps
play generated text. Here you practise on real stations that are on the air right now, with
real noise, fading and real fists, and the decoder is your answer key: you read by ear
first, and the text appears only after a delay you set.
See [Learn](#learn-practise-reading-cw-on-the-live-band).

## What is new

Most titles lead to the description in the manual.

**New in version 0.0.8**

- **[Callsigns in ordinary contacts](guide/how-it-reads.md#on-ordinary-traffic).** The list of callsigns now comes from a whole year of
  reception reports: it has 41,018 callsigns that contest programs do not know, instead of 11,230, and 6105 of them are written with a
  stroke (`EA8/SP9XYZ`, `SP9XYZ/P`). A callsign that stands on the border of two parts of the text waits until it has been heard
  whole. One that no list knows is remembered, too, once it has been read well. On seven further days of real traffic, which we had
  not used to build this, the callsign of the station was right in **84.3%** of the places instead of 80.8%.
- **[Go back in time on the waterfall](guide/features.md#zooming-the-waterfall).** Missed a callsign? Stop the picture with the pause
  button or the T key and drag it back, up to about four minutes. The decoder goes on meanwhile, and one click brings you back to now.
- **[Many more signals at once](guide/sdr.md#three-ways-to-use-it)** (desktop app, an SDR in **Band** mode). Instead of 32 decoders the
  program now uses 32, 128 or 256 by itself, depending on the processor, and by hand you can choose up to twice as many (512 at most).
  On a recording of half an hour of a crowded CW contest band 256 decoders read 1.5 times as many different callsigns as 32 decoders.
  A band as full as that needs a fast processor; when the computer cannot keep up, the program lowers the number and says so.
- **CW or RTTY in Band mode.** You choose what is decoded. The switch **Also decode RTTY**, which read both at once, is gone.
- **Spots wait for the logger.** Everything above 60 spots a minute used to be dropped; now they wait their turn, up to 300 a minute.

**New in version 0.0.7**

- **[Zoom the waterfall](guide/features.md#zooming-the-waterfall).** Hold Ctrl and turn the wheel over two stations that are
  close together, or spread two fingers on a phone: each gets a trace of its own, down to a view 100 Hz wide. Drag the
  picture to move along the band. In the desktop app the picture of the whole band from an SDR zooms the same way.
- **[Callsigns in ordinary contacts](guide/how-it-reads.md#on-ordinary-traffic).** Outside contests about half of the stations are
  not in the list of callsigns that contest programs use. The decoder now knows 11,230 callsigns more, and how often each of them
  is on the air. It also remembers the callsigns given in the conversation: a bad copy becomes the callsign that was given, and
  `SP 9XYZ`, cut by a slow hand, is one word again. On seven days of real traffic that we had not used to build this, the callsign of
  the station was right in **79.5%** of the places instead of 67.4%.
- **No callsigns without their beginning.** When you press Start or change from One to All in the middle of a callsign, the piece
  that was heard (`P9XYZ` of `SP9XYZ`) stays in the text, but it no longer gets on the list, on the cards and into the spots.
- **[Two stations close together](guide/how-it-reads.md#on-simulated-signals).** The second opinion takes the other station out of
  the sound before it reads. At 8 to 35 Hz from yours a quarter of the wrong characters are left, at 35 to 150 Hz a little
  more than a third (simulated). In All each channel now stays with its own station: 36% fewer wrong characters when another
  one sends 15 to 60 Hz beside it.
- **Start, Stop and files no longer hold the window** (Windows). The decoder is made in the background, and a receiver opens there, too.
- **A receiver that goes away and comes back.** After a break of the cable the reception goes on by itself, now on the page as
  well, and the hours beside the text stay true. A callsign that the break cut in two no longer
  counts as a callsign, and a station that calls right after the return is read from its first letter.
- **[New names and a new order in the packages for Windows](#desktop-app-for-windows).** Unpack each version into a folder of its own.

**New in version 0.0.6**

- **[Cleaner cards and notes](guide/features.md#work-areas-ragchew-contest-and-dx).** The exchange card shows a callsign that does
  not exist about half as often: on recordings of a CW contest 620 unknown names of the called station became **297**.
  One wrong reading no longer replaces the callsign of the station that calls CQ, and the QSO notes no longer mix
  the two sides of a contact.
- **[Sooner corrections in All](guide/features.md#second-opinion).** The second opinion now reads while the stations are still
  sending. In simulated bands a callsign is corrected after about **3 seconds** instead of 5.5 to 5.8.
- **[Conversations in seven more languages](guide/how-it-reads.md#conversations-in-seven-more-languages).** When the station
  sends Polish, German, Czech, Finnish, Spanish, Italian or French, the second opinion notices it and reads with a language
  model of these languages. In simulated conversations 27 to 52% of the wrong characters went away. Names, towns and callsigns do not
  gain from it.
- **[A station close beside yours](guide/how-it-reads.md#on-simulated-signals).** When a second station sends within 50 Hz of yours,
  the second opinion no longer makes the text worse: 38.7 wrong characters in 100 instead of 43.9 (simulated).
- **[Contest text line by line](guide/features.md#transcript).** In the text of one frequency every CQ, every TU and every change of the
  station starts a line of its own, and routine words such as `CQ` and `TU` have a colour of their own. A caller's number that was read only once
  is orange: check it by ear.
- **[Wait longer, correct better](guide/features.md#second-opinion).** A new switch, off by default, for conversations with one
  station: a few errors fewer, and each correction about a second later.
- **[The web version works whole without the internet](#try-it-in-your-browser)** after the first visit, with the context
  and the second opinion. On a slow computer it leaves out some corrections, and no sound is lost.
- **[A Windows package with the SDR libraries inside](#desktop-app-for-windows)**, and a small one with only the bridge that
  brings an SDR to the web page.

A script also clicked, typed and opened files at random in both versions for hours. Nothing crashed, but 28 faults came out, and
all of them are repaired.

Added earlier in December 2026:

**It reads more and invents less**

- **[Second opinion](guide/features.md#second-opinion).** When the program is not sure of the
  text, a second decoder, built in quite a different way, reads it once more from the sound and
  corrects it a few seconds later, while the station is still sending. On real contest recordings the callsign of the calling
  station then stood in the text in **64.9%** of the logged contacts instead of 58.7%. In the
  transmissions that it read again there were a third fewer callsigns that no known station has.
  Corrected letters and digits are underlined, and the first reading is one hover away. It also
  reads behind the CW filter of your receiver, down to about 150 Hz. It is on by default; the
  switch is in Settings, tab **Context**.
- **[Conversations, straight keys and bugs](guide/how-it-reads.md#conversations-corrected-as-they-go).**
  A ragchew is corrected while the station is still sending. The second opinion now helps there,
  too: it knows how radio amateurs talk, and it also reads what was sent by hand, where the letters
  are often right and the spaces wrong. In simulated conversations wrong characters fell from 8.44%
  to **2.43%** in hand keying, and from 2.24% to **0.29%** with a keyer.
- **[RTTY in fading](guide/features.md#rtty-contests).** The reading follows the level of each
  of the two tones, so selective fading hurts it less. A correction of the text after a
  transmission is there to try; it is off by default.

**It works with you on the band**

- **[Next stations](guide/features.md#next-stations).** A card in the Contest area names up to
  three stations to call and says what each of them is doing: calling CQ, repeating its CQ, in a
  contact. In the Windows program `Ctrl+Enter` tunes your radio to the station, a line tells you
  whose callsign is read there, and `Ctrl+R` takes you back. The radio moves only on your command.
- **[An SDR in the background](guide/features.md#an-sdr-in-the-background)** (Windows). You work on
  your radio as always, and an SDR beside it listens to the whole band for you. Its stations go to
  the same card.
- **[Where the DX really listens](guide/features.md#where-the-dx-really-listens).** In a pile-up the
  program can read the callers, too, up to 32 at a time. It finds the one the DX has just answered
  and shows where he was calling, for example `+0.9 kHz`, and which way the DX is moving. Off by
  default.
- **[A place for CQ](guide/features.md#a-place-for-cq)** (`Q`). Up to three quiet places on the band,
  each with the distance to the nearest signal. That needs an SDR and the Windows program; otherwise
  the program watches only the frequency your radio stands on. "Quiet" does not mean "free": listen
  and ask `QRL?`.
- **[Replay of the DX](guide/features.md#replay-of-the-dx)** (`V`). The DX came back to you? A short
  film of the contact is ready, with the sound, the waterfall and the letters: to watch, to save and
  to show to your friends. The program itself sends it nowhere.

**On the screen and beside your logger**

- **[Letters on the waterfall](guide/features.md#letters-on-the-waterfall).** The decoded letters lie
  on the signal they came from. In the vertical view whole words stand beside it.
- **[N1MM Logger+ talks to the decoder](guide/features.md#data-from-n1mm-logger)** (Windows, off by
  default). The program takes the frequency, your callsign, the contest and the stations already
  worked (`B4`) from your logger, and closes the exchange card when the contact is logged.
- **[Check your log after the contest](guide/features.md#check-your-log-after-the-contest).** One command
  compares the callsigns in your N1MM log with the ones that were read, and lists the entries worth
  a second look.
- **[The web version keeps working behind your logger](guide/sdr.md#the-web-page).** With an SDR on the page no
  sound is lost any more while its tab is hidden.
- **[83 contests](guide/features.md#contest-rules)** in the catalogue instead of 9: 69 in CW and 14 in
  RTTY. Four of them forbid decoders, and the program tells you so.
- **More signals at once.** **All** reads up to 16 signals by default and up to 32 if you allow it
  (it was 8 and 16).
- **Fewer surprises at three in the morning.** The list of callsigns stands still under your pointer.
  The alarm works in a minimised window. The program says plainly when there is no sound output or
  when the decoder has stopped.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-second-opinion-light.png" alt="The second opinion in the Contest area: changed letters underlined in the text, and the corrected serial number on the exchange card with the first reading struck through"></td>
    <td width="50%"><img src="assets/screenshots/app-next-stations-light.png" alt="The Next stations card: three stations with what each of them is doing, and the buttons Next, Pin, Skip, Listen and Undo"></td>
  </tr>
  <tr>
    <td align="center"><b>Second opinion</b>: what it changed is underlined</td>
    <td align="center"><b>Next stations</b>: whom to call, and what they are doing</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-callers-light.png" alt="The DX area with Read the callers on: the measured split on the DX card and triangles on the waterfall where the DX has answered"></td>
    <td width="50%"><img src="assets/screenshots/app-cq-place-light.png" alt="A place for CQ: three quiet places marked on the picture of the band and listed with the nearest signal"></td>
  </tr>
  <tr>
    <td align="center"><b>Read the callers</b>: where the DX really listens</td>
    <td align="center"><b>A place for CQ</b>: three quiet places on the band</td>
  </tr>
</table>

All screenshots show simulated signals; the callsigns are only examples.

## How well it works

### On real contest recordings

Eight half-hours of the Saturday of a CW contest, on 160, 40, 20 and 10 m, from one
wideband receiver. The program (neural network v7) decoded every signal on them, once without and once
with the second opinion. The right answers come from the public contest logs, not from any decoder: a
station counts as read when its callsign stands in the text at the time and on the frequency of the
logged contact.

| Real recordings, 33,702 logged contacts | Without the second opinion | With it |
|---|---:|---:|
| **Calling stations** read | 58.7% | **64.9%** |
| **Run stations** read (about 32,500 contacts, with an earlier version of the second opinion) | 82.8% | **85.4%** |
| Callsigns in the text that no known station has (per hour of one signal, in the transmissions that were read again) | 72.75 | **49.00** |

The first line needs a word of explanation. In about three out of four of those contacts the callsign was
read only in the run station's answer, with the report, and not in the caller's own call (counted with
the previous network). Only contacts that stand in both logs, and whose run station the receiver heard,
are counted.

The weakest signals gain most: 8.3 points, against 2.8 points for medium ones (this is the strength of
the run station). The last line of the table is a reminder. On a crowded band the program shows
everything it believes it heard, and some of it is wrong.

### On ordinary CW traffic

Two weekdays in December 2026, whole bands from the same receiver: 172 recordings of nine and a half minutes, from 160 to
15 m. The answers come from the [Reverse Beacon Network](https://www.reversebeacon.net): the stations that its receivers in
Europe heard calling CQ, when there was a signal at our receiver, too. Another 24 recordings, full of interference, are not
counted yet.

| Real recordings, ordinary traffic | Version 0.0.4, without the second opinion | Version 0.0.6, with it |
|---|---:|---:|
| Stations calling CQ, read at least once (2728) | 44.2% | **53.5%** |
| The same, counted by single transmissions (7591) | 33.2% | **43.5%** |
| Junk characters, per hour of one signal | 477 | **402** |
| Callsigns that no list knows, per hour of one signal | 86.9 | 87.0 |

Version 0.0.7 also knows the callsigns of ordinary traffic and remembers those given in the conversation. On 1967 recordings of one
station each, 59 hours from seven other days without contests, the callsign of this station was right in **79.5%** of the places
where it stands in the text, whole or damaged. In version 0.0.6 it was 67.4%.

Version 0.0.8 has a list of callsigns from a whole year, waits for the rest of a word before it cuts the text, and remembers callsigns
that no list knows. Seven more days, 1872 recordings, 57 hours: **84.3%** of the places right, 80.8% with the rules of version 0.0.7.

### On simulated signals

One hard test, the same for all three: random contest texts with noise, fading, static crashes, hand
keying and neighbouring stations, from very weak to strong, 53,947 characters in all.

| Simulated signals | Wrong characters |
|---|---:|
| Classic decoder, which times dots and dashes | 73.2% |
| Our neural network, with context | 8.95% |
| The same, with the second opinion | **4.06%** |

The callsigns of this test are in the program's list of known callsigns, and that helps the last two
lines. A separate test uses callsigns that are not in it: there the second opinion lowers the errors from
5.99% to 1.82%.

On simulated noise without a signal (40 clips) the present version wrote no character.

Some things were last measured with the previous network (v6): a real recording of a pile-up (4 stations,
3.5 minutes) gave 12 callsigns copied exactly; short simulated contest transmissions had 2.1% wrong
characters, long ones 0.0% when sent by a keyer and 1.7% when sent by hand.

### What each new idea gave

Each idea has a name in bold. Beside it stand what it does, what was measured, and on what; a line without a
name belongs to the idea above it. **Do not add the lines together.** They come from different tests, and some
ideas are part of others. *Calling stations read* counts the logged contacts in which the callsign of the calling
station stood in the program's text, in most cases because the run station repeated it. In the column *Change*,
"points" are the difference between two percentages (58.7% → 64.9% is +6.2 points), and "%" is counted from the
value before. For mistakes and for time a minus is the gain.

| Idea, and what it does | Before → after | Change | Measured on |
|---|---|---|---|
| **Second opinion.** A second decoder reads uncertain text once more, from the sound. | calling stations read: 58.7%&nbsp;→&nbsp;**64.9%** | +6.2&nbsp;points | real recordings |
| | callsigns in the text that no known station has (per hour of one signal, in the transmissions that were read again): 72.75&nbsp;→&nbsp;**49.00** | −33% | real recordings |
| **Lost first letter.** `L1ABC` becomes `DL1ABC` again when the list of callsigns, the language and a trace in the sound all agree. | calling stations read, of 2902: 2062&nbsp;→&nbsp;**2070** | +0.4% | real recordings |
| **Callsigns heard lately.** A station that was there a minute ago is more likely than a similar one that was not. | calling stations read, of 2902: 2070&nbsp;→&nbsp;**2091** | +1.0% | real recordings |
| | callsigns from the list that neither the logs nor the Reverse Beacon Network confirm: 330&nbsp;→&nbsp;**196** | −41% | real recordings |
| **Glued words.** `OK1XYZ5NN14` is split into `OK1XYZ 5NN14`. | calling stations read, of 2890: 2094&nbsp;→&nbsp;**2100** | +0.3% | real recordings |
| **Callsigns of ordinary traffic.** 11,230 callsigns that contest programs do not know, and how often each of them is on the air. | places with the callsign of the station right: 70.4%&nbsp;→&nbsp;**76.0%** | +5.6&nbsp;points | real recordings |
| **Callsigns given in the conversation.** One that comes again is more likely, a bad copy of it becomes the callsign that was given, and one that a slow hand has cut (`SP 9XYZ`) is one word again. | places with the callsign of the station right: 76.5%&nbsp;→&nbsp;**79.5%** | +3.0&nbsp;points | real recordings |
| **A year of callsigns, and words heard whole.** 41,018 callsigns that contest programs do not know; the last word of a part waits for the rest; a callsign of no list is remembered. | places with the callsign of the station right: 80.8%&nbsp;→&nbsp;**84.3%** | +3.5&nbsp;points | real recordings |
| **A station close beside yours** is taken out of the sound before the second opinion reads. | wrong characters where both send at once, 8 to 35 Hz apart: 5921&nbsp;→&nbsp;**1460** | −75% | simulated |
| **Second opinion in conversations.** It knows how radio amateurs talk, and it also reads what was sent with a straight key or a bug, where the spaces are often wrong. | wrong characters, sent by hand: 8.44%&nbsp;→&nbsp;**2.43%** | −71% | simulated |
| | wrong characters, sent with a keyer: 2.24%&nbsp;→&nbsp;**0.29%** | −87% | simulated |
| **Revise as it goes.** A conversation is corrected while the station is still sending. | words exactly right, sent by hand: 53.60%&nbsp;→&nbsp;**62.76%** | +9.2&nbsp;points | simulated, network v6 |
| **Better model of conversation.** The program knows more of how radio amateurs talk. | words exactly right, sent by hand: 74.85%&nbsp;→&nbsp;**76.01%** | +1.2&nbsp;points | simulated |
| **Newer neural network** (v7). It learned from texts with many short words (`I`, `AM`, `IT IS`), after which the old one often lost the space. | words exactly right, sent by hand: 63.5%&nbsp;→&nbsp;**79.8%** | +16.3&nbsp;points | simulated |
| | spotted callsigns read, 40,430 cases (only the difference was written down) | +0.18&nbsp;points | real recordings |
| **Faster second opinion.** The same reading with less work for the processor. | one processor core, for 10 s of sending: 1.81&nbsp;s&nbsp;→&nbsp;**0.11&nbsp;s** | −94% | simulated |
| **RTTY in fading.** The reading follows the level of each of the two tones. | callsigns read in slow selective fading: 44.6%&nbsp;→&nbsp;**55.3%** | +10.7&nbsp;points | simulated |
| **RTTY corrected after a transmission** (a trial, off by default). | contest exchanges read: 38.91%&nbsp;→&nbsp;**53.97%** | +15.1&nbsp;points | simulated |
| **RTTY in the Band mode of an SDR** reads the right polarity and short transmissions. | stations read at least once, of 94: 0&nbsp;→&nbsp;**41** | +41&nbsp;stations | simulated |
| **Reading the callers of a DX**, 32 at a time instead of 8. | the caller the DX answered was read: 57.6%&nbsp;→&nbsp;**86.7%** | +29.1&nbsp;points | simulated |
| **List of callsigns** waits for the second opinion. | confirmed entries on it: 3279&nbsp;→&nbsp;**4399** | +34% | real recordings |
| | uncertain entries on it: 4022&nbsp;→&nbsp;**2217** | −45% | real recordings |
| **Exchange card** takes the second opinion. | contacts with the right callsign on it, of 3780 from the logs: 1686&nbsp;→&nbsp;**2197** | +30% | real recordings |
| | unconfirmed callsigns on it: 1248&nbsp;→&nbsp;**565** | −55% | real recordings |
| **Spots for your logger** wait for the second opinion. | different confirmed callsigns: 624&nbsp;→&nbsp;**792** | +27% | real recordings |
| | different unconfirmed callsigns: 109&nbsp;→&nbsp;**83** | −24% | real recordings |
| **Alarm for your callsign** rings once more when only the second opinion has it. | contacts in which it rang for exactly this callsign, of 3779: 2194&nbsp;→&nbsp;**2560** | +17% | real recordings |

The lines about the list, the card, the spots and the alarm were counted on a quarter of the signals in two half-hour
recordings of a CW contest: 100 kHz of 40 m and 100 kHz of 20 m. *Confirmed* means there that the
callsign is in the list of known callsigns or was on the air that day, according to the public contest logs. An
*uncertain entry* is one that the list shows and nothing confirms: a whole callsign, or one with a `?` in it. For the
alarm, the stations from the logs took turns in the part of the operator.

The full tables, by band and by strength, how it was measured and what has not been measured yet: [How it reads CW,
and what each idea gave](guide/how-it-reads.md).

## What it does

Two independent choices on the top bar: **what to decode** (One / All / RTTY) and **what kind of
operating you are doing** (Ragchew / Contest / DX / Learn).

| | What it does | Good for |
|---|---|---|
| **One** | Decodes the signal at the set frequency. Click the waterfall or use the arrow keys to tune; automatic tuning (AFC) follows small drift. | Everyday operating, one QSO at a time |
| **All** | Finds every CW signal in the passband and gives each its own channel (up to 16 by default, 32 at most), with frequency, speed and text. | Watching a band segment; a helper mode |
| **RTTY** | Receives RTTY (ITA2): 45.45, 50 or 75 baud, shifts from 85 to 850 Hz, normal or reversed. | RTTY contests and listening |
| **Ragchew** | Transcript split into overs; QSO notes (name, QTH, RST, rig, power, antenna, weather, age) picked out of the text. | Conversations |
| **Contest** | Exchange card with CALL, RST and zone, serial number or another field; Contest Radar; next stations; a catalogue of 83 contests. | Contests, next to your logger |
| **DX** | DX card: when to call, the stations the DX has worked, its rate in QSOs per hour, and where it listens. | DXpeditions and pile-ups |
| **Learn** | The decoder as an answer key: the text is hidden until a delay you set. Needs a live input. | Learning to read CW from the band |

- **No speed to set.** It is built for 8 to 50 WPM, hand keying, fading, static crashes and neighbouring
  stations.
- **Own-call alarm.** A banner (and an optional sound) when your callsign, something one character away from it,
  or a fragment like `SP9?` is heard. You can watch other callsigns, too, for example a DXpedition.
- **Context that marks what it corrects.** A few seconds after the first reading a language model and the Super Check Partial
  callsign database can correct the text. Corrected letters and digits are underlined, and the original reading of such
  a word is one hover away.
- **It shows how sure it is.** Uncertain characters are grey, unreadable ones become `?`, and the decoder's second
  choice can be shown next to a character.
- **Light on your PC.** No graphics card needed: the first reading takes under 1% of one processor core per
  signal. The second opinion works only when the program is not sure.
- **Private by design.** Your audio and text never leave your computer. The desktop app talks only to the programs
  you connect yourself: the logger, the radio, the SDR.
- **Always know what it is doing.** The first item in the status bar says it in one word and one symbol.
- **16 interface languages**, dark, light, night and high-contrast themes, a colour-vision-friendly palette, ten
  waterfall looks, and full keyboard control.

<p align="center"><img src="assets/screenshots/web-status-light.png" alt="The status bar shows in one word and one symbol whether the program is receiving, waiting for a signal or overloaded" width="860"><br><sub>Receiving, waiting for a signal, overload: the first item of the status bar.</sub></p>

More about the modes and what each option is for: [Modes and work areas](guide/modes.md).

## Try it in your browser

The web version is the same decoder (Rust compiled to WebAssembly) with the same
interface as the desktop app. Nothing is installed, and the audio and the decoded text
stay in your browser. The page counts visits and decoder starts anonymously (PostHog, servers in the EU; no cookies); you can switch this off in Settings, Session.
The Windows program sends no statistics. After the first visit it works without the internet, too, with the context and the second opinion.

<p align="center"><img src="assets/screenshots/web-ragchew-light.png" alt="The web version in the Ragchew area, light theme" width="760"></p>

**[Open Modern CW Decoder in your browser](https://sp9eps.github.io/modern-cw-decoder/)**

A short description to share: [Morse code (CW) decoder for ham radio](https://sp9eps.github.io/modern-cw-decoder/morse-code-decoder/).

Use Chrome or Edge on a computer. Feed it from the microphone input (your radio's audio)
or open a WAV file. What needs a direct connection to other programs is in the desktop app: tuning
the radio to the next station, the data from N1MM, the SDR in the background and the picture of the whole
band. The page can send text to N1MM and, with a small helper program, know the frequency of your radio.

The page also has a layout for a phone (window up to 600 px wide): larger touch targets,
the settings behind a gear button, and a status bar that wraps to a second row.

<p align="center"><img src="assets/screenshots/web-phone-light.png" alt="The web version on a phone (390 by 844 px): large buttons, the areas, the waterfall and the decoded text" width="300"></p>

## Desktop app for Windows

The desktop app (`cw-app.exe`) is a native program for 64-bit Windows. It
listens to any sound card input (your radio's audio, a USB codec, or a virtual audio
cable) and can also decode WAV files: drag one onto the window.

**[Download for Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**: unzip the archive and start `cw-app.exe`. The
archive contains the app, the command-line tool `cw-cli.exe`, the model and the data
files. You can also [build it yourself](guide/building.md).

**No SDR? Take `modern-cw-decoder-<version>-windows-x64.zip`** and skip the table (`<version>` is the number of the release, for example 0.0.8).

| You have an SDR and want | File |
|---|---|
| the program, with an RTL-SDR, Airspy, Airspy HF+, SDRplay or RX888 | `modern-cw-decoder-<version>-windows-x64-sdr.zip`: the same program with the SDR libraries inside (for an SDRplay you also install the API of its manufacturer) |
| the program, with another receiver (a HackRF, for example) | `modern-cw-decoder-<version>-windows-x64.zip`; you install SoapySDR and the driver yourself |
| the web version, with one of the receivers of the first line | `modern-cw-decoder-<version>-windows-x64-web-bridge.zip`: only the bridge between the SDR and the page |

The two SDR packages are new. The program has been tried on Windows with an SDRplay RSP1A; the other receivers and the bridge package have not been tried yet. The steps: [Receiving from an SDR](guide/sdr.md).

To update, unzip the new archive and use the whole new folder, not only `cw-app.exe`: a new version may
come with new model and data files. Your settings are kept separately, in `%APPDATA%\ModernCwDecoder`. The names of the ZIP files and the
folders inside are new since 0.0.7; you can replace the old folder with the new one (with an RX888,
[move its firmware file first](tools/windows-sdr.md#rx888-and-rx888-mkii)).

### Quick start

1. [Download](https://github.com/SP9EPS/modern-cw-decoder/releases/latest) `modern-cw-decoder-<version>-windows-x64.zip`, unzip it and start `cw-app.exe`.
   Windows may warn that it does not know the publisher, because the program is not code-signed:
   [why, and how to check the file](guide/faq.md#why-does-windows-warn-me-when-i-start-it).
2. The first-start tutorial asks for your callsign (for the alarm; you can skip it) and
   the audio input. Press **Check level** and keep peaks below −6 dBFS.
3. Choose a work area on the top bar: **Ragchew**, **Contest**, **DX** or **Learn** (Ctrl+1/2/3/4).
4. Press **Start** (Ctrl+Shift+Enter). In **One** mode, click a signal on the waterfall
   to tune to it.
5. Read the transcript. Click a callsign to copy it.

Radio tips: a CW filter of roughly 500 Hz to 2.4 kHz, fast AGC or AGC off, and no
overload. The status bar tells you if the level is too quiet or too loud.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-dx-light.png" alt="DX area in the light theme: the DX card with the listening frequency, rate and worked stations, and the operator's own callsign highlighted"></td>
    <td width="50%"><img src="assets/screenshots/app-ragchew-light.png" alt="Ragchew area in the light theme: transcript and automatic QSO notes"></td>
  </tr>
  <tr>
    <td align="center"><b>DX</b>: who the DX station works, where it listens, and your own callsign highlighted</td>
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

**Light or dark?** Both versions start in the dark theme, shown below. Most pictures on this page show the
light one. You choose in Settings, **Appearance**.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-contest-dark.png" alt="Contest area of the desktop app in the dark theme"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-dark.png" alt="The web version in the dark theme"></td>
  </tr>
</table>

## Learn: practise reading CW on the live band

The fourth work area (Ctrl+4; Alt+4 in the browser) trains your ear on **real stations on the
air right now**, not on generated text. You listen and try to read on your own, and the decoder's
text shows up only after a short delay, so it works as an answer key. Nothing is typed in and no
statistics are kept. It needs a live input (a sound card). Use headphones: with speakers the
microphone hears the sound and feeds it back.

There are **three ways to practise**, set with the reveal delay (`[` and `]`):

1. **Words.** The text of a station appears one word behind your ears: you read first, then check.
2. **Characters.** The same, but only a few characters behind: a faster, tighter check.
3. **Blind.** Nothing shows until you press `R`: copy on paper or in your head, then reveal everything.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-learn-light.png" alt="Learn area of the desktop app: reveal delay, aids, replay row with Farnsworth and the keying strip"></td>
    <td width="50%"><img src="assets/screenshots/web-learn-light.png" alt="Learn area of the web version: the replay and speed row under the text, and the Sound card with Farnsworth"></td>
  </tr>
  <tr>
    <td align="center"><b>Desktop app</b>: the replay, speed and Farnsworth row</td>
    <td align="center"><b>Web version</b>: the same, with Farnsworth in the card on the right</td>
  </tr>
</table>

- **Replay and loop** the last 5 minutes: 5, 10 or 20 seconds, from the last word, or a fragment in a loop.
  The text follows the sound.
- **Slow down** the replay to 75, 50 or 35% **without changing the pitch**, or stretch only the gaps
  (**Farnsworth**).
- **Own tone:** every station at the same comfortable pitch through a narrow filter.
- **Stations card** with a traffic light (green, yellow, red) against your level: beginner 10,
  intermediate 18, advanced 28 WPM. It never shows the text.
- **Helpers** on separate switches: dots and dashes, abbreviations and Q-codes explained on hover, where a
  station is from, and a **callsign quiz**.

Every step is in the [manual](guide/features.md#learn-practise-reading-cw-on-the-live-band).

## Contest Radar and next stations

In the **Contest** area the **Next stations** card names up to three stations to call, with their strength and what
each of them is doing. The keys `N`, `F`, `K`, `H` and `B` go to the next one, pin it, skip it, listen to it and undo.
In the desktop app, with **A click may tune the radio** on (Settings, **Radio**), `Ctrl+Enter` tunes your radio to the
station through Hamlib, flrig or N1MM. Then a line says who is there: the station you wanted, another one, or nothing
read. `Ctrl+R` takes you back.

Below, the **Radar** shows the stations in the received slice (up to 40) as pins on a frequency axis and as a list, with
the **phase** of the latest transmission: CQ, exchange, request to repeat (`AGN`, `?`, `QRZ?`) or probably finished
(`TU`, `73`). Each phase says whether it is a fact (read from the words) or a guess.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-radar-light.png" alt="Contest Radar: the stations on their frequencies, the marks of the next stations, and the card of the first one: what it is doing now, its speed and its strength"></td>
    <td width="50%"><img src="assets/screenshots/app-radar-light.png" alt="The Radar card in the desktop app in the All mode"></td>
  </tr>
  <tr>
    <td align="center"><b>Web version</b>: next stations and the Radar</td>
    <td align="center"><b>Desktop app</b>: the Radar card in the All mode</td>
  </tr>
</table>

- **Your strategy.** Set your own speed and choose *easy contact*, *fast contact* or *little competition*: the order of
  the stations follows it. It is your preference, **not the chance of a contact**.
- **[Magic Selection](guide/features.md#magic-selection-and-the-magnifier)** (`Z`). Mark a part
  of the waterfall, listen to it filtered and slower, and have it read again.
- **[RTTY too](guide/features.md#rtty-contests).** The Radar, the phases and the callsign marks work for RTTY. In
  **CQ WW RTTY** the exchange card also reads the state or province after the zone.

**Contest rules.** Using a CW decoder can change your entry category, and decoding many signals at once counts as a
multi-channel decoder in some contests. The program shows what it knows about the rules of the chosen contest, but
always read the current rules yourself.

## Waterfall views

The waterfall is a picture only: whatever you change here, the decoding stays the same.

- **Vertical or horizontal.** Vertical is the classic waterfall: frequency across, time running down. Horizontal
  turns it by 90 degrees: time runs from right to left, as in a strip chart.
- **Letters on the signals.** What was decoded stands on the picture, at the signal it came from. A click on a
  callsign there works on its station.
- **[Ten looks](guide/features.md#waterfall-views-and-looks):** Classic (the default), Ice, Magma, Neon, Amber CRT,
  Green phosphor, Viridis, Aurora, Paper (light background, dark ink) and Ridges (a profile line per row).
- **Auto scale** keeps the noise dark and the signals clear, whatever the gain of your receiver. Ready sets (**Calm**,
  **Lively**, **Retro CRT**) set the movement in one click.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-wf-vertical.png" alt="Vertical waterfall: frequency across, time down, decoded words beside the signals"></td>
    <td width="50%"><img src="assets/screenshots/web-wf-horizontal.png" alt="Horizontal waterfall: time from right to left, decoded letters on the signals"></td>
  </tr>
  <tr>
    <td align="center"><b>Vertical</b>: words beside the signal</td>
    <td align="center"><b>Horizontal</b>: letters on the signal</td>
  </tr>
</table>

The desktop app has the same views and settings, here with the horizontal waterfall in the Contest area:

<p align="center"><img src="assets/screenshots/app-wf-horizontal.png" alt="The desktop app with the horizontal waterfall in the Contest area, All mode with a card per channel" width="860"></p>

## Bar mode

Press **Bar** (Ctrl+.) to shrink the program to a narrow bar with the newest decoded words, the speed and the signal
level. Put it just above or below your logger's entry window and keep operating; the same shortcut brings the full
window back. In the desktop app the bar is always on top of other windows. In Chrome and Edge it opens as its own small
window that stays on top, too; other browsers fold the page into a bar in place.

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

Decoding is only half of the work: the callsign still has to get into the log.

- **Click a callsign to copy it**, in the text, in the **Callsigns** list or on a card. The status bar says
  `copied DL1ABC`; then paste it into your logger. **Ctrl+Shift+C** copies the newest callsign without the mouse.
- **The exchange card** keeps the run station and the caller apart, with CALL, RST and the zone or serial number in
  large type; click a field to copy it. A zone that does not match the callsign's country is flagged.

<table>
  <tr>
    <td width="65%"><img src="assets/screenshots/web-click-copies.png" alt="A click on the callsign DL1ABC in the Callsigns list: the status bar shows copied DL1ABC"></td>
    <td width="35%"><img src="assets/screenshots/web-card-exchange.png" alt="The exchange card: the run station and the caller, each with callsign, report and zone"></td>
  </tr>
  <tr>
    <td align="center"><b>One click</b> and the callsign is on the clipboard</td>
    <td align="center"><b>Exchange card</b>: callsign, report and zone of each station</td>
  </tr>
</table>

### N1MM Logger+

The two programs can talk in both directions:

- **Text to N1MM.** The decoded text appears in the **CW Reader** window of N1MM, over a pair of virtual serial ports
  (for example com0com). Works in the desktop app and in the web version (Chrome or Edge), in **One** mode.
- **Data from N1MM** (desktop app, off by default). Your logger tells the decoder the frequency of the radio, when it
  transmits, your callsign, the contest and every logged contact. Stations already worked get a `B4` mark, and the
  exchange card closes when the contact is in the log.

The decoder does not key your radio and changes nothing in your log. Step by step: [N1MM Logger+](guide/n1mm.md).

## 16 languages

The whole interface, including the tutorial and the tips, comes in 16 languages: English,
Polish, German, French, Spanish, Italian, Portuguese (Portugal and Brazil), Dutch,
Swedish, Czech, Ukrainian, Russian, Chinese, Japanese and Korean. Choose one in Settings,
**Appearance**; the desktop app also starts in the language of your system.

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

## How it was built

The decoder is written in Rust: the signal processing, the neural network, the language model and callsign
logic for context, the second opinion and the desktop interface. The same core runs in the Windows app and,
compiled to WebAssembly, in the browser. No Python and no graphics card are needed.

The Machine Learning model learns from a **CW simulator** that produces millions of varied clips:
machine and hand keying (straight key, bug, paddle), 8 to 50 WPM, noise, fading, static
crashes, neighbouring stations, and the receiver's filter and AGC. Every clip comes with
a perfect transcript, so the model learns from the truth, never from its own guesses. It is small, about
0.57 million parameters: think of it as a very compact ear trained on many examples.

The second opinion works the other way round. Its decoder was not trained on sounds: it knows how CW is made, and it
looks for the text that would sound most like what was received.

The proof is on the real band. The author recorded a CW contest weekend on several bands with a wideband SDR
receiver. The neural network and the second opinion are checked on these recordings, against public contest logs and
Reverse Beacon Network spots, and the limits they have to meet are written down before each measurement.

Like any decoder, it reads clear signals best: check the callsigns and exchanges that
matter to you.

## FAQ

<details>
<summary><b>Nothing is decoded. What should I check?</b></summary>

1. **Is there any sound?** When the bottom of the window says "no sound, check the input", choose another input: Settings, **Audio**.
   At "level: too quiet" raise the radio's output level or the sound card's input level.
2. **Does the decoder listen where the signal is?** In **One** it reads one signal, the one under the line on the waterfall.
   Click the bright trace on the waterfall. **All** reads every signal at once.
3. **Is it CW?** RTTY has a mode of its own (Ctrl+Y). The program does not read FT8 or speech.
</details>

<details>
<summary><b>Does it transmit or key my radio?</b></summary>

No. It only receives and never keys your radio. It can tune it, only if you allow that in the settings and only when you
press the key or choose it from a menu.
</details>

<details>
<summary><b>Which radios work?</b></summary>

Any radio whose audio reaches your computer: a sound card input, a built-in USB audio
codec, or a virtual audio cable. An SDR can also be received directly,
in a Receiver mode and a Band mode; which file to download for it: [SDR](guide/sdr.md). For the frequency and for tuning the program talks to
Hamlib (`rigctld`), flrig or N1MM Logger+.
</details>

<details>
<summary><b>Why did a word change after a few seconds?</b></summary>

Every few seconds, while the station is still sending, the context corrects what does not fit, and a second decoder
reads uncertain text once more from the sound (**Second opinion**). Changed letters and digits are underlined;
hover over them to see the first reading. The switches are in Settings, **Context**. More:
[How it reads CW](guide/how-it-reads.md).
</details>

<details>
<summary><b>Can I use it in a contest?</b></summary>

That depends on the contest rules. In some contests a CW decoder means an Assisted entry,
decoding many signals at once can be forbidden outside the Unlimited category, and a few contests allow no decoder at
all. The program shows what it knows, but the current rules are what count.
</details>

More questions: [FAQ](guide/faq.md).

## Report a problem

Bad decoding is the most useful report you can send. Please
[open an issue](https://github.com/SP9EPS/modern-cw-decoder/issues) and include:

- **a short recording** (a WAV, 10 to 60 seconds) of the signal that was decoded wrongly,
  and what was really sent if you know it. Tip: **Ctrl+B** marks the last 15 seconds as
  decoded wrongly in the session log, and the **Record** button saves the input audio;
- the **version** (Settings, About; or `cw-cli --version`) and whether it was the desktop
  app or the web version (and which browser);
- your **settings**: work area, One / All / RTTY, decoder, context and second opinion on or off;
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
  recordings. The list of callsigns of ordinary traffic (`databases/active-calls.txt`) was
  made from its spots of 14 December 2025 to 25 November 2026.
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
