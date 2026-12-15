"""Convert the official YAMNet Keras weights (yamnet.h5, Apache 2.0) into the small int8 file
Hatchling Desktop embeds (src-tauri/models/yamnet-q8.bin).

  python scripts/yamnet-convert.py path/to/yamnet.h5 src-tauri/models/yamnet-q8.bin

Get yamnet.h5 from https://storage.googleapis.com/audioset/yamnet.h5 (linked from
https://github.com/tensorflow/models/tree/master/research/audioset/yamnet). Needs numpy and h5py.

What it does:
- folds each batch norm (center=True, scale=False, epsilon=1e-4) into the conv before it,
  so every layer becomes conv + bias + ReLU;
- stores each layer's weights as int8 with one float scale per output channel, plus a float bias.

File layout (little endian): b"YAMNETQ8", u32 version (1), u32 tensor count, then per tensor:
u32 rows, u32 cols, f32 scale[rows], i8 data[rows * cols], f32 bias[rows].
Rows are output channels. Tensors in order: layer1 conv (32 x 9, kernel rows then columns),
then for layers 2 to 14 a depthwise conv (C x 9) and a pointwise conv (Cout x Cin), then the
classifier (521 x 1024).

Pass --check to also run the float and the int8 network in numpy on a few test sounds and
print how closely they agree.
"""
import struct
import sys

import h5py
import numpy as np

EPS = 1e-4
LAYERS = [  # (kind, stride, filters), the same table as yamnet.py
    ("conv", 2, 32),
    ("sep", 1, 64), ("sep", 2, 128), ("sep", 1, 128), ("sep", 2, 256), ("sep", 1, 256),
    ("sep", 2, 512), ("sep", 1, 512), ("sep", 1, 512), ("sep", 1, 512), ("sep", 1, 512),
    ("sep", 1, 512), ("sep", 2, 1024), ("sep", 1, 1024),
]


def get(f, path):
    return np.array(f[path], dtype=np.float32)


def fold(f, layer, part, kernel_name):
    base = f"{layer}/{part}"
    k = get(f, f"{base}/{base}/{kernel_name}:0")
    bn = f"{base}/bn"
    beta = get(f, f"{bn}/{bn}/beta:0")
    mean = get(f, f"{bn}/{bn}/moving_mean:0")
    var = get(f, f"{bn}/{bn}/moving_variance:0")
    inv = 1.0 / np.sqrt(var + EPS)
    return k, inv, beta - mean * inv


def load(path):
    """Return the float network as a list of (rows x cols matrix, bias)."""
    f = h5py.File(path, "r")
    tensors = []
    k, inv, b = fold(f, "layer1", "conv", "kernel")  # (3, 3, 1, 32)
    w = k[:, :, 0, :].reshape(9, 32).T * inv[:, None]
    tensors.append((w, b))
    for i in range(2, 15):
        k, inv, b = fold(f, f"layer{i}", "depthwise_conv", "depthwise_kernel")  # (3, 3, C, 1)
        c = k.shape[2]
        w = k[:, :, :, 0].reshape(9, c).T * inv[:, None]
        tensors.append((w, b))
        k, inv, b = fold(f, f"layer{i}", "pointwise_conv", "kernel")  # (1, 1, Cin, Cout)
        w = k[0, 0].T * inv[:, None]  # (Cout, Cin)
        tensors.append((w, b))
    w = get(f, "logits/logits/kernel:0").T  # (521, 1024)
    b = get(f, "logits/logits/bias:0")
    tensors.append((w, b))
    return tensors


def quantize(w):
    scale = np.abs(w).max(axis=1) / 127.0
    scale[scale == 0] = 1.0
    q = np.clip(np.round(w / scale[:, None]), -127, 127).astype(np.int8)
    return q, scale.astype(np.float32)


def write(tensors, out):
    with open(out, "wb") as fh:
        fh.write(b"YAMNETQ8")
        fh.write(struct.pack("<II", 1, len(tensors)))
        for w, b in tensors:
            q, s = quantize(w)
            fh.write(struct.pack("<II", *w.shape))
            fh.write(s.astype("<f4").tobytes())
            fh.write(q.tobytes())
            fh.write(b.astype("<f4").tobytes())


# ---------- numpy reference (for --check) ----------

def mel_matrix():
    sr, nfft, bands, lo, hi = 16000.0, 512, 64, 125.0, 7500.0
    mel = lambda hz: 1127.0 * np.log(1.0 + hz / 700.0)
    freqs = np.linspace(0.0, sr / 2, nfft // 2 + 1)[1:]
    m = mel(freqs)[:, None]
    edges = np.linspace(mel(lo), mel(hi), bands + 2)
    lower, center, upper = edges[:-2][None], edges[1:-1][None], edges[2:][None]
    w = np.maximum(0.0, np.minimum((m - lower) / (center - lower), (upper - m) / (upper - center)))
    return np.vstack([np.zeros((1, bands)), w]).astype(np.float32)


def log_mel_patch(wave):
    """wave: 15600 samples at 16 kHz -> (96, 64)."""
    win = (0.5 - 0.5 * np.cos(2 * np.pi * np.arange(400) / 400)).astype(np.float32)
    frames = np.stack([wave[i * 160:i * 160 + 400] * win for i in range(96)])
    mag = np.abs(np.fft.rfft(frames, n=512))
    return np.log(mag @ mel_matrix() + 0.001)


def pad_same(x, stride):
    h, w = x.shape[:2]
    def p(n):
        out = -(-n // stride)
        total = max((out - 1) * stride + 3 - n, 0)
        return total // 2, total - total // 2
    return np.pad(x, (p(h), p(w), (0, 0)))


def conv3(x, w, b, stride, depthwise):
    xp = pad_same(x, stride)
    h = -(-x.shape[0] // stride)
    wd = -(-x.shape[1] // stride)
    out = np.zeros((h, wd, w.shape[0]), np.float32)
    k = w.reshape(w.shape[0], 3, 3)
    for dy in range(3):
        for dx in range(3):
            patch = xp[dy:dy + h * stride:stride, dx:dx + wd * stride:stride, :]
            if depthwise:
                out += patch * k[:, dy, dx]
            else:
                out += patch[..., :1] * k[:, dy, dx]
    return np.maximum(out + b, 0)


def forward(tensors, patch):
    x = patch[:, :, None]
    x = conv3(x, *tensors[0], LAYERS[0][1], False)
    t = 1
    for kind, stride, _ in LAYERS[1:]:
        x = conv3(x, *tensors[t], stride, True)
        w, b = tensors[t + 1]
        x = np.maximum(x @ w.T + b, 0)
        t += 2
    emb = x.mean(axis=(0, 1))
    w, b = tensors[t]
    return 1 / (1 + np.exp(-(emb @ w.T + b)))


def check(tensors):
    import csv, os
    names = [r[2] for r in csv.reader(open(os.path.join(os.path.dirname(sys.argv[1]), "yamnet_class_map.csv")))][1:]
    deq = []
    for w, b in tensors:
        q, s = quantize(w)
        deq.append((q.astype(np.float32) * s[:, None], b))
    t = np.arange(15600) / 16000.0
    rng = np.random.default_rng(1)
    tests = {
        "silence": np.zeros(15600, np.float32),
        "sine 440": (0.5 * np.sin(2 * np.pi * 440 * t)).astype(np.float32),
        "noise": (0.1 * rng.standard_normal(15600)).astype(np.float32),
    }
    for path in sys.argv[3:]:
        if path != "--check":
            tests[path] = np.fromfile(path, "<f4")[:15600]
    for name, wave in tests.items():
        patch = log_mel_patch(wave)
        a, b = forward(tensors, patch), forward(deq, patch)
        top = np.argsort(-a)[:3]
        print(f"{name:>10}: float top {[(names[i], round(float(a[i]), 3)) for i in top]}")
        print(f"{'':>10}  int8 top {[(names[i], round(float(b[i]), 3)) for i in np.argsort(-b)[:3]]}  max diff {np.abs(a - b).max():.4f}")
        if name == "sine 440":
            print("sine 440 top5 for the Rust test:", [(int(i), float(a[i])) for i in np.argsort(-a)[:5]])


if __name__ == "__main__":
    tensors = load(sys.argv[1])
    write(tensors, sys.argv[2])
    if "--check" in sys.argv:
        check(tensors)
