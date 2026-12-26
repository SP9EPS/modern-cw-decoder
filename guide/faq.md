# FAQ

[Back to the README](../README.md) · [Feature manual](features.md) · [How it reads CW](how-it-reads.md)

- **The program and your station:** [Does it transmit?](#does-it-transmit-or-key-my-radio) ·
  [Can it tune my radio?](#can-it-tune-my-radio) · [Radios and sound cards](#which-radios-and-sound-cards-work) ·
  [SDR](#can-i-use-it-with-an-sdr) · [Loggers](#does-it-work-with-my-logger) · [Spots](#does-it-send-spots-to-a-cluster) ·
  [Contests](#can-i-use-it-in-a-contest)
- **How it reads:** [Why did a word change?](#why-did-a-word-change-after-i-had-read-it) ·
  [Accuracy on the air](#how-accurate-is-it-on-the-air) · [Stray characters](#why-do-i-sometimes-see-stray-characters) ·
  [Speeds](#what-speeds-does-it-handle) · [Machine Learning](#why-machine-learning) · [Training](#was-it-trained-on-real-recordings)
- **Your computer:** [How fast a PC?](#do-i-need-a-gpu-or-a-fast-pc) · [Phones](#does-it-work-on-a-phone) ·
  [Internet](#does-it-need-the-internet) · [Files](#where-are-my-files) · [Windows warning](#why-does-windows-warn-me-when-i-start-it) ·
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

### Can I use it with an SDR?

Audio from an SDR program through a virtual audio cable works like any other input. The program can also receive an SDR
directly (IQ through SoapySDR), with a "Receiver" mode that tunes one station and a "Band" mode that finds every signal.
An SDR can also listen [in the background](features.md#an-sdr-in-the-background) while you operate your radio, and tell you whom to call next.
The SoapySDR runtime and the drivers are not shipped with the program; see [SDR](sdr.md). RTL-SDR, Airspy R2 / Mini and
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

### Why did a word change after I had read it?

The first reading comes at once, letter by letter, like live copy. When the transmission is over the program looks at it again: first at what usually stands
there (**Context**), and if it was not sure, it reads the whole transmission once more from the sound (**Second opinion**).
Changed letters and digits are underlined, and the first reading of such a word is one hover away. When this happens, which parts of the program wait for it and how to
switch it off: [Second opinion](features.md#second-opinion). Why it helps: [How it reads CW](how-it-reads.md).

### How accurate is it on the air?

It depends on the signal: strength, interference, fading, the sender's fist and the speed. There is no single
number that applies to your station and your band.

What was measured: on real recordings of a contest Saturday, from one receiver, the callsign of the calling station stood in the program's text in
64.9% of 33,702 logged contacts, in most cases because the run station repeated it. Without the second opinion it was 58.7%. In more than half of
these contacts the run station was very weak at that receiver. Ordinary traffic outside contests has not been measured, nor has a comparison with a
human operator. All the numbers:
[What each idea gave](how-it-reads.md#what-each-idea-gave).

Treat the text as help, check what matters (callsigns, exchanges), and send us recordings where it fails.

### Why do I sometimes see stray characters?

In band noise with no signal (for example on a quiet band at night) the neural network can now and then print a
stray character. When the second opinion finds nothing but noise in such a piece, it takes the characters away again. In **All** mode a
busy band can produce a duplicate or junk channel. Uncertain characters are shown in grey, so you can tell them apart.

### What speeds does it handle?

The decoder is built for 8 to 50 WPM without any speed setting.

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

No. A normal 4-core PC is more than enough: the first reading uses well under 1% of one CPU core per signal, and the second opinion about 0.11 s of
one core for a transmission of 10 seconds. On a noisy band at night there is more for it to do; if the fan gets loud, switch it off
([what it costs](how-it-reads.md#what-it-costs)). How the program behaves on very old or slow laptops has not been measured; reports welcome.

### Does it work on a phone?

The web version has a layout for narrow windows (up to 600 px) with larger touch targets, measured in a browser at
phone sizes. The supported browsers are still Chrome and Edge on a computer; use on real phones has not been tested.
The desktop app is for Windows only and has no phone layout.

### Does it need the internet?

No. The web version loads its files from the server once; after that it also works offline. The desktop app connects only to what you switch on
yourself: your radio program, N1MM Logger+ or your logger, normally on the same computer. Audio and text never leave your computer.

### Where are my files?

The desktop app keeps a session log: what was read, when and on which frequency. The files are in
`Documents\ModernCwDecoder\sessions`, one folder per day; old days can be deleted automatically. The session audio archive is off until you switch
it on. Both are in Settings, **Session**. The files contain other stations' callsigns: do not publish them without consent.

### Why does Windows warn me when I start it?

The program is not code-signed. If you downloaded it, compare its SHA-256 checksum with the one published next to
the download (`Get-FileHash` in PowerShell). Releases built from 2026-12-20 on also carry a build provenance attestation,
which shows that the package was built by this repository's release workflow from the tagged commit:
`gh attestation verify ModernCwDecoder-windows-x64.zip --repo SP9EPS/modern-cw-decoder` (needs the GitHub CLI).
If the file is the right one, choose **More info** in the warning and then **Run anyway**.

### Linux? macOS?

Officially Windows only. The code builds and the tests pass on Linux, but live audio on Linux has not been tested.
macOS has not been tried. The web version is meant for Chrome or Edge on a computer.

### What does it cost?

Nothing. It is open source under the Apache License 2.0.
