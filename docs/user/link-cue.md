# LINK CUE

LINK CUE sends what rbxport plays to the headphone cue of a DJM mixer on the
LINK network, as rekordbox's Link Monitor does. You can then preview a track on
the computer and hear it in the mixer's headphones, without loading it on a
player.

## Turning it on

1. Turn LINK on and connect the computer to the mixer's network.
2. In **Preferences › Audio**, check **LINK MONITOR › Use "LINK MONITOR" of
   Pioneer DJ Mixers**, as in rekordbox. The setting is kept between launches.
3. Press **LINK CUE** on the mixer, then play a track on a deck or in the
   browser's preview.

While it is checked, the decks and the preview play into the mixer
instead of the computer's audio output. Uncheck it to hear them on the computer
again. The LINK panel's mixer cell lights its **LINK CUE** lamp while the
mixer's button is on.

## Mixers

The mixer must take LINK CUE audio from a computer: the DJM-900NXS, the
DJM-900NXS2, the DJM-V10, the DJM-A9 and models like them. The DJM sends rbxport
a timing packet every 7 ms on UDP port 50004, and rbxport answers each with the
next 7 ms of 48 kHz audio, so the mixer's clock paces playback. An all-in-one
unit such as the XDJ-RX3 has its own LINK CUE for its own preview player and
takes no audio from a computer.

A CDJ-3000 that uses touch cue takes the mixer's cue over. rbxport takes it back
the next time playback starts.

## CDJ-3000 Touch Cue on older mixers (experimental)

A CDJ-3000 streams its Touch Cue and Touch Preview only to a mixer that asks it
to: the DJM-900NXS2, the DJM-V10 and the DJM-A9. A DJM-2000 or a DJM-900NXS
takes LINK CUE audio from a computer but never asks a player.

Check **Preferences › Audio › LINK MONITOR › Relay CDJ-3000 Touch Cue to mixers
without it (experimental)** and rbxport does the mixer's part for the CDJ-3000s:
it passes each timing packet the mixer sends it on to every CDJ-3000 on the
link, in the mixer's name, hands the cue to the player you touch, and plays the
audio that player sends into the mixer's LINK CUE as its own. While a CDJ-3000
sends sound it comes ahead of rbxport's own playback.

Press **LINK CUE** on the mixer, then touch a CDJ-3000's waveform. LINK must be
on and the mixer must already hear rbxport, as for LINK MONITOR.

This has not yet been tried on hardware. A player might only take timing from
the mixer itself. The log files (`~/Library/Application
Support/rbxport/logs` on macOS) say how far it got: `touch relay: passing the
mixer's timing to a CDJ-3000`, then `touch relay: first audio from a player`
and `touch relay: player elected`. Leave it unchecked with a DJM-900NXS2, V10
or A9: those ask the players themselves.

## Limits

- Only one mixer is answered at a time: the first one heard.
- rbxport must be able to bind UDP port 50004. If rekordbox is running on the
  same computer, it holds the port, and LINK CUE is unavailable.
- The packet layouts come from the community protocol analysis and from cyanbox.
  They have not been checked against a capture made for this project or on
  every mixer model. Please report the model and firmware if LINK CUE stays
  silent on your mixer.

### Touch Preview study (read probe)

While a CDJ reads a track from rbxport, the log notes how it moves through
the file: `touch probe: new file`, `touch probe: jump` (the player went to a
new place, `at_pct` of the file) and `touch probe: run` (a stretch read in
one go, with its speed). A touch on a waveform is expected to show as a jump
followed by a short run. These lines are only for study; they change nothing.

### The relay's DJM-A9

A CDJ-3000 sends its touch audio only to a mixer that supports it. While the
relay is on, rbxport also announces itself as a "DJM-A9" numbered 33 (the
players ignore any other number) and passes the real mixer's timing to the
CDJ-3000s under that name. The real mixer, also 33, objects with "number in
use" announcements; rbxport ignores them. With two mixers on the
link a CDJ may show channel state or fader start oddly: test it away from a
set, and uncheck the option to make the DJM-A9 go away.
