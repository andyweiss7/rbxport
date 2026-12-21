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
the next time playback starts, or when you turn the mixer's LINK CUE off and on
again while rbxport plays. Letting go of the touchscreen is not enough: the
mixer still names the CDJ as its source, and nothing on the network says the
touch has ended.

A DJM-2000nexus has no LINK CUE of its own; with a modified firmware that
gives the cue back once the CDJ stops sending, rbxport keeps offering its
audio while it plays, so it is back in the headphones as soon as the touch is
let go.

## Limits

- Only one mixer is answered at a time: the first one heard.
- rbxport must be able to bind UDP port 50004. If rekordbox is running on the
  same computer, it holds the port, and LINK CUE is unavailable.
- The packet layouts come from the community protocol analysis and from cyanbox.
  They have not been checked against a capture made for this project or on
  every mixer model. Please report the model and firmware if LINK CUE stays
  silent on your mixer.
