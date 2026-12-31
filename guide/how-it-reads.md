# How it reads CW, and what each idea gave

[Back to the README](../README.md) · [Feature manual](features.md)

This page is for the operator who wants to know what happens between the sound in the headphones
and the text on the screen: how the program reads, why a word may change a moment later, and how
much each of the new ideas improved the reading.

Every number here was measured, and each one says on what: on **real recordings** of a contest or of
ordinary traffic, or on **simulated signals** made by our own CW simulator. The two are never mixed.

## Contents

- [Three readings of one transmission](#three-readings-of-one-transmission)
- [The second opinion](#the-second-opinion), and [what it costs](#what-it-costs)
- [Conversations: corrected as they go](#conversations-corrected-as-they-go), and
  [in seven more languages](#conversations-in-seven-more-languages)
- [What each idea gave](#what-each-idea-gave): [on real recordings](#on-real-contest-recordings) ·
  [on ordinary traffic](#on-ordinary-traffic) ·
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
Only a space that was added, removed or moved has no mark.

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
- **A whole band at once** (the **Band** mode of the SDR, an IQ file) is read after the end of each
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
  come within half a second (3 seconds in **All**) keeps its first reading. The live text does not wait.
- **Noise at night is the expensive case**, because it reads that, too. In one recording, half an hour of
  40 m at night with the whole band decoded at once, the decoding took about ten times as much processor
  time with the second opinion as without it (measured on a busy computer). If the fan gets loud on an
  empty band, switch it off there.
- **In a conversation** it reads often, but only short pieces: that takes about 1% of one core.
- In the web version it reads in the background, too: the text and the waterfall go on meanwhile. When the computer is too slow,
  the page leaves some corrections out and says so. The sound comes first: none of it is lost.

## Conversations: corrected as they go

In a conversation nobody wants to wait for the end of a long over. With **Revise as it goes** (on by
default in the Ragchew area) the text is corrected while the station is still sending, usually about
5 seconds after a letter was keyed. Three things help there:

- **a model of how radio amateurs talk**: greetings, reports, names, rigs, weather, and a list of
  ordinary words and abbreviations;
- **callsigns given in the same conversation**: one that comes again is more likely. A copy that is one letter wrong, or one dot or
  dash, becomes the callsign that was given. When a slow hand leaves long pauses in a callsign (`SP 9XYZ`), it is written as one word;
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

### Conversations in seven more languages

The program knows English best. Since version 0.0.6 it has a second language model, for Polish, German, Czech, Finnish, Spanish, Italian
and French. You choose nothing: the second opinion notices the language from the words and reads with that model until the station
goes back to English. It works in the Ragchew area, with **One** and **Revise as it goes**. The web version loads the model (1.9 MB) when it
hears such a conversation for the first time.

Wrong characters per 100 in simulated conversations, about 27,000 characters in each cell:

| Language | By hand, before → after | Keyer, before → after |
|---|---|---|
| Polish | 6.52 → **4.10** | 1.62 → **0.89** |
| German | 5.87 → **4.11** | 1.12 → **0.66** |
| Czech | 7.95 → **4.86** | 1.90 → **0.92** |
| Finnish | 8.46 → **4.43** | 2.13 → **1.04** |
| Spanish | 6.75 → **4.40** | 1.53 → **0.86** |
| Italian | 6.61 → **4.31** | 1.52 → **0.76** |
| French | 6.86 → **4.97** | 1.59 → **1.06** |

The ordinary words gain. Names, towns and callsigns do not: of 2851 such words 358 were wrong before and 372 after. English conversations
read as before: the text of all 1440 simulated ones was the same, letter for letter.

Version 0.0.7 reads these names, towns and callsigns a little better: in other simulated conversations 1518 of 10,861 were wrong instead
of 1597 (14.0 and 14.7 in 100).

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
| **A callsign of the list on the card.** When the card has read a callsign that nobody knows, and a known one differs by a letter or two, it takes the known one. | unknown names of the called station on the card | 620 → **297** |
| | contacts with the right caller on the card, of 3779 | 2216 → **2245** |
| **Newer neural network** (model v7 instead of v6) | callsigns read of stations that the Reverse Beacon Network spotted at the same time, 40,430 cases | **+0.18 points** |

### On ordinary traffic

Conversations and calls outside contests, from the same receiver. Nobody publishes a log of them, so the answers come
from the Reverse Beacon Network, whose receivers all over Europe write down who calls CQ, and where.

| Idea | What was measured | Before → after |
|---|---|---|
| **Second opinion** (version 0.0.6 against 0.0.4, which had none) | stations calling CQ, read at least once, of 2728 | **44.2% → 53.5%** |
| | the same, counted by single transmissions, 7591 of them | 33.2% → **43.5%** |
| | junk characters, per hour of one signal | 477 → **402** |
| | callsigns that no list knows, per hour of one signal | 86.9 → 87.0 |
| **Callsigns of ordinary traffic.** The list of callsigns that contest programs use has only about half of the stations that one hears on an ordinary day. The decoder now knows 11,230 callsigns more. It also knows how often each callsign is on the air: when two of them sound almost alike, the busier one is more likely. | places in the text with the callsign of the station, right ones (1954 and 1973 places) | **70.4% → 76.0%** |
| | the same, only stations that the contest list does not have | 47.9% → **69.6%** |
| | recordings with the callsign of the station in the text, of 581 | 346 → **368** |
| **Callsigns given in the conversation.** A callsign that was given before is more likely when it comes again. | places in the text with the callsign of the station, right ones (seven days, 7585 and 7728 places) | 76.5% → **77.9%** |
| **A bad copy of a callsign that was given.** One letter wrong, or one dot or dash, and it becomes the callsign that was given. | the same (7728 and 7723 places) | 77.9% → **78.8%** |
| **A callsign cut by a slow hand.** `SP 9XYZ` becomes `SP9XYZ`. | the same (7728 places) | 77.9% → **78.5%** |
| **A general call sent in one go.** `CQCQDE` becomes `CQ CQ DE`. | glued calls left in the text | 208 → **11** |
| **All of this together** (version 0.0.7 against 0.0.6) | places in the text with the callsign of the station, right ones (seven days, 7468 and 7713 places) | 67.4% → **79.5%** |
| | the same, only stations that the contest list does not have | 51.0% → **72.0%** |
| **A year of callsigns, and words heard whole** (version 0.0.8). The list comes from a whole year of reception reports: 41,018 callsigns that the contest list does not have instead of 11,230, 6105 of them with a stroke. The last word of a part of the text, when no silence ends it, waits and is read again together with the next part. | places in the text with the callsign of the station, right ones (seven further days) | 80.8% → **83.8%** |
| **A callsign that no list knows.** Once it has been read well, it is remembered like one of the list. | the same, only stations of no list | 55.8% → **64.1%** |
| **All of this together** (version 0.0.8 against the rules of 0.0.7) | places in the text with the callsign of the station, right ones (seven further days, 7705 and 7858 places) | 80.8% → **84.3%** |
| | the same, only stations that the lists of version 0.0.7 did not have | 55.8% → **69.2%** |
| | the same, only stations with a stroke in the callsign | 56.8% → **74.8%** |

The longer list works in CW, outside the areas Contest and DX (on the page not in IQ files). The callsigns given in the conversation, those of no list, the slow hand and the words that wait work while you
listen to one station; general calls are divided in **All**, too. A list helps only the stations that are on it: the others are read as before.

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
| **Second opinion in pieces, in All** | time until a callsign is corrected (middle value) | 5.5 to 5.8 s → **about 3 s** |
| **A second station within 50 Hz.** The second opinion takes less from the wrong station. | wrong characters where two stations send at once | 43.9% → **38.7%** |
| **A station close beside yours, sending at the same time.** The second opinion takes it out of the sound before it reads. | wrong characters where both send, 8 to 35 Hz apart | 5921 → **1460** |
| | the same, 35 to 150 Hz apart | 3476 → **1292** |
| **Each channel stays with its station, in All** | wrong characters, a second station 15 to 60 Hz away | 5794 → **3702** |
| | wrong characters, a caller within 50 Hz | 616 → **485** |
| **QSO notes of one station** | values of the other station on the card | 1699 → **68** |
| | right values on the card | 3549 → **5599** |
| **Wait longer, correct better** (off by default) | wrong characters, conversations with one station | 1.61% → **1.53%** |
| | time until a correction (middle value) | 3.56 s → 4.44 s |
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
first reading. Both ways were counted on the same signals: a quarter of those in two half-hour recordings of a CW
contest (100 kHz of 40 m and 100 kHz of 20 m), with 3780 contacts from the public logs:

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

- **Stations that are not in the callsign list gain nothing.** On the real recordings of the contest there were 1160
  contacts with such callers: the second opinion won 57 of them and lost 62. It prefers a similar callsign
  that it knows.
- **A similar callsign may take the place of a rare one.** In a simulated test made of such traps, a
  wrong callsign stood in the place of the right one 83 times out of 512 instead of 37. The first
  reading of a changed word is always one hover away: look at it before you log a callsign that you
  do not expect. A new callsign, a special event station or a rare prefix is worth a second listen.
- **In a conversation it sometimes spoils what was right.** A single letter may vanish (`DE DL1ABC K` becomes
  `DE DL1ABC`), two short words may grow together (`KIT ES` becomes `KITES`), and now and then a letter of
  a callsign changes even on a strong signal. When the two stations have callsigns that differ by one dot or dash, one of them may
  take the place of the other. A callsign that is not in the list may be cut into one that is and a rest (`HI3R GY`).
- **For contest exchanges the knowledge of conversations is no help.** With **Revise as it goes** on, one simulated
  test with serial numbers had a few more wrong characters than before (131 instead of 122, of 8529) and one five
  times larger a few fewer (589 instead of 603, of 41,705). That switch is meant for conversations.
- **It comes later.** The list, the notes and the spots stand a few seconds behind the first reading.
  With the whole band decoded at once it can be up to a minute when a station works fast and without pauses. In the count above,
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

The lines about the first letter, the callsigns heard lately, the glued words, the callsign of the list and the rest of the program each
come from a quarter of the signals of two other half-hours of the same Saturday. The line about the newer network
comes from the Sunday, compared with spots of the Reverse Beacon Network.

**Ordinary traffic.** Whole bands from 160 to 15 m, recorded by the same receiver on sixteen ordinary days in December 2026. For the second
opinion: 172 recordings of nine and a half minutes from two of the days, every signal in them read by both versions of the program;
another 24 recordings, full of interference, are not counted yet. For the list of callsigns: 581 recordings of up to two minutes from
two other days, without contests, each with one station that at least three receivers of the Reverse Beacon Network had heard there. The list itself
was made from other days (15 October to 25 November 2026 in version 0.0.7, 14 December 2025 to 25 November 2026 since version 0.0.8). For the callsigns given in the conversation, the slow hand, the general calls and version 0.0.7 as a whole: 1967 such
recordings (59 hours) from seven days, those two among them; each idea was tried on other recordings first and read these once. For version 0.0.8: 1872 recordings (57 hours) from seven
further days, read once in the same way. A place counts when the callsign of the station stands in the text, right
or with a wrong letter or a wrong space.

**Simulated signals.** Our simulator keys texts with a keyer, a paddle, a bug or a straight key at 8 to
50 WPM and adds noise, fading, static crashes, neighbouring stations and the filter and AGC of a
receiver. There we know every letter that was sent, so we can count every mistake. The callsigns and the
hand that keys them are made up, and so are the texts, except in the check of the 433 callsigns above, whose
texts were heard on the band.

**What has not been measured:**

- real conversations, word by word. On ordinary traffic we can only count callsigns, because nobody knows the exact text that was
  sent. The other numbers about conversations on this page come from the simulator, the uneven hand that keys them, too;
- a whole contest live, with the logger and the radio connected;
- signals at the edge of what can be read on the real band.

So treat the text as help, and check what matters to you.

---

[Back to the README](../README.md) · [Feature manual](features.md) · [Modes and work areas](modes.md) · [FAQ](faq.md)
