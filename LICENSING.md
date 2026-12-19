# Licensing

rbxport is licensed as a whole under GPL-2.0-or-later. See
[`LICENSE`](LICENSE); the complete GPL text is included in
[`crates/rbl-deck/vendor/rubberband/COPYING`](crates/rbl-deck/vendor/rubberband/COPYING).

## Rubber Band

`crates/rbl-deck/vendor/rubberband` is the [Rubber Band
Library](https://breakfastquay.com/rubberband/) v4.0.0, vendored, and it is
GPL-2.0-or-later or a commercial licence from Particular Programs Ltd. This
project takes the GPL. Its own copyright and terms are in
`crates/rbl-deck/vendor/rubberband/COPYING`, unmodified.

Linking it makes the binary a combined work, so anything distributed from a
default build must comply with the GPL, including the corresponding-source
requirements.

It is here because a DJ deck needs a stretcher that holds a pitch. The WSOLA
backend written for this crate stretches tempo well and misses an interval by
25 to 50 cents, which is a key shift that puts a track in the wrong key.
Rubber Band R3 lands the same intervals inside 1.4 cents.

## Building without it

```sh
cargo build -p rbl-deck --no-default-features
```

The `rubberband` feature is on by default. With it off, `MASTER TEMPO` falls
back to the WSOLA backend and key shifting is not offered.

## cyanbox

LINK CUE's decisions in `crates/rbl-link/src/cue.rs` (when a computer asks a
mixer to take over, to go on, or sends nothing) are adapted from
[cyanbox](https://github.com/cyanreg/cyanbox)'s `src/link/cue.c`, Copyright ©
2026, Lynne, under the BSD 2-clause license. Its notice is in
[`docs/licenses/cyanbox.txt`](docs/licenses/cyanbox.txt).
