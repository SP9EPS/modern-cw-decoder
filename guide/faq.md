# FAQ

[Back to the README](../README.md)

### Does it transmit or key my radio?

No. It only receives. The only output is text: on screen, in files you choose to save, and optionally on a serial
port for N1MM.

### Which radios and sound cards work?

Any radio whose audio reaches your computer: a sound card input, a radio's built-in USB audio codec, or a virtual
audio cable. Specific radio models have not been tested one by one. Recommended: a CW filter of roughly 500 Hz to
2.4 kHz, fast AGC or AGC off, and no overload (keep peaks below −6 dBFS; the status bar tells you when the level is
too quiet or too loud). On a stereo input you can choose the left or right channel, or their sum.

### Can I use it with an SDR?

Audio from an SDR program through a virtual audio cable should work like any other input, but this has not been
tested one by one. Receiving an SDR directly (IQ through SoapySDR, with a "Receiver" mode that tunes one station and
a "Band" mode that finds every signal) is **experimental**: it works on a simulated receiver and on files, but has
not yet been run on a real device, and the SoapySDR runtime and drivers are not shipped with the program. Do not
count on it. RTL-SDR, Airspy R2 / Mini and Airspy HF+ have profiles in the helper (rates, gain, tuner range), also
only tested on a simulated module so far. The RTL-SDR Blog V3 (direct sampling) and V4 (built-in upconverter) are meant
to receive HF; a plain RTL-SDR does not. This is untested on real hardware.

### Does it send spots to a cluster?

No. It is an assistant for one operator at the radio. The **All** mode decodes every CW signal in your audio
passband, but it makes no connection to the cluster network. There is an optional telnet server on your own computer
(local only, off by default) that your logger can connect to; spots from your own decoder can affect your category in
a contest (Assisted).

### Can I practise reading CW with it?

Yes: the **Learn** area (Ctrl+4) hides the decoded text for a delay you set, so you read by ear and the decoder acts
as an answer key, with replay, loop, slow-down without changing the pitch, a tone of your own, Farnsworth spacing
and a quiz. See [Modes and work areas](modes.md#learn). The answer key is the decoder's reading and can be wrong.

### Why Machine Learning?

A classic decoder measures the length of each tone and gap and applies rules. That works on clean, machine-sent
signals and breaks down with fading, noise, hand keying and neighbours. A Machine Learning model (a small neural network) learns what CW sounds like
in those conditions from millions of examples, a bit like an operator gaining experience. On the project's hardest simulated test set the neural decoder makes
about 10% character errors and the classic decoder about 73%. The classic decoder is still included, for
comparison and as a fallback.

### Was it trained on real recordings?

No. The model was trained on simulated CW with perfect transcripts, so the decoder never learns from its own
guesses. Real band recordings are used to judge it: recordings from CW contests, scored automatically against Reverse Beacon Network spots. A model only becomes the default
after that test.

### How accurate is it on the air?

It depends on the signal: strength, interference, fading, the sender's fist and the speed. There is no single
number that applies to your station and your band. Treat the text as help, check what matters (callsigns,
exchanges), and send us recordings where it fails.

### Why do I sometimes see stray characters?

In band noise with no signal (for example on a quiet band at night) the neural decoder can now and then print a
stray character. Very short gaps between words can merge two words, and after a long silence the first character
of a transmission can be lost. In **All** mode a busy band can produce a duplicate or junk channel. Uncertain
characters are shown in grey, so you can tell them apart.

### Do I need a GPU or a fast PC?

No. A normal 4-core PC is more than enough: the neural decoder uses well under 1% of one CPU core per signal.
How it behaves on very old or slow laptops has not been measured; reports welcome.

### What speeds does it handle?

The decoder is built for 8 to 50 WPM without any speed setting.

### Does it work on a phone?

The web version has a layout for narrow windows (up to 600 px) with larger touch targets, measured in a browser at
phone sizes. The supported browsers are still Chrome and Edge on a computer; use on real phones has not been tested.
The desktop app is for Windows only and has no phone layout.

### Does it need the internet?

The desktop app makes no network connections. The web version loads its files from the server once; after that it
also works offline. Audio and text never leave your computer.

### Does it learn from my recordings?

No. Nothing is learned automatically. If you want to help, send a short recording with an issue report.

### Can I use it in a contest?

That depends on the contest. In many contests a CW decoder means an Assisted entry, and decoding many signals at
once (the **All** mode) can be forbidden outside the Unlimited category. The program shows a note for each contest
in its catalogue, with the date it was checked, but always read the current rules.

### Where are my files?

If you switch on the session log or the session audio archive (Settings, Session), the files go to
`Documents\ModernCwDecoder\sessions` by default, one folder per day; old days can be deleted automatically. They
contain other stations' callsigns: do not publish them without consent.

### Why does Windows warn me when I start it?

The program is not code-signed. If you downloaded it, compare its SHA-256 checksum with the one published next to
the download (`Get-FileHash` in PowerShell).

### Linux? macOS?

Officially Windows only. The code builds and the tests pass on Linux, but live audio on Linux has not been tested.
macOS has not been tried. The web version is meant for Chrome or Edge on a computer.

### What does it cost?

Nothing. It is open source under the Apache License 2.0.
