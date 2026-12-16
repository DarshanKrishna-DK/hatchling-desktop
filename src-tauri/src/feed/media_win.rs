//! Windows side of `media.rs`: reading frames and details with Media Foundation, and
//! converting with the system's own transcoder. Only encoders that come with Windows are used.

use super::super::{Ctx, Fail, Res, fail};
use super::{AudioInfo, Info, Target, VideoInfo};
use image::RgbaImage;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Foundation::TimeSpan;
use windows::Media::MediaProperties::{AudioEncodingProperties, AudioEncodingQuality, MediaEncodingProfile, VideoEncodingQuality};
use windows::Media::Transcoding::{MediaTranscoder, TranscodeFailureReason};
use windows::Storage::StorageFile;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::{VT_I8, VT_UI8};
use windows::core::{GUID, HSTRING};
use windows_future::{AsyncActionProgressHandler, AsyncStatus};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;

fn cannot_read(_: windows::core::Error) -> Fail {
    Fail::Msg("I could not read this video or sound file.".into())
}

/// A path the way Windows wants it: whole, without the `\\?\` that canonicalize adds.
fn plain(path: &Path) -> Res<String> {
    let full = std::fs::canonicalize(path)?.display().to_string();
    Ok(full.strip_prefix(r"\\?\").unwrap_or(&full).to_string())
}

/// Media Foundation, running for as long as this is held. It is shut down again after each
/// piece of work, so nothing of it is left running when the app closes.
struct Running {
    mf: bool,
    /// COM for this thread, ended after Media Foundation.
    _com: super::super::native::ComScope,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.mf {
            // SAFETY: pairs with the start that succeeded in `start`.
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
}

/// Keep one handle on the graphics card for as long as the app runs. The system media parts
/// open and close the card for every file; on some drivers (Intel) the driver unloads and loads
/// itself each time and then falls over when the app closes. Holding one handle keeps the
/// driver loaded once, which is how every app that draws with the card behaves.
///
/// Not on Windows' own Basic Render Driver (computers without a graphics card, such as build
/// servers): it never unloads like that, and a handle on it still open at exit crashed the
/// process (STATUS_INVALID_PARAMETER) once a PDF had been drawn.
unsafe fn hold_graphics() {
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device};
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::core::Interface;
    /// The PCI vendor id of Microsoft's software adapters (Basic Render Driver, WARP).
    const MICROSOFT: u32 = 0x1414;
    let mut device: Option<ID3D11Device> = None;
    // SAFETY: a plain call; a computer with no card gives an error and nothing is held.
    let _ = unsafe { D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, windows::Win32::Foundation::HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&mut device), None, None) };
    let Some(device) = device else { return };
    // SAFETY: plain queries on the device just made.
    let vendor = unsafe { device.cast::<IDXGIDevice>().and_then(|d| d.GetAdapter()).and_then(|a| a.GetDesc()).map(|d| d.VendorId).ok() };
    if vendor == Some(MICROSOFT) {
        return; // released here, while everything is still loaded
    }
    std::mem::forget(device);
}

#[must_use]
fn start_media() -> Running {
    // SAFETY: COM for this thread and Media Foundation for the process. Both count how
    // often they were started.
    let com = super::super::native::ComScope::shared();
    unsafe {
        // Keep the shared apartment for as long as the app runs. Without this it goes away
        // when the last thread that used it ends, while system media threads still need it.
        static KEEP: std::sync::Once = std::sync::Once::new();
        KEEP.call_once(|| {
            let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
            hold_graphics();
        });
        Running { mf: MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok(), _com: com }
    }
}

/// Open a file for reading. Call `start_media` first and keep what it gives until the reader is gone.
fn open(path: &Path, convert: bool) -> Res<IMFSourceReader> {
    let url = HSTRING::from(plain(path)?);
    // SAFETY: plain Media Foundation calls; every result is checked.
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 3).map_err(cannot_read)?;
        let attrs = attrs.ok_or(Fail::Msg("I could not read this video or sound file.".into()))?;
        // Decode on the processor, not the graphics card. Frames are only read for small
        // pictures, and some graphics drivers fall over when the app closes after they were used.
        attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1).map_err(cannot_read)?;
        if convert {
            // Lets the reader hand out frames as plain colour dots, whatever the video is made of.
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).map_err(cannot_read)?;
        }
        MFCreateSourceReaderFromURL(&url, &attrs).map_err(|e| {
            // 0xC00D36C4: no part of Windows knows this kind of file.
            if e.code().0 as u32 == 0xC00D_36C4 { Fail::Msg("This computer cannot play this kind of file, so I cannot work on it.".into()) } else { cannot_read(e) }
        })
    }
}

/// The name of a kind of video, from its four letters.
fn video_codec(sub: &GUID) -> String {
    let four = sub.data1.to_le_bytes();
    let name = String::from_utf8_lossy(&four).to_uppercase();
    match name.as_str() {
        "H264" | "AVC1" | "X264" => "H.264".into(),
        "HEVC" | "HVC1" | "H265" | "HEV1" => "H.265".into(),
        "AV01" => "AV1".into(),
        "VP90" => "VP9".into(),
        "VP80" => "VP8".into(),
        "MP4V" | "M4S2" | "MP4S" => "MPEG-4".into(),
        "WMV3" | "WMV2" | "WMV1" | "WVC1" => "WMV".into(),
        "MJPG" => "Motion JPEG".into(),
        n if n.chars().all(|c| c.is_ascii_alphanumeric()) => n.to_string(),
        _ => match sub.data1 {
            20 | 21 | 22 => "Plain colour dots".into(),
            _ => "Unknown".into(),
        },
    }
}

fn audio_codec(sub: &GUID) -> String {
    match sub.data1 {
        0x0001 => "PCM",
        0x0003 => "PCM (float)",
        0x0055 => "MP3",
        0x0050 => "MPEG",
        0x1610 | 0x00FF | 0x1600 => "AAC",
        0x0161 | 0x0162 | 0x0163 => "WMA",
        0xF1AC => "FLAC",
        0x704F => "Opus",
        0x6C61 => "ALAC",
        0x2000 | 0x0092 => "Dolby Digital",
        0x0011 | 0x0002 => "ADPCM",
        0x566F | 0x6750 => "Vorbis",
        _ => "Unknown",
    }
    .into()
}

pub fn probe(path: &Path) -> Res<Info> {
    let _running = start_media();
    let reader = open(path, false)?;
    // SAFETY: reads attributes from interfaces Media Foundation handed out.
    unsafe {
        let duration = reader.GetPresentationAttribute(SOURCE, &MF_PD_DURATION).ok().map(|v| ticks(&v)).unwrap_or(0) as f64 / 1e7;
        let video = reader.GetNativeMediaType(VIDEO, 0).ok().and_then(|t| {
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
            let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let (num, den) = ((rate >> 32) as u32, rate as u32);
            let codec = t.GetGUID(&MF_MT_SUBTYPE).map(|g| video_codec(&g)).unwrap_or_else(|_| "Unknown".into());
            Some(VideoInfo {
                width: (size >> 32) as u32,
                height: size as u32,
                fps: if den == 0 || num == 0 { (30, 1) } else { (num, den) },
                codec,
                bitrate: t.GetUINT32(&MF_MT_AVG_BITRATE).unwrap_or(0),
                turn: t.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) % 360,
            })
        });
        let audio = reader.GetNativeMediaType(AUDIO, 0).ok().map(|t| AudioInfo {
            codec: t.GetGUID(&MF_MT_SUBTYPE).map(|g| audio_codec(&g)).unwrap_or_else(|_| "Unknown".into()),
            rate: t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(0),
            channels: t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(0),
            bitrate: t.GetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND).unwrap_or(0).saturating_mul(8),
        });
        if video.is_none() && audio.is_none() {
            return fail("I found no video or sound in this file.");
        }
        Ok(Info { duration, video, audio })
    }
}

/// The whole number in a variant that holds a time or a length.
unsafe fn ticks(v: &PROPVARIANT) -> u64 {
    // SAFETY: the kind of value is checked before the matching field is read.
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt == VT_UI8 {
            inner.Anonymous.uhVal
        } else if inner.vt == VT_I8 {
            inner.Anonymous.hVal.max(0) as u64
        } else {
            0
        }
    }
}

fn time_variant(seconds: f64) -> PROPVARIANT {
    let mut v = PROPVARIANT::default();
    // SAFETY: writes a plain 64 bit number and its kind into a zeroed variant.
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_I8;
        inner.Anonymous.hVal = (seconds.max(0.0) * 1e7) as i64;
    }
    v
}

/// Read frames from `start` seconds on. `each(time, frame)` gets every frame in turn, no
/// wider than `max_w`, and returns false to stop.
pub fn frames(path: &Path, start: f64, max_w: u32, each: &mut dyn FnMut(f64, RgbaImage) -> Res<bool>) -> Res<()> {
    let _running = start_media();
    let reader = open(path, true)?;
    // SAFETY: Media Foundation calls with checked results. A locked buffer is read only
    // within the length the lock reports, and unlocked before it is let go.
    unsafe {
        let turn = reader.GetNativeMediaType(VIDEO, 0).ok().and_then(|t| t.GetUINT32(&MF_MT_VIDEO_ROTATION).ok()).unwrap_or(0) % 360;
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        reader.SetStreamSelection(VIDEO, true).map_err(|_| Fail::Msg("This file has no video in it.".into()))?;
        let want = MFCreateMediaType().map_err(cannot_read)?;
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(cannot_read)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(cannot_read)?;
        reader.SetCurrentMediaType(VIDEO, None, &want).map_err(|_| Fail::Msg("This computer has no decoder for this kind of video.".into()))?;
        let got = reader.GetCurrentMediaType(VIDEO).map_err(cannot_read)?;
        let size = got.GetUINT64(&MF_MT_FRAME_SIZE).map_err(cannot_read)?;
        let (w, h) = ((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize);
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return fail("I could not read this video.");
        }
        // Rows may be stored upside down; the stride says so with its sign.
        let stride = got.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or((w * 4) as i32);
        // The part of the frame that is meant to be seen (1080 of 1088 rows, say).
        let mut area = [0u8; 16];
        let shown = if got.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None).is_ok() {
            let x = i16::from_le_bytes([area[2], area[3]]).max(0) as usize;
            let y = i16::from_le_bytes([area[6], area[7]]).max(0) as usize;
            let cx = i32::from_le_bytes([area[8], area[9], area[10], area[11]]).max(0) as usize;
            let cy = i32::from_le_bytes([area[12], area[13], area[14], area[15]]).max(0) as usize;
            if cx > 0 && cy > 0 && x + cx <= w && y + cy <= h { (x, y, cx, cy) } else { (0, 0, w, h) }
        } else {
            (0, 0, w, h)
        };
        if start > 0.0 {
            let _ = reader.SetCurrentPosition(&GUID::zeroed(), &time_variant(start));
        }
        loop {
            let (mut flags, mut stamp, mut sample) = (0u32, 0i64, None);
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut stamp), Some(&mut sample)).map_err(cannot_read)?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            let Some(sample) = sample else { continue };
            let time = stamp as f64 / 1e7;
            // A seek lands on the picture before: skip up to where we were asked to start.
            if time + 0.001 < start {
                continue;
            }
            let buffer = sample.ConvertToContiguousBuffer().map_err(cannot_read)?;
            let (mut data, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut data, None, Some(&mut len)).map_err(cannot_read)?;
            let row = stride.unsigned_abs() as usize;
            let mut img = RgbaImage::new(shown.2 as u32, shown.3 as u32);
            let ok = !data.is_null() && row >= w * 4 && len as usize >= row * h;
            if ok {
                let bytes = std::slice::from_raw_parts(data, len as usize);
                for (y, out) in img.chunks_exact_mut(shown.2 * 4).enumerate() {
                    let src_y = if stride < 0 { h - 1 - (shown.1 + y) } else { shown.1 + y };
                    let line = &bytes[src_y * row + shown.0 * 4..][..shown.2 * 4];
                    for (o, p) in out.chunks_exact_mut(4).zip(line.chunks_exact(4)) {
                        o.copy_from_slice(&[p[2], p[1], p[0], 255]);
                    }
                }
            }
            let _ = buffer.Unlock();
            if !ok {
                return fail("I could not read this video.");
            }
            let img = if img.width() > max_w { image::imageops::thumbnail(&img, max_w, ((img.height() as u64 * max_w as u64) / img.width() as u64).max(1) as u32) } else { img };
            // Phone videos are often stored on their side, with a note to turn them.
            let img = match turn {
                90 => image::imageops::rotate270(&img),
                180 => image::imageops::rotate180(&img),
                270 => image::imageops::rotate90(&img),
                _ => img,
            };
            if !each(time, img)? {
                break;
            }
        }
    }
    Ok(())
}

fn storage_file(path: &Path) -> Res<StorageFile> {
    StorageFile::GetFileFromPathAsync(&HSTRING::from(plain(path)?)).and_then(|op| op.join()).map_err(cannot_read)
}

fn span(seconds: f64) -> TimeSpan {
    TimeSpan { Duration: (seconds.max(0.0) * 1e7) as i64 }
}

/// Convert `src` into the file at `dest` (which exists and is empty). Progress runs from
/// `lo` to `hi`.
pub fn transcode(src: &Path, dest: &Path, target: &Target, trim: Option<(f64, Option<f64>)>, ctx: &Ctx, lo: f32, hi: f32, label: &str) -> Res<()> {
    let _running = start_media();
    let bad = |_: windows::core::Error| Fail::Msg("I could not convert this file.".into());
    let source = storage_file(src)?;
    let out = storage_file(dest)?;
    let profile = match target {
        Target::Mp4 { width, height, fps, video_bitrate, audio_bitrate } => {
            let p = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD720p).map_err(bad)?;
            let v = p.Video().map_err(bad)?;
            v.SetWidth(*width).map_err(bad)?;
            v.SetHeight(*height).map_err(bad)?;
            v.SetBitrate(*video_bitrate).map_err(bad)?;
            let rate = v.FrameRate().map_err(bad)?;
            rate.SetNumerator(fps.0).map_err(bad)?;
            rate.SetDenominator(fps.1.max(1)).map_err(bad)?;
            match audio_bitrate {
                Some(b) => p.Audio().and_then(|a| a.SetBitrate(*b)).map_err(bad)?,
                None => p.SetAudio(None::<&AudioEncodingProperties>).map_err(bad)?,
            }
            p
        }
        Target::M4a { bitrate } => {
            let p = MediaEncodingProfile::CreateM4a(AudioEncodingQuality::High).map_err(bad)?;
            p.Audio().and_then(|a| a.SetBitrate(*bitrate)).map_err(bad)?;
            p
        }
        Target::Mp3 { bitrate } => {
            let p = MediaEncodingProfile::CreateMp3(AudioEncodingQuality::High).map_err(bad)?;
            p.Audio().and_then(|a| a.SetBitrate(*bitrate)).map_err(bad)?;
            p
        }
        Target::Wav => MediaEncodingProfile::CreateWav(AudioEncodingQuality::High).map_err(bad)?,
        Target::Flac => MediaEncodingProfile::CreateFlac(AudioEncodingQuality::High).map_err(bad)?,
    };
    let coder = MediaTranscoder::new().map_err(bad)?;
    let _ = coder.SetHardwareAccelerationEnabled(true);
    let _ = coder.SetAlwaysReencode(true);
    if let Some((from, to)) = trim {
        coder.SetTrimStartTime(span(from)).map_err(bad)?;
        if let Some(to) = to {
            coder.SetTrimStopTime(span(to)).map_err(bad)?;
        }
    }
    let ready = coder.PrepareFileTranscodeAsync(&source, &out, &profile).and_then(|op| op.join()).map_err(bad)?;
    if !ready.CanTranscode().map_err(bad)? {
        return match ready.FailureReason().map_err(bad)? {
            TranscodeFailureReason::CodecNotFound => fail("This computer has no decoder or encoder for this kind of file."),
            _ => fail("I could not convert this file."),
        };
    }
    let work = ready.TranscodeAsync().map_err(bad)?;
    // Per cent done, times 100, told by Windows as it goes.
    let done = Arc::new(AtomicU32::new(0));
    let seen = done.clone();
    work.SetProgress(&AsyncActionProgressHandler::new(move |_, percent| {
        let percent: f64 = *percent;
        seen.store((percent * 100.0).clamp(0.0, 10_000.0) as u32, Ordering::Relaxed);
        Ok(())
    }))
    .map_err(bad)?;
    loop {
        match work.Status().map_err(bad)? {
            AsyncStatus::Started => {
                let part = done.load(Ordering::Relaxed) as f32 / 10_000.0;
                if ctx.tick(lo + (hi - lo) * part, label).is_err() {
                    let _ = work.Cancel();
                    // Give Windows a moment to let go of the files.
                    for _ in 0..100 {
                        if work.Status().map(|s| s != AsyncStatus::Started).unwrap_or(true) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(30));
                    }
                    return Err(Fail::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            AsyncStatus::Completed => break,
            AsyncStatus::Canceled => return Err(Fail::Cancelled),
            _ => return fail("I could not convert this file."),
        }
    }
    work.GetResults().map_err(bad)?;
    Ok(())
}
