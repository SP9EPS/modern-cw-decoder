# How it reads CW, and what each idea gave

[Back to the README](../README.md) · [Feature manual](features.md)

This page is for the operator who wants to know what happens between the sound in the headphones
and the text on the screen: how the program reads, why a word may change a moment later, and how
much each of the new ideas improved the reading.

Every number here was measured, and each one says on what: on **real recordings** of a contest, or
on **simulated signals** made by our own CW simulator. The two are never mixed.

## Contents

- [Three readings of one transmission](#three-readings-of-one-transmission)
- [The second opinion](#the-second-opinion), and [what it costs](#what-it-costs)
- [Conversations: corrected as they go](#conversations-corrected-as-they-go)
- [What each idea gave](#what-each-idea-gave): [on real recordings](#on-real-contest-recordings) ·
  [on simulated signals](#on-simulated-signals) · [one hard test, step by step](#one-hard-test-step-by-step) ·
  [in the rest of the program](#in-the-rest-of-the-program)
- [Where the second opinion helps most](#where-the-second-opinion-helps-most)
- [Where it does not help](#where-it-does-not-help)
- [How it was measured](#how-it-was-measured)

## Three readings of one transmission

A good operator does not copy dot by dot. You catch the letters as they come. You know what usually
stands there: a callsign, a report, a name. And when something was lost, you go over the whole
transmission once more in your head before you answer. The program works in the same three steps.

| Step | When | What it does |
|---|---|---|
| **1. First reading** | while the station is sending, about 0.6 s behind the key | A neural network (Machine Learning), trained on millions of simulated transmissions, writes down letter by letter what it hears. |
| **2. Context** | every few seconds, while the station is still sending | The program knows what usually stands in an exchange or in a conversation and has a list of known callsigns (Super Check Partial). It corrects what does not fit. |
| **3. Second opinion** | every few seconds, when the network was not sure | A second decoder, built in quite a different way, reads the text again from the sound. |

You never wait for the text: the first reading is on the screen at once, and the other two correct
it in place. Changed letters and digits are underlined, and what stood there first is one hover away.
Only a space that was moved has no mark.

## The second opinion

The neural network hears the signal go by once, like an operator who copies live. The second
decoder has more to go on: a whole piece of the transmission and the sound before it. It finds the speed, the
rhythm of the hand or of the keyer and the way the signal rises and fades. Then it looks for the text
that explains the sound best: which letters, sent at this speed and in this rhythm, would sound like
that? The list of known callsigns, the callsigns heard lately and the first reading help it to choose
between texts that sound almost the same.

That takes more work than the first reading, so it is done only where it pays:

- **Piece by piece, while the station is still sending**, where the network was less than 97% sure of
  its letters on average. A piece is a few seconds long and usually ends between two words. The rest
  is read when the station stops (1.5 seconds without a letter).
- **Many stations at once** (**All**, the **Band** mode of the SDR, an IQ file) are read after the end of each
  transmission. A station that sends without a pause is read about once a minute there.
- **In a conversation**, with **Revise as it goes** on, the pieces are longer, 8 to 10 seconds, because it reads a longer
  piece better. Only where the network was clearly unsure (below 80%) does it read sooner. It also reads again
  everything that was sent with a straight key or a bug, because the spaces in it are often wrong.
- **CW only**, with the neural decoder and the context switched on. RTTY has no second opinion.
- It does not read a piece in the middle of which you turned the dial or sound was lost: its
  sound does not fit together.
- **Behind the CW filter of your receiver** it reads down to about 150 Hz: it knows what the filter took
  away. Behind a narrower one the first reading stays. To tell a weak dot from noise, it listens to the
  noise beside the station, and such a filter leaves none.

<p align="center"><img src="../assets/screenshots/app-second-opinion-light.png" alt="The second opinion at work in the Contest area: changed letters underlined in the text, and on the exchange card the new serial number underlined with the first reading small and struck through beside it" width="860"></p>

What you see on the screen, which parts of the program wait for it, and how to switch it off:
[Second opinion](features.md#second-opinion) in the manual.

### What it costs

- A transmission of 10 seconds takes about **0.12 s** of one processor core in a conversation and about
  0.03 s in a contest. The first reading, for comparison, takes under 1% of a core per signal.
- In the desktop app it takes at most half of the processor, and a piece whose turn does not
  come within half a second keeps its first reading. The live text does not wait.
- **Noise at night is the expensive case**, because it reads that, too. In one recording, half an hour of
  40 m at night with the whole band decoded at once, the decoding took about ten times as much processor
  time with the second opinion as without it (measured on a busy computer). If the fan gets loud on an
  empty band, switch it off there.
- **In a conversation** it reads often, but only short pieces: that takes about 1% of one core.
- In the web version it reads in the background, too: the text and the waterfall go on meanwhile.

## Conversations: corrected as they go

In a conversation nobody wants to wait for the end of a long over. With **Revise as it goes** (on by
default in the Ragchew area) the text is corrected while the station is still sending, usually about
5 seconds after a letter was keyed. Three things help there:

- **a model of how radio amateurs talk**: greetings, reports, names, rigs, weather, and a list of
  ordinary words and abbreviations;
- **callsigns heard in the same conversation**;
- **the second opinion**, which knows how radio amateurs talk, too, and also reads what was sent with a
  straight key or a bug. There the letters are often right and the spaces wrong. The second decoder fits
  itself to the hand it hears, and the language tells it where one word ends and the next begins.

An example from the simulator, a straight key at 22 WPM:

| | |
|---|---|
| sent | `KEY HR IS A BUG = ABOUT FORTY YEARS OLD = I HAD A BAD CONTACT IN THE PLUG` |
| read before | `KEY HR IS A BUG = ATOUT FORY YEARS OLD = I HAD A-D CEONKCT IN THE PLUG` |
| read now | `KEY HR IS A BUG = ABOUT FORTY YEARS OLD = I HAD A BAD CONTACT IN THE PLUG` |

Callsigns gain, too: of 433 sent by hand in such conversations 330 were read right instead of 309, and the wrong
ones fell from 108 to 80 (texts from the band, keyed by the simulator).

The program knows English best. Conversations in Polish, German, Czech and Finnish gain less: in simulated ones
sent by hand 28 to 48% of the mistakes went away, in English 71%.

## What each idea gave

Each line is one idea: what was measured, before and after it. **Do not add the lines together.**
They come from different tests, and some ideas are part of others: the lost first letter, the
callsigns heard lately and the glued words belong to the second opinion.

### On real contest recordings

*Calling stations read* counts the contacts from the logs in which the callsign of the calling station stood in
the program's text, at the time and on the frequency of the contact. In about three out of four of them it was
read only in the run station's answer, with the report, and not in the caller's own call (counted with the
previous network).

| Idea | What was measured | Before → after |
|---|---|---|
| **Second opinion** | calling stations read, of 33,702 | **58.7% → 64.9%** |
| | in transmissions the network was not sure of: callsigns of no known station, per hour of one signal | 72.75 → **49.00** |
| | in the same transmissions: callsigns one letter away from a station on the air (most of them mistakes) | 4.8% → **2.1%** |
| **Lost first letter.** A transmitter comes up in the middle of the first letter, or fading takes it, and `DL1ABC` arrives as `L1ABC`. The program adds the letter when the list of callsigns, the language and a trace in the sound all agree. | calling stations read, of 2902 | 2062 → **2070** |
| **Callsigns heard lately.** A station that is on the air now was often heard a minute ago. That makes it more likely than a similar one that was not. | calling stations read, of 2902 | 2070 → **2091** |
| | callsigns from the list that neither the logs nor the Reverse Beacon Network confirm | 330 → **196** |
| **Glued words.** `OK1XYZ5NN14`, sent without a pause, becomes `OK1XYZ 5NN14`. | calling stations read, of 2890 | 2094 → **2100** |
| **Newer neural network** (model v7 instead of v6) | callsigns read of stations that the Reverse Beacon Network spotted at the same time, 40,430 cases | **+0.18 points** |

### On simulated signals

| Idea | What was measured | Before → after |
|---|---|---|
| **Second opinion** | wrong characters, seven test sets, 161,165 characters | 6.96% → **3.75%** |
| | contest exchanges with zones, wrong characters | 5.22% → **1.53%** |
| | contest exchanges with serial numbers, wrong characters | 4.89% → **1.79%** |
| | DX and pile-up, wrong characters | 5.12% → **2.57%** |
| | conversations with a keyer, wrong characters | 5.05% → **0.81%** |
| **Second opinion in conversations.** It knows how radio amateurs talk, and it also reads what was sent by hand. | keyer, wrong characters | 2.24% → **0.29%** |
| | bug, wrong characters | 6.01% → **1.80%** |
| | straight key, wrong characters | 11.06% → **3.10%** |
| | bug and straight key together, wrong characters | 8.44% → **2.43%** |
| **Newer neural network** (model v7 instead of v6). It learned from texts with many short words (`I`, `AM`, `IT IS`), after which the old one often lost the space. | words exactly right, sent by hand | 63.5% → **79.8%** |
| **Revise as it goes**, with a model of conversation and a list of words (measured with network v6) | words exactly right, keyer | 78.06% → **83.53%** |
| | words exactly right, sent by hand | 53.60% → **62.76%** |
| **A better model of conversation** (since 22 December 2026) | words exactly right, keyer | 90.23% → **90.93%** |
| | words exactly right, sent by hand | 74.85% → **76.01%** |
| **Faster second opinion** | one processor core for a transmission of 10 s | 1.81 s → **0.11 s** |
| **RTTY follows the level of each tone** | callsigns read, slow selective fading | 44.6% → **55.3%** |
| **RTTY correction after a transmission** (a trial, off by default) | contest exchanges read | 38.91% → **53.97%** |
| **RTTY in the Band mode of an SDR** | stations read at least once, of 94 | 0 → **41** |
| **Reading the callers of a DX station** with 32 signals at a time instead of 8 | callsign of the caller the DX answered | 57.6% → **86.7%** |

The lines about conversations start from different numbers because they were measured on different texts
and signals, and some of them with the previous neural network. Compare only within one line.

### One hard test, step by step

Random contest texts with noise, fading, static crashes, hand keying and neighbouring stations, from very
weak to strong (simulated). All three versions read the same 53,947 characters:

| Version | Wrong characters |
|---|---:|
| Classic decoder, which times dots and dashes | 73.2% |
| Neural network, with context | 8.95% |
| The same, with the second opinion | **4.06%** |

The callsigns of this test are in the program's list of known callsigns, and that helps the last two lines.
In a separate test the callsigns are not in the list. There the second opinion lowers the errors from 5.99% to 1.82%.

### In the rest of the program

The list of callsigns, the cards, the spots and the alarm use the second opinion, too. Before, they had only the
first reading. Both ways were counted on the same signals: a quarter of those in two half-hour recordings of a contest
(28 November 2026, 100 kHz of 40 m and 100 kHz of 20 m), with 3780 contacts from the public logs:

| Part of the program | What was counted | First reading → with the second opinion |
|---|---|---|
| **List of callsigns** | confirmed entries on it | 3279 → **4399** |
| | uncertain entries on it | 4022 → **2217** |
| **Exchange card** | contacts from the logs with the right callsign on it | 1686 → **2197** |
| | unconfirmed callsigns on it | 1248 → **565** |
| **Spots for your logger** | different confirmed callsigns | 624 → **792** |
| | different unconfirmed callsigns | 109 → **83** |
| **Alarm for your callsign** | contacts in which it rang for exactly this callsign | 2194 → **2560** |

*Confirmed* means that the callsign is in the list of known callsigns or was on the air that day, according to the
public contest logs. An *uncertain entry* is one that the list shows and nothing confirms: a whole callsign, or one with
a `?` in it. For the alarm, the stations from the logs took turns in the part of the operator: does the program ring when
somebody works *you*?

The card was counted after the second opinion had read the text. Until then it shows the first reading, marked
*1st reading*. Together with everything that stood on it even for a moment, there were more unconfirmed callsigns than
before: 1522 instead of 1248.

Look at one thing on the list with care. The second opinion leaves hardly any question marks: it names a whole
callsign, right or wrong. Entries with a `?` have almost vanished (3 instead of 1666), but whole callsigns that nothing
confirms are nearly as many as before: 2214 instead of 2356. An entry without a `?` is therefore not yet a sure one. The
mark **√** (it is in the list of known callsigns) and the number of times it was heard tell you more.

A piece of a callsign, such as `DL6` or `5NT`, has to be heard twice before it gets on the list. The program takes for a
piece what has three characters or fewer and is not among the known callsigns. Only a letter, a digit and a letter, as in
`K1A`, are listed at once.

## Where the second opinion helps most

The weakest signals gain most. The table splits the same logged contacts of the real recordings by band and by
the strength of the run station at the receiver. Only 53 contacts had a strong run station, too few to count apart.

| Group | Contacts | Won | Lost | Change, percentage points |
|---|---:|---:|---:|---:|
| 160 m | 2562 | 255 | 6 | **+9.7** |
| 40 m | 9150 | 651 | 101 | **+6.0** |
| 20 m | 18,646 | 1128 | 99 | **+5.5** |
| 10 m | 3344 | 266 | 5 | **+7.8** |
| run station very weak | 18,523 | 1664 | 128 | **+8.3** |
| run station weak | 11,364 | 531 | 73 | **+4.0** |
| run station medium | 3329 | 103 | 10 | **+2.8** |

"Won" are contacts in which only the second opinion had the calling station's callsign, "lost" those in
which only the first reading had it. Of 100 contacts that the first reading missed it recovers 17, and of
100 that it had it loses 1.

How weak may a signal be? In the simulator we looked for the level at which one character in ten is
wrong. The second opinion moves it down by about 2 to 3 dB (signal to noise in 2500 Hz):

| Condition (simulated) | Without | With the second opinion |
|---|---:|---:|
| white noise | −9.30 dB | below −12 dB |
| receiver sound, with its filter and AGC | −8.36 dB | −11.46 dB |
| static crashes | −7.16 dB | −10.19 dB |
| sent by hand | −6.77 dB | −9.51 dB |
| fading | −3.10 dB | −5.29 dB |
| a station close by | −8.20 dB | −10.15 dB |

## Where it does not help

- **Stations that are not in the callsign list gain nothing.** On the real recordings there were 1160
  contacts with such callers: the second opinion won 57 of them and lost 62. It prefers a similar callsign
  that it knows.
- **A similar callsign may take the place of a rare one.** In a simulated test made of such traps, a
  wrong callsign stood in the place of the right one 83 times out of 512 instead of 37. The first
  reading of a changed word is always one hover away: look at it before you log a callsign that you
  do not expect. A new callsign, a special event station or a rare prefix is worth a second listen.
- **In a conversation it sometimes spoils what was right.** A single letter may vanish (`DE DL1ABC K` becomes
  `DE DL1ABC`), two short words may grow together (`KIT ES` becomes `KITES`), and now and then a letter of
  a callsign changes even on a strong signal.
- **For contest exchanges the knowledge of conversations is no help.** With **Revise as it goes** on, one simulated
  test with serial numbers had a few more wrong characters than before (131 instead of 122, of 8529) and one five
  times larger a few fewer (589 instead of 603, of 41,705). That switch is meant for conversations.
- **It comes later.** The list, the notes and the spots stand a few seconds behind the first reading.
  In **All**, and with the whole band decoded at once, it can be up to a minute when a station works fast and without
  pauses. In the count above,
  which was made that way, half of the confirmed callsigns came on the list at most 3.5 s later than before, nine
  out of ten at most 14.7 s later.
- **It costs processor time**, most of all on noise at night.
- **RTTY without fading** loses a little with the new weighing of the tones: on very weak signals (−10 to
  −4 dB) 68.0% of the callsigns before, 67.3% after (simulated).
- **RTTY has no second opinion.** Its context after a transmission is a trial that you switch on yourself.

## How it was measured

**Real recordings.** Eight half-hours of the CW contest, on 160, 40, 20
and 10 m, from one wideband receiver. The program decoded every signal in them, once without and once
with the second opinion. The right answers come from the public contest logs, not from any decoder: a
calling station counts as read when its callsign stands in the text at the time and on the frequency
of the logged contact, in its own call or in the run station's answer. Only contacts that stand in both logs, and
whose run station the receiver heard, are counted. Hits that would come by chance were counted, too, and
taken away: 6.13 points of the 6.20 remain. Earlier versions of the README gave 55.1% for calling stations and 77.3% for
run stations. Those numbers came from four other recordings and from the previous network (v6), so they cannot be
compared with these.

The lines about the first letter, the callsigns heard lately, the glued words and the rest of the program each
come from a quarter of the signals of two other half-hours of the same Saturday. The line about the newer network
comes from the Sunday, compared with spots of the Reverse Beacon Network.

**Simulated signals.** Our simulator keys texts with a keyer, a paddle, a bug or a straight key at 8 to
50 WPM and adds noise, fading, static crashes, neighbouring stations and the filter and AGC of a
receiver. There we know every letter that was sent, so we can count every mistake. The callsigns and the
hand that keys them are made up, and so are the texts, except in the check of the 433 callsigns above, whose
texts were heard on the band.

**What has not been measured:**

- ordinary traffic on the band outside contests. Everything about conversations on this page comes from the
  simulator, the uneven hand that keys them, too: there are no recordings of real ones whose text is known for
  certain;
- a whole contest live, with the logger and the radio connected;
- signals at the edge of what can be read on the real band.

So treat the text as help, and check what matters to you.

---

[Back to the README](../README.md) · [Feature manual](features.md) · [Modes and work areas](modes.md) · [FAQ](faq.md)
