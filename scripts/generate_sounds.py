#!/usr/bin/env python3
"""Synthesize QuickShare+ UI sounds (original, pure stdlib).

Writes 44.1 kHz / 16-bit / mono WAVs to src-tauri/sounds/. Each sound is a few soft
sine/bell partials with smooth attack and exponential release, peaking near -6 dBFS.

    python3 scripts/generate_sounds.py
"""
import math
import os
import random
import struct
import wave

SR = 44100
PEAK = 0.5  # about -6 dBFS
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src-tauri", "sounds")


def env(t, dur, attack, release):
    """Raised-cosine attack, exponential-ish decay, forced to zero at the end."""
    if t < 0 or t > dur:
        return 0.0
    a = 0.5 - 0.5 * math.cos(math.pi * min(t / attack, 1.0))
    r_t = max(0.0, t - (dur - release))
    r = 0.5 + 0.5 * math.cos(math.pi * min(r_t / release, 1.0)) if release > 0 else 1.0
    decay = math.exp(-t * 6.0 / dur)
    return a * r * decay


def tone(buf, start, freq, dur, amp, partials, attack=0.008, release=0.06, glide=0.0):
    """Add a note. partials: list of (harmonic multiple, relative amp, decay speed-up)."""
    n0 = int(start * SR)
    n = int(dur * SR)
    phase = [0.0] * len(partials)
    for i in range(n):
        t = i / SR
        f = freq * (1.0 + glide * (t / dur))
        e = env(t, dur, attack, release)
        s = 0.0
        for k, (mult, a, fast) in enumerate(partials):
            phase[k] += 2 * math.pi * f * mult / SR
            s += a * math.sin(phase[k]) * math.exp(-t * fast)
        if n0 + i < len(buf):
            buf[n0 + i] += amp * e * s


def lowpass(buf, alpha):
    y = 0.0
    for i, x in enumerate(buf):
        y += alpha * (x - y)
        buf[i] = y


def normalize(buf, peak=PEAK, fade=0.012):
    m = max(abs(x) for x in buf) or 1.0
    g = peak / m
    nf = int(fade * SR)
    for i in range(len(buf)):
        buf[i] *= g
        if i > len(buf) - nf:  # guarantee a click-free tail
            buf[i] *= (len(buf) - i) / nf
        buf[i] *= min(1.0, i / 64.0)  # and head


def write(name, buf):
    normalize(buf)
    path = os.path.join(OUT, name + ".wav")
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, x)) * 32767)) for x in buf))
    print(f"{name}.wav  {len(buf) / SR:.2f}s")


def blank(d):
    return [0.0] * int(d * SR)


GLASS = [(1, 1.0, 0.0), (2.0, 0.28, 4.0), (3.0, 0.10, 8.0), (5.4, 0.05, 14.0)]  # glassy bell
WARM = [(1, 1.0, 0.0), (2, 0.35, 2.0), (3, 0.12, 5.0)]
SOFT = [(1, 1.0, 0.0), (2, 0.18, 3.0)]


def incoming():
    b = blank(0.58)
    tone(b, 0.00, 987.77, 0.34, 0.8, GLASS, attack=0.006, release=0.12)   # B5
    tone(b, 0.13, 1318.51, 0.44, 1.0, GLASS, attack=0.006, release=0.18)  # E6
    return b


def received():
    b = blank(0.58)
    for i, f in enumerate((523.25, 659.25, 783.99)):  # C5 E5 G5
        tone(b, 0.0 + i * 0.11, f, 0.36, 0.8 + 0.1 * i, WARM, attack=0.01, release=0.14)
    return b


def sent():
    rnd = random.Random(7)
    b = blank(0.40)
    n = len(b)
    # airy band-limited noise swell (the "whoosh"), rising then gone
    noise = [rnd.uniform(-1, 1) for _ in range(n)]
    lowpass(noise, 0.22)
    hp = noise[:]
    lowpass(hp, 0.02)
    for i in range(n):
        t = i / SR
        x = noise[i] - hp[i]
        e = math.sin(math.pi * min(t / 0.26, 1.0)) ** 2 * math.exp(-max(0.0, t - 0.2) * 14)
        b[i] += 0.55 * x * e
    # little pop at the end of the whoosh
    tone(b, 0.17, 880.0, 0.2, 0.9, SOFT, attack=0.004, release=0.1, glide=0.12)
    return b


def failed():
    b = blank(0.5)
    tone(b, 0.00, 311.13, 0.3, 0.9, SOFT, attack=0.01, release=0.12)   # Eb4
    tone(b, 0.16, 233.08, 0.34, 1.0, SOFT, attack=0.01, release=0.16)  # Bb3
    lowpass(b, 0.35)
    return b


def copied():
    b = blank(0.12)
    tone(b, 0.0, 1760.0, 0.1, 1.0, [(1, 1.0, 0.0), (2.0, 0.2, 10.0)], attack=0.002, release=0.05, glide=-0.15)
    return b


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    for name, fn in (("incoming", incoming), ("received", received), ("sent", sent),
                     ("failed", failed), ("copied", copied)):
        write(name, fn())
