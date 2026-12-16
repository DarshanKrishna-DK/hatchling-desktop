//! Ogg sound files (Vorbis and Opus). Media Foundation on most Windows computers cannot open
//! them, so they are decoded here, in Rust, to a plain WAV that the usual sound path converts.
//! Vorbis is `lewton` (MIT or Apache-2.0) and Opus is `opus-pure` (BSD-3-Clause).

use super::{Ctx, Fail, Res, fail};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The file to give Media Foundation: the input itself, or a WAV made from it that is
/// deleted when this is dropped.
pub struct Readable {
    path: PathBuf,
    temp: bool,
}

impl Readable {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Readable {
    fn drop(&mut self) {
        if self.temp {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Codec {
    Vorbis,
    Opus,
}

/// Vorbis or Opus, when the file is an Ogg stream of one of them.
fn codec_of(path: &Path) -> Option<Codec> {
    let mut head = [0u8; 512];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).ok()?;
    let head = &head[..n];
    if !head.starts_with(b"OggS") {
        return None;
    }
    if head.windows(8).any(|w| w == b"OpusHead") {
        Some(Codec::Opus)
    } else if head.windows(7).any(|w| w == b"\x01vorbis") {
        Some(Codec::Vorbis)
    } else {
        None
    }
}

const UNREADABLE: &str = "I could not read the sound in this file.";

pub fn readable(input: &Path, ctx: &Ctx) -> Res<Readable> {
    let Some(codec) = codec_of(input) else { return Ok(Readable { path: input.to_path_buf(), temp: false }) };
    ctx.tick(0.01, "Reading the sound")?;
    let path = std::env::temp_dir().join(format!("hatchling-sound-{}-{}.wav", std::process::id(), super::naming::stem(input)));
    let out = Readable { path, temp: true };
    let file = std::fs::File::open(input)?;
    let mut wav = Wav::create(&out.path)?;
    match codec {
        Codec::Vorbis => {
            let mut reader = lewton::inside_ogg::OggStreamReader::new(std::io::BufReader::new(file)).map_err(|_| Fail::Msg(UNREADABLE.into()))?;
            wav.start(reader.ident_hdr.audio_sample_rate, reader.ident_hdr.audio_channels as u16)?;
            let mut i = 0u32;
            while let Some(block) = reader.read_dec_packet_itl().map_err(|_| Fail::Msg(UNREADABLE.into()))? {
                wav.samples(&block)?;
                i += 1;
                if i % 256 == 0 {
                    ctx.check()?;
                }
            }
        }
        Codec::Opus => {
            use opus_pure::{MAX_PACKET_SAMPLES, OggOpusReader, Trim};
            let bad = |_| Fail::Msg(UNREADABLE.into());
            let mut reader = OggOpusReader::new(std::io::BufReader::new(file)).map_err(bad)?;
            let channels = reader.head().channel_count as usize;
            if channels == 0 || channels > 2 {
                return fail("I can only read Opus sound with one or two channels.");
            }
            let mut decoder = reader.head().decoder(48_000).map_err(bad)?;
            let mut trim = Trim::new(reader.head(), 48_000, channels).map_err(bad)?;
            wav.start(48_000, channels as u16)?;
            let mut block = vec![0.0f32; MAX_PACKET_SAMPLES * channels];
            let mut pcm = Vec::with_capacity(block.len());
            for (i, packet) in reader.packets().enumerate() {
                let packet = packet.map_err(bad)?;
                let n = decoder.decode(&packet.data, MAX_PACKET_SAMPLES, &mut block).map_err(bad)?;
                pcm.clear();
                pcm.extend(trim.keep(&packet, &block[..n * channels]).iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16));
                wav.samples(&pcm)?;
                if i % 256 == 0 {
                    ctx.check()?;
                }
            }
        }
    }
    wav.finish()?;
    Ok(out)
}

/// A 16-bit PCM WAV written as it goes, with the sizes filled in at the end.
struct Wav {
    out: BufWriter<std::fs::File>,
    bytes: u64,
}

impl Wav {
    fn create(path: &Path) -> Res<Self> {
        Ok(Wav { out: BufWriter::new(std::fs::File::create(path)?), bytes: 0 })
    }

    fn start(&mut self, rate: u32, channels: u16) -> Res<()> {
        if rate == 0 || channels == 0 {
            return fail(UNREADABLE);
        }
        let block = channels * 2;
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&channels.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * block as u32).to_le_bytes());
        h.extend_from_slice(&block.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data\0\0\0\0");
        self.out.write_all(&h)?;
        Ok(())
    }

    fn samples(&mut self, s: &[i16]) -> Res<()> {
        // A WAV cannot hold more than 4 GB.
        if self.bytes + s.len() as u64 * 2 > u32::MAX as u64 - 64 {
            return fail("This sound is too long for me to convert.");
        }
        for v in s {
            self.out.write_all(&v.to_le_bytes())?;
        }
        self.bytes += s.len() as u64 * 2;
        Ok(())
    }

    fn finish(mut self) -> Res<()> {
        if self.bytes == 0 {
            return fail(UNREADABLE);
        }
        self.out.flush()?;
        let mut f = self.out.into_inner().map_err(|e| Fail::Msg(e.to_string()))?;
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&(36 + self.bytes as u32).to_le_bytes())?;
        f.seek(SeekFrom::Start(40))?;
        f.write_all(&(self.bytes as u32).to_le_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn an_opus_file_becomes_a_wav_of_the_same_length() {
        use opus_pure::{Application, MAX_PACKET_BYTES, OggOpusWriter, OpusEncoder, OpusHead};
        let dir = TempDir::new("ogg-opus");
        let src = dir.path("tone.opus");
        // One second of a 440 Hz tone, in 20 ms packets.
        let pcm: Vec<f32> = (0..48_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.3).collect();
        let mut enc = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let mut w = OggOpusWriter::new(std::fs::File::create(&src).unwrap(), OpusHead::for_encoder(&enc, 48_000)).unwrap();
        let mut packet = vec![0u8; MAX_PACKET_BYTES];
        for block in pcm.chunks_exact(960) {
            let n = enc.encode(block, 960, &mut packet).unwrap();
            w.write_packet(&packet[..n]).unwrap();
        }
        w.finish().unwrap();
        assert_eq!(codec_of(&src), Some(Codec::Opus));

        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let r = readable(&src, &ctx).unwrap();
        let wav = std::fs::read(r.path()).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        let data = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(data, wav.len() - 44);
        // Close to one second of mono 16-bit sound, and not silent.
        assert!((data as i64 - 96_000).abs() < 4_000, "{data}");
        let loud = wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap();
        assert!(loud > 5_000, "{loud}");
        let temp = r.path().to_path_buf();
        drop(r);
        assert!(!temp.exists(), "the WAV is removed after use");
    }

    #[test]
    fn other_files_are_read_as_they_are() {
        let dir = TempDir::new("ogg-none");
        let src = dir.path("tone.wav");
        crate::feed::media::tests::write_wav(&src, 0.2, 440.0);
        assert_eq!(codec_of(&src), None);
        let cancel = AtomicBool::new(false);
        let progress = |_: f32, _: &str| {};
        let ctx = Ctx { cancel: &cancel, progress: &progress, out_dir: None };
        let r = readable(&src, &ctx).unwrap();
        assert_eq!(r.path(), src.as_path());
        drop(r);
        assert!(src.exists());
    }
}
