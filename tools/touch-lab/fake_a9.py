#!/usr/bin/env python3
"""fake_a9.py: poses as a DJM-A9 on Pro DJ Link and records what the CDJ-3000s
send it as Touch Cue / Touch Preview audio. A lab for the LINK CUE touch relay:
try a variant in seconds, without rebuilding rbxport.

Quit rbxport first (it uses the same ports). Python 3 only, no packages;
runs on macOS, Windows and Linux (on Windows, allow it through the firewall).

    python3 fake_a9.py --ip 192.168.1.27            # DJM-A9 as number 33
    python3 fake_a9.py --ip 192.168.1.27 --unicast  # seen by the CDJs only
    python3 fake_a9.py --ip 192.168.1.27 --claim     # with the A9's power-on claims

Opened with no option (a double-click), it runs the whole test by itself, 45 s
a try: a DJM-A9 numbered 33 told to the CDJ-3000s only, 50 times a second, to
outtalk the real mixer (which speaks every 1.5 s, and never hears the A9).
This gets touch audio from both CDJs with the real mixer undisturbed, but ON
AIR blinks, even with the real mixer's ON AIR repeated 50 times a second (a
blocked real mixer sends no ON AIR at all). The tries look for why: 1) the
A9 silent (does it blink anyway?), 2) the A9 answering each of the real
mixer's keep-alives at once, 3) plus the A9's own mixer status, 4) the A9
with the real mixer's MAC.
Touch the waveforms on both CDJs during each try. Ctrl+C to stop early. Each player's touch audio is written to touch_<player>.wav
next to the script, and every line is also written to fake_a9.log.

Packet layouts: Deep Symmetry's dysentery (touch_audio.adoc, by nudge) and
cueline's captures of a real DJM-A9 (dev/tools/rig/prodjlink.py, Apache-2.0).
Test away from a set: a second mixer on the link can upset the real one.
"""

import argparse
import os
import re
import socket
import struct
import subprocess
import sys
import threading
import time
import wave

MAGIC = b"Qspt1WmJOL"
NAME = "DJM-A9"
P_ANNOUNCE, P_BEAT, P_STATUS, P_TOUCH = 50000, 50001, 50002, 50004
HERE = os.path.dirname(os.path.abspath(__file__))
LOG = open(os.path.join(HERE, "fake_a9.log"), "a", buffering=1)


def log(*parts):
    line = time.strftime("%H:%M:%S") + "  " + " ".join(str(p) for p in parts)
    print(line, flush=True)
    LOG.write(line + "\n")


def fail(message):
    log("ERREUR:", message)
    raise SystemExit(1)


def find_ip(wait=15):
    """This computer's address on the link: hear any Pro DJ Link device on
    50000, then ask the system which of our addresses reaches it."""
    log("recherche du reseau Pro DJ Link (jusqu'a %d s)..." % wait)
    s = bind("", P_ANNOUNCE)
    s.settimeout(1)
    end = time.monotonic() + wait
    while time.monotonic() < end:
        try:
            d, (src, _) = s.recvfrom(2048)
        except socket.timeout:
            continue
        if d.startswith(MAGIC):
            s.close()
            probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            probe.connect((src, P_ANNOUNCE))
            ip = probe.getsockname()[0]
            probe.close()
            log("appareil Pro DJ Link entendu a %s ; cet ordinateur y est %s" % (src, ip))
            return ip
    s.close()
    fail("aucun appareil Pro DJ Link entendu : ce PC est-il branche sur le meme switch que la table et les CDJ, "
         "et le pare-feu laisse-t-il passer Python ?")


def hexs(data, n=0x40):
    return " ".join("%02x" % b for b in data[:n])


def name20(name):
    return name.encode()[:20].ljust(20, b"\0")


def hdr(kind, dev, body, sub=0):
    """50001/50002/50004 layout: kind @0x0a, name @0x0b, 01 @0x1f, sub @0x20, device @0x21, len @0x22."""
    return MAGIC + bytes([kind]) + name20(NAME) + bytes([1, sub, dev]) + struct.pack(">H", len(body)) + body


def ann(kind, body, sub=2):
    """50000 layout: kind @0x0a, 00 @0x0b, name @0x0c, 01 @0x20, sub @0x21, total length @0x22."""
    head = MAGIC + bytes([kind, 0]) + name20(NAME) + bytes([1, sub])
    return head + struct.pack(">H", len(head) + 2 + len(body)) + body


def keep_alive(dev, mac, ip, peers, args):
    """A real DJM-A9's keep-alive (cueline): 0x25=02, 0x34=03, 0x35=31."""
    p = bytearray(0x36)
    p[:10] = MAGIC
    p[0x0A] = 0x06
    p[0x0C:0x20] = name20(NAME)
    p[0x20], p[0x21] = 1, args.gen
    p[0x22:0x24] = struct.pack(">H", 0x36)
    p[0x24], p[0x25] = dev, 0x02
    p[0x26:0x2C] = mac
    p[0x2C:0x30] = ip
    p[0x30], p[0x34], p[0x35] = peers, args.kind, args.caps
    return bytes(p)


def mac_of(ip):
    """The MAC of the interface holding `ip`: ipconfig /all on Windows, ifconfig elsewhere."""
    if os.name == "nt":
        out = subprocess.run(["ipconfig", "/all"], capture_output=True).stdout.decode("latin-1")
        mac = None
        for line in out.splitlines():
            if line and not line[0].isspace():
                mac = None  # a new adapter
            m = re.search(r"([0-9A-Fa-f]{2}(?:-[0-9A-Fa-f]{2}){5})", line)
            if m:
                mac = m.group(1)
            if re.search(r"\b%s\b" % re.escape(ip), line) and mac:
                return bytes(int(x, 16) for x in mac.split("-"))
    else:
        out = subprocess.run(["ifconfig"], capture_output=True).stdout.decode("latin-1")
        for block in re.split(r"\n(?=\S)", out):
            if re.search(r"inet (addr:)?%s\b" % re.escape(ip), block):
                m = re.search(r"(?:ether|HWaddr)\s+([0-9a-fA-F:]{17})", block)
                if m:
                    return bytes(int(x, 16) for x in m.group(1).split(":"))
    fail("aucune carte reseau n'a l'adresse %s : verifie --ip (ipconfig ou ifconfig la montre)" % ip)


def bind(ip, port, any_addr=True):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    if hasattr(socket, "SO_REUSEPORT"):
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    try:
        s.bind(("" if any_addr else ip, port))
    except OSError as e:
        fail("le port %d est deja pris (%s) : quitte rbxport et rekordbox d'abord" % (port, e))
    return s


class Lab:
    def __init__(self, args):
        self.args = args
        self.ip = socket.inet_aton(args.ip)
        self.mac = bytes(int(x, 16) for x in args.mac.split(":")) if args.mac else mac_of(args.ip)
        self.bcast = args.broadcast or ".".join(args.ip.split(".")[:3] + ["255"])
        self.ann = bind(args.ip, P_ANNOUNCE)
        self.touch = bind(args.ip, P_TOUCH)
        self.status = bind(args.ip, P_STATUS)
        self.beat = bind(args.ip, P_BEAT)
        self.posing = not args.auto  # the automatic run poses only during a try
        self.onair = {}         # source ip -> on-air packets heard this try
        self.relayed = 0
        self.last_onair = None  # the real mixer's latest ON AIR packet
        self.onair_style = None # None: each ON AIR repeated once; "a9"/"raw": the latest one, 50 times a second
        self.reactive = False   # answer each of the real mixer's keep-alives at once, A9 keep-alive + ON AIR
        self.send_mixer_status = False  # the A9's own mixer status (kind 29 on 50002) to the CDJs
        self.use_mixer_mac = False      # the A9's keep-alive carries the real mixer's MAC (and this PC's IP)
        self.last_ka = None     # the A9 keep-alive last sent to the CDJs
        self.mixer_talk = 0     # the real mixer's claims (02/04) this try: it is re-joining the link
        self.mixer_ka = 0       # the real mixer's keep-alives this try: still on the link as 33
        self.devices = {}       # number -> (name, ip, type)
        self.real_mac = {}      # number -> its MAC, from its keep-alive
        self.first_broadcast = False
        self.real_ka = {}       # number -> its raw keep-alive
        self.variant = None     # the automatic run's keep-alive variant, a dict
        self.seen_ka = set()
        self.seen_touch = set()
        self.counter = 1000
        self.elected = 0
        self.wavs = {}
        self.counts = {}
        self.total = {}
        self.protests = 0
        self.lock = threading.Lock()
        self.run = True

    # ---- announce port: keep-alives in and out
    def claims(self):
        """A real DJM-A9's power-on number claims, for the number now in use."""
        for kind in (0x00, 0x02, 0x04):
            for k in (1, 2, 3):
                if kind == 0x00:
                    body = bytes([k, 3]) + self.mac
                elif kind == 0x02:
                    body = self.ip + self.mac + bytes([self.args.number, k, 3, 1])
                else:
                    body = bytes([self.args.number, k])
                self.ann.sendto(ann(kind, body), (self.bcast, P_ANNOUNCE))
                time.sleep(0.3)
        log("power-on claims sent as number", self.args.number)

    def announce_loop(self):
        if self.args.claim:
            self.claims()
        while self.run:
            if not self.posing:
                time.sleep(0.2)
                continue
            peers = max(1, len(self.devices))
            mac, ip = self.mac, self.ip
            real = self.devices.get(self.args.number)
            if self.args.clone and real:
                # the real mixer's own address in the A9's keep-alive: the CDJs keep one address for 33
                mac, ip = self.real_mac.get(self.args.number, mac), socket.inet_aton(real[1])
            if self.use_mixer_mac and self.args.number in self.real_mac:
                mac = self.real_mac[self.args.number]
            packet = keep_alive(self.args.number, mac, ip, peers, self.args)
            self.last_ka = packet
            v = self.variant
            if v:
                packet = self.variant_keep_alive(v, peers)
                if packet is None:
                    time.sleep(0.2)
                    continue
                self.ann.sendto(packet, (self.bcast, P_ANNOUNCE))
                time.sleep(v["every"])
                continue
            if self.first_broadcast:
                self.first_broadcast = False
                self.ann.sendto(packet, (self.bcast, P_ANNOUNCE))
                log("une seule annonce a tout le reseau (pour que les CDJ adoptent l'A9)")
            elif self.args.unicast:
                # to the CDJ-3000s only: the real mixer never hears a second 33
                for _, ip in self.cdjs():
                    self.ann.sendto(packet, (ip, P_ANNOUNCE))
            else:
                self.ann.sendto(packet, (self.bcast, P_ANNOUNCE))
            time.sleep(self.args.every)

    def variant_keep_alive(self, v, peers):
        """The keep-alive of one variant of the automatic run, built from the real mixer's."""
        real = self.real_ka.get(self.args.number)
        if real is None:
            return None
        if v["copy"]:
            # the real mixer's own keep-alive, its compatibility byte set as an A9's
            p = bytearray(real)
        else:
            p = bytearray(keep_alive(self.args.number, self.mac, self.ip, peers, self.args))
            p[0x2C:0x30] = real[0x2C:0x30] if v["ip"] == "mixer" else self.ip
            p[0x26:0x2C] = real[0x26:0x2C] if v["mac"] == "mixer" else self.mac
        p[0x35] = 0x31
        return bytes(p)

    def hear_announce(self):
        self.ann.settimeout(0.5)
        while self.run:
            try:
                d, (src, port) = self.ann.recvfrom(2048)
            except socket.timeout:
                continue
            if not d.startswith(MAGIC) or src == self.args.ip:
                continue
            kind = d[0x0A]
            if kind == 0x06 and len(d) >= 0x36:
                num, typ = d[0x24], d[0x34]
                name = d[0x0C:0x20].split(b"\0")[0].decode(errors="replace")
                if num == 33 and "A9" not in name:
                    with self.lock:
                        self.mixer_ka += 1
                    if self.posing and self.reactive and self.last_ka:
                        # the CDJs just heard the real mixer: the A9 at once, then its ON AIR
                        onair = (self.onair_packet(self.last_onair)
                                 if self.last_onair and self.args.relay_onair and self.onair_style else None)
                        for _, ip in self.cdjs():
                            self.ann.sendto(self.last_ka, (ip, P_ANNOUNCE))
                            if onair:
                                self.beat.sendto(onair, (ip, P_BEAT))
                self.devices[num] = (name, src, typ)
                self.real_mac[num] = bytes(d[0x26:0x2C])
                self.real_ka[num] = bytes(d[:0x36])
                if num not in self.seen_ka:
                    self.seen_ka.add(num)
                    log("device heard:", num, name, src, "type %02x" % typ, "| keep-alive", hexs(d, 0x36))
            elif kind in (0x00, 0x02, 0x04, 0x05, 0x08, 0x07):
                with self.lock:
                    if kind == 0x08:
                        self.protests += 1
                    elif kind in (0x02, 0x04):
                        self.mixer_talk += 1
                log("announce kind %02x from %s:" % (kind, src), hexs(d))

    # ---- status port: just log what is sent to the 'mixer'
    def hear_status(self):
        self.status.settimeout(0.5)
        seen = set()
        while self.run:
            try:
                d, (src, port) = self.status.recvfrom(2048)
            except socket.timeout:
                continue
            if not d.startswith(MAGIC) or src == self.args.ip:
                continue
            key = (src, d[0x0A])
            if key not in seen:
                seen.add(key)
                cd = "0xcd=%02x" % d[0xCD] if len(d) > 0xCD else ""
                log("status kind %02x from %s len %d %s" % (d[0x0A], src, len(d), cd))

    # ---- beat port: the real mixer's ON AIR packets, optionally repeated as the DJM-A9
    def hear_beat(self):
        self.beat.settimeout(0.5)
        seen = set()
        while self.run:
            try:
                d, (src, port) = self.beat.recvfrom(2048)
            except socket.timeout:
                continue
            if not d.startswith(MAGIC) or src == self.args.ip:
                continue
            kind = d[0x0A]
            if (src, kind) not in seen:
                seen.add((src, kind))
                log("50001 kind %02x from %s len %d:" % (kind, src, len(d)), hexs(d, 0x40))
            if kind != 0x03:
                continue
            with self.lock:
                self.onair[src] = self.onair.get(src, 0) + 1
            if self.devices.get(d[0x21], ("", ""))[1] == src:
                self.last_onair = d
            if self.posing and self.args.relay_onair and self.devices.get(d[0x21], ("", ""))[1] == src:
                # the real mixer's ON AIR, sent again from the address the CDJs now take as the mixer's
                packet = self.onair_packet(d)
                for _, ip in self.cdjs():
                    self.beat.sendto(packet, (ip, P_BEAT))
                with self.lock:
                    self.relayed += 1

    def onair_packet(self, d):
        """The real mixer's ON AIR as the A9 says it ("a9"), or exactly as the mixer sent it."""
        if self.onair_style == "a9":
            n = struct.unpack(">H", d[0x22:0x24])[0]
            return hdr(0x03, self.args.number, d[0x24:0x24 + n], sub=d[0x20])
        if self.onair_style == "on":
            # every channel on air, whatever the real mixer says: is the blinking ours or the mixer's?
            return hdr(0x03, self.args.number, bytes([1, 1, 1, 1]) + bytes(5) + bytes([1, 1]) + bytes(6), sub=0x03)
        if self.onair_style == "six":
            # the six-channel ON AIR of the DJM-V10 era (dysentery): subtype 03, 0x11 bytes,
            # F1-F4, five zeros, F5 F6, six zeros
            return hdr(0x03, self.args.number, bytes(d[0x24:0x28]) + bytes(5) + bytes(2) + bytes(6), sub=0x03)
        return d

    def mixer_status_loop(self):
        """The A9's mixer status (kind 29 on 50002, 0x38 bytes, as dysentery lays it out), 5 times a second."""
        while self.run:
            time.sleep(0.2)
            if not (self.posing and self.send_mixer_status):
                continue
            n = self.args.number
            body = (bytes([n, 0, 0, 0x00]) + bytes.fromhex("00100000") + bytes.fromhex("8000")
                    + struct.pack(">H", 12000) + bytes.fromhex("7fffffff") + bytes.fromhex("00100000") + bytes([0, 0, 0xFF, 0]))
            packet = hdr(0x29, n, body)
            for _, ip in self.cdjs():
                self.status.sendto(packet, (ip, P_STATUS))

    def onair_repeat_loop(self):
        """The real mixer's latest ON AIR, to the CDJs 50 times a second: whenever they
        hear the real mixer and then the A9 again, ON AIR is back within 20 ms."""
        while self.run:
            time.sleep(0.02)
            d = self.last_onair
            if self.onair_style == "on":
                d = d or b""
            if not (self.posing and self.args.relay_onair and self.onair_style and d is not None):
                continue
            packet = self.onair_packet(d)
            for _, ip in self.cdjs():
                self.beat.sendto(packet, (ip, P_BEAT))

    # ---- touch port: timing out, audio in
    def cdjs(self):
        return [(n, ip) for n, (name, ip, typ) in self.devices.items() if typ == 1 and "3000" in name]

    def timing_loop(self):
        nxt = time.monotonic()
        while self.run:
            self.counter += 1
            if self.posing and not self.args.no_timing:
                pkt = hdr(0x20, self.args.number, struct.pack(">IBB", self.counter & 0xFFFFFFFF, 1, self.elected))
                for _, ip in self.cdjs():
                    self.touch.sendto(pkt, (ip, P_TOUCH))
            nxt += 0.007
            time.sleep(max(0, nxt - time.monotonic()))

    def hear_touch(self):
        self.touch.settimeout(0.5)
        while self.run:
            try:
                d, (src, port) = self.touch.recvfrom(4096)
            except socket.timeout:
                continue
            if src == self.args.ip or not d.startswith(MAGIC):
                continue
            kind, dev = d[0x0A], d[0x21]
            if (src, kind) not in self.seen_touch:
                self.seen_touch.add((src, kind))
                log("!!! first packet kind %02x on 50004 from %s (player %d) len %d:" % (kind, src, dev, len(d)), hexs(d))
            if kind != 0x1E or len(d) < 0x2C:
                continue
            engage = d[0x24]
            if dev != self.elected and engage:
                log(">>> player %d asks for the cue (engage); handing it over" % dev)
                self.touch.sendto(hdr(0x1F, self.args.number, b""), (src, P_TOUCH))
                self.elected = dev
            pcm = d[0x2C:0x2C + 0x540]
            with self.lock:
                self.counts[dev] = self.counts.get(dev, 0) + 1
                self.total[dev] = self.total.get(dev, 0) + 1
                if any(pcm):
                    w = self.wavs.get(dev)
                    if w is None:
                        w = wave.open(os.path.join(HERE, "touch_%d.wav" % dev), "wb")
                        w.setnchannels(2)
                        w.setsampwidth(2)
                        w.setframerate(48000)
                        self.wavs[dev] = w
                        log(">>> sound from player %d: recording touch_%d.wav" % (dev, dev))
                    w.writeframes(pcm)

    def onair_loop(self):
        """ON AIR as the mixer sends it (kind 03 on 50001, broadcast), channels from --onair."""
        while self.run:
            time.sleep(0.2)
            if self.posing and self.args.onair:
                flags = [1 if ch in self.args.onair else 0 for ch in (1, 2, 3, 4)]
                self.beat.sendto(hdr(0x03, self.args.number, bytes(flags) + bytes(5), sub=2), (self.bcast, P_BEAT))

    def solo(self, seconds):
        """The real mixer off the link: this computer is the only mixer, a DJM-A9 numbered 33."""
        real = self.devices.get(self.args.number)
        if real and "A9" not in real[0]:
            log("ATTENTION : la vraie table (%s, %s) est encore sur le reseau ! Debranche son cable reseau, "
                "attends 10 s et relance ce script." % (real[0], real[1]))
            return
        self.args.number, self.args.unicast, self.args.every, self.args.onair = 33, False, 1.5, [2, 3]
        with self.lock:
            self.total, self.protests = {}, 0
        log("=" * 70)
        log("ESSAI UNIQUE (%d s) : ce PC est la seule table du reseau, une DJM-A9, et allume ON AIR des voies 2 et 3" % seconds)
        log("PENDANT CET ESSAI : 1) TOUCHE LES WAVEFORMS DES DEUX CDJ, PLUSIEURS FOIS  2) REGARDE SI ON AIR S'ALLUME SUR LES DEUX CDJ ET RESTE ALLUME")
        log("=" * 70)
        self.posing = True
        self.claims()
        time.sleep(seconds)
        self.posing = False
        with self.lock:
            got, protests = dict(self.total), self.protests
        log("=" * 70)
        log("RESULTAT : son des CDJ %s, protestations %d" % (got or "AUCUN", protests))
        log("termine : rebranche la table, envoie fake_a9.log et dis si ON AIR etait allume et stable sur les deux CDJ")

    def numbers(self, tries, seconds, rest=25):
        """Tries each (number, text) in turn, broadcast as a DJM-A9 with this computer's address."""
        found = []
        for i, (number, text) in enumerate(tries, 1):
            self.args.number, self.args.unicast, self.args.every = number, False, 1.5
            self.elected = 0
            with self.lock:
                self.total, self.protests, self.mixer_talk = {}, 0, 0
            log("=" * 70)
            log("ESSAI %d/%d (%d s) : DJM-A9 numero %d -- %s" % (i, len(tries), seconds, number, text))
            log("PENDANT CET ESSAI : TOUCHE LES WAVEFORMS DES DEUX CDJ, PLUSIEURS FOIS")
            log("=" * 70)
            self.posing = True
            time.sleep(seconds)
            self.posing = False
            with self.lock:
                got, protests, talk = dict(self.total), self.protests, self.mixer_talk
            log("fin de l'essai %d : son des CDJ %s | protestations de la table %d | re-annonces de la table %d"
                % (i, got or "aucun", protests, talk))
            found.append((i, number, got, protests, talk))
            if i < len(tries):
                log("pause de %d s : silence, la table et les CDJ se calment" % rest)
                time.sleep(rest)
        log("=" * 70)
        for i, number, got, protests, talk in found:
            log("RESULTAT essai %d (A9 numero %d) : son des CDJ %s, protestations %d, re-annonces de la table %d"
                % (i, number, got or "AUCUN", protests, talk))
        log("termine : envoie les lignes RESULTAT")

    def flood(self, tries, seconds, rest=15):
        """Each try a dict: text, and silent (the A9 says nothing: the control), or the A9 #33 to
        the CDJs only 50 times a second with the real mixer's ON AIR repeated, plus reactive,
        status and mac (see __init__). The user says, try by try, whether ON AIR blinked."""
        found = []
        for i, t in enumerate(tries, 1):
            self.args.number, self.args.unicast, self.args.every, self.args.relay_onair = 33, True, 0.02, True
            self.onair_style = t.get("onair", "a9")
            self.args.relay_onair = self.onair_style is not None
            self.reactive, self.send_mixer_status, self.use_mixer_mac = t.get("reactive", False), t.get("status", False), t.get("mac", False)
            self.elected = 0
            with self.lock:
                self.total, self.protests, self.mixer_talk, self.relayed, self.mixer_ka = {}, 0, 0, 0, 0
            log("=" * 70)
            log("ESSAI %d/%d (%d s) : %s" % (i, len(tries), seconds, t["text"]))
            log("PENDANT CET ESSAI : 1) TOUCHE LES WAVEFORMS DES DEUX CDJ  2) REGARDE SI ON AIR CLIGNOTE, ET A QUEL RYTHME")
            log("=" * 70)
            self.posing = not t.get("silent", False)
            time.sleep(seconds)
            self.posing, self.onair_style, self.reactive, self.send_mixer_status, self.use_mixer_mac = False, None, False, False, False
            with self.lock:
                got, protests, talk, ka = dict(self.total), self.protests, self.mixer_talk, self.mixer_ka
            log("fin de l'essai %d : son des CDJ %s | protestations %d | re-annonces de la table %d | keep-alives de la table %d"
                % (i, got or "aucun", protests, talk, ka))
            found.append((i, t["text"], got, protests, talk))
            if i < len(tries):
                log("pause de %d s : silence (note si ON AIR clignotait)" % rest)
                time.sleep(rest)
        log("=" * 70)
        for i, text, got, protests, talk in found:
            log("RESULTAT essai %d (%s) : son des CDJ %s, protestations %d, re-annonces %d" % (i, text, got or "AUCUN", protests, talk))
        log("termine : envoie les lignes RESULTAT et dis, pour chaque essai, si ON AIR clignotait (et a quel rythme)")

    def report_loop(self):
        while self.run:
            time.sleep(5)
            with self.lock:
                counts, self.counts = self.counts, {}
            cdjs = ", ".join("%d@%s" % c for c in self.cdjs()) or "none yet"
            if not self.posing:
                continue
            log("as DJM-A9 #%d | CDJ-3000s: %s | audio packets in 5 s: %s | elected: %d"
                % (self.args.number, cdjs, counts or "none", self.elected))

    def sequence(self, phases, seconds):
        """Runs each try, `seconds` each, with a pause between them, then stops."""
        found = []
        for i, (clone, relay, once, text) in enumerate(phases, 1):
            self.args.number, self.args.claim, self.args.unicast = 33, False, True
            self.args.clone, self.args.relay_onair, self.first_broadcast = clone, relay, once
            self.elected = 0
            with self.lock:
                self.total, self.protests, self.mixer_talk, self.onair, self.relayed = {}, 0, 0, {}, 0
            log("=" * 70)
            log("ESSAI %d/%d (%d s) : %s" % (i, len(phases), seconds, text))
            log("PENDANT CET ESSAI : 1) TOUCHE LES WAVEFORMS DES DEUX CDJ  2) REGARDE SI ON AIR CLIGNOTE  3) REGARDE SI RBXPORT GARDE LA TABLE")
            log("=" * 70)
            self.posing = True
            time.sleep(seconds)
            self.posing = False
            with self.lock:
                got, protests, talk, onair, relayed = dict(self.total), self.protests, self.mixer_talk, dict(self.onair), self.relayed
            log("fin de l'essai %d : son des CDJ %s | protestations de la table %d | la table se re-annonce %d fois | ON AIR de la table %s | ON AIR repetes %d"
                % (i, got or "aucun", protests, talk, onair or "aucun", relayed))
            found.append((i, got, protests, talk, onair, relayed))
            if i < len(phases):
                log("pause de 20 s : la fausse A9 se tait, les CDJ retrouvent la vraie table (note ce que tu as vu)")
                time.sleep(20)
        log("=" * 70)
        for i, got, protests, talk, onair, relayed in found:
            log("RESULTAT essai %d : son des CDJ %s, protestations %d, re-annonces de la table %d, ON AIR repetes %d"
                % (i, got or "AUCUN", protests, talk, relayed))
        log("termine : envoie fake_a9.log (et ecoute touch_*.wav s'il y en a)")

    def variants(self, variants, seconds, rest=25):
        """Tries each keep-alive variant, broadcast, `seconds` each, `rest` s of silence between."""
        found = []
        for i, v in enumerate(variants, 1):
            self.args.number, self.args.relay_onair = 33, v.get("relay", False)
            self.elected = 0
            with self.lock:
                self.total, self.protests, self.mixer_talk, self.onair, self.relayed = {}, 0, 0, {}, 0
            log("=" * 70)
            log("ESSAI %d/%d (%d s) : %s" % (i, len(variants), seconds, v["text"]))
            log("PENDANT CET ESSAI : 1) TOUCHE LES WAVEFORMS DES DEUX CDJ  2) REGARDE SI ON AIR CLIGNOTE  3) REGARDE SI RBXPORT GARDE LA TABLE")
            log("=" * 70)
            self.variant, self.posing = v, True
            time.sleep(seconds)
            self.variant, self.posing = None, False
            with self.lock:
                got, protests, talk = dict(self.total), self.protests, self.mixer_talk
            log("fin de l'essai %d : son des CDJ %s | protestations de la table %d | la table se re-annonce %d fois"
                % (i, got or "aucun", protests, talk))
            found.append((i, v["text"], got, protests, talk))
            if i < len(variants):
                log("pause de %d s : silence, la table et les CDJ se calment (note ce que tu as vu)" % rest)
                time.sleep(rest)
        log("=" * 70)
        for i, text, got, protests, talk in found:
            log("RESULTAT essai %d (%s) : son des CDJ %s, protestations %d, re-annonces de la table %d"
                % (i, text, got or "AUCUN", protests, talk))
        log("termine : envoie fake_a9.log, et dis pour chaque essai si ON AIR clignotait et si rbxport gardait la table")

    def start(self, phases=None, seconds=30, variants=None, solo=False, tries=None, flood=None):
        log("fake DJM-A9 #%d on %s (mac %s), broadcast %s; variant gen=%02x kind=%02x caps=%02x every=%.1fs%s"
            % (self.args.number, self.args.ip, self.mac.hex(":"), self.bcast, self.args.gen, self.args.kind,
               self.args.caps, self.args.every, ", NO timing" if self.args.no_timing else ""))
        for f in (self.announce_loop, self.hear_announce, self.hear_status, self.hear_beat, self.timing_loop,
                  self.hear_touch, self.report_loop, self.onair_loop, self.onair_repeat_loop,
                  self.mixer_status_loop):
            threading.Thread(target=f, daemon=True).start()
        try:
            if flood:
                time.sleep(5)  # hear the devices first, silent
                self.flood(flood, seconds)
            elif tries:
                time.sleep(5)  # hear the devices first, silent
                self.numbers(tries, seconds)
            elif solo:
                time.sleep(5)  # hear the devices first, silent
                self.solo(seconds)
            elif variants:
                time.sleep(5)  # hear the devices first, silent
                self.variants(variants, seconds)
            elif phases:
                time.sleep(5)  # hear the devices first, silent
                self.sequence(phases, seconds)
            else:
                while True:
                    time.sleep(1)
        except KeyboardInterrupt:
            pass
        finally:
            self.run = False
            with self.lock:
                for w in self.wavs.values():
                    w.close()
            log("arrete")


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--ip", help="this computer's address on the link, e.g. 192.168.1.27 (default: found by itself)")
    a.add_argument("--mac", help="this Mac's MAC on the link (default: read from ifconfig)")
    a.add_argument("--broadcast", help="the link's broadcast address (default: x.y.z.255)")
    a.add_argument("--number", type=int, default=33, help="the DJM-A9's device number (33, as the real ones; the CDJs ignore 34)")
    a.add_argument("--claim", action="store_true", help="send the A9's power-on number claims first")
    a.add_argument("--every", type=float, default=2.0, help="seconds between keep-alives (A9: 2.0)")
    a.add_argument("--gen", type=lambda v: int(v, 0), default=0x02, help="keep-alive byte 0x21 (A9: 0x02)")
    a.add_argument("--kind", type=lambda v: int(v, 0), default=0x03, help="keep-alive byte 0x34 (A9: 0x03)")
    a.add_argument("--caps", type=lambda v: int(v, 0), default=0x31, help="keep-alive byte 0x35 (A9: 0x31)")
    a.add_argument("--unicast", action="store_true", help="announce the DJM-A9 to the CDJ-3000s only, not to the whole link")
    a.add_argument("--clone", action="store_true", help="put the real mixer's IP and MAC in the A9's keep-alive")
    a.add_argument("--relay-onair", action="store_true", help="send the real mixer's ON AIR packets again from this computer")
    a.add_argument("--onair", type=lambda v: [int(c) for c in v.split(",")], default=[],
                   help="channels to show ON AIR, e.g. 2,3 (only with the real mixer off the link)")
    a.add_argument("--no-timing", action="store_true", help="send no timing: see whether a touch alone sends anything")
    a.add_argument("--seconds", type=int, default=30, help="length of each try in the automatic run")
    auto = len(sys.argv) == 1  # opened by a double-click: the whole test, by itself
    args = a.parse_args()
    args.auto = auto
    log("fake_a9 demarre (%s, Python %s)" % (sys.platform, sys.version.split()[0]))
    if not args.ip:
        args.ip = find_ip()
    if auto:
        log("test automatique : 2 essais de 30 s ; l'A9 dit a tous les CDJ 'ON AIR' en permanence")
        Lab(args).start(flood=[
            dict(reactive=True, onair="on", text="ON AIR FORCE ALLUME par l'A9 : LAISSE LES FADERS DES VOIES 2 ET 3 EN HAUT"),
            dict(reactive=True, onair="on", text="ON AIR FORCE ALLUME par l'A9 : BAISSE LES FADERS DES VOIES 2 ET 3 A ZERO"),
        ], seconds=30)
    else:
        Lab(args).start()


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        pass
    except Exception as e:  # anything else, logged rather than lost with the window
        import traceback
        log("ERREUR inattendue:", e)
        LOG.write(traceback.format_exc())
    finally:
        if os.name == "nt":
            input("Appuie sur Entree pour fermer cette fenetre.")
