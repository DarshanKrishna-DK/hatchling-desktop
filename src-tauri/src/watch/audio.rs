//! System audio capture, turned into 16 kHz mono for the classifier.
//!
//! Windows: WASAPI loopback on the default output device (what you hear, no permission needed).
//! macOS: ScreenCaptureKit audio (needs the Screen Recording permission), see `audio_mac.rs`.
//!
//! Audio is only held in memory, for about two seconds, and only while something is playing.
//! Nothing is written to disk or sent anywhere.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use super::yamnet::SAMPLE_RATE;

/// Keep at most this many 16 kHz samples waiting (2 s). Older audio is dropped.
const MAX_PENDING: usize = 2 * SAMPLE_RATE;

/// Shared between the capture thread and the analysis loop.
#[derive(Clone, Default)]
pub struct Sink {
    pending: Arc<Mutex<Vec<f32>>>,
    /// Set by the capture side when it fails for good (device gone, permission refused).
    pub failed: Arc<Mutex<Option<String>>>,
}

impl Sink {
    pub fn push(&self, samples: &[f32]) {
        if let Ok(mut p) = self.pending.lock() {
            p.extend_from_slice(samples);
            if p.len() > MAX_PENDING {
                let drop = p.len() - MAX_PENDING;
                p.drain(..drop);
            }
        }
    }
    pub fn take(&self) -> Vec<f32> {
        self.pending.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default()
    }
    pub fn fail(&self, why: String) {
        if let Ok(mut f) = self.failed.lock() {
            *f = Some(why);
        }
    }
}

pub struct Capture {
    pub sink: Sink,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    #[cfg(target_os = "macos")]
    mac: Option<super::audio_mac::Stream>,
}

impl Capture {
    /// Start capturing system audio.
    pub fn start() -> Result<Self, String> {
        let sink = Sink::default();
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        {
            let (s, st) = (sink.clone(), stop.clone());
            let thread = std::thread::Builder::new()
                .name("watch-audio".into())
                .spawn(move || win::run(s, st))
                .map_err(|e| e.to_string())?;
            Ok(Self { sink, stop, thread: Some(thread) })
        }
        #[cfg(target_os = "macos")]
        {
            let mac = super::audio_mac::Stream::start(sink.clone())?;
            Ok(Self { sink, stop, thread: None, mac: Some(mac) })
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = (sink, stop);
            Err("System audio capture is not available on this system.".into())
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(target_os = "macos")]
        if let Some(m) = self.mac.take() {
            m.stop();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Downmixed audio at any rate in, 16 kHz out: a windowed sinc low-pass at 7.6 kHz (the model
/// looks at 125 Hz to 7.5 kHz) followed by linear interpolation.
pub struct Resampler {
    step: f64,
    taps: Vec<f32>,
    hist: Vec<f32>,
    pos: f64,
    filtered: Vec<f32>,
}

impl Resampler {
    pub fn new(src_rate: u32) -> Self {
        let src = src_rate.max(1) as f64;
        let n = 31usize;
        let cutoff = (7600.0 / src).min(0.5);
        let mid = (n - 1) as f64 / 2.0;
        let mut taps: Vec<f32> = (0..n)
            .map(|i| {
                let x = i as f64 - mid;
                let sinc = if x == 0.0 { 2.0 * cutoff } else { (2.0 * std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * x) };
                let w = 0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
                (sinc * w) as f32
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Self { step: src / SAMPLE_RATE as f64, hist: vec![0.0; n - 1], taps, pos: 0.0, filtered: Vec::new() }
    }

    /// Feed mono samples at the source rate; 16 kHz samples are appended to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let n = self.taps.len();
        self.hist.extend_from_slice(input);
        // Filter every input sample that has a full history behind it.
        let count = self.hist.len() + 1 - n;
        self.filtered.reserve(count);
        for i in 0..count {
            let w = &self.hist[i..i + n];
            self.filtered.push(w.iter().zip(&self.taps).map(|(a, b)| a * b).sum());
        }
        self.hist.drain(..count);
        // Interpolate at 16 kHz positions.
        while self.pos + 1.0 < self.filtered.len() as f64 {
            let i = self.pos as usize;
            let f = (self.pos - i as f64) as f32;
            out.push(self.filtered[i] * (1.0 - f) + self.filtered[i + 1] * f);
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(self.filtered.len());
        self.filtered.drain(..used);
        self.pos -= used as f64;
    }
}

#[cfg(windows)]
mod win {
    use super::{Resampler, Sink};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient,
        IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
    };
    use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
    use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};

    #[derive(Clone, Copy, PartialEq)]
    enum Sample {
        F32,
        I16,
        I32,
    }

    /// Capture until `stop`, reopening the device if it changes or goes away.
    pub fn run(sink: Sink, stop: Arc<AtomicBool>) {
        // SAFETY: COM is initialised for this thread and torn down when it ends.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut failures = 0;
        while !stop.load(Ordering::SeqCst) {
            match session(&sink, &stop) {
                Ok(()) => failures = 0,
                Err(e) => {
                    failures += 1;
                    if failures >= 10 {
                        sink.fail(format!("Could not listen to the speakers: {e}"));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1000));
                }
            }
        }
        if com.is_ok() {
            // SAFETY: balanced with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }

    /// One capture session on the current default output device. Returns Ok when the default
    /// device changed (to start over on the new one) or when asked to stop.
    fn session(sink: &Sink, stop: &AtomicBool) -> windows::core::Result<()> {
        // SAFETY: plain WASAPI calls on this thread's COM apartment. Pointers returned by
        // GetMixFormat and GetBuffer are used only within their documented lifetimes.
        unsafe {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let device_id = device.GetId()?.to_string().unwrap_or_default();
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let fmt_ptr = client.GetMixFormat()?;
            let fmt: WAVEFORMATEX = *fmt_ptr;
            let tag = fmt.wFormatTag as u32;
            let sample = if tag == WAVE_FORMAT_IEEE_FLOAT && fmt.wBitsPerSample == 32 {
                Some(Sample::F32)
            } else if tag == WAVE_FORMAT_EXTENSIBLE {
                let ext: WAVEFORMATEXTENSIBLE = std::ptr::read_unaligned(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
                let sub = ext.SubFormat;
                match (sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, sub == KSDATAFORMAT_SUBTYPE_PCM, fmt.wBitsPerSample) {
                    (true, _, 32) => Some(Sample::F32),
                    (_, true, 16) => Some(Sample::I16),
                    (_, true, 32) => Some(Sample::I32),
                    _ => None,
                }
            } else if tag == 1 && fmt.wBitsPerSample == 16 {
                Some(Sample::I16)
            } else {
                None
            };
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 10_000_000, 0, fmt_ptr, None);
            CoTaskMemFree(Some(fmt_ptr as *const _));
            init?;
            let Some(sample) = sample else {
                return Err(windows::core::Error::new(windows::core::HRESULT(0x80004001u32 as i32), "unsupported mix format"));
            };
            let channels = fmt.nChannels.max(1) as usize;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;

            let mut resampler = Resampler::new(fmt.nSamplesPerSec);
            let mut mono: Vec<f32> = Vec::with_capacity(4800);
            let mut out: Vec<f32> = Vec::with_capacity(1600);
            let mut checked = Instant::now();
            let result = loop {
                if stop.load(Ordering::SeqCst) {
                    break Ok(());
                }
                std::thread::sleep(Duration::from_millis(60));
                // The default device can change (headphones plugged in): follow it.
                if checked.elapsed() > Duration::from_secs(3) {
                    checked = Instant::now();
                    let now = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| d.GetId());
                    if now.map(|id| id.to_string().unwrap_or_default() != device_id).unwrap_or(true) {
                        break Ok(());
                    }
                }
                let mut failed = None;
                loop {
                    match capture.GetNextPacketSize() {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    }
                    let mut data = std::ptr::null_mut();
                    let (mut frames, mut flags) = (0u32, 0u32);
                    if let Err(e) = capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) {
                        failed = Some(e);
                        break;
                    }
                    let n = frames as usize;
                    mono.clear();
                    if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                        mono.resize(n, 0.0);
                    } else {
                        let total = n * channels;
                        let scale = 1.0 / channels as f32;
                        match sample {
                            Sample::F32 => {
                                let s = std::slice::from_raw_parts(data as *const f32, total);
                                mono.extend(s.chunks_exact(channels).map(|c| c.iter().sum::<f32>() * scale));
                            }
                            Sample::I16 => {
                                let s = std::slice::from_raw_parts(data as *const i16, total);
                                mono.extend(
                                    s.chunks_exact(channels).map(|c| c.iter().map(|&v| v as f32 / 32768.0).sum::<f32>() * scale),
                                );
                            }
                            Sample::I32 => {
                                let s = std::slice::from_raw_parts(data as *const i32, total);
                                mono.extend(
                                    s.chunks_exact(channels)
                                        .map(|c| c.iter().map(|&v| v as f32 / 2_147_483_648.0).sum::<f32>() * scale),
                                );
                            }
                        }
                    }
                    let _ = capture.ReleaseBuffer(frames);
                    out.clear();
                    resampler.push(&mono, &mut out);
                    sink.push(&out);
                }
                if let Some(e) = failed {
                    break Err(e);
                }
            };
            let _ = client.Stop();
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize).map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin()).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn resamples_48k_and_44k1_to_16k_in_chunks() {
        for rate in [48_000u32, 44_100] {
            let mut r = Resampler::new(rate);
            let input = tone(rate, 1000.0, 1.0);
            let mut out = Vec::new();
            for chunk in input.chunks(441) {
                r.push(chunk, &mut out);
            }
            assert!((out.len() as i64 - 16_000).abs() < 40, "{rate}: {} samples", out.len());
            // A 1 kHz tone passes at full level.
            assert!((rms(&out[400..]) - 0.707).abs() < 0.03, "{rate}: rms {}", rms(&out[400..]));
        }
    }

    #[test]
    fn removes_what_would_alias() {
        // 12 kHz would fold down to 4 kHz at 16 kHz without the low-pass.
        let mut r = Resampler::new(48_000);
        let mut out = Vec::new();
        r.push(&tone(48_000, 12_000.0, 1.0), &mut out);
        assert!(rms(&out[400..]) < 0.03, "rms {}", rms(&out[400..]));
    }

    #[test]
    fn sink_keeps_two_seconds_at_most() {
        let s = Sink::default();
        s.push(&vec![0.1; 50_000]);
        assert_eq!(s.take().len(), MAX_PENDING);
        assert!(s.take().is_empty());
    }
}
