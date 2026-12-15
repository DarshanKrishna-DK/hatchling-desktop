//! macOS system audio through ScreenCaptureKit (macOS 13 and later).
//!
//! ScreenCaptureKit is the supported way for an app to hear what the Mac plays. It needs the
//! Screen Recording permission (System Settings > Privacy & Security > Screen & System Audio
//! Recording). Only audio is used: the video side is set to a 2 x 2 pixel frame once a second,
//! and those frames are dropped unseen. Without the permission, Watch with me still watches and
//! protests, it just cannot react to the scene.

use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_media::{CMBlockBuffer, CMSampleBuffer, CMTime};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamOutput, SCStreamOutputType,
};

use super::audio::{Resampler, Sink};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// True if the app may capture system audio. Asks the user once (macOS shows its own prompt
/// that leads to System Settings) when it is not granted yet.
pub fn request_permission() -> bool {
    // SAFETY: plain CoreGraphics calls without arguments.
    unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() }
}

pub struct Ivars {
    sink: Sink,
    resampler: std::cell::RefCell<Option<(u32, Resampler)>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "HatchlingWatchAudioOutput"]
    #[ivars = Ivars]
    struct AudioOutput;

    unsafe impl NSObjectProtocol for AudioOutput {}

    unsafe impl SCStreamOutput for AudioOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn stream_didOutputSampleBuffer_ofType(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind != SCStreamOutputType::Audio {
                return;
            }
            // SAFETY: the sample buffer is valid for the duration of this callback.
            unsafe { self.audio(sample_buffer) };
        }
    }
);

impl AudioOutput {
    fn new(sink: Sink) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { sink, resampler: std::cell::RefCell::new(None) });
        // SAFETY: NSObject's init on a freshly allocated object.
        unsafe { msg_send![super(this), init] }
    }

    /// Copy the first channel out as floats and hand it on at 16 kHz.
    #[allow(deprecated)]
    unsafe fn audio(&self, sb: &CMSampleBuffer) {
        // SAFETY (whole function): CoreMedia getters on a valid sample buffer; the copy below
        // writes at most `bytes` into a buffer of exactly that size.
        unsafe {
            let Some(desc) = sb.format_description() else { return };
            let asbd = objc2_core_media::CMAudioFormatDescriptionGetStreamBasicDescription(&desc);
            if asbd.is_null() {
                return;
            }
            let asbd = *asbd;
            // ScreenCaptureKit delivers 32-bit float PCM, one plane per channel.
            if asbd.mBitsPerChannel != 32 {
                return;
            }
            let Some(block): Option<objc2_core_foundation::CFRetained<CMBlockBuffer>> = sb.data_buffer() else { return };
            let bytes = block.data_length();
            let frames = sb.num_samples().max(0) as usize;
            if bytes == 0 || frames == 0 {
                return;
            }
            let mut all = vec![0f32; bytes / 4];
            let Some(dst) = NonNull::new(all.as_mut_ptr().cast()) else { return };
            if block.copy_data_bytes(0, all.len() * 4, dst) != 0 {
                return;
            }
            let channels = asbd.mChannelsPerFrame.max(1) as usize;
            let non_interleaved = asbd.mFormatFlags & (1 << 5) != 0; // kAudioFormatFlagIsNonInterleaved
            let mono: Vec<f32> = if channels == 1 || non_interleaved {
                all.truncate(frames.min(all.len()));
                all
            } else {
                all.chunks_exact(channels).map(|c| c[0]).collect()
            };
            let rate = asbd.mSampleRate.round() as u32;
            let ivars = self.ivars();
            if rate == super::yamnet::SAMPLE_RATE as u32 {
                ivars.sink.push(&mono);
            } else {
                let mut r = ivars.resampler.borrow_mut();
                if r.as_ref().map(|(sr, _)| *sr != rate).unwrap_or(true) {
                    *r = Some((rate, Resampler::new(rate)));
                }
                let mut out = Vec::with_capacity(mono.len() / 2);
                r.as_mut().unwrap().1.push(&mono, &mut out);
                ivars.sink.push(&out);
            }
        }
    }
}

/// The running capture. Dropping it without `stop` leaves the stream to end with the app.
pub struct Stream {
    stream: Retained<SCStream>,
    _output: Retained<AudioOutput>,
    _queue: dispatch2::DispatchRetained<DispatchQueue>,
}

// SAFETY: SCStream may be started and stopped from any thread; the output object is only
// called on its own serial queue.
unsafe impl Send for Stream {}

struct SendContent(Option<Retained<SCShareableContent>>, Option<String>);
// SAFETY: SCShareableContent is an immutable snapshot.
unsafe impl Send for SendContent {}

impl Stream {
    pub fn start(sink: Sink) -> Result<Self, String> {
        // SAFETY: CoreGraphics permission check, no arguments.
        if !unsafe { CGPreflightScreenCaptureAccess() } {
            return Err("Screen Recording permission is not granted, so system audio cannot be heard.".into());
        }
        let (tx, rx) = mpsc::channel::<SendContent>();
        let tx = std::sync::Mutex::new(Some(tx));
        let handler = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: the pointers are valid for this call; retain what we keep.
            let content = unsafe { Retained::retain(content) };
            let err = (!error.is_null()).then(|| unsafe { (*error).localizedDescription().to_string() });
            if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
                let _ = tx.send(SendContent(content, err));
            }
        });
        // SAFETY: the block lives until the handler has run (we wait for it below).
        unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
        let got = rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "The system did not answer in time.".to_string())?;
        let content = got.0.ok_or_else(|| {
            let e = got.1.unwrap_or_default();
            if e.to_lowercase().contains("declined") || e.to_lowercase().contains("permission") {
                format!("Screen Recording permission was declined. {e}")
            } else {
                format!("Could not start listening: {e}")
            }
        })?;

        // SAFETY: plain ScreenCaptureKit setup on objects we own.
        unsafe {
            let display = content.displays().firstObject().ok_or("There is no display to attach to.")?;
            let filter = SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::new());
            let config = SCStreamConfiguration::new();
            config.setCapturesAudio(true);
            config.setSampleRate(16_000);
            config.setChannelCount(1);
            config.setExcludesCurrentProcessAudio(true);
            config.setWidth(2);
            config.setHeight(2);
            config.setMinimumFrameInterval(CMTime::new(1, 1));
            config.setQueueDepth(3);
            let stream = SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), &filter, &config, None);
            let output = AudioOutput::new(sink.clone());
            let queue = DispatchQueue::new("com.get-hatchling.desktop.watch-audio", None);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Audio,
                    Some(&queue),
                )
                .map_err(|e| format!("Could not start listening: {}", e.localizedDescription()))?;
            let fail = sink.clone();
            let started = RcBlock::new(move |error: *mut NSError| {
                if !error.is_null() {
                    let e = (*error).localizedDescription().to_string();
                    fail.fail(format!("Could not start listening: {e}"));
                }
            });
            stream.startCaptureWithCompletionHandler(Some(&started));
            Ok(Self { stream, _output: output, _queue: queue })
        }
    }

    pub fn stop(self) {
        // SAFETY: stopping a stream we started.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}
