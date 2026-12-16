//! Video and sound: shrink a video, make it an MP4, trim it, turn it into a GIF, take the
//! sound out, a sheet of frames, and the details. Sound files: convert, trim, details.
//!
//! Decoding and encoding are done by the computer's own media parts (Media Foundation on
//! Windows), so nothing is bundled and whatever the computer can play can be worked on.
//! The GIF is written here: frames are read through the system decoder, drawn with one
//! palette for the whole clip, and only the dots that change are stored.

use super::naming::{self, Pending, write_new};
use super::{Ctx, Fail, Outcome, Report, Res, Row, check_size, fail, file_name, human_size, images};
use image::{DynamicImage, RgbImage, RgbaImage};
use std::path::Path;

#[cfg(windows)]
#[path = "media_win.rs"]
mod os;

#[cfg(not(windows))]
mod os {
    //! Other systems: not built yet. Every call fails with a plain message.
    use super::super::{Ctx, Res, fail};
    use super::{Info, Target};
    use image::RgbaImage;
    use std::path::Path;

    const NO: &str = "Working on video and sound is not available on this computer yet.";

    pub fn probe(_path: &Path) -> Res<Info> {
        fail(NO)
    }
    pub fn frames(_path: &Path, _start: f64, _max_w: u32, _each: &mut dyn FnMut(f64, RgbaImage) -> Res<bool>) -> Res<()> {
        fail(NO)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn transcode(_src: &Path, _dest: &Path, _target: &Target, _trim: Option<(f64, Option<f64>)>, _ctx: &Ctx, _lo: f32, _hi: f32, _label: &str) -> Res<()> {
        fail(NO)
    }
}

/// Whether this computer can work on video and sound.
pub fn available() -> bool {
    cfg!(windows)
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// As stored. A video with a quarter `turn` is shown the other way up.
    pub width: u32,
    pub height: u32,
    /// Frames a second, as a fraction.
    pub fps: (u32, u32),
    pub codec: String,
    /// Bits a second, 0 when not known.
    pub bitrate: u32,
    /// Degrees the picture is to be turned when shown: 0, 90, 180 or 270.
    pub turn: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    pub codec: String,
    pub rate: u32,
    pub channels: u32,
    pub bitrate: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    /// Seconds.
    pub duration: f64,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
}

/// What to convert into.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Mp4 { width: u32, height: u32, fps: (u32, u32), video_bitrate: u32, audio_bitrate: Option<u32> },
    M4a { bitrate: u32 },
    Mp3 { bitrate: u32 },
    Wav,
    Flac,
}

// ---------- Times ----------

/// Read a time someone typed: "90", "12.5", "1:30", "1:02:03", "1m30s", "45s".
pub fn parse_time(text: &str) -> Option<f64> {
    let s = text.trim().to_ascii_lowercase().replace(' ', "");
    if s.is_empty() {
        return None;
    }
    let secs = if s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() > 3 {
            return None;
        }
        let mut total = 0.0;
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let n: f64 = if last { part.parse().ok()? } else { part.parse::<u32>().ok()? as f64 };
            if i > 0 && n >= 60.0 {
                return None;
            }
            total = total * 60.0 + n;
        }
        total
    } else if s.contains(['h', 'm', 's']) {
        let (mut total, mut number, mut any) = (0.0, String::new(), false);
        for c in s.chars() {
            match c {
                '0'..='9' | '.' => number.push(c),
                'h' | 'm' | 's' => {
                    let n: f64 = number.parse().ok()?;
                    number.clear();
                    any = true;
                    total += n * match c {
                        'h' => 3600.0,
                        'm' => 60.0,
                        _ => 1.0,
                    };
                }
                _ => return None,
            }
        }
        if !number.is_empty() || !any {
            return None;
        }
        total
    } else {
        s.parse().ok()?
    };
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

/// Seconds as a clock: "0:05", "12:40", "1:02:03".
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The part to keep, from what was typed. An empty end means the end of the file.
pub fn parse_trim(start: &str, end: &str, duration: f64) -> Res<(f64, Option<f64>)> {
    let from = if start.trim().is_empty() { 0.0 } else { parse_time(start).ok_or(Fail::Msg("I could not read the start. Try 0:05 or 5.".into()))? };
    let to = if end.trim().is_empty() { None } else { Some(parse_time(end).ok_or(Fail::Msg("I could not read the end. Try 1:30 or 90.".into()))?) };
    if duration > 0.0 && from >= duration - 0.05 {
        return fail(format!("The start is past the end. This one is {} long.", clock(duration)));
    }
    // An end past the end of the file means the end of the file.
    let to = to.filter(|t| duration <= 0.0 || *t < duration - 0.05);
    if let Some(t) = to {
        if t <= from + 0.05 {
            return fail("The end has to come after the start.");
        }
    }
    if from < 0.05 && to.is_none() {
        return fail("That is the whole thing. Give a start, an end or both.");
    }
    Ok((from, to))
}

// ---------- Plans ----------

fn even(n: f64) -> u32 {
    ((n / 2.0).round() as u32 * 2).max(2)
}

/// The size and bit rate to write a video at. `level` is "same" (keep the size), "small"
/// (up to 720 lines) or "smaller" (up to 480 lines).
pub fn plan_video(v: &VideoInfo, level: &str) -> (u32, u32, u32) {
    let (cap, bits_per_dot) = match level {
        "smaller" => (480.0, 0.055),
        "small" => (720.0, 0.07),
        _ => (2160.0, 0.11),
    };
    let short = v.width.min(v.height).max(1) as f64;
    let scale = (cap / short).min(1.0);
    let (w, h) = (even(v.width as f64 * scale), even(v.height as f64 * scale));
    let fps = (v.fps.0 as f64 / v.fps.1.max(1) as f64).clamp(1.0, 60.0);
    let mut rate = w as f64 * h as f64 * fps * bits_per_dot;
    if v.bitrate > 0 {
        // Never spend more than the video had; to shrink, spend clearly less.
        rate = rate.min(v.bitrate as f64 * if level == "same" { 1.0 } else { 0.7 });
    }
    (w, h, rate.clamp(120_000.0, 40_000_000.0) as u32)
}

fn stored(input: &Path) -> Res<Info> {
    if !available() {
        return fail("Working on video and sound is not available on this computer yet.");
    }
    if !input.is_file() {
        return fail("I cannot find that file any more.");
    }
    os::probe(input)
}

fn video_of(info: &Info) -> Res<&VideoInfo> {
    info.video.as_ref().ok_or(Fail::Msg("This file has no video in it.".into()))
}

fn mp4_target(info: &Info, level: &str) -> Res<Target> {
    let v = video_of(info)?;
    let (width, height, video_bitrate) = plan_video(v, level);
    let audio_bitrate = info.audio.as_ref().map(|_| if level == "smaller" { 96_000 } else { 128_000 });
    Ok(Target::Mp4 { width, height, fps: v.fps, video_bitrate, audio_bitrate })
}

fn convert(input: &Path, stem: &str, ext: &str, target: &Target, trim: Option<(f64, Option<f64>)>, ctx: &Ctx, label: &str) -> Res<std::path::PathBuf> {
    let pending = Pending::file(&ctx.dir_for(input), stem, ext)?;
    os::transcode(input, pending.path(), target, trim, ctx, 0.04, 0.98, label)?;
    if std::fs::metadata(pending.path()).map(|m| m.len()).unwrap_or(0) == 0 {
        return fail("I could not convert this file.");
    }
    pending.commit()
}

// ---------- Video ----------

pub fn shrink_video(input: &Path, level: &str, ctx: &Ctx) -> Res<Outcome> {
    let before = std::fs::metadata(input)?.len();
    let info = stored(input)?;
    ctx.tick(0.02, "Getting ready")?;
    let target = mp4_target(&info, level)?;
    let pending = Pending::file(&ctx.dir_for(input), &format!("{}-small", naming::stem(input)), "mp4")?;
    os::transcode(input, pending.path(), &target, None, ctx, 0.04, 0.98, "Shrinking")?;
    let after = std::fs::metadata(pending.path())?.len();
    if after == 0 {
        return fail("I could not shrink this video.");
    }
    if after >= before {
        return fail("This video is already small. I could not make it smaller.");
    }
    let Target::Mp4 { width, height, .. } = target else { unreachable!() };
    Ok(Outcome { outputs: vec![pending.commit()?], saved: Some((before, after)), note: Some(format!("{width} x {height}")), ..Default::default() })
}

pub fn to_mp4(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let info = stored(input)?;
    ctx.tick(0.02, "Getting ready")?;
    let target = mp4_target(&info, "same")?;
    let path = convert(input, &naming::stem(input), "mp4", &target, None, ctx, "Converting")?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("MP4, {}", clock(info.duration))), ..Default::default() })
}

pub fn trim_video(input: &Path, start: &str, end: &str, ctx: &Ctx) -> Res<Outcome> {
    let info = stored(input)?;
    let (from, to) = parse_trim(start, end, info.duration)?;
    ctx.tick(0.02, "Getting ready")?;
    let target = mp4_target(&info, "same")?;
    let path = convert(input, &format!("{}-trim", naming::stem(input)), "mp4", &target, Some((from, to)), ctx, "Trimming")?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("{} to {}", clock(from), clock(to.unwrap_or(info.duration)))), ..Default::default() })
}

fn audio_target(format: &str) -> Res<(Target, &'static str)> {
    Ok(match format {
        "mp3" => (Target::Mp3 { bitrate: 192_000 }, "mp3"),
        "m4a" | "aac" => (Target::M4a { bitrate: 192_000 }, "m4a"),
        "wav" => (Target::Wav, "wav"),
        "flac" => (Target::Flac, "flac"),
        _ => return fail("I can save sound as MP3, M4A, WAV or FLAC."),
    })
}

/// Take the sound out of a video, or save a sound file as another kind.
pub fn to_audio(input: &Path, format: &str, ctx: &Ctx) -> Res<Outcome> {
    let info = stored(input)?;
    if info.audio.is_none() {
        return fail(if info.video.is_some() { "This video has no sound." } else { "This file has no sound in it." });
    }
    let (target, ext) = audio_target(format)?;
    ctx.tick(0.02, "Getting ready")?;
    let path = convert(input, &naming::stem(input), ext, &target, None, ctx, if info.video.is_some() { "Taking the sound out" } else { "Converting" })?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("{}, {}", ext.to_uppercase(), clock(info.duration))), ..Default::default() })
}

pub fn trim_audio(input: &Path, start: &str, end: &str, ctx: &Ctx) -> Res<Outcome> {
    let info = stored(input)?;
    if info.audio.is_none() {
        return fail("This file has no sound in it.");
    }
    let (from, to) = parse_trim(start, end, info.duration)?;
    // Keep the kind of file where we can write it; anything else becomes M4A.
    let ext = input.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (target, ext) = audio_target(match ext.as_str() {
        "mp3" => "mp3",
        "wav" => "wav",
        "flac" => "flac",
        _ => "m4a",
    })?;
    ctx.tick(0.02, "Getting ready")?;
    let path = convert(input, &format!("{}-trim", naming::stem(input)), ext, &target, Some((from, to)), ctx, "Trimming")?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("{} to {}", clock(from), clock(to.unwrap_or(info.duration)))), ..Default::default() })
}

// ---------- GIF ----------

/// Colours for a whole clip: up to 255, found from dots spread over all the frames. The last
/// place in the table is kept for "nothing changed here".
struct Palette {
    quant: color_quant::NeuQuant,
    rgb: Vec<u8>,
    /// Colour to place in the table, for colours seen before (5 bits a channel).
    cache: Vec<u16>,
}

const CLEAR: u8 = 255;

impl Palette {
    fn of(frames: &[RgbaImage]) -> Self {
        let mut sample = Vec::new();
        let take = frames.len().min(24);
        for k in 0..take {
            let f = &frames[k * frames.len() / take];
            let step = ((f.width() as usize * f.height() as usize) / 6000).max(1);
            for p in f.pixels().step_by(step) {
                sample.extend_from_slice(&[p.0[0], p.0[1], p.0[2], 255]);
            }
        }
        if sample.is_empty() {
            sample.extend_from_slice(&[0, 0, 0, 255]);
        }
        let quant = color_quant::NeuQuant::new(10, 255, &sample);
        let mut rgb = quant.color_map_rgb();
        rgb.resize(256 * 3, 0);
        Palette { quant, rgb, cache: vec![u16::MAX; 32 * 32 * 32] }
    }

    fn index(&mut self, p: [u8; 4]) -> u8 {
        let key = ((p[0] as usize) >> 3) << 10 | ((p[1] as usize) >> 3) << 5 | (p[2] as usize) >> 3;
        if self.cache[key] == u16::MAX {
            self.cache[key] = self.quant.index_of(&[p[0], p[1], p[2], 255]) as u16;
        }
        self.cache[key] as u8
    }

    fn colour(&self, i: u8) -> [u8; 3] {
        let at = i as usize * 3;
        [self.rgb[at], self.rgb[at + 1], self.rgb[at + 2]]
    }
}

/// Write frames (all the same size) as a GIF that plays for ever. `delay` is hundredths of a
/// second between frames.
pub fn encode_gif(frames: &[RgbaImage], delay: u16) -> Res<Vec<u8>> {
    let bad = |_| Fail::Msg("I could not write the GIF.".into());
    let first = frames.first().ok_or(Fail::Msg("I found no frames in this video.".into()))?;
    let (w, h) = (first.width() as usize, first.height() as usize);
    if w == 0 || h == 0 || w > u16::MAX as usize || h > u16::MAX as usize || frames.iter().any(|f| f.dimensions() != first.dimensions()) {
        return fail("I could not write the GIF.");
    }
    let mut palette = Palette::of(frames);
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, w as u16, h as u16, &palette.rgb).map_err(bad)?;
        enc.set_repeat(gif::Repeat::Infinite).map_err(bad)?;
        // What is on screen so far, as the colours the table really has.
        let mut shown: Vec<[u8; 3]> = Vec::new();
        for frame in frames {
            let mut indexes = vec![CLEAR; w * h];
            let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
            for (i, p) in frame.pixels().enumerate() {
                let p = p.0;
                if let Some(old) = shown.get(i) {
                    // Close enough to what is there already: leave it.
                    let far = (p[0] as i32 - old[0] as i32).abs() + (p[1] as i32 - old[1] as i32).abs() + (p[2] as i32 - old[2] as i32).abs();
                    if far <= 9 {
                        continue;
                    }
                }
                let index = palette.index(p);
                if shown.get(i) == Some(&palette.colour(index)) {
                    continue;
                }
                indexes[i] = index;
                let (x, y) = (i % w, i / w);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
            if shown.is_empty() {
                // The first frame is drawn whole.
                (x0, y0, x1, y1) = (0, 0, w - 1, h - 1);
                shown = indexes.iter().map(|i| palette.colour(*i)).collect();
            } else {
                for (i, index) in indexes.iter().enumerate().filter(|(_, index)| **index != CLEAR) {
                    shown[i] = palette.colour(*index);
                }
            }
            // Nothing changed: one dot that changes nothing, to keep the time.
            if x1 < x0 || y1 < y0 {
                (x0, y0, x1, y1) = (0, 0, 0, 0);
            }
            let (fw, fh) = (x1 - x0 + 1, y1 - y0 + 1);
            let mut buffer = Vec::with_capacity(fw * fh);
            for y in y0..=y1 {
                buffer.extend_from_slice(&indexes[y * w + x0..y * w + x0 + fw]);
            }
            let f = gif::Frame { delay, dispose: gif::DisposalMethod::Keep, transparent: Some(CLEAR), left: x0 as u16, top: y0 as u16, width: fw as u16, height: fh as u16, buffer: buffer.into(), ..Default::default() };
            enc.write_frame(&f).map_err(bad)?;
        }
    }
    Ok(out)
}

/// A GIF of the frames that is no bigger than `limit` bytes when that can be done: the
/// picture is made smaller, and then every other frame is left out, until it fits.
/// Returns the bytes, the width and the frames a second it ended with.
pub fn fit_gif(mut frames: Vec<RgbaImage>, mut fps: f32, limit: u64, ctx: &Ctx) -> Res<(Vec<u8>, u32, f32)> {
    let mut best: Option<(Vec<u8>, u32, f32)> = None;
    for attempt in 0..6 {
        ctx.tick(0.55 + attempt as f32 * 0.07, if attempt == 0 { "Drawing the GIF" } else { "Making it fit" })?;
        let delay = (100.0 / fps).round().clamp(2.0, 200.0) as u16;
        let bytes = encode_gif(&frames, delay)?;
        let size = bytes.len() as u64;
        let width = frames[0].width();
        if best.as_ref().is_none_or(|b| (bytes.len()) < b.0.len()) {
            best = Some((bytes, width, fps));
        }
        if size <= limit {
            break;
        }
        // The size goes with the number of dots: aim a little under the limit.
        let scale = ((limit as f64 / size as f64).sqrt() * 0.9).clamp(0.4, 0.95);
        let (w, h) = (frames[0].width(), frames[0].height());
        let (nw, nh) = (((w as f64 * scale) as u32).max(48), ((h as f64 * scale) as u32).max(48));
        if nw >= 120 && nw < w {
            frames = frames.iter().map(|f| image::imageops::resize(f, nw, nh.max(1), image::imageops::FilterType::Triangle)).collect();
        } else if frames.len() > 8 && fps > 4.0 {
            frames = frames.into_iter().step_by(2).collect();
            fps /= 2.0;
        } else {
            break;
        }
    }
    best.ok_or(Fail::Msg("I could not write the GIF.".into()))
}

/// The longest clip a GIF is made from, in seconds.
const GIF_SECONDS: f64 = 12.0;

pub fn to_gif(input: &Path, size: &str, ctx: &Ctx) -> Res<Outcome> {
    let limit: u64 = match size {
        "5" => 5,
        "25" => 25,
        _ => 10,
    } * 1024 * 1024;
    let info = stored(input)?;
    video_of(&info)?;
    let length = if info.duration > 0.0 { info.duration.min(GIF_SECONDS) } else { GIF_SECONDS };
    let fps = 10.0f32;
    let step = 1.0 / fps as f64;
    let mut frames: Vec<RgbaImage> = Vec::new();
    let mut next = 0.0;
    os::frames(input, 0.0, 480, &mut |time, frame| {
        if time > length + 0.001 {
            return Ok(false);
        }
        // Keep one frame for each step of the clock, however many the video has.
        if time + 0.001 >= next {
            frames.push(frame);
            next = (next + step).max(time + step * 0.5);
        }
        ctx.tick(0.05 + 0.5 * (time / length.max(0.1)).min(1.0) as f32, "Reading frames")?;
        Ok(true)
    })?;
    if frames.is_empty() {
        return fail("I found no frames in this video.");
    }
    let (bytes, width, fps) = fit_gif(frames, fps, limit, ctx)?;
    ctx.tick(0.97, "Saving")?;
    let path = write_new(&ctx.dir_for(input), &naming::stem(input), "gif", &bytes)?;
    let mut note = format!("{width} wide, {fps:.0} frames a second");
    if info.duration > GIF_SECONDS + 0.5 {
        note = format!("The first {GIF_SECONDS:.0} seconds, {width} wide");
    }
    Ok(Outcome { outputs: vec![path], note: Some(note), ..Default::default() })
}

// ---------- A sheet of frames ----------

/// Put frames side by side on one sheet, `columns` to a row, with a thin gap.
pub fn sheet(frames: &[RgbaImage], columns: u32) -> Option<RgbImage> {
    let first = frames.first()?;
    let (w, h) = first.dimensions();
    let gap = (w / 60).max(4);
    let rows = (frames.len() as u32).div_ceil(columns);
    let mut out = RgbImage::from_pixel(columns * w + (columns + 1) * gap, rows * h + (rows + 1) * gap, image::Rgb([17, 17, 16]));
    for (i, frame) in frames.iter().enumerate() {
        let (col, row) = (i as u32 % columns, i as u32 / columns);
        let frame = if frame.dimensions() == (w, h) { DynamicImage::ImageRgba8(frame.clone()) } else { DynamicImage::ImageRgba8(image::imageops::resize(frame, w, h, image::imageops::FilterType::Triangle)) };
        image::imageops::replace(&mut out, &frame.to_rgb8(), (gap + col * (w + gap)) as i64, (gap + row * (h + gap)) as i64);
    }
    Some(out)
}

/// Nine frames from across the video, on one picture.
pub fn frame_sheet(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    const COUNT: usize = 9;
    let info = stored(input)?;
    video_of(&info)?;
    let mut frames = Vec::new();
    for k in 0..COUNT {
        ctx.tick(0.05 + 0.8 * k as f32 / COUNT as f32, "Picking frames")?;
        // The middle of each ninth, so the black first frame is not one of them.
        let at = if info.duration > 0.0 { info.duration * (k as f64 + 0.5) / COUNT as f64 } else { k as f64 };
        let mut got = None;
        let read = os::frames(input, at, 640, &mut |_, frame| {
            got = Some(frame);
            Ok(false)
        });
        match (got, read) {
            (Some(f), _) => frames.push(f),
            (None, Err(e)) if frames.is_empty() => return Err(e),
            // Past the last frame: that was all there is.
            _ => break,
        }
    }
    let sheet = sheet(&frames, 3).ok_or(Fail::Msg("I found no frames in this video.".into()))?;
    ctx.tick(0.92, "Saving")?;
    let bytes = images::encode_jpeg(&DynamicImage::ImageRgb8(sheet), 88)?;
    let path = write_new(&ctx.dir_for(input), &format!("{}-frames", naming::stem(input)), "jpg", &bytes)?;
    Ok(Outcome { outputs: vec![path], note: Some(format!("{} frames", frames.len())), ..Default::default() })
}

// ---------- Details ----------

fn rate_words(bits: u32) -> String {
    if bits >= 1_000_000 { format!("{:.1} Mbit a second", bits as f64 / 1e6) } else { format!("{} kbit a second", (bits as f64 / 1000.0).round()) }
}

pub fn info_card(input: &Path, ctx: &Ctx) -> Res<Outcome> {
    let size = check_size(input).or_else(|_| std::fs::metadata(input).map(|m| m.len()))?;
    let info = stored(input)?;
    ctx.tick(0.6, "")?;
    let row = |label: &str, detail: String| Row { copy: Some(detail.clone()), ..Row::new(label, detail) };
    let mut rows = vec![row("Length", clock(info.duration)), row("Size", human_size(size))];
    if let Some(v) = &info.video {
        let (w, h) = if v.turn == 90 || v.turn == 270 { (v.height, v.width) } else { (v.width, v.height) };
        rows.push(row("Picture", format!("{w} x {h}")));
        let fps = v.fps.0 as f64 / v.fps.1.max(1) as f64;
        rows.push(row("Frames a second", if (fps - fps.round()).abs() < 0.005 { format!("{fps:.0}") } else { format!("{fps:.2}") }));
        rows.push(row("Video kind", v.codec.clone()));
        if v.bitrate > 0 {
            rows.push(row("Video rate", rate_words(v.bitrate)));
        }
    }
    if let Some(a) = &info.audio {
        rows.push(row("Sound kind", a.codec.clone()));
        let channels = match a.channels {
            1 => "mono".to_string(),
            2 => "stereo".to_string(),
            n => format!("{n} channels"),
        };
        rows.push(row("Sound", format!("{} Hz, {channels}", a.rate)));
        if a.bitrate > 0 {
            rows.push(row("Sound rate", rate_words(a.bitrate)));
        }
    } else if info.video.is_some() {
        rows.push(row("Sound", "None".into()));
    }
    if info.duration > 0.0 {
        rows.push(row("In all", rate_words((size as f64 * 8.0 / info.duration).min(u32::MAX as f64) as u32)));
    }
    let text = rows.iter().map(|r| format!("{}: {}", r.label, r.detail)).collect::<Vec<_>>().join("\n");
    Ok(Outcome { report: Some(Report { title: file_name(input), rows, footer: "Click a line to copy it".into() }), text: Some(text), quiet: true, ..Default::default() })
}

#[cfg(test)]
pub mod tests {
    use super::super::testing::*;
    use super::*;
    use serde_json::json;

    /// A WAV file: a tone, 16 bit, mono.
    pub fn write_wav(path: &Path, seconds: f64, hz: f64) {
        let rate = 44_100u32;
        let n = (seconds * rate as f64) as u32;
        let mut out = Vec::with_capacity(44 + n as usize * 2);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + n * 2).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(n * 2).to_le_bytes());
        for i in 0..n {
            let v = (i as f64 / rate as f64 * hz * std::f64::consts::TAU).sin() * 9000.0;
            out.extend_from_slice(&(v as i16).to_le_bytes());
        }
        std::fs::write(path, out).unwrap();
    }

    /// The colour of frame `i` of the test video: it changes a little every frame, and a
    /// white square moves across.
    pub fn test_frame(i: u32, w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let sq = (i * 4) % (w - 16);
            if x >= sq && x < sq + 16 && y >= 8 && y < 24 { image::Rgb([255, 255, 255]) } else { image::Rgb([(40 + i * 2).min(255) as u8, (x * 255 / w) as u8, (y * 255 / h) as u8]) }
        })
    }

    /// An AVI file with plain (not packed) frames and, if asked, a tone. Any Windows can read it.
    pub fn write_avi(path: &Path, w: u32, h: u32, fps: u32, count: u32, sound: bool) {
        fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut out = id.to_vec();
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
            if data.len() % 2 == 1 {
                out.push(0);
            }
            out
        }
        fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
            let mut body = kind.to_vec();
            parts.iter().for_each(|p| body.extend_from_slice(p));
            chunk(b"LIST", &body)
        }
        let le = |v: &[u32]| v.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
        let row = (w * 3).div_ceil(4) * 4;
        let frame_bytes = row * h;
        let rate = 44_100u32;
        let per_frame = rate / fps;
        // The main header.
        let avih = le(&[1_000_000 / fps, frame_bytes * fps + rate * 2, 0, 0x10, count, 0, if sound { 2 } else { 1 }, frame_bytes, w, h, 0, 0, 0, 0]);
        // The video stream: bottom-up rows of blue, green, red.
        let mut strh_v = b"vidsDIB ".to_vec();
        strh_v.extend(le(&[0, 0, 0, 1, fps, 0, count, frame_bytes, u32::MAX, 0]));
        strh_v.extend([0u16, 0, w as u16, h as u16].iter().flat_map(|n| n.to_le_bytes()));
        let mut strf_v = le(&[40, w, h]);
        strf_v.extend([1u16, 24].iter().flat_map(|n| n.to_le_bytes()));
        strf_v.extend(le(&[0, frame_bytes, 0, 0, 0, 0]));
        let mut streams = vec![chunk(b"avih", &avih), list(b"strl", &[chunk(b"strh", &strh_v), chunk(b"strf", &strf_v)])];
        if sound {
            let mut strh_a = b"auds".to_vec();
            strh_a.extend(le(&[0, 0, 0, 0, 1, rate, 0, per_frame * count, rate, u32::MAX, 2]));
            strh_a.extend([0u16; 4].iter().flat_map(|n| n.to_le_bytes()));
            let mut strf_a: Vec<u8> = [1u16, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
            strf_a.extend(le(&[rate, rate * 2]));
            strf_a.extend([2u16, 16].iter().flat_map(|n| n.to_le_bytes()));
            streams.push(list(b"strl", &[chunk(b"strh", &strh_a), chunk(b"strf", &strf_a)]));
        }
        let mut movi = Vec::new();
        let mut index = Vec::new();
        let mut at = 4u32;
        let mut put = |id: &[u8; 4], data: &[u8], movi: &mut Vec<Vec<u8>>, index: &mut Vec<u8>| {
            index.extend_from_slice(id);
            index.extend(le(&[0x10, at, data.len() as u32]));
            let c = chunk(id, data);
            at += c.len() as u32;
            movi.push(c);
        };
        for i in 0..count {
            let img = test_frame(i, w, h);
            let mut data = vec![0u8; frame_bytes as usize];
            for y in 0..h {
                for x in 0..w {
                    let p = img.get_pixel(x, h - 1 - y).0;
                    let o = (y * row + x * 3) as usize;
                    data[o..o + 3].copy_from_slice(&[p[2], p[1], p[0]]);
                }
            }
            put(b"00db", &data, &mut movi, &mut index);
            if sound {
                let tone: Vec<u8> = (0..per_frame).flat_map(|k| ((((i * per_frame + k) as f64 / rate as f64 * 440.0 * std::f64::consts::TAU).sin() * 8000.0) as i16).to_le_bytes()).collect();
                put(b"01wb", &tone, &mut movi, &mut index);
            }
        }
        let mut body = b"AVI ".to_vec();
        body.extend(list(b"hdrl", &streams));
        body.extend(list(b"movi", &movi));
        body.extend(chunk(b"idx1", &index));
        std::fs::write(path, chunk(b"RIFF", &body)).unwrap();
    }

    fn quiet() -> (std::sync::atomic::AtomicBool, impl Fn(f32, &str)) {
        (std::sync::atomic::AtomicBool::new(false), |_: f32, _: &str| {})
    }

    #[test]
    fn times_are_read() {
        assert_eq!(parse_time("90"), Some(90.0));
        assert_eq!(parse_time(" 12.5 "), Some(12.5));
        assert_eq!(parse_time("1:30"), Some(90.0));
        assert_eq!(parse_time("1:02:03"), Some(3723.0));
        assert_eq!(parse_time("0:05.5"), Some(5.5));
        assert_eq!(parse_time("1m30s"), Some(90.0));
        assert_eq!(parse_time("45s"), Some(45.0));
        assert_eq!(parse_time("2m"), Some(120.0));
        assert_eq!(parse_time("1h 5m"), Some(3900.0));
        for bad in ["", "abc", "1:75", "1:2:3:4", "-4", "5x", "m"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(clock(5.2), "0:05");
        assert_eq!(clock(760.0), "12:40");
        assert_eq!(clock(3723.0), "1:02:03");
    }

    #[test]
    fn trims_are_checked() {
        assert_eq!(parse_trim("0:05", "0:20", 60.0), Ok((5.0, Some(20.0))));
        assert_eq!(parse_trim("", "20", 60.0), Ok((0.0, Some(20.0))));
        assert_eq!(parse_trim("30", "", 60.0), Ok((30.0, None)));
        // An end past the end is the end.
        assert_eq!(parse_trim("30", "5:00", 60.0), Ok((30.0, None)));
        assert_eq!(parse_trim("30", "20", 60.0), fail("The end has to come after the start."));
        assert_eq!(parse_trim("90", "", 60.0), fail("The start is past the end. This one is 1:00 long."));
        assert_eq!(parse_trim("", "", 60.0), fail("That is the whole thing. Give a start, an end or both."));
        assert_eq!(parse_trim("0", "2:00", 60.0), fail("That is the whole thing. Give a start, an end or both."));
        assert!(parse_trim("soon", "", 60.0).is_err() && parse_trim("", "later", 60.0).is_err());
    }

    #[test]
    fn video_plans_keep_the_shape() {
        let v = |w, h, bitrate| VideoInfo { width: w, height: h, fps: (30, 1), codec: "H.264".into(), bitrate, turn: 0 };
        // 4K down to 720 lines, with even sides.
        let (w, h, rate) = plan_video(&v(3840, 2160, 0), "small");
        assert_eq!((w, h), (1280, 720));
        assert_eq!(rate, (1280.0 * 720.0 * 30.0 * 0.07) as u32);
        // An upright phone video keeps its shape: the short side is what counts.
        assert_eq!(plan_video(&v(1080, 1920, 0), "smaller").0, 480);
        assert_eq!(plan_video(&v(1080, 1920, 0), "smaller").1, 854);
        // Small already: the size stays, the rate goes clearly under what it was.
        let (w, h, rate) = plan_video(&v(640, 360, 500_000), "small");
        assert_eq!((w, h, rate), (640, 360, 350_000));
        // Odd sizes become even, as the encoders want.
        assert_eq!(plan_video(&v(853, 479, 0), "same").0 % 2, 0);
        assert_eq!(plan_video(&v(853, 479, 0), "same").1 % 2, 0);
        // To MP4 never spends more than the video had.
        assert_eq!(plan_video(&v(1920, 1080, 2_000_000), "same").2, 2_000_000);
    }

    #[test]
    fn a_gif_keeps_its_frames_and_only_stores_what_changes() {
        let frames: Vec<RgbaImage> = (0..12).map(|i| DynamicImage::ImageRgb8(test_frame(i, 96, 64)).to_rgba8()).collect();
        let bytes = encode_gif(&frames, 10).unwrap();
        assert_eq!(&bytes[..6], b"GIF89a");
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut dec = options.read_info(std::io::Cursor::new(&bytes)).unwrap();
        assert_eq!((dec.width(), dec.height()), (96, 64));
        let mut count = 0;
        let mut canvas = RgbaImage::new(96, 64);
        while let Some(frame) = dec.read_next_frame().unwrap() {
            assert_eq!(frame.delay, 10);
            for (i, p) in frame.buffer.chunks_exact(4).enumerate() {
                if p[3] > 0 {
                    canvas.put_pixel(frame.left as u32 + (i % frame.width as usize) as u32, frame.top as u32 + (i / frame.width as usize) as u32, image::Rgba([p[0], p[1], p[2], 255]));
                }
            }
            count += 1;
        }
        assert_eq!(count, 12);
        // What is on screen after the last frame is the last frame, give or take the palette.
        let last = &frames[11];
        let far: u64 = canvas.pixels().zip(last.pixels()).map(|(a, b)| (0..3).map(|c| (a.0[c] as i64 - b.0[c] as i64).unsigned_abs()).sum::<u64>()).sum();
        assert!(far / (96 * 64) < 30, "{} away a dot", far / (96 * 64));
        assert_eq!(canvas.get_pixel((11 * 4) % 80 + 8, 16).0[..3], [255, 255, 255]);

        // A clip where nothing moves stores next to nothing after the first frame.
        let still: Vec<RgbaImage> = (0..12).map(|_| frames[0].clone()).collect();
        let small = encode_gif(&still, 10).unwrap();
        let mut dec = gif::DecodeOptions::new().read_info(std::io::Cursor::new(&small)).unwrap();
        let mut sizes = Vec::new();
        while let Some(frame) = dec.read_next_frame().unwrap() {
            sizes.push((frame.width, frame.height));
        }
        assert_eq!(sizes[0], (96, 64));
        assert!(sizes.len() == 12 && sizes[1..].iter().all(|s| *s == (1, 1)), "{sizes:?}");
        assert!(encode_gif(&[], 10).is_err());
    }

    #[test]
    fn a_gif_is_made_to_fit() {
        let (cancel, progress) = quiet();
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        // Noise packs badly, so the first try is far over the limit.
        let mut seed = 1u32;
        let frames: Vec<RgbaImage> = (0..16)
            .map(|_| {
                RgbaImage::from_fn(320, 180, |_, _| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    image::Rgba([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255])
                })
            })
            .collect();
        let whole = encode_gif(&frames, 10).unwrap().len() as u64;
        let limit = whole / 4;
        let (bytes, width, fps) = fit_gif(frames, 10.0, limit, &ctx).unwrap();
        assert!(bytes.len() as u64 <= limit, "{} over {limit}", bytes.len());
        assert!(width < 320 || fps < 10.0);
    }

    #[test]
    fn frames_make_a_sheet() {
        let frames: Vec<RgbaImage> = (0..5).map(|i| RgbaImage::from_pixel(120, 60, image::Rgba([i * 50, 0, 0, 255]))).collect();
        let sheet = sheet(&frames, 3).unwrap();
        assert_eq!(sheet.dimensions(), (3 * 120 + 4 * 4, 2 * 60 + 3 * 4));
        assert_eq!(sheet.get_pixel(0, 0).0, [17, 17, 16]);
        assert_eq!(sheet.get_pixel(10, 10).0, [0, 0, 0]);
        assert_eq!(sheet.get_pixel(4 + 124 + 10, 4 + 64 + 10).0, [200, 0, 0]);
        assert!(super::sheet(&[], 3).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn details_of_a_video_and_a_sound_are_read() {
        let dir = TempDir::new("media-info");
        let avi = dir.path("clip.avi");
        write_avi(&avi, 160, 120, 10, 30, true);
        let info = os::probe(&avi).unwrap();
        let v = info.video.clone().unwrap();
        assert_eq!((v.width, v.height, v.fps.0 / v.fps.1), (160, 120, 10));
        assert!((info.duration - 3.0).abs() < 0.2, "{}", info.duration);
        let a = info.audio.clone().unwrap();
        assert_eq!((a.rate, a.channels, a.codec.as_str()), (44_100, 1, "PCM"));
        let report = run_now("vid.info", &[avi], json!({})).unwrap().report.unwrap();
        let detail = |label: &str| report.rows.iter().find(|r| r.label == label).map(|r| r.detail.clone()).unwrap();
        assert_eq!(detail("Length"), "0:03");
        assert_eq!(detail("Picture"), "160 x 120");
        assert_eq!(detail("Frames a second"), "10");
        assert_eq!(detail("Sound"), "44100 Hz, mono");

        let wav = dir.path("tone.wav");
        write_wav(&wav, 2.0, 440.0);
        let info = os::probe(&wav).unwrap();
        assert!(info.video.is_none());
        assert!((info.duration - 2.0).abs() < 0.1);
        let text = dir.path("not.mp4");
        std::fs::write(&text, "this is not a video").unwrap();
        assert!(os::probe(&text).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn frames_come_out_the_right_way_up_and_in_colour() {
        let dir = TempDir::new("media-frames");
        let avi = dir.path("clip.avi");
        write_avi(&avi, 160, 120, 10, 30, false);
        let mut seen = Vec::new();
        os::frames(&avi, 0.0, 480, &mut |time, frame| {
            seen.push((time, frame));
            Ok(true)
        })
        .unwrap();
        assert_eq!(seen.len(), 30);
        assert!(seen[0].0.abs() < 0.01 && (seen[10].0 - 1.0).abs() < 0.01);
        // Frame 10: the same dots that were written, give or take what colour maths costs.
        let want = test_frame(10, 160, 120);
        let got = &seen[10].1;
        assert_eq!(got.dimensions(), (160, 120));
        for (x, y) in [(2, 2), (150, 5), (5, 110), (150, 110), (48, 16), (80, 60)] {
            let (a, b) = (got.get_pixel(x, y).0, want.get_pixel(x, y).0);
            assert!((0..3).all(|c| (a[c] as i32 - b[c] as i32).abs() <= 6), "at {x},{y}: {a:?} against {b:?}");
        }
        // Starting part way in gives the frame from there, and a small copy when asked.
        let mut first = None;
        os::frames(&avi, 2.0, 80, &mut |time, frame| {
            first = Some((time, frame));
            Ok(false)
        })
        .unwrap();
        let (time, frame) = first.unwrap();
        assert!((time - 2.0).abs() < 0.11, "{time}");
        assert_eq!(frame.dimensions(), (80, 60));
    }

    #[cfg(windows)]
    #[test]
    fn a_video_becomes_an_mp4_a_gif_a_sound_file_and_a_sheet() {
        let dir = TempDir::new("media-video");
        let avi = dir.path("clip.avi");
        write_avi(&avi, 320, 240, 10, 40, true);
        let before = std::fs::metadata(&avi).unwrap().len();

        let out = run_now("vid.mp4", &[avi.clone()], json!({})).unwrap();
        let mp4 = out.outputs[0].clone();
        assert_eq!(mp4.file_name().unwrap(), "clip.mp4");
        assert_eq!(out.note.as_deref(), Some("MP4, 0:04"));
        let info = os::probe(&mp4).unwrap();
        let v = info.video.unwrap();
        assert_eq!((v.width, v.height, v.codec.as_str()), (320, 240, "H.264"));
        assert_eq!(info.audio.unwrap().codec, "AAC");
        assert!((info.duration - 4.0).abs() < 0.3, "{}", info.duration);
        assert_eq!(crate::feed::sniff::kind_of(&mp4), crate::feed::Kind::Video);
        assert!(std::fs::metadata(&mp4).unwrap().len() < before / 4);

        let out = run_now("vid.shrink", &[avi.clone()], json!({ "level": "smaller" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "clip-small.mp4");
        let (was, now) = out.saved.unwrap();
        assert!(was == before && now < was);

        let out = run_now("vid.trim", &[avi.clone()], json!({ "start": "1", "end": "0:03" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "clip-trim.mp4");
        assert_eq!(out.note.as_deref(), Some("0:01 to 0:03"));
        let cut = os::probe(&out.outputs[0]).unwrap();
        assert!((cut.duration - 2.0).abs() < 0.4, "{}", cut.duration);
        assert_eq!(run_now("vid.trim", &[avi.clone()], json!({ "start": "9", "end": "" })).unwrap_err(), Fail::Msg("The start is past the end. This one is 0:04 long.".into()));

        let out = run_now("vid.gif", &[avi.clone()], json!({ "size": "5" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "clip.gif");
        let bytes = std::fs::read(&out.outputs[0]).unwrap();
        let mut dec = gif::DecodeOptions::new().read_info(std::io::Cursor::new(&bytes)).unwrap();
        assert_eq!((dec.width(), dec.height()), (320, 240));
        let mut count = 0;
        while dec.read_next_frame().unwrap().is_some() {
            count += 1;
        }
        assert_eq!(count, 40);
        assert!(bytes.len() < 5 * 1024 * 1024);

        let out = run_now("vid.audio", &[avi.clone()], json!({ "format": "m4a" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "clip.m4a");
        let sound = os::probe(&out.outputs[0]).unwrap();
        assert!(sound.video.is_none() && sound.audio.unwrap().codec == "AAC");

        let out = run_now("vid.grid", &[avi.clone()], json!({})).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "clip-frames.jpg");
        assert_eq!(out.note.as_deref(), Some("9 frames"));
        assert_eq!(images::dimensions(&out.outputs[0]).unwrap(), (3 * 320 + 4 * 5, 3 * 240 + 4 * 5));

        // The video that was fed is still there, untouched.
        assert_eq!(std::fs::metadata(&avi).unwrap().len(), before);
        // A video with no sound has none to take out, and still becomes an MP4.
        let silent = dir.path("silent.avi");
        write_avi(&silent, 160, 120, 10, 10, false);
        assert_eq!(run_now("vid.audio", &[silent.clone()], json!({})).unwrap_err(), Fail::Msg("This video has no sound.".into()));
        let out = run_now("vid.mp4", &[silent], json!({})).unwrap();
        assert!(os::probe(&out.outputs[0]).unwrap().audio.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn sound_is_converted_and_trimmed() {
        let dir = TempDir::new("media-sound");
        let wav = dir.path("tone.wav");
        write_wav(&wav, 4.0, 440.0);
        for (format, name, codec) in [("mp3", "tone.mp3", "MP3"), ("m4a", "tone.m4a", "AAC"), ("flac", "tone.flac", "FLAC")] {
            let out = run_now("aud.convert", &[wav.clone()], json!({ "format": format })).unwrap();
            assert_eq!(out.outputs[0].file_name().unwrap(), name);
            let info = os::probe(&out.outputs[0]).unwrap();
            assert_eq!(info.audio.unwrap().codec, codec, "{format}");
            // Windows reads the length of a FLAC file in whole seconds, rounded down.
            assert!(info.duration > 2.99 && info.duration < 4.3, "{format}: {}", info.duration);
        }
        let mp3 = dir.path("tone.mp3");
        let back = run_now("aud.convert", &[mp3.clone()], json!({ "format": "wav" })).unwrap();
        assert_eq!(back.outputs[0].file_name().unwrap(), "tone-1.wav", "never over the file that was fed");
        assert_eq!(crate::feed::sniff::kind_of(&back.outputs[0]), crate::feed::Kind::Audio);

        let out = run_now("aud.trim", &[mp3], json!({ "start": "1", "end": "2.5" })).unwrap();
        assert_eq!(out.outputs[0].file_name().unwrap(), "tone-trim.mp3");
        let cut = os::probe(&out.outputs[0]).unwrap();
        assert!((cut.duration - 1.5).abs() < 0.3, "{}", cut.duration);
        assert!(run_now("aud.convert", &[wav], json!({ "format": "ogg" })).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_long_job_stops_when_asked() {
        let dir = TempDir::new("media-stop");
        let avi = dir.path("clip.avi");
        write_avi(&avi, 320, 240, 10, 60, true);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        // Ask to stop as soon as the work has started.
        let progress = |f: f32, _: &str| {
            if f >= 0.04 {
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        };
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        assert_eq!(to_mp4(&avi, &ctx).unwrap_err(), Fail::Cancelled);
        // Nothing half made is left behind.
        let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["clip.avi"]);
    }
}
