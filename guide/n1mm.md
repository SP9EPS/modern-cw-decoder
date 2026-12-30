# N1MM Logger+

[Back to the README](../README.md) · [Feature manual](features.md)

The decoder and N1MM Logger+ can work together in four ways. All of them stay on your computer, each one is off until you switch it on,
and you can use any of them alone.

| What | Direction | Where |
|---|---|---|
| [Decoded text in N1MM's CW Reader window](#decoded-text-in-the-cw-reader-window) | decoder → N1MM | desktop app, web version (Chrome or Edge) |
| [What N1MM knows](#data-from-n1mm): frequency, your callsign, the contest, the stations in your log | N1MM → decoder | desktop app |
| [Tuning the radio](#tuning-the-radio-through-n1mm) to the next station, on your key or click | decoder → N1MM | desktop app |
| [Spots](#spots) of the callsigns the decoder reads, as from a DX cluster | decoder → N1MM | desktop app; web version with a small helper program |

The decoder never logs a contact, never keys your radio and never transmits.

## Decoded text in the CW Reader window

N1MM's CW Reader has a **TNC** engine that reads text from a serial port, and the decoder writes plain text to the other end of a virtual serial
port pair. This is the simplest way N1MM offers.

- The decoder writes plain ASCII, one line per transmission (a pause of about 3 seconds ends the line),
  lines ended with CR LF.
- The text is always the first reading, without the later corrections (**Context**, **Second opinion**) you see in the
  decoder's own window. N1MM cannot take a text back, and the corrections come after it.
- With a sound card every letter goes to N1MM at once. With an SDR receiver a word goes there when it is over: about a second after
  its last letter, the last word of a transmission after 2 to 3 seconds. So N1MM never gets a piece of a callsign that the receiver
  cut by going away.
- It works in **One** mode only (one text stream per port). In **All** mode writing is paused, and it resumes when
  you switch back to One.

### Set-up

1. Install a virtual serial port pair, for example **com0com**, and create a pair such as `COM15` ↔ `COM16`.
2. In N1MM Logger+, open the CW Reader window settings and choose the **TNC** engine on one end of the pair, e.g.
   `COM15`: 9600 baud, 8 data bits, no parity, 1 stop bit, no flow control, empty initialization string.
3. In Modern CW Decoder:
   - **Desktop app:** Settings (Ctrl+,), **N1MM** tab, enter the other end (e.g. `COM16`) or pick it from the
     list of detected ports, then **Connect**. The status bar shows the port state.
   - **Web version (Chrome or Edge):** Settings, **N1MM** tab, **Connect TNC port**, and choose the port in the
     browser's window.
4. Choose **One** mode and press **Start**. The text appears in N1MM's CW Reader window.

**Disconnect** closes the port at once and it stays closed until you click **Connect** again.

N1MM is normally started after the decoder, so the decoder shows an amber **waiting for N1MM** state (not an
error) until N1MM reads the port; decoding goes on and the port connects by itself. The same state appears when
you close N1MM during a session, and the text starts flowing again when you reopen it. On the web page, after a
write error, click **Connect** to continue.

### When N1MM says both ports are busy

This can happen with the web version in Chrome or Edge. The browser remembers the ports you allowed the page to use,
and if it was allowed **both ends** of the virtual pair, it can hold both, so N1MM finds its end busy too.

1. In the browser's port window, choose **only** the other end of the pair (the one N1MM does not use).
2. The page forgets earlier permissions by itself when you connect and when you disconnect. The **Forget port
   permissions** button in the **N1MM** tab does it on demand. Older browsers cannot do this; then remove the
   permissions by hand: `chrome://settings/content/serialPorts` (Edge: `edge://settings/content/serialPorts`).
3. Open the CW Reader in N1MM **before** you connect the page.

If the page says that the port is still busy after Disconnect, close the tab that holds it (or reload the page),
then restart N1MM's CW Reader. Reconnecting a device does not help with a virtual pair.

**One tab per pair of ports.** The browser keeps the permissions per site, so **Forget port permissions** (and the
forgetting that happens when you choose a port) removes them for the whole site and can cut a port that is open in
another tab of the same page. With two radios and two pairs of ports, use one tab for both, or do not use the button
in the second tab.

## Data from N1MM

N1MM can send what it knows to other programs on the same computer. The decoder takes from it:

- the **frequency and the mode** of the radio, so the waterfall shows real kilohertz without a second connection to the radio;
- whether **N1MM is transmitting**, so your own sending is not taken for a station;
- **your callsign and the contest**, if you allow it;
- the **contacts you log**: a station you have worked on this band gets the mark **B4** and is not proposed again, and the exchange card
  closes when its contact is logged (you can switch that off). If you logged the first reading and the second opinion, before or after that,
  reads another known callsign, one or two letters away, the heading of the card says so for a minute: `✓ G4XYA ≠ G4XYZ?`, or
  `✓ G4XYA · second opinion: G4XYZ` when there is room. The decoder changes nothing in your log.

### Set-up

1. In N1MM: Config, Config Ports, **Broadcast Data**. Tick **Radio** and **Contacts**, and add the address `127.0.0.1:12060`. Leave the other
   addresses there: other programs may need them.
2. In the decoder: Settings (Ctrl+,), **N1MM** tab, **Take data from N1MM (UDP)**. If port 12060 is taken by another program, enter another port
   here and add it in N1MM, too.
3. Watch the line below the switch:

| The line says | What it means |
|---|---|
| **Waiting for N1MM (port 12060)** | Nothing has come yet. Is N1MM running? Is the address in its list? |
| **N1MM: … packets, … refused** | It works. |
| **packets arrive, but without the frequency** | Tick **Radio** in Broadcast Data. |
| **port … is used by another program** | Close that program, or use another port in both places. The decoder tries again by itself. |
| **N1MM has no link to the radio** | The frequency is the one typed in N1MM, not the one of the radio. |

4. To take the radio's frequency from N1MM, press **Take the frequency from N1MM**, or choose **N1MM** in Settings, **Radio**.

### Good to know

- N1MM tells the contest with the first contact you log. The decoder knows the names of CQ WW, CQ WPX, ARRL DX, IARU, SP DX and All Asian DX in CW, and of CQ
  WW, CQ WPX and ARRL Roundup in RTTY. In other contests choose the contest by hand.
- What you change in the decoder afterwards stays: N1MM sets your callsign and the contest only when it reports a new value.
- N1MM reports only what it sends itself. It does not see a key or a PTT connected to the radio.

## Tuning the radio through N1MM

With **N1MM** as the source of the frequency and **A click may tune the radio** ticked (Settings, **Radio**), the decoder asks N1MM to tune the radio:

- **Ctrl+Enter** in the Contest area: to the [next station](features.md#next-stations); **Ctrl+R** back to where the radio stood before;
- the right-click menu of the waterfall: to the signal under the pointer.

This happens only on your key or click. The decoder does not tune while N1MM transmits, and it tells you when N1MM has no link to the radio or did not
confirm the new frequency.

- **Mind the window.** The keys work in the window of the decoder. In N1MM's own window Ctrl+Enter logs the contact.
- **Sending by hand?** With a key or a PTT connected to the radio neither N1MM nor the decoder knows that you are transmitting, and the radio can be tuned meanwhile.

## Spots

The decoder can be a small DX cluster on your own computer: in Settings, **Radio**, tick **Serve spots to a logger on this computer**. In N1MM's Telnet
window add `127.0.0.1` with the port shown there (7300 by default) and log in with any callsign. A callsign becomes a spot after the
decoder has read it twice. In a contest this is a skimmer: use it only in an Assisted category, unless the rules say otherwise.

## After the contest

The decoder keeps the contacts N1MM reports together with what it has read. One command compares the callsigns and lists the entries that
deserve a second look: [Check your log after the contest](features.md#check-your-log-after-the-contest).

## Status

N1MM showing text sent this way in its CW Reader window has been confirmed. The data from N1MM and the tuning through it were tested with recorded and
simulated messages, not yet beside a running N1MM. A long live session of the decoder
together with N1MM has not been done yet, either. If you try it, please
[report how it went](https://github.com/SP9EPS/modern-cw-decoder/issues), including your N1MM version and Windows
version.

## Contest rules

Using a CW decoder can move you to an Assisted (or similar) category, and a decoder that shows many signals at once
counts as multi-channel in some contests. For 22 of the 69 CW contests in its catalogue the decoder shows what the rules say about
decoders. For the other CW contests and in RTTY it asks you to check. The current rules of the contest are what count.
