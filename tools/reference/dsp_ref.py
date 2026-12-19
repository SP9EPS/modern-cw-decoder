#!/usr/bin/env python3
"""Reference (float64, slow, obviously-correct) implementation of the
channelizer and FeatV1 feature extractor defined in SPEC §7-§9.

Usage:
    python3 tools/reference/dsp_ref.py            # regenerate testdata/golden/*
    python3 tools/reference/dsp_ref.py --check    # verify committed files

The Rust implementation in crates/cw-dsp must reproduce the golden files
within the tolerances given in SPEC §9.5. Do not edit the golden
files by hand; if SPEC changes, change this script and regenerate.
"""
import sys
from pathlib import Path
import numpy as np

FS = 8000
DECIM = 16
CH_TAPS = 257
CH_CUTOFF_HZ = 150.0
HOP_BB = 2
RES = [(16, 1), (32, 3), (64, 6)]   # (window length N, K): bins -K..K are features
NOISE_N = 16
NOISE_SIDES = [[-3, -2], [2, 3]]   # bins of the lower and upper noise side
NOISE_PCT = 0.2
REF_WINDOW = 1000
REF_UPDATE = 25
EPS = 1e-12
CLAMP_LO, CLAMP_HI, SCALE = -3.0, 12.0, 4.0


def channel_fir():
    m = np.arange(CH_TAPS) - (CH_TAPS - 1) / 2
    fc = CH_CUTOFF_HZ / FS
    h = 2 * fc * np.sinc(2 * fc * m)
    h *= 0.54 - 0.46 * np.cos(2 * np.pi * np.arange(CH_TAPS) / (CH_TAPS - 1))
    return h / h.sum()


def channelize(x, f0):
    """x: real audio at 8 kHz. Returns complex baseband at 500 Hz.
    b[m] = sum_{j=0}^{256} h[j] * z[16 m - j],  z[n] = x[n] exp(-j 2 pi f0 n / FS),
    z[n] = 0 for n < 0.  len(b) = ceil(len(x) / 16)."""
    n = np.arange(len(x))
    z = x * np.exp(-2j * np.pi * f0 * n / FS)
    h = channel_fir()
    y = np.convolve(z, h)[: len(x)]
    return y[::DECIM]


def hann(N):
    return 0.5 - 0.5 * np.cos(2 * np.pi * (np.arange(N) + 0.5) / N)


def bin_power(b_padded, c, N, ks):
    """Power of bins ks for the window of length N centred at baseband index c.
    b_padded has 32 zeros prepended, so index c maps to c + 32."""
    w = hann(N)
    seg = b_padded[c + 32 - N // 2: c + 32 + N // 2] * w
    n = np.arange(N) - N // 2
    out = []
    for k in ks:
        X = np.sum(seg * np.exp(-2j * np.pi * k * n / N))
        out.append((X.real ** 2 + X.imag ** 2) / np.sum(w ** 2))
    return np.array(out)


def percentile(v):
    """Element floor(NOISE_PCT * (n - 1)) of v sorted ascending."""
    srt = np.sort(v)
    return srt[int(np.floor(NOISE_PCT * (len(srt) - 1)))]


def features(b):
    """b: complex baseband. Returns float array [n_frames, 23]."""
    M = len(b)
    if M < 32:
        return np.zeros((0, 23))
    n_frames = (M - 32) // HOP_BB + 1
    bp = np.concatenate([np.zeros(32, complex), b])
    feats = np.zeros((n_frames, 23))
    side = np.zeros((n_frames, 2))
    ref = 0.0
    for i in range(n_frames):
        c = HOP_BB * i
        row = []
        for N, K in RES:
            row.append(bin_power(bp, c, N, range(-K, K + 1)))
        row = np.concatenate(row)
        for s, ks in enumerate(NOISE_SIDES):
            side[i, s] = np.log(np.mean(bin_power(bp, c, NOISE_N, ks)) + EPS)
        if i % REF_UPDATE == 0:
            lo = max(0, i - (REF_WINDOW - 1))
            ref = max(percentile(side[lo: i + 1, 0]), percentile(side[lo: i + 1, 1]))
        feats[i] = np.clip(np.log(row + EPS) - ref, CLAMP_LO, CLAMP_HI) / SCALE
    return feats


def test_signal():
    """3 s of 8 kHz audio: keyed 600 Hz tone + weaker 680 Hz keyed tone + noise."""
    rng = np.random.default_rng(20261115)
    n = np.arange(3 * FS)
    t = n / FS
    key1 = ((t % 0.24) < 0.06) | (((t % 0.24) >= 0.12) & ((t % 0.24) < 0.18) & (t % 0.96 > 0.48))
    key1 &= t > 0.5
    key2 = ((t + 0.03) % 0.4) < 0.25
    x = 0.20 * key1 * np.cos(2 * np.pi * 600.0 * t + 0.3)
    x += 0.05 * key2 * np.cos(2 * np.pi * 680.0 * t + 1.1)
    x += rng.normal(0.0, 0.05, len(n))
    return x.astype(np.float32)


def main():
    out = Path(__file__).resolve().parents[2] / "testdata" / "golden"
    check = "--check" in sys.argv
    if check:
        x = np.fromfile(out / "chan_input_8k.f32", dtype="<f4")
    else:
        x = test_signal()
    b = channelize(x.astype(np.float64), 605.0)
    f = features(b)
    bb = np.stack([b.real, b.imag], axis=1).astype("<f4")
    ff = f.astype("<f4")
    if check:
        b0 = np.fromfile(out / "chan_bb_expected.f32", dtype="<f4").reshape(-1, 2)
        f0 = np.fromfile(out / "feat_v1_expected.f32", dtype="<f4").reshape(-1, 23)
        assert np.array_equal(b0, bb) and np.array_equal(f0, ff), "golden mismatch"
        print("golden files OK")
        return
    out.mkdir(parents=True, exist_ok=True)
    x.astype("<f4").tofile(out / "chan_input_8k.f32")
    bb.tofile(out / "chan_bb_expected.f32")
    ff.tofile(out / "feat_v1_expected.f32")
    print(f"input {len(x)} samples, baseband {len(b)} samples, features {f.shape}")
    print("feature min/max/mean:", f.min(), f.max(), f.mean())


if __name__ == "__main__":
    main()
