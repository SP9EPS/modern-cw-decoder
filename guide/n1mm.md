# N1MM Logger+

[Back to the README](../README.md)

Modern CW Decoder can put its decoded text into N1MM Logger+'s **CW Reader** window. It does this the simplest
way N1MM offers: N1MM's CW Reader has a **TNC** engine that reads text from a serial port, and the decoder writes
plain text to the other end of a virtual serial port pair.

## What it does and does not do

- It **writes** decoded text: plain ASCII, one line per transmission (a pause of about 3 seconds ends the line),
  lines ended with CR LF.
- The text is the raw decoder output, without the later context corrections you see in the decoder's own window.
- It works in **One** mode only (one text stream per port). In **All** mode writing is paused, and it resumes when
  you switch back to One.
- It does **not** read anything from N1MM, does **not** key your radio, and does **not** send spots. There is no UDP
  or telnet connection to N1MM.

## Set-up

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

## When N1MM says both ports are busy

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

## Status

N1MM showing text sent this way in its CW Reader window has been confirmed. A long live session of the decoder
together with N1MM has not been done yet. If you try it, please
[report how it went](https://github.com/SP9EPS/modern-cw-decoder/issues), including your N1MM version and Windows
version.

## Contest rules

Using a CW decoder can move you to an Assisted (or similar) category, and a decoder that shows many signals at once
counts as multi-channel in some contests. The decoder shows a note for each contest in its catalogue, but the
current rules of the contest are what count.
