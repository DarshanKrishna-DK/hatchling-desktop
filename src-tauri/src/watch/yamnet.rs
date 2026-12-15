//! YAMNet, the open audio event classifier from Google Research (Apache 2.0), run in plain Rust.
//!
//! YAMNet is MobileNet v1 trained on AudioSet. It takes 0.975 s of 16 kHz mono audio, turns it
//! into a 96 x 64 log mel spectrogram and scores 521 sound classes (Laughter, Crying, Music,
//! Applause, Explosion, Scary music and so on). The weights come from the official `yamnet.h5`,
//! with batch norm folded in and stored as int8 (see `scripts/yamnet-convert.py`), so the file
//! is 3.8 MB. They are turned back into floats once, when Watch with me starts.
//!
//! One inference is about 69 million multiply-adds. The 1 x 1 convolutions, which are almost all
//! of the work, run as matrix products through `matrixmultiply` (SIMD, one thread).

use std::sync::OnceLock;

pub const SAMPLE_RATE: usize = 16_000;
/// Samples in one analysis window: 96 frames of 10 ms plus the last 25 ms window.
pub const WINDOW: usize = 15_600;
const FRAMES: usize = 96;
const BANDS: usize = 64;
const FFT: usize = 512;
const WIN_LEN: usize = 400;
const HOP: usize = 160;
pub const NUM_CLASSES: usize = 521;

static MODEL_BYTES: &[u8] = include_bytes!("../../models/yamnet-q8.bin");
static CLASS_CSV: &str = include_str!("../../models/yamnet_class_map.csv");

/// (stride, output channels) for layers 2 to 14, the depthwise separable blocks.
const BLOCKS: [(usize, usize); 13] = [
    (1, 64),
    (2, 128),
    (1, 128),
    (2, 256),
    (1, 256),
    (2, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (1, 512),
    (2, 1024),
    (1, 1024),
];

struct Tensor {
    rows: usize,
    cols: usize,
    w: Vec<f32>,
    b: Vec<f32>,
}

/// Display names of the 521 classes, in model order.
pub fn class_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        CLASS_CSV
            .lines()
            .skip(1)
            .filter(|l| !l.trim().is_empty())
            .map(|line| {
                // index,mid,display_name where display_name may be quoted and contain commas.
                let mut field = 0;
                let mut quoted = false;
                let mut name = String::new();
                for c in line.chars() {
                    match c {
                        '"' => quoted = !quoted,
                        ',' if !quoted => field += 1,
                        _ if field == 2 => name.push(c),
                        _ => {}
                    }
                }
                name
            })
            .collect()
    })
}

/// Index of a class by its exact display name.
pub fn class_index(name: &str) -> Option<usize> {
    class_names().iter().position(|n| n == name)
}

pub struct Yamnet {
    tensors: Vec<Tensor>,
    /// Per mel band: the first FFT bin it covers and the triangle's weights from there.
    mel: Vec<(usize, Vec<f64>)>,
    hann: Vec<f64>,
    fft: Fft,
    // Scratch buffers, reused between calls.
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Yamnet {
    pub fn load() -> Result<Self, String> {
        let tensors = parse(MODEL_BYTES)?;
        if tensors.len() != 2 + 2 * BLOCKS.len() || tensors.last().map(|t| t.rows) != Some(NUM_CLASSES) {
            return Err("unexpected model layout".into());
        }
        let hann = (0..WIN_LEN)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / WIN_LEN as f64).cos())
            .collect();
        let dense = mel_matrix();
        let bins = FFT / 2 + 1;
        let mel = (0..BANDS)
            .map(|b| {
                let col: Vec<f64> = (0..bins).map(|k| dense[k * BANDS + b]).collect();
                let first = col.iter().position(|&v| v > 0.0).unwrap_or(0);
                let last = col.iter().rposition(|&v| v > 0.0).unwrap_or(0);
                (first, col[first..=last.max(first)].to_vec())
            })
            .collect();
        Ok(Self { tensors, mel, hann, fft: Fft::new(FFT), a: Vec::new(), b: Vec::new() })
    }

    /// Log mel spectrogram of one window: 96 frames x 64 bands, row major. Computed in double
    /// precision: quiet bands next to a loud tone otherwise drown in rounding noise.
    pub fn log_mel(&mut self, wave: &[f32]) -> Vec<f32> {
        assert!(wave.len() >= WINDOW);
        let bins = FFT / 2 + 1;
        let mut out = vec![0.0f32; FRAMES * BANDS];
        let mut re = vec![0.0f64; FFT];
        let mut im = vec![0.0f64; FFT];
        let mut mag = vec![0.0f64; bins];
        let mut row = [0.0f64; BANDS];
        for f in 0..FRAMES {
            let start = f * HOP;
            for i in 0..FFT {
                re[i] = if i < WIN_LEN { wave[start + i] as f64 * self.hann[i] } else { 0.0 };
                im[i] = 0.0;
            }
            self.fft.run(&mut re, &mut im);
            for k in 0..bins {
                mag[k] = (re[k] * re[k] + im[k] * im[k]).sqrt();
            }
            for (r, (first, weights)) in row.iter_mut().zip(&self.mel) {
                *r = mag[*first..*first + weights.len()].iter().zip(weights).map(|(m, w)| m * w).sum();
            }
            for (o, r) in out[f * BANDS..(f + 1) * BANDS].iter_mut().zip(&row) {
                *o = (r + 0.001).ln() as f32;
            }
        }
        out
    }

    /// Class scores (0 to 1, independent sigmoids) for one 96 x 64 log mel patch.
    pub fn infer(&mut self, patch: &[f32]) -> Vec<f32> {
        let mut a = std::mem::take(&mut self.a);
        let mut b = std::mem::take(&mut self.b);
        // Layer 1: full 3 x 3 conv, 1 -> 32 channels, stride 2.
        let (mut h, mut w, mut c) = (FRAMES, BANDS, 1usize);
        a.clear();
        a.extend_from_slice(patch);
        let t = &self.tensors[0];
        let (oh, ow) = conv3x3(&a, h, w, c, t, 2, false, &mut b);
        std::mem::swap(&mut a, &mut b);
        (h, w, c) = (oh, ow, t.rows);

        for (i, &(stride, out_c)) in BLOCKS.iter().enumerate() {
            let dw = &self.tensors[1 + 2 * i];
            let (oh, ow) = conv3x3(&a, h, w, c, dw, stride, true, &mut b);
            std::mem::swap(&mut a, &mut b);
            (h, w) = (oh, ow);
            let pw = &self.tensors[2 + 2 * i];
            debug_assert_eq!((pw.rows, pw.cols), (out_c, c));
            pointwise(&a, h * w, pw, &mut b);
            std::mem::swap(&mut a, &mut b);
            c = out_c;
        }

        // Global average pool, then the classifier.
        let positions = (h * w) as f32;
        let mut emb = vec![0.0f32; c];
        for p in 0..h * w {
            for (e, v) in emb.iter_mut().zip(&a[p * c..(p + 1) * c]) {
                *e += v;
            }
        }
        emb.iter_mut().for_each(|e| *e /= positions);
        let head = self.tensors.last().unwrap();
        let scores = (0..head.rows)
            .map(|k| {
                let row = &head.w[k * head.cols..(k + 1) * head.cols];
                let z: f32 = row.iter().zip(&emb).map(|(x, y)| x * y).sum::<f32>() + head.b[k];
                1.0 / (1.0 + (-z).exp())
            })
            .collect();
        self.a = a;
        self.b = b;
        scores
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Tensor>, String> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], String> {
        let s = bytes.get(at..at + n).ok_or("model file is truncated")?;
        at += n;
        Ok(s)
    };
    if take(8)? != b"YAMNETQ8" {
        return Err("not a YAMNet int8 file".into());
    }
    let u32_at = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize;
    let version = u32_at(take(4)?);
    if version != 1 {
        return Err(format!("unknown model version {version}"));
    }
    let count = u32_at(take(4)?);
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let rows = u32_at(take(4)?);
        let cols = u32_at(take(4)?);
        let scales: Vec<f32> =
            take(rows * 4)?.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let q = take(rows * cols)?;
        let mut w = Vec::with_capacity(rows * cols);
        for r in 0..rows {
            w.extend(q[r * cols..(r + 1) * cols].iter().map(|&v| v as i8 as f32 * scales[r]));
        }
        let b = take(rows * 4)?.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        out.push(Tensor { rows, cols, w, b });
    }
    Ok(out)
}

/// TensorFlow "same" padding: output size and the padding before the first row or column.
fn same(n: usize, stride: usize) -> (usize, isize) {
    let out = n.div_ceil(stride);
    let total = ((out - 1) * stride + 3).saturating_sub(n);
    (out, (total / 2) as isize)
}

/// 3 x 3 convolution in HWC layout with bias and ReLU. Depthwise (one filter per channel) or,
/// for the first layer, a full conv from one input channel to `t.rows` channels.
#[allow(clippy::too_many_arguments)]
fn conv3x3(x: &[f32], h: usize, w: usize, c: usize, t: &Tensor, stride: usize, depthwise: bool, out: &mut Vec<f32>) -> (usize, usize) {
    let (oh, pad_t) = same(h, stride);
    let (ow, pad_l) = same(w, stride);
    let oc = t.rows;
    out.clear();
    out.resize(oh * ow * oc, 0.0);
    // Weights as [tap][channel], so the inner loop runs over contiguous channels.
    let mut k = vec![0.0f32; 9 * oc];
    for ch in 0..oc {
        for tap in 0..9 {
            k[tap * oc + ch] = t.w[ch * 9 + tap];
        }
    }
    for oy in 0..oh {
        for ox in 0..ow {
            let o = &mut out[(oy * ow + ox) * oc..(oy * ow + ox + 1) * oc];
            o.copy_from_slice(&t.b);
            for dy in 0..3 {
                let iy = (oy * stride) as isize + dy as isize - pad_t;
                if iy < 0 || iy >= h as isize {
                    continue;
                }
                for dx in 0..3 {
                    let ix = (ox * stride) as isize + dx as isize - pad_l;
                    if ix < 0 || ix >= w as isize {
                        continue;
                    }
                    let kk = &k[(dy * 3 + dx) * oc..(dy * 3 + dx + 1) * oc];
                    let base = (iy as usize * w + ix as usize) * c;
                    if depthwise {
                        let xi = &x[base..base + c];
                        for ((o, &xv), &kv) in o.iter_mut().zip(xi).zip(kk) {
                            *o += xv * kv;
                        }
                    } else {
                        let xv = x[base];
                        for (o, &kv) in o.iter_mut().zip(kk) {
                            *o += xv * kv;
                        }
                    }
                }
            }
            o.iter_mut().for_each(|v| *v = v.max(0.0));
        }
    }
    (oh, ow)
}

/// Up to this many positions, 1 x 1 convolutions use plain dot products instead of a packed
/// matrix product (see `pointwise`). Measured: 8 (the last two layers) is fastest.
const DIRECT_MAX: usize = 8;

/// 1 x 1 convolution: (positions x Cin) times the weights (Cout x Cin, used transposed), plus bias, ReLU.
fn pointwise(x: &[f32], positions: usize, t: &Tensor, out: &mut Vec<f32>) {
    let (cout, cin) = (t.rows, t.cols);
    if positions <= DIRECT_MAX {
        // The deep layers have few positions and many weights: one pass over the weights with
        // dot products is faster than packing them for a matrix product.
        out.clear();
        out.resize(positions * cout, 0.0);
        for o in 0..cout {
            let wr = &t.w[o * cin..(o + 1) * cin];
            for p in 0..positions {
                let v = dot(&x[p * cin..(p + 1) * cin], wr) + t.b[o];
                out[p * cout + o] = v.max(0.0);
            }
        }
        return;
    }
    out.clear();
    out.reserve(positions * cout);
    for _ in 0..positions {
        out.extend_from_slice(&t.b);
    }
    // SAFETY: the slices hold exactly positions*cin, cout*cin and positions*cout floats, and
    // the strides below describe row-major (positions x cin), (cin x cout) seen through the
    // (cout x cin) weights, and row-major (positions x cout).
    unsafe {
        matrixmultiply::sgemm(
            positions,
            cin,
            cout,
            1.0,
            x.as_ptr(),
            cin as isize,
            1,
            t.w.as_ptr(),
            1,
            cin as isize,
            1.0,
            out.as_mut_ptr(),
            cout as isize,
            1,
        );
    }
    out.iter_mut().for_each(|v| *v = v.max(0.0));
}

/// Dot product with eight running sums, so the compiler can use SIMD.
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            // SAFETY: the CPU supports AVX2 and FMA, checked just above.
            return unsafe { dot_avx2(a, b) };
        }
    }
    dot_plain(a, b)
}

#[inline(always)]
fn dot_plain(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0.0f32; 16];
    let (ca, cb) = (a.chunks_exact(16), b.chunks_exact(16));
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        for i in 0..16 {
            acc[i] = x[i].mul_add(y[i], acc[i]);
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in ra.iter().zip(rb) {
        s += x * y;
    }
    s
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_avx2(a: &[f32], b: &[f32]) -> f32 {
    dot_plain(a, b)
}

/// The same mel filter bank as `tf.signal.linear_to_mel_weight_matrix` (HTK mel scale, the DC
/// bin left out), 125 Hz to 7.5 kHz, as (257 x 64).
fn mel_matrix() -> Vec<f64> {
    let bins = FFT / 2 + 1;
    let mel = |hz: f64| 1127.0 * (1.0 + hz / 700.0).ln();
    let (lo, hi) = (mel(125.0), mel(7500.0));
    let edges: Vec<f64> = (0..BANDS + 2).map(|i| lo + (hi - lo) * i as f64 / (BANDS + 1) as f64).collect();
    let mut m = vec![0.0f64; bins * BANDS];
    for k in 1..bins {
        let f = mel(8000.0 * k as f64 / (bins - 1) as f64);
        for b in 0..BANDS {
            let (l, c, u) = (edges[b], edges[b + 1], edges[b + 2]);
            let v = ((f - l) / (c - l)).min((u - f) / (u - c)).max(0.0);
            m[k * BANDS + b] = v;
        }
    }
    m
}

/// A small in-place radix-2 FFT for one fixed power-of-two size.
struct Fft {
    n: usize,
    cos: Vec<f64>,
    sin: Vec<f64>,
    rev: Vec<usize>,
}

impl Fft {
    fn new(n: usize) -> Self {
        assert!(n.is_power_of_two());
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let (cos, sin) = (0..n / 2)
            .map(|i| {
                let a = -2.0 * std::f64::consts::PI * i as f64 / n as f64;
                (a.cos(), a.sin())
            })
            .unzip();
        Self { n, cos, sin, rev }
    }

    fn run(&self, re: &mut [f64], im: &mut [f64]) {
        let n = self.n;
        for i in 0..n {
            let j = self.rev[i];
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for start in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (wr, wi) = (self.cos[k * step], self.sin[k * step]);
                    let (a, b) = (start + k, start + k + len / 2);
                    let tr = re[b] * wr - im[b] * wi;
                    let ti = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            len <<= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(scores: &[f32], n: usize) -> Vec<(usize, f32)> {
        let mut idx: Vec<usize> = (0..scores.len()).collect();
        idx.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
        idx.into_iter().take(n).map(|i| (i, scores[i])).collect()
    }

    #[test]
    fn class_map_has_521_names() {
        assert_eq!(class_names().len(), NUM_CLASSES);
        assert_eq!(class_index("Laughter"), Some(13));
        assert_eq!(class_index("Chuckle, chortle"), Some(18));
        assert_eq!(class_index("Silence"), Some(494));
    }

    #[test]
    fn fft_matches_a_plain_dft() {
        let fft = Fft::new(16);
        let x: Vec<f64> = (0..16).map(|i| ((i * 7 % 5) as f64) - 2.0).collect();
        let (mut re, mut im) = (x.clone(), vec![0.0; 16]);
        fft.run(&mut re, &mut im);
        for k in 0..16 {
            let (mut r, mut i) = (0.0f64, 0.0f64);
            for (n, v) in x.iter().enumerate() {
                let a = -2.0 * std::f64::consts::PI * (k * n) as f64 / 16.0;
                r += v * a.cos();
                i += v * a.sin();
            }
            assert!((re[k] - r).abs() < 1e-9 && (im[k] - i).abs() < 1e-9);
        }
    }

    #[test]
    fn silence_is_silence() {
        let mut m = Yamnet::load().unwrap();
        let patch = m.log_mel(&vec![0.0; WINDOW]);
        let s = m.infer(&patch);
        assert_eq!(top(&s, 1)[0].0, class_index("Silence").unwrap());
    }

    /// Matches the numpy reference in scripts/yamnet-convert.py (float weights):
    /// a 440 Hz sine at half scale scores Telephone 0.997, Dial tone 0.990, Alarm 0.977.
    #[test]
    fn sine_matches_reference() {
        let mut m = Yamnet::load().unwrap();
        let wave: Vec<f32> =
            (0..WINDOW).map(|i| (0.5 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / 16000.0).sin()) as f32).collect();
        let patch = m.log_mel(&wave);
        let s = m.infer(&patch);
        let t = top(&s, 3);
        assert_eq!(t.iter().map(|x| x.0).collect::<Vec<_>>(), vec![383, 387, 382], "{t:?}");
        // int8 weights in numpy give 0.996, 0.990, 0.975.
        assert!((t[0].1 - 0.996).abs() < 0.01 && (t[1].1 - 0.990).abs() < 0.01 && (t[2].1 - 0.975).abs() < 0.01, "{t:?}");
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn timing() {
        let mut m = super::Yamnet::load().unwrap();
        let wave: Vec<f32> = (0..super::WINDOW).map(|i| ((i * 7919 % 1000) as f32 / 1000.0 - 0.5) * 0.3).collect();
        let mut p = Vec::new();
        let mut mel = f64::MAX;
        for _ in 0..40 {
            let t = std::time::Instant::now();
            p = m.log_mel(&wave);
            mel = mel.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        let mut best = f64::MAX;
        for _ in 0..40 {
            let t = std::time::Instant::now();
            std::hint::black_box(m.infer(&p));
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("BENCH log_mel {mel:.2} ms, infer best {best:.2} ms");
    }
}
