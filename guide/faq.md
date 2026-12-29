# FAQ

[Back to the README](../README.md) · [Feature manual](features.md) · [How it reads CW](how-it-reads.md)

- **The program and your station:** [Does it transmit?](#does-it-transmit-or-key-my-radio) ·
  [Can it tune my radio?](#can-it-tune-my-radio) · [Radios and sound cards](#which-radios-and-sound-cards-work) ·
  [Which input?](#which-input-do-i-choose) · ["Too quiet"](#what-does-too-quiet-mean) · [My own sending](#why-is-my-own-sending-in-the-text) ·
  [No sound](#why-do-i-hear-nothing-from-the-program) · [SDR](#can-i-use-it-with-an-sdr) · [Loggers](#does-it-work-with-my-logger) · [Spots](#does-it-send-spots-to-a-cluster) ·
  [Contests](#can-i-use-it-in-a-contest)
- **How it reads:** [Nothing is decoded](#nothing-is-decoded-what-should-i-check) · [Why did a word change?](#why-did-a-word-change-after-i-had-read-it) ·
  [Accuracy on the air](#how-accurate-is-it-on-the-air) · [Stray characters](#why-do-i-sometimes-see-stray-characters) ·
  [Speeds](#what-speeds-does-it-handle) · [Machine Learning](#why-machine-learning) · [Training](#was-it-trained-on-real-recordings) ·
  [=, + and \<SK\>](#what-are---and-sk) · [National letters](#does-it-read-national-letters) · [No √](#why-is-a-correct-callsign-without-)
- **Your computer:** [How fast a PC?](#do-i-need-a-gpu-or-a-fast-pc) · [Phones](#does-it-work-on-a-phone) ·
  [Internet](#does-it-need-the-internet) · [Files](#where-are-my-files) · [Default settings](#how-do-i-start-again-with-the-default-settings) · [Windows warning](#why-does-windows-warn-me-when-i-start-it) ·
  [Linux and macOS](#linux-macos)

## The program and your station

### Does it transmit or key my radio?

No. It only receives. It never keys your radio and never sends anything on the air. What it gives you is text: on the screen, in files, and,
if you want, on a serial port for N1MM.

### Can it tune my radio?

Yes, if you allow it. In Settings, **Radio**, connect the radio through Hamlib, flrig or N1MM Logger+ and tick **A click may tune the radio**. Then
one key takes the radio to the next station worth calling, and the right-click menu of the waterfall takes it to the signal under the pointer.
Nothing is tuned by itself. In the web version only the right-click menu can tune the radio, through a small helper program on your computer.
The key for the next station and N1MM as the connection are in the desktop app.
See [Spots for loggers and radio sync](features.md#spots-for-loggers-and-radio-sync).

### Which radios and sound cards work?

Any radio whose audio reaches your computer: a sound card input, a radio's built-in USB audio codec, or a virtual
audio cable. Specific radio models have not been tested one by one. Recommended: a CW filter of roughly 500 Hz to
2.4 kHz, fast AGC or AGC off, and no overload (keep peaks below −6 dBFS; the status bar tells you when the level is
too quiet or too loud). When you let the program [read the callers of a DX](features.md#where-the-dx-really-listens), use a wide filter
and a slow AGC instead, so that the loudest caller does not hide the others. On a stereo input you can choose the left or right
channel, or their sum.

### Which input do I choose?

The one that carries your radio's sound. For a radio with USB it is the radio's own sound card, often called "USB Audio CODEC"; for a cable
from the headphone or line output it is the socket the cable is in; for an SDR program it is the virtual audio cable. The microphone of the
laptop hears only the room. Choose it in Settings, **Audio**, **Input device**, while the decoder is stopped. It is the right one when the level
meter moves with the signals. In the web version the browser first asks whether the page may use the microphone: allow it, every sound input
counts as a microphone there.

### What does "too quiet" mean?

The sound that reaches the program is very weak: for five seconds its peaks have stayed below −40 dBFS. Raise the radio's output level or the
sound card's input level, until the status bar says "good". Above −6 dBFS it says "too loud". If raising the level changes nothing,
you may have chosen [another input](#which-input-do-i-choose).

### Why is my own sending in the text?

Because the radio's sidetone comes through the same cable as the stations, and the program reads everything it hears. When it is connected to
your radio or to N1MM and these say that you are transmitting, that text raises no alarm, does not fill the exchange card and makes no spot;
in the Ragchew area the text also gets the label **mine**. To be rid of it altogether, turn down the sidetone in the sound that goes to the computer,
if your radio can do that.

### Why do I hear nothing from the program?

It does not play the received sound by itself: you listen to your radio as always. To hear the sound from the program, open the **Learn** area and switch
**Listen** on, with headphones. In the desktop app this works with a sound card and with an SDR in Receiver mode, in the web version only with a sound card.
In the Band mode of the SDR, click a signal in the picture or in the table to hear it. A WAV file that you open is read without sound.

### Can I use it with an SDR?

Audio from an SDR program through a virtual audio cable works like any other input. The program can also receive an SDR
directly (as IQ), with a "Receiver" mode that tunes one station and a "Band" mode that finds every signal.
An SDR can also listen [in the background](features.md#an-sdr-in-the-background) while you operate your radio, and tell you whom to call next.
For an RTL-SDR, Airspy, Airspy HF+, SDRplay or RX888 take the Windows package with SDR support: the libraries are in it. For an SDRplay you
also install the API of its manufacturer. For other receivers you install SoapySDR and the driver yourself. [Which file is for whom](sdr.md#which-windows-file). RTL-SDR, Airspy R2 / Mini and
Airspy HF+ have profiles in the helper (rates, gain, tuner range). The RTL-SDR Blog V3 (direct sampling) and V4 (built-in
upconverter) are meant to receive HF; a plain RTL-SDR does not.

### Does it work with my logger?

With **N1MM Logger+** it works in both directions: the decoded text goes to N1MM's CW Reader window, and the frequency, the contest and the
stations you have worked come from N1MM. Step by step: [N1MM Logger+](n1mm.md). Any logger that can connect to a DX cluster can take
the callsigns the decoder reads as spots. The decoder never writes to your log.

### Does it send spots to a cluster?

No. It is an assistant for one operator at the radio. The **All** mode decodes every CW signal in your audio
passband, but it makes no connection to the cluster network. There is an optional telnet server on your own computer
(local only, off by default) that your logger can connect to; spots from your own decoder can affect your category in
a contest (Assisted).

### Can I use it in a contest?

That depends on the contest. In some contests a CW decoder means an Assisted entry, and decoding many signals at
once (the **All** mode, spots, an SDR in the background) can be forbidden outside the Unlimited category. Four contests in the catalogue
forbid decoders altogether. For 22 of the 69 CW contests in the catalogue the program shows what the rules say about decoders, with the date they
were read. For the other CW contests and in RTTY it asks you to check. Always read the current rules yourself.

### Can I practise reading CW with it?

Yes, and on the live band: the **Learn** area (Ctrl+4) hides the decoded text for a delay you set, so you read by ear and the decoder acts
as an answer key, with replay, loop, slow-down without changing the pitch, a tone of your own, Farnsworth spacing
and a quiz. See [Modes and work areas](modes.md#learn). The answer key is the decoder's reading and can be wrong.

## How it reads

### Nothing is decoded. What should I check?

The empty text area tells you how to begin, and names a missing sound. If that is not enough:

1. **Is there any sound?** When the bottom of the window says "no sound, check the input", choose another input: Settings, **Audio**. At "level: too
   quiet" raise the radio's output level or the sound card's input level.
2. **Does the decoder listen where the signal is?** In **One** it reads one signal, the one under the line on the waterfall. Click the bright trace on the
   waterfall. When nothing has been read for ten seconds and a clear signal is at another tone, the empty text area names that tone. **All** reads every
   signal at once.
3. **Is it CW?** RTTY has a mode of its own (Ctrl+Y). The program does not read FT8 or speech.

A station that you can hardly hear in the noise may stay unread, or come with gaps: see [How accurate is it on the air?](#how-accurate-is-it-on-the-air)

### Why did a word change after I had read it?

The first reading comes at once, letter by letter, like live copy. A few seconds later, while the station is still sending, the program looks at the text again: first at what usually stands
there (**Context**), and where it was not sure, it reads the text once more from the sound (**Second opinion**).
Changed letters and digits are underlined, and the first reading of such a word is one hover away. When this happens, which parts of the program wait for it and how to
switch it off: [Second opinion](features.md#second-opinion). Why it helps: [How it reads CW](how-it-reads.md).

### How accurate is it on the air?

It depends on the signal: strength, interference, fading, the sender's fist and the speed. There is no single
number that applies to your station and your band.

What was measured: on real recordings of a contest Saturday, from one receiver, the callsign of the calling station stood in the program's text in
64.9% of 33,702 logged contacts, in most cases because the run station repeated it. Without the second opinion it was 58.7%. In more than half of
these contacts the run station was very weak at that receiver. In ordinary traffic outside contests, on two weekdays in December, the program read 53.5% of the stations that the Reverse Beacon
Network heard calling CQ and that had a signal at our receiver; without the second opinion it was 44.2%. All the numbers:
[What each idea gave](how-it-reads.md#what-each-idea-gave).

Treat the text as help, check what matters (callsigns, exchanges), and send us recordings where it fails.

### Why do I sometimes see stray characters?

In band noise with no signal (for example on a quiet band at night) the neural network can now and then print a
stray character. When the second opinion finds nothing but noise in such a piece, it takes the characters away again. In **All** mode a
busy band can produce a duplicate or junk channel. Uncertain characters are shown in grey, so you can tell them apart.

### What speeds does it handle?

The decoder is built for 8 to 50 WPM without any speed setting.

### What are =, + and \<SK\>?

Signs that are sent as one character:

| On the screen | Sent as | Meaning |
|---|---|---|
| `=` | BT, `-...-` | a pause between two thoughts, like a new line |
| `+` | AR, `.-.-.` | end of the message |
| `<SK>` | `...-.-` | end of the contact |
| `<KN>` | `-.--.` | go ahead, only the station I am in contact with |
| `<AS>` | `.-...` | wait |
| `<ERR>` | `........` | the sender made a mistake and corrects it |

### Does it read national letters?

No. It knows the letters A to Z, the digits and `/ ? . , = + -`, and the signs in the table above. A letter such as Ä, Ö, Ą or Ł comes out as other
characters.

### Why is a correct callsign without √?

**√** means only that the callsign is in the callsign list that comes with the program (Super Check Partial, made from contest logs). Many stations are
not in it: those who seldom work contests, new callsigns, special events. A callsign without √ can be right, and one with √ can still be misread as another known
callsign. In CW the marks need **Context** to be on in Settings and do not work with the classic decoder; in RTTY the list is enough.

### Why Machine Learning?

A classic decoder measures the length of each tone and gap and applies rules. That works on clean, machine-sent
signals and breaks down with fading, noise, hand keying and neighbours. A Machine Learning model (a small neural network) learns what CW sounds like
in those conditions from millions of examples, a bit like an operator gaining experience. On one hard simulated test the classic decoder gets
73% of the characters wrong, the neural network with context 9%, and with the second opinion 4%. The classic decoder is still included, for
comparison and as a fallback.

### Was it trained on real recordings?

No. The neural network was trained on simulated CW with perfect transcripts, so the decoder never learns from its own
guesses. Real recordings of CW contests are used to judge it, against public contest logs and Reverse Beacon Network spots. A new network becomes the default only
after that test.

### Does it learn from my recordings?

No. Nothing is learned automatically. If you want to help, send a short recording with an issue report.

## Your computer

### Do I need a GPU or a fast PC?

No. A normal 4-core PC is more than enough: the first reading uses well under 1% of one CPU core per signal, and the second opinion about 0.12 s of
one core for a transmission of 10 seconds. If a computer is too slow for it in the browser, the page leaves some corrections out and tells you; no sound is lost. On a noisy band at night there is more for it to do; if the fan gets loud, switch it off
([what it costs](how-it-reads.md#what-it-costs)). How the program behaves on very old or slow laptops has not been measured; reports welcome.

### Does it work on a phone?

The web version has a layout for narrow windows (up to 600 px) with larger touch targets, measured in a browser at
phone sizes. The supported browsers are still Chrome and Edge on a computer; use on real phones has not been tested.
The desktop app is for Windows only and has no phone layout.

### Does it need the internet?

No. The web version loads its files from the server at the first visit; after that it works without the internet, too, with the context and the second opinion. The desktop app connects only to what you switch on
yourself: your radio program, N1MM Logger+ or your logger, normally on the same computer. Audio and text never leave your computer.

### Where are my files?

The desktop app keeps a session log: what was read, when and on which frequency. The files are in
`Documents\ModernCwDecoder\sessions`, one folder per day; old days can be deleted automatically. The session audio archive is off until you switch
it on. Both are in Settings, **Session**. The files contain other stations' callsigns: do not publish them without consent.

### How do I start again with the default settings?

There is no button for it. In the desktop app, close the program and rename the file `%APPDATA%\ModernCwDecoder\settings.json` (paste
`%APPDATA%\ModernCwDecoder` into the address bar of the file manager). At the next start all settings are the default ones, your callsign and the input
must be entered again. The session files stay. In the web version, delete the data of this site in the browser's settings; everything the page
keeps goes with it, also its copy for work without the internet.

### Why does Windows warn me when I start it?

The program is not code-signed. If you downloaded it, compare its SHA-256 checksum with the one published next to
the download (`Get-FileHash` in PowerShell). Releases built from 2026-12-20 on also carry a build provenance attestation,
which shows that the package was built by this repository's release workflow from the tagged commit:
`gh attestation verify modern-cw-decoder-0.0.7-windows-x64.zip --repo SP9EPS/modern-cw-decoder` (needs the GitHub CLI; put in the name of the file
that you downloaded).
If the file is the right one, choose **More info** in the warning and then **Run anyway**.

### Linux? macOS?

Officially Windows only. The code builds and the tests pass on Linux, but live audio on Linux has not been tested.
macOS has not been tried. The web version is meant for Chrome or Edge on a computer.

### What does it cost?

Nothing. It is open source under the Apache License 2.0.
