#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::AppConfig;
use crate::diag::{compute_audio_metrics, is_diag_enabled, log_audio_event, rms_to_dbfs};
use crate::pipeline::{AudioEvent, UtteranceAudioStats, VadGate};
use crate::vad::{
    EnergyVadGate, SileroVadGate, SpeechSegmenter, StreamEmit, PRE_ROLL_FRAMES, VAD_BATCH_FRAMES,
    VAD_FRAME_SAMPLES,
};
use crate::win32::{
    wide, CloseHandle, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    CreateEventW, PropVariantClear, SetEvent, WaitForMultipleObjects, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMOPTIONS_NONE,
    AUDCLNT_STREAMOPTIONS_RAW, AUDIO_CATEGORY_SPEECH, AUDIO_CATEGORY_VOICE_TYPING,
    AUDIO_CLIENT_PROPERTIES, CLSCTX_ALL, CLSID_MMDEVICE_ENUMERATOR, COINIT_MULTITHREADED,
    DEVICE_STATE_ACTIVE, E_CAPTURE, E_COMMUNICATIONS, E_CONSOLE, GUID, HANDLE,
    IID_IAUDIO_CAPTURE_CLIENT, IID_IAUDIO_CLIENT, IID_IAUDIO_CLIENT2, IID_IMMDEVICE_ENUMERATOR,
    KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, KSDATAFORMAT_SUBTYPE_PCM, PKEY_DEVICE_FRIENDLY_NAME,
    PROPERTYKEY, PROPVARIANT, STGM_READ, VT_LPWSTR, WAIT_OBJECT_0_WIN,
    WAVEFORMATEXTENSIBLE_PACKED, WAVEFORMATEX_PACKED, WAVE_FORMAT_EXTENSIBLE_TAG,
    WAVE_FORMAT_IEEE_FLOAT_TAG, WAVE_FORMAT_PCM_TAG,
};

const TARGET_SAMPLE_RATE: u32 = 16_000;
const RING_CAPACITY: usize = 131_072; // power of 2 (~2.7s @ 48kHz mono)
const WARM_MIC_IDLE_CLOSE_SECS: u64 = 300;

// WinMM fallback constants
const WAVE_MAPPER: u32 = u32::MAX;
const WAVE_FORMAT_PCM: u16 = 1;
const CALLBACK_EVENT: u32 = 0x0005_0000;
const WHDR_DONE: u32 = 0x0000_0001;
const WINMM_NUM_BUFS: usize = 8;
const WINMM_FRAME_SAMPLES: usize = 640; // 40ms @ 16kHz

#[repr(C)]
struct WAVEFORMATEX {
    wFormatTag: u16,
    nChannels: u16,
    nSamplesPerSec: u32,
    nAvgBytesPerSec: u32,
    nBlockAlign: u16,
    wBitsPerSample: u16,
    cbSize: u16,
}

#[repr(C)]
struct WAVEHDR {
    lpData: *mut u8,
    dwBufferLength: u32,
    dwBytesRecorded: u32,
    dwUser: usize,
    dwFlags: u32,
    dwLoops: u32,
    lpNext: *mut WAVEHDR,
    reserved: usize,
}

#[link(name = "winmm")]
extern "system" {
    fn waveInGetNumDevs() -> u32;
    fn waveInOpen(
        phwi: *mut isize,
        uDeviceID: u32,
        pwfx: *const WAVEFORMATEX,
        dwCallback: usize,
        dwInstance: usize,
        fdwOpen: u32,
    ) -> u32;
    fn waveInPrepareHeader(hwi: isize, pwh: *mut WAVEHDR, cbwh: u32) -> u32;
    fn waveInUnprepareHeader(hwi: isize, pwh: *mut WAVEHDR, cbwh: u32) -> u32;
    fn waveInAddBuffer(hwi: isize, pwh: *mut WAVEHDR, cbwh: u32) -> u32;
    fn waveInStart(hwi: isize) -> u32;
    fn waveInReset(hwi: isize) -> u32;
    fn waveInClose(hwi: isize) -> u32;
}

/// Lock-free Single-Producer Single-Consumer ring buffer (zero mutexes, zero heap allocations on push).
pub struct SpscRing {
    buf: Box<[UnsafeCell<f32>]>,
    mask: usize,
    head: AtomicUsize, // read index (consumer)
    tail: AtomicUsize, // write index (producer)
}

unsafe impl Sync for SpscRing {}
unsafe impl Send for SpscRing {}

impl SpscRing {
    pub fn new(capacity_pow2: usize) -> Self {
        assert!(capacity_pow2.is_power_of_two() && capacity_pow2 >= 1024);
        let vec: Vec<UnsafeCell<f32>> = (0..capacity_pow2).map(|_| UnsafeCell::new(0.0)).collect();
        Self {
            buf: vec.into_boxed_slice(),
            mask: capacity_pow2 - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    pub fn push_slice(&self, samples: &[f32]) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Relaxed);
        let free = self.buf.len().saturating_sub(tail.wrapping_sub(head));
        let count = samples.len().min(free);
        for (i, &s) in samples[..count].iter().enumerate() {
            let idx = tail.wrapping_add(i) & self.mask;
            unsafe {
                *self.buf[idx].get() = s;
            }
        }
        self.tail.store(tail.wrapping_add(count), Ordering::Release);
        count
    }

    pub fn pop_into(&self, dst: &mut Vec<f32>) -> usize {
        let tail = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Relaxed);
        let avail = tail.wrapping_sub(head);
        if avail == 0 {
            return 0;
        }
        dst.reserve(avail);
        for i in 0..avail {
            let idx = head.wrapping_add(i) & self.mask;
            unsafe {
                dst.push(*self.buf[idx].get());
            }
        }
        self.head.store(head.wrapping_add(avail), Ordering::Release);
        avail
    }
}

#[derive(Clone, Copy, Debug)]
enum SampleKind {
    Float32,
    Int16,
    Int24,
    Int32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StereoMode {
    Probing,
    Average,
    Channel0,
    Channel1,
}

struct StereoHealthMixer {
    mode: StereoMode,
    e0: f64,
    e1: f64,
    dot: f64,
    probed_frames: usize,
    reported_health: bool,
}

impl StereoHealthMixer {
    fn new() -> Self {
        Self {
            mode: StereoMode::Probing,
            e0: 0.0,
            e1: 0.0,
            dot: 0.0,
            probed_frames: 0,
            reported_health: false,
        }
    }

    fn take_health_log(&mut self) -> Option<String> {
        if self.reported_health || self.mode == StereoMode::Probing {
            return None;
        }
        self.reported_health = true;
        let denom = (self.e0 * self.e1).sqrt().max(1e-12);
        let corr = self.dot / denom;
        let mode_str = match self.mode {
            StereoMode::Average => "Average",
            StereoMode::Channel0 => "Channel0",
            StereoMode::Channel1 => "Channel1",
            StereoMode::Probing => "Probing",
        };
        Some(format!(
            "ChannelHealth: mode={mode_str} e0={:.5} e1={:.5} corr={corr:.3}",
            self.e0, self.e1
        ))
    }

    #[inline]
    fn mix(&mut self, a: f32, b: f32) -> f32 {
        match self.mode {
            StereoMode::Average => 0.5 * (a + b),
            StereoMode::Channel0 => a,
            StereoMode::Channel1 => b,
            StereoMode::Probing => {
                let ea = (a as f64) * (a as f64);
                let eb = (b as f64) * (b as f64);
                // Only count active signal frames so silent lead-in doesn't lock stereo mode prematurely.
                if ea + eb > 2e-5 {
                    self.e0 += ea;
                    self.e1 += eb;
                    self.dot += (a as f64) * (b as f64);
                    self.probed_frames += 1;
                }

                if self.probed_frames >= 1200 {
                    let denom = (self.e0 * self.e1).sqrt();
                    if self.e1 < self.e0 * 0.01 {
                        self.mode = StereoMode::Channel0;
                    } else if self.e0 < self.e1 * 0.01 {
                        self.mode = StereoMode::Channel1;
                    } else if denom > 1e-9 && (self.dot / denom) < -0.35 {
                        self.mode = if self.e0 >= self.e1 {
                            StereoMode::Channel0
                        } else {
                            StereoMode::Channel1
                        };
                    } else {
                        self.mode = StereoMode::Average;
                    }
                }
                0.5 * (a + b)
            }
        }
    }
}

/// Stateful streaming Blackman-windowed Sinc resampler from `src_rate` to `16_000 Hz`.
pub struct StreamingResampler {
    src_rate: u32,
    step: f64,
    cutoff: f64,
    half_taps: isize,
    buf: Vec<f32>,
    next_pos: f64,
}

impl StreamingResampler {
    pub fn new(src_rate: u32) -> Self {
        let rate = src_rate.max(8_000);
        let step = rate as f64 / TARGET_SAMPLE_RATE as f64;
        let cutoff = (0.45 * (TARGET_SAMPLE_RATE as f64 / rate as f64)).min(0.45);
        let half_taps = ((12.0 * step.max(1.0)).ceil() as isize).clamp(12, 48);
        let mut buf = Vec::with_capacity(4096);
        if rate != TARGET_SAMPLE_RATE {
            buf.resize(half_taps as usize, 0.0);
        }
        Self {
            src_rate: rate,
            step,
            cutoff,
            half_taps,
            buf,
            next_pos: half_taps as f64,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.src_rate == TARGET_SAMPLE_RATE {
            out.extend_from_slice(input);
            return;
        }

        self.buf.extend_from_slice(input);
        self.emit_ready(out);
    }

    pub fn flush(&mut self, out: &mut Vec<f32>) {
        if self.src_rate == TARGET_SAMPLE_RATE {
            return;
        }
        let pad = self.half_taps as usize + 2;
        self.buf.resize(self.buf.len() + pad, 0.0);
        self.emit_ready(out);
    }

    fn emit_ready(&mut self, out: &mut Vec<f32>) {
        let pi = std::f64::consts::PI;
        let avail_end = self.buf.len() as isize - self.half_taps - 1;
        while (self.next_pos.floor() as isize) < avail_end {
            let center = self.next_pos;
            let center_idx = center.floor() as isize;
            let mut acc = 0.0f64;
            let mut wsum = 0.0f64;

            for k in -self.half_taps..=self.half_taps {
                let idx = center_idx + k;
                if idx < 0 || idx >= self.buf.len() as isize {
                    continue;
                }
                let x = (idx as f64) - center;
                let norm_pos = (x / (self.half_taps as f64) + 1.0) * 0.5;
                let window = 0.42
                    - 0.5 * (2.0 * pi * norm_pos).cos()
                    + 0.08 * (4.0 * pi * norm_pos).cos();
                let arg = 2.0 * self.cutoff * x;
                let sinc = if arg.abs() < 1e-8 {
                    2.0 * self.cutoff
                } else {
                    (pi * arg).sin() / (pi * x)
                };
                let w = sinc * window;
                acc += self.buf[idx as usize] as f64 * w;
                wsum += w;
            }
            let val = if wsum.abs() > 1e-9 {
                (acc / wsum) as f32
            } else {
                0.0
            };
            out.push(val.clamp(-1.0, 1.0));
            self.next_pos += self.step;
        }

        let drop_count = (self.next_pos.floor() as isize - self.half_taps).max(0) as usize;
        if drop_count > 0 && drop_count <= self.buf.len() {
            self.buf.drain(..drop_count);
            self.next_pos -= drop_count as f64;
        }
    }
}

/// Stateful 75 Hz 1st-order High-Pass Filter (removes DC offset, fan/AC hum, and desk thumps).
pub struct StreamingHpf {
    alpha: f32,
    prev_x: f32,
    prev_y: f32,
    initialized: bool,
}

impl StreamingHpf {
    pub fn new() -> Self {
        Self {
            alpha: 0.9714,
            prev_x: 0.0,
            prev_y: 0.0,
            initialized: false,
        }
    }

    pub fn reset(&mut self) {
        self.prev_x = 0.0;
        self.prev_y = 0.0;
        self.initialized = false;
    }

    #[inline]
    pub fn filter_in_place(&mut self, samples: &mut [f32]) {
        for s in samples.iter_mut() {
            let x = *s;
            if !self.initialized {
                self.prev_x = x;
                self.prev_y = 0.0;
                self.initialized = true;
                *s = 0.0;
                continue;
            }
            let y = self.alpha * (self.prev_y + x - self.prev_x);
            self.prev_x = x;
            self.prev_y = y;
            *s = y;
        }
    }
}

/// Noise-floor-gated pre-VAD streaming AGC (rolling 10th-percentile floor, max 6x gain, fast attack / slow release).
pub struct StreamingAgc {
    gain: f32,
    noise_floor: f32,
    floor_history: [f32; 64],
    history_len: usize,
    history_cursor: usize,
    seeded_floor: bool,
}

impl StreamingAgc {
    const MAX_GAIN: f32 = 6.0;
    const TARGET_RMS: f32 = 0.09;
    const MIN_FLOOR: f32 = 0.0005;
    const MAX_FLOOR: f32 = 0.035;

    pub fn new() -> Self {
        Self {
            gain: 1.0,
            noise_floor: 0.002,
            floor_history: [0.0; 64],
            history_len: 0,
            history_cursor: 0,
            seeded_floor: false,
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
        self.noise_floor = 0.002;
        self.floor_history = [0.0; 64];
        self.history_len = 0;
        self.history_cursor = 0;
        self.seeded_floor = false;
    }

    pub fn noise_floor_rms(&self) -> f32 {
        self.noise_floor
    }

    pub fn current_gain(&self) -> f32 {
        self.gain
    }

    fn update_noise_floor(&mut self, block_rms: f32) {
        if block_rms <= 1e-6 {
            // Pure digital zeros should not collapse noise floor below MIN_FLOOR or lock gain up.
            if !self.seeded_floor {
                self.noise_floor = Self::MIN_FLOOR;
            }
            return;
        }
        if !self.seeded_floor {
            self.noise_floor = block_rms.clamp(Self::MIN_FLOOR, Self::MAX_FLOOR);
            self.seeded_floor = true;
        }
        self.floor_history[self.history_cursor] = block_rms;
        self.history_cursor = (self.history_cursor + 1) % self.floor_history.len();
        if self.history_len < self.floor_history.len() {
            self.history_len += 1;
        }

        if self.history_len >= 4 {
            let mut scratch = [0.0f32; 64];
            let slice = &mut scratch[..self.history_len];
            slice.copy_from_slice(&self.floor_history[..self.history_len]);
            let kth = (self.history_len / 10).min(self.history_len - 1);
            let (_, nth, _) = slice.select_nth_unstable_by(kth, |a, b| a.total_cmp(b));
            let p10 = nth.clamp(Self::MIN_FLOOR, Self::MAX_FLOOR);
            if p10 < self.noise_floor {
                // Fast downward adaptation when room gets quieter
                self.noise_floor = (self.noise_floor * 0.80 + p10 * 0.20)
                    .clamp(Self::MIN_FLOOR, Self::MAX_FLOOR);
            } else if p10 <= self.noise_floor * 2.2 {
                // Very slow upward drift so continuous speech never drags the noise floor up
                self.noise_floor = (self.noise_floor * 0.994 + p10 * 0.006)
                    .clamp(Self::MIN_FLOOR, Self::MAX_FLOOR);
            }
        }
    }

    /// Processes 512-sample sub-blocks in place and returns `true` if raw energy exceeded `noise_floor * 1.4`.
    pub fn process_block_in_place(&mut self, samples: &mut [f32]) -> bool {
        if samples.is_empty() {
            return false;
        }
        let mut any_above_floor = false;
        for chunk in samples.chunks_mut(VAD_FRAME_SAMPLES) {
            let mut sum_sq = 0.0f64;
            let mut raw_peak = 0.0f32;
            for &s in chunk.iter() {
                sum_sq += (s as f64) * (s as f64);
                let av = s.abs();
                if av > raw_peak {
                    raw_peak = av;
                }
            }
            let raw_rms = (sum_sq / chunk.len() as f64).sqrt() as f32;
            self.update_noise_floor(raw_rms);

            let gate_thresh = (self.noise_floor * 1.4).max(Self::MIN_FLOOR * 1.4);
            let above = raw_rms >= gate_thresh;
            if above {
                any_above_floor = true;
            }

            let target_gain = if above {
                let raw_target = (Self::TARGET_RMS / raw_rms.max(1e-4)).clamp(1.0, Self::MAX_GAIN);
                let peak_cap = (0.88 / raw_peak.max(1e-4)).max(1.0);
                raw_target.min(peak_cap)
            } else {
                // Sub-floor fan noise: gate gain toward 1.0x instead of amplifying background hum
                1.0
            };

            let prev_gain = self.gain;
            let alpha = if target_gain < prev_gain {
                if raw_peak * prev_gain > 0.88 {
                    0.55 // immediate transient attenuation to prevent clipping
                } else if above {
                    0.25
                } else {
                    0.06 // slow smooth release in quiet pauses (~500 ms)
                }
            } else {
                0.45 // fast upward speech attack so initial syllables aren't buried
            };
            let next_gain = (prev_gain + (target_gain - prev_gain) * alpha).clamp(1.0, Self::MAX_GAIN);
            let n = chunk.len() as f32;
            for (i, s) in chunk.iter_mut().enumerate() {
                let g = prev_gain + (next_gain - prev_gain) * ((i + 1) as f32 / n);
                *s = (*s * g).clamp(-1.0, 1.0);
            }
            self.gain = next_gain;
        }
        any_above_floor
    }
}

/// Shared Batched Pre-VAD AGC + 96ms (3x512) Silero VAD + RMS energy bypass stage (live + --bench).
pub fn process_pre_agc_batches<F>(
    pre_agc_accum: &mut Vec<f32>,
    agc: &mut StreamingAgc,
    vad: &mut dyn VadGate,
    segmenter: &mut SpeechSegmenter,
    probs_scratch: &mut Vec<f32>,
    is_flushing: bool,
    mut on_chunk: F,
) where
    F: FnMut(StreamEmit),
{
    let batch_len = VAD_FRAME_SAMPLES * VAD_BATCH_FRAMES; // 1536 samples = 96 ms
    let mut cursor = 0usize;

    while cursor + batch_len <= pre_agc_accum.len() {
        let batch = &mut pre_agc_accum[cursor..cursor + batch_len];
        cursor += batch_len;

        let above_floor = agc.process_block_in_place(batch);
        if !above_floor && !segmenter.is_in_speech() {
            // Cheap RMS energy pre-check bypass: strictly < noise_floor * 1.4 outside speech
            for frame_slice in batch.chunks_exact(VAD_FRAME_SAMPLES) {
                let mut frame = [0.0f32; VAD_FRAME_SAMPLES];
                frame.copy_from_slice(frame_slice);
                if let Some(emit) = segmenter.push_frame(&frame, 0.0) {
                    on_chunk(emit);
                }
            }
        } else {
            vad.score_batch(batch, VAD_FRAME_SAMPLES, probs_scratch);
            for (i, frame_slice) in batch.chunks_exact(VAD_FRAME_SAMPLES).enumerate() {
                let mut frame = [0.0f32; VAD_FRAME_SAMPLES];
                frame.copy_from_slice(frame_slice);
                let prob = probs_scratch.get(i).copied().unwrap_or(0.0);
                if let Some(emit) = segmenter.push_frame(&frame, prob) {
                    on_chunk(emit);
                }
            }
        }
    }

    if cursor > 0 {
        pre_agc_accum.drain(..cursor);
    }

    if is_flushing && !pre_agc_accum.is_empty() {
        // Align any remaining 1..2 frames + fractional tail up to full 512-sample boundary
        let rem = pre_agc_accum.len() % VAD_FRAME_SAMPLES;
        if rem != 0 {
            let pad = VAD_FRAME_SAMPLES - rem;
            pre_agc_accum.resize(pre_agc_accum.len() + pad, 0.0);
        }
        let above_floor = agc.process_block_in_place(pre_agc_accum);
        if !above_floor && !segmenter.is_in_speech() {
            for frame_slice in pre_agc_accum.chunks_exact(VAD_FRAME_SAMPLES) {
                let mut frame = [0.0f32; VAD_FRAME_SAMPLES];
                frame.copy_from_slice(frame_slice);
                if let Some(emit) = segmenter.push_frame(&frame, 0.0) {
                    on_chunk(emit);
                }
            }
        } else {
            vad.score_batch(pre_agc_accum, VAD_FRAME_SAMPLES, probs_scratch);
            for (i, frame_slice) in pre_agc_accum.chunks_exact(VAD_FRAME_SAMPLES).enumerate() {
                let mut frame = [0.0f32; VAD_FRAME_SAMPLES];
                frame.copy_from_slice(frame_slice);
                let prob = probs_scratch.get(i).copied().unwrap_or(0.0);
                if let Some(emit) = segmenter.push_frame(&frame, prob) {
                    on_chunk(emit);
                }
            }
        }
        pre_agc_accum.clear();
    }
}

#[derive(Clone, Debug)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
}

pub fn warm_mic_enabled() -> bool {
    std::env::var("CRABB_WARM_MIC")
        .map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true")
        })
        .unwrap_or(false)
}

struct MicStartReq {
    utterance_id: u64,
    toggle_mode: bool,
    asr_tx: SyncSender<AudioEvent>,
    asr_busy: Arc<AtomicBool>,
    started_at: Instant,
}

struct MicControlState {
    pending_start: Option<MicStartReq>,
    utterance_running: bool,
    stop_requested: bool,
    cancel_requested: bool,
    shutdown: bool,
}

struct MicShared {
    rms_bits: Arc<AtomicU32>,
    has_mic: Arc<AtomicBool>,
    active_uid: AtomicU64,
    warm_mic: AtomicBool,
    hold_pause_ms: AtomicU32,
    toggle_pause_ms: AtomicU32,
    config_dirty: AtomicBool,
    mic_device: Mutex<String>,
    mix_format: Mutex<String>,
    wake_event: HANDLE,
    ctrl: Mutex<MicControlState>,
    cv: Condvar,
}

struct CaptureProducer {
    ring: Arc<SpscRing>,
    capture_rate: Arc<AtomicU32>,
    stop_event: HANDLE,
    running: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    resampler: StreamingResampler,
    hpf: StreamingHpf,
    agc: StreamingAgc,
    warm_pre_roll: VecDeque<[f32; VAD_FRAME_SAMPLES]>,
    warm_tail: Vec<f32>,
    raw_scratch: Vec<f32>,
    resampled_scratch: Vec<f32>,
    idle_since: Instant,
}

impl CaptureProducer {
    fn open(
        has_mic: Arc<AtomicBool>,
        device_sel: String,
        mix_format_out: Option<Arc<Mutex<String>>>,
    ) -> Option<Self> {
        let ring = Arc::new(SpscRing::new(RING_CAPACITY));
        let capture_rate = Arc::new(AtomicU32::new(0));
        let stop_event = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
        if stop_event == 0 {
            return None;
        }
        let capture_ready = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
        let running = Arc::new(AtomicBool::new(true));

        let ring_prod = Arc::clone(&ring);
        let rate_prod = Arc::clone(&capture_rate);
        let has_mic_prod = Arc::clone(&has_mic);
        let running_prod = Arc::clone(&running);

        let handle = thread::spawn(move || {
            let wasapi_ok = unsafe {
                run_wasapi_producer(
                    stop_event,
                    capture_ready,
                    &ring_prod,
                    &rate_prod,
                    &has_mic_prod,
                    &running_prod,
                    &device_sel,
                    mix_format_out.as_deref(),
                )
            };
            if !wasapi_ok && running_prod.load(Ordering::Acquire) {
                unsafe {
                    run_winmm_producer(
                        stop_event,
                        capture_ready,
                        &ring_prod,
                        &rate_prod,
                        &has_mic_prod,
                        &running_prod,
                    );
                }
            }
            if capture_ready != 0 {
                unsafe {
                    SetEvent(capture_ready);
                }
            }
        });

        if capture_ready != 0 {
            unsafe {
                crate::win32::WaitForSingleObject(capture_ready, 1500);
                CloseHandle(capture_ready);
            }
        }

        let src_rate = capture_rate.load(Ordering::Acquire);
        if src_rate == 0 {
            running.store(false, Ordering::Release);
            unsafe {
                SetEvent(stop_event);
            }
            let _ = handle.join();
            unsafe {
                CloseHandle(stop_event);
            }
            return None;
        }

        Some(Self {
            ring,
            capture_rate,
            stop_event,
            running,
            handle: Some(handle),
            resampler: StreamingResampler::new(src_rate),
            hpf: StreamingHpf::new(),
            agc: StreamingAgc::new(),
            warm_pre_roll: VecDeque::with_capacity(PRE_ROLL_FRAMES + 1),
            warm_tail: Vec::with_capacity(2048),
            raw_scratch: Vec::with_capacity(4096),
            resampled_scratch: Vec::with_capacity(2048),
            idle_since: Instant::now(),
        })
    }

    fn drain_into_warm_preroll(&mut self) {
        self.raw_scratch.clear();
        self.ring.pop_into(&mut self.raw_scratch);
        if self.raw_scratch.is_empty() {
            return;
        }
        self.resampled_scratch.clear();
        self.resampler
            .process(&self.raw_scratch, &mut self.resampled_scratch);
        self.raw_scratch.clear();
        if self.resampled_scratch.is_empty() {
            return;
        }
        self.hpf.filter_in_place(&mut self.resampled_scratch);
        self.warm_tail.extend_from_slice(&self.resampled_scratch);

        let aligned = (self.warm_tail.len() / VAD_FRAME_SAMPLES) * VAD_FRAME_SAMPLES;
        if aligned > 0 {
            let _ = self.agc.process_block_in_place(&mut self.warm_tail[..aligned]);
            for slice in self.warm_tail[..aligned].chunks_exact(VAD_FRAME_SAMPLES) {
                let mut frame = [0.0f32; VAD_FRAME_SAMPLES];
                frame.copy_from_slice(slice);
                if self.warm_pre_roll.len() == PRE_ROLL_FRAMES {
                    self.warm_pre_roll.pop_front();
                }
                self.warm_pre_roll.push_back(frame);
            }
            self.warm_tail.drain(..aligned);
        }
    }

    fn close(mut self) {
        self.running.store(false, Ordering::Release);
        unsafe {
            if self.stop_event != 0 {
                SetEvent(self.stop_event);
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        unsafe {
            if self.stop_event != 0 {
                CloseHandle(self.stop_event);
                self.stop_event = 0;
            }
        }
    }
}

/// Real-time capture + streaming resampler + noise-floor AGC + persistent Silero VAD controller.
pub struct MicRecorder {
    shared: Arc<MicShared>,
    worker: Option<JoinHandle<()>>,
}

impl MicRecorder {
    pub fn new() -> Self {
        Self::new_with_config(&AppConfig::default_for_ram_mb(8192))
    }

    pub fn new_with_config(cfg: &AppConfig) -> Self {
        let has_device = probe_has_capture_device();
        let wake_event = unsafe { CreateEventW(null_mut(), 0, 0, null()) };
        let shared = Arc::new(MicShared {
            rms_bits: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            has_mic: Arc::new(AtomicBool::new(has_device)),
            active_uid: AtomicU64::new(0),
            warm_mic: AtomicBool::new(cfg.warm_mic || warm_mic_enabled()),
            hold_pause_ms: AtomicU32::new(cfg.hold_pause_ms),
            toggle_pause_ms: AtomicU32::new(cfg.toggle_pause_ms),
            config_dirty: AtomicBool::new(false),
            mic_device: Mutex::new(cfg.mic_device.clone()),
            mix_format: Mutex::new("Not opened yet (on-demand)".to_string()),
            wake_event,
            ctrl: Mutex::new(MicControlState {
                pending_start: None,
                utterance_running: false,
                stop_requested: false,
                cancel_requested: false,
                shutdown: false,
            }),
            cv: Condvar::new(),
        });

        let shared_worker = Arc::clone(&shared);
        let worker = thread::spawn(move || {
            run_persistent_audio_worker(&shared_worker);
        });

        Self {
            shared,
            worker: Some(worker),
        }
    }

    pub fn apply_config(&self, cfg: &AppConfig) {
        self.shared.warm_mic.store(cfg.warm_mic, Ordering::Release);
        self.shared
            .hold_pause_ms
            .store(cfg.hold_pause_ms, Ordering::Release);
        self.shared
            .toggle_pause_ms
            .store(cfg.toggle_pause_ms, Ordering::Release);
        if let Ok(mut dev) = self.shared.mic_device.lock() {
            if *dev != cfg.mic_device {
                *dev = cfg.mic_device.clone();
                self.shared.config_dirty.store(true, Ordering::Release);
            }
        }
        self.shared.config_dirty.store(true, Ordering::Release);
        self.shared.cv.notify_all();
        unsafe {
            if self.shared.wake_event != 0 {
                SetEvent(self.shared.wake_event);
            }
        }
    }

    pub fn active_mix_format(&self) -> String {
        self.shared
            .mix_format
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "Unknown".to_string())
    }

    pub fn rms(&self) -> f32 {
        f32::from_bits(self.shared.rms_bits.load(Ordering::Relaxed))
    }

    pub fn rms_flag(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.shared.rms_bits)
    }

    pub fn is_live_mic(&self) -> bool {
        self.shared.has_mic.load(Ordering::Relaxed)
    }

    pub fn start_streaming(
        &mut self,
        utterance_id: u64,
        toggle_mode: bool,
        asr_tx: SyncSender<AudioEvent>,
        asr_busy: Arc<AtomicBool>,
    ) -> bool {
        if !probe_has_capture_device() {
            self.shared.has_mic.store(false, Ordering::Relaxed);
            return false;
        }
        self.shared.has_mic.store(true, Ordering::Relaxed);
        self.shared.active_uid.store(utterance_id, Ordering::Release);

        if let Ok(mut ctrl) = self.shared.ctrl.lock() {
            ctrl.pending_start = Some(MicStartReq {
                utterance_id,
                toggle_mode,
                asr_tx,
                asr_busy,
                started_at: Instant::now(),
            });
            ctrl.stop_requested = false;
            ctrl.cancel_requested = false;
            self.shared.cv.notify_all();
        }
        unsafe {
            if self.shared.wake_event != 0 {
                SetEvent(self.shared.wake_event);
            }
        }
        true
    }

    /// Signals stop without blocking the UI thread (Audio+VAD worker drains & emits EndOfUtterance).
    pub fn stop_async(&mut self) {
        if let Ok(mut ctrl) = self.shared.ctrl.lock() {
            ctrl.stop_requested = true;
            ctrl.cancel_requested = false;
            self.shared.cv.notify_all();
        }
        unsafe {
            if self.shared.wake_event != 0 {
                SetEvent(self.shared.wake_event);
            }
        }
    }

    /// Signals immediate abort without blocking the UI thread.
    pub fn cancel_async(&mut self) {
        self.shared.active_uid.store(0, Ordering::Release);
        if let Ok(mut ctrl) = self.shared.ctrl.lock() {
            ctrl.pending_start = None;
            ctrl.cancel_requested = true;
            ctrl.stop_requested = false;
            self.shared.cv.notify_all();
        }
        unsafe {
            if self.shared.wake_event != 0 {
                SetEvent(self.shared.wake_event);
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop_async();
        if let Ok(mut ctrl) = self.shared.ctrl.lock() {
            while ctrl.utterance_running || ctrl.pending_start.is_some() {
                if let Ok((next, _)) = self
                    .shared
                    .cv
                    .wait_timeout(ctrl, Duration::from_millis(2500))
                {
                    ctrl = next;
                    if !ctrl.utterance_running && ctrl.pending_start.is_none() {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
    }
}

impl Drop for MicRecorder {
    fn drop(&mut self) {
        self.cancel_async();
        if let Ok(mut ctrl) = self.shared.ctrl.lock() {
            ctrl.shutdown = true;
            self.shared.cv.notify_all();
        }
        unsafe {
            if self.shared.wake_event != 0 {
                SetEvent(self.shared.wake_event);
            }
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        unsafe {
            if self.shared.wake_event != 0 {
                CloseHandle(self.shared.wake_event);
            }
        }
    }
}

fn load_persistent_vad_gate() -> Box<dyn VadGate> {
    match SileroVadGate::load_default() {
        Ok(g) => Box::new(g),
        Err(e) => {
            log_audio_event(&format!("Silero ONNX fallback to EnergyVadGate: {e}"));
            Box::new(EnergyVadGate::new())
        }
    }
}

fn run_persistent_audio_worker(shared: &MicShared) {
    // Persistent Silero VAD context: initialized once at worker startup; only reset_state() per utterance.
    let mut vad_gate = load_persistent_vad_gate();
    let mut warm_mode = shared.warm_mic.load(Ordering::Acquire);
    let current_device = || {
        shared
            .mic_device
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "default".to_string())
    };
    let mut warm_capture: Option<CaptureProducer> = if warm_mode {
        CaptureProducer::open(Arc::clone(&shared.has_mic), current_device(), None)
    } else {
        None
    };
    let mut warm_paused_after_idle = false;

    loop {
        if shared.config_dirty.swap(false, Ordering::AcqRel) {
            let next_warm = shared.warm_mic.load(Ordering::Acquire);
            if !next_warm {
                if let Some(cap) = warm_capture.take() {
                    cap.close();
                }
            } else if !warm_mode || warm_capture.is_some() {
                if let Some(cap) = warm_capture.take() {
                    cap.close();
                }
                warm_capture =
                    CaptureProducer::open(Arc::clone(&shared.has_mic), current_device(), None);
            }
            warm_mode = next_warm;
            warm_paused_after_idle = false;
        }
        let req = {
            let mut ctrl = match shared.ctrl.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            loop {
                if ctrl.shutdown {
                    drop(ctrl);
                    if let Some(cap) = warm_capture.take() {
                        cap.close();
                    }
                    return;
                }
                if shared.config_dirty.load(Ordering::Acquire) {
                    break None;
                }
                if let Some(req) = ctrl.pending_start.take() {
                    if ctrl.cancel_requested {
                        ctrl.cancel_requested = false;
                        ctrl.utterance_running = false;
                        shared.cv.notify_all();
                        let _ = req.asr_tx.send(AudioEvent::EndOfUtterance {
                            utterance_id: req.utterance_id,
                            cancelled: true,
                            stats: None,
                        });
                        continue;
                    }
                    // Preserve stop_requested if stop_async arrived before worker popped pending_start.
                    ctrl.utterance_running = true;
                    break Some(req);
                }

                if warm_mode {
                    drop(ctrl);
                    if let Some(ref mut cap) = warm_capture {
                        cap.drain_into_warm_preroll();
                        if cap.idle_since.elapsed() >= Duration::from_secs(WARM_MIC_IDLE_CLOSE_SECS)
                        {
                            let old = warm_capture.take().unwrap();
                            old.close();
                            warm_paused_after_idle = true;
                            log_audio_event("Warm mic standby auto-closed after 300s idle");
                        } else {
                            unsafe {
                                WaitForMultipleObjects(1, &shared.wake_event, 0, 15);
                            }
                        }
                    } else if warm_paused_after_idle {
                        // Auto-closed after 300s idle: wait sleep-zero until next StartReq re-arms warm standby.
                        ctrl = match shared.ctrl.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        let res = shared.cv.wait(ctrl);
                        ctrl = match res {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        continue;
                    } else {
                        // No mic detected at launch: wait for next request
                        ctrl = match shared.ctrl.lock() {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        let res = shared.cv.wait(ctrl);
                        ctrl = match res {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                        continue;
                    }
                    ctrl = match shared.ctrl.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                } else {
                    let res = shared.cv.wait(ctrl);
                    ctrl = match res {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
            }
        };

        if let Some(req) = req {
            warm_paused_after_idle = false;
            run_utterance_with_vad(
                req,
                shared,
                vad_gate.as_mut(),
                warm_mode,
                &mut warm_capture,
            );
            if let Ok(mut ctrl) = shared.ctrl.lock() {
                ctrl.utterance_running = false;
                shared.cv.notify_all();
            }
        }
    }
}

fn run_utterance_with_vad(
    req: MicStartReq,
    shared: &MicShared,
    vad_gate: &mut dyn VadGate,
    warm_mode: bool,
    warm_capture: &mut Option<CaptureProducer>,
) {
    let utterance_id = req.utterance_id;
    vad_gate.reset();

    let pause_ms = if req.toggle_mode {
        shared.toggle_pause_ms.load(Ordering::Acquire)
    } else {
        shared.hold_pause_ms.load(Ordering::Acquire)
    };
    let mut segmenter = SpeechSegmenter::with_pause_ms(req.toggle_mode, pause_ms);
    let mut cold_start_ms: Option<u32>;
    let device_sel = shared
        .mic_device
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "default".to_string());

    let mut cap = if warm_mode {
        if let Some(mut existing) = warm_capture.take() {
            existing.drain_into_warm_preroll();
            segmenter.seed_pre_roll(&existing.warm_pre_roll);
            existing.warm_pre_roll.clear();
            cold_start_ms = Some(0);
            existing
        } else {
            cold_start_ms = None;
            match CaptureProducer::open(Arc::clone(&shared.has_mic), device_sel.clone(), None) {
                Some(c) => c,
                None => {
                    shared.rms_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                    let _ = req.asr_tx.send(AudioEvent::EndOfUtterance {
                        utterance_id,
                        cancelled: true,
                        stats: None,
                    });
                    return;
                }
            }
        }
    } else {
        cold_start_ms = None;
        match CaptureProducer::open(Arc::clone(&shared.has_mic), device_sel, None) {
            Some(c) => c,
            None => {
                shared.rms_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                let _ = req.asr_tx.send(AudioEvent::EndOfUtterance {
                    utterance_id,
                    cancelled: true,
                    stats: None,
                });
                return;
            }
        }
    };

    if !warm_mode {
        cap.hpf.reset();
        cap.agc.reset();
    }

    let diag_on = is_diag_enabled();
    let mut raw_16k_diag = if diag_on {
        Vec::with_capacity(16_000 * 6)
    } else {
        Vec::new()
    };
    let mut raw_sum_sq = 0.0f64;
    let mut raw_count = 0usize;
    let mut raw_peak = 0.0f32;
    let mut clipped_count = 0usize;

    let mut pre_agc_accum = if warm_mode && !cap.warm_tail.is_empty() {
        std::mem::take(&mut cap.warm_tail)
    } else {
        Vec::with_capacity(2048)
    };
    let mut resampled_16k = Vec::with_capacity(2048);
    let mut raw_scratch = Vec::with_capacity(4096);
    let mut probs_scratch = Vec::with_capacity(8);

    let mut drain_step = |cap: &mut CaptureProducer, is_flushing: bool| {
        raw_scratch.clear();
        cap.ring.pop_into(&mut raw_scratch);
        if raw_scratch.is_empty() && !is_flushing {
            return;
        }
        if !raw_scratch.is_empty() && cold_start_ms.is_none() {
            cold_start_ms = Some(req.started_at.elapsed().as_millis() as u32);
        }

        resampled_16k.clear();
        if !raw_scratch.is_empty() {
            cap.resampler.process(&raw_scratch, &mut resampled_16k);
            raw_scratch.clear();
        }
        if is_flushing && !warm_mode {
            cap.resampler.flush(&mut resampled_16k);
        }
        if !resampled_16k.is_empty() {
            for &s in &resampled_16k {
                let av = s.abs();
                raw_sum_sq += (s as f64) * (s as f64);
                raw_count += 1;
                if av > raw_peak {
                    raw_peak = av;
                }
                if av >= 0.999 {
                    clipped_count += 1;
                }
            }
            if diag_on {
                raw_16k_diag.extend_from_slice(&resampled_16k);
            }

            cap.hpf.filter_in_place(&mut resampled_16k);

            let sum_sq: f64 = resampled_16k
                .iter()
                .map(|&v| (v as f64) * (v as f64))
                .sum();
            let rms = (sum_sq / resampled_16k.len() as f64).sqrt() as f32;
            shared
                .rms_bits
                .store((rms * 5.5).clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);

            pre_agc_accum.extend_from_slice(&resampled_16k);
        }

        process_pre_agc_batches(
            &mut pre_agc_accum,
            &mut cap.agc,
            vad_gate,
            &mut segmenter,
            &mut probs_scratch,
            is_flushing,
            |emit| {
                let want_partial = emit.request_partial && !req.asr_busy.load(Ordering::Relaxed);
                let _ = req.asr_tx.send(AudioEvent::StreamChunk {
                    utterance_id,
                    chunk_seq: emit.chunk_seq,
                    pcm_16k: emit.pcm_16k,
                    is_final_segment: emit.is_final_segment,
                    is_final_utterance: false,
                    request_partial: want_partial,
                    stats: None,
                });
            },
        );
    };

    let mut cancelled = false;
    loop {
        if shared.active_uid.load(Ordering::Acquire) != utterance_id {
            cancelled = true;
            break;
        }
        if let Ok(ctrl) = shared.ctrl.lock() {
            if ctrl.shutdown || ctrl.cancel_requested {
                cancelled = true;
                break;
            }
            if ctrl.stop_requested || ctrl.pending_start.is_some() {
                break;
            }
        }
        unsafe {
            WaitForMultipleObjects(1, &shared.wake_event, 0, 15);
        }
        drain_step(&mut cap, false);
    }

    if !warm_mode {
        // Close on-demand WASAPI/WinMM producer cleanly and join so driver buffers flush before final drain.
        cap.running.store(false, Ordering::Release);
        unsafe {
            if cap.stop_event != 0 {
                SetEvent(cap.stop_event);
            }
        }
        if let Some(h) = cap.handle.take() {
            let _ = h.join();
        }
        unsafe {
            if cap.stop_event != 0 {
                CloseHandle(cap.stop_event);
                cap.stop_event = 0;
            }
        }
    } else {
        // Warm standby stays open cleanly: brief settle wait to pull final buffered packet
        thread::sleep(Duration::from_millis(12));
    }

    shared.rms_bits.store(0.0f32.to_bits(), Ordering::Relaxed);

    if cancelled {
        segmenter.reset();
        raw_16k_diag.fill(0.0);
        raw_16k_diag.clear();
        pre_agc_accum.clear();
        let _ = req.asr_tx.send(AudioEvent::EndOfUtterance {
            utterance_id,
            cancelled: true,
            stats: None,
        });
        if warm_mode {
            cap.idle_since = Instant::now();
            *warm_capture = Some(cap);
        }
        return;
    }

    drain_step(&mut cap, true);

    let had_speech = segmenter.has_minimum_speech();
    let vad_speech_ms = segmenter.voiced_speech_ms();
    let final_tail = segmenter.finish(true);
    let aborted_short = final_tail.is_none() && !had_speech;

    let (rms_dbfs, peak_dbfs, clip_ratio) = if raw_count > 0 {
        let m = if diag_on {
            compute_audio_metrics(&raw_16k_diag)
        } else {
            let rms = (raw_sum_sq / raw_count as f64).sqrt() as f32;
            crate::diag::AudioMetrics {
                rms_dbfs: rms_to_dbfs(rms),
                peak_dbfs: rms_to_dbfs(raw_peak),
                clip_ratio: clipped_count as f32 / raw_count as f32,
            }
        };
        (m.rms_dbfs, m.peak_dbfs, m.clip_ratio)
    } else {
        (-120.0, -120.0, 0.0)
    };

    let stats = UtteranceAudioStats {
        rms_dbfs,
        peak_dbfs,
        clip_ratio,
        noise_floor_dbfs: rms_to_dbfs(cap.agc.noise_floor_rms()),
        vad_speech_ms,
        cold_start_ms: cold_start_ms.unwrap_or(0),
        raw_16k: raw_16k_diag,
    };

    if warm_mode {
        cap.idle_since = Instant::now();
        cap.warm_pre_roll.clear();
        *warm_capture = Some(cap);
    }

    if let Some(emit) = final_tail {
        let _ = req.asr_tx.send(AudioEvent::StreamChunk {
            utterance_id,
            chunk_seq: emit.chunk_seq,
            pcm_16k: emit.pcm_16k,
            is_final_segment: true,
            is_final_utterance: true,
            request_partial: false,
            stats: Some(stats),
        });
    } else {
        let _ = req.asr_tx.send(AudioEvent::EndOfUtterance {
            utterance_id,
            cancelled: aborted_short,
            stats: Some(stats),
        });
    }
}

#[inline]
unsafe fn com_vtbl(obj: *mut c_void) -> *const usize {
    *(obj as *const *const usize)
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        type FnRelease = unsafe extern "system" fn(*mut c_void) -> u32;
        let f: FnRelease = std::mem::transmute(*com_vtbl(obj).add(2));
        let _ = f(obj);
    }
}

unsafe fn read_pwstr_and_free(pwstr: *mut u16) -> String {
    if pwstr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *pwstr.add(len) != 0 {
        len += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(pwstr, len));
    CoTaskMemFree(pwstr as *mut c_void);
    s
}

unsafe fn device_friendly_name(dev: *mut c_void) -> String {
    type FnOpenPropStore = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    let open_props: FnOpenPropStore = std::mem::transmute(*com_vtbl(dev).add(4));
    let mut store: *mut c_void = null_mut();
    if open_props(dev, STGM_READ, &mut store) < 0 || store.is_null() {
        return String::new();
    }
    type FnGetValue =
        unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut PROPVARIANT) -> i32;
    let get_val: FnGetValue = std::mem::transmute(*com_vtbl(store).add(5));
    let mut prop = std::mem::zeroed::<PROPVARIANT>();
    let mut name = String::new();
    if get_val(store, &PKEY_DEVICE_FRIENDLY_NAME, &mut prop) >= 0 && prop.vt == VT_LPWSTR {
        let ptr = prop.val1 as *const u16;
        if !ptr.is_null() {
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            name = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        }
    }
    PropVariantClear(&mut prop);
    com_release(store);
    name
}

pub fn enumerate_capture_devices() -> Vec<AudioDeviceInfo> {
    let mut devices = Vec::new();
    unsafe {
        let hr_co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
        let need_uninit = hr_co == 0 || hr_co == 1;
        let mut enum_ptr: *mut c_void = null_mut();
        if CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut enum_ptr,
        ) >= 0
            && !enum_ptr.is_null()
        {
            type FnEnumEndpoints =
                unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32;
            let enum_ep: FnEnumEndpoints = std::mem::transmute(*com_vtbl(enum_ptr).add(3));
            let mut coll: *mut c_void = null_mut();
            if enum_ep(enum_ptr, E_CAPTURE, DEVICE_STATE_ACTIVE, &mut coll) >= 0 && !coll.is_null()
            {
                type FnGetCount = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
                type FnItem = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
                let get_count: FnGetCount = std::mem::transmute(*com_vtbl(coll).add(3));
                let get_item: FnItem = std::mem::transmute(*com_vtbl(coll).add(4));
                let mut count = 0u32;
                if get_count(coll, &mut count) >= 0 {
                    for i in 0..count {
                        let mut dev: *mut c_void = null_mut();
                        if get_item(coll, i, &mut dev) >= 0 && !dev.is_null() {
                            type FnGetId =
                                unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;
                            let get_id: FnGetId = std::mem::transmute(*com_vtbl(dev).add(5));
                            let mut id_ptr: *mut u16 = null_mut();
                            let id = if get_id(dev, &mut id_ptr) >= 0 {
                                read_pwstr_and_free(id_ptr)
                            } else {
                                String::new()
                            };
                            let name = device_friendly_name(dev);
                            if !id.is_empty() && !name.is_empty() {
                                devices.push(AudioDeviceInfo { id, name });
                            }
                            com_release(dev);
                        }
                    }
                }
                com_release(coll);
            }
            com_release(enum_ptr);
        }
        if need_uninit {
            CoUninitialize();
        }
    }
    devices
}

unsafe fn open_selected_capture_device(enumerator: *mut c_void, selector: &str) -> *mut c_void {
    let sel = selector.trim();
    if !sel.is_empty() && !sel.eq_ignore_ascii_case("default") {
        type FnGetDevice =
            unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32;
        let get_dev: FnGetDevice = std::mem::transmute(*com_vtbl(enumerator).add(5));
        let sel_w = wide(sel);
        let mut dev: *mut c_void = null_mut();
        if get_dev(enumerator, sel_w.as_ptr(), &mut dev) >= 0 && !dev.is_null() {
            return dev;
        }
        // Fallback: match by friendly name across active endpoints
        type FnEnumEndpoints =
            unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32;
        let enum_ep: FnEnumEndpoints = std::mem::transmute(*com_vtbl(enumerator).add(3));
        let mut coll: *mut c_void = null_mut();
        if enum_ep(enumerator, E_CAPTURE, DEVICE_STATE_ACTIVE, &mut coll) >= 0 && !coll.is_null() {
            type FnGetCount = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
            type FnItem = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
            let get_count: FnGetCount = std::mem::transmute(*com_vtbl(coll).add(3));
            let get_item: FnItem = std::mem::transmute(*com_vtbl(coll).add(4));
            let mut count = 0u32;
            if get_count(coll, &mut count) >= 0 {
                for i in 0..count {
                    let mut cand: *mut c_void = null_mut();
                    if get_item(coll, i, &mut cand) >= 0 && !cand.is_null() {
                        let name = device_friendly_name(cand);
                        if name.eq_ignore_ascii_case(sel) {
                            com_release(coll);
                            return cand;
                        }
                        com_release(cand);
                    }
                }
            }
            com_release(coll);
        }
    }
    open_default_capture_device(enumerator)
}

unsafe fn open_default_capture_device(enumerator: *mut c_void) -> *mut c_void {
    type FnGetDefault =
        unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32;
    let get_default: FnGetDefault = std::mem::transmute(*com_vtbl(enumerator).add(4));

    let mut dev: *mut c_void = null_mut();
    if get_default(enumerator, E_CAPTURE, E_CONSOLE, &mut dev) >= 0 && !dev.is_null() {
        return dev;
    }
    if get_default(enumerator, E_CAPTURE, E_COMMUNICATIONS, &mut dev) >= 0 && !dev.is_null() {
        return dev;
    }
    null_mut()
}

fn probe_has_capture_device() -> bool {
    unsafe {
        if waveInGetNumDevs() > 0 {
            return true;
        }
        let hr_co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
        let need_uninit = hr_co == 0 || hr_co == 1;
        let mut enum_ptr: *mut c_void = null_mut();
        let hr_ci = CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut enum_ptr,
        );
        let found = if hr_ci >= 0 && !enum_ptr.is_null() {
            let dev = open_default_capture_device(enum_ptr);
            let ok = !dev.is_null();
            com_release(dev);
            com_release(enum_ptr);
            ok
        } else {
            false
        };
        if need_uninit {
            CoUninitialize();
        }
        found
    }
}

unsafe fn detect_sample_format(fmt_ptr: *const u8) -> Option<(u32, usize, SampleKind, usize)> {
    let wfx = std::ptr::read_unaligned(fmt_ptr as *const WAVEFORMATEX_PACKED);
    let sample_rate = wfx.nSamplesPerSec;
    let channels = wfx.nChannels as usize;
    let block_align = wfx.nBlockAlign as usize;
    let bits = wfx.wBitsPerSample;
    let tag = wfx.wFormatTag;
    let cb_size = wfx.cbSize;

    if sample_rate == 0 || channels == 0 || block_align == 0 {
        return None;
    }

    let kind = if tag == WAVE_FORMAT_IEEE_FLOAT_TAG && bits == 32 {
        SampleKind::Float32
    } else if tag == WAVE_FORMAT_PCM_TAG {
        match bits {
            16 => SampleKind::Int16,
            24 => SampleKind::Int24,
            32 => SampleKind::Int32,
            _ => return None,
        }
    } else if tag == WAVE_FORMAT_EXTENSIBLE_TAG && cb_size >= 22 {
        let wfxe = std::ptr::read_unaligned(fmt_ptr as *const WAVEFORMATEXTENSIBLE_PACKED);
        let sub = wfxe.SubFormat;
        if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
            SampleKind::Float32
        } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
            match bits {
                16 => SampleKind::Int16,
                24 => SampleKind::Int24,
                32 => SampleKind::Int32,
                _ => return None,
            }
        } else {
            return None;
        }
    } else {
        return None;
    };

    Some((sample_rate, channels, kind, block_align))
}

#[inline]
unsafe fn read_sample(sp: *const u8, kind: SampleKind) -> f32 {
    match kind {
        SampleKind::Float32 => {
            let b = std::slice::from_raw_parts(sp, 4);
            let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if v.is_finite() {
                v.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        }
        SampleKind::Int16 => {
            let b = std::slice::from_raw_parts(sp, 2);
            i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0
        }
        SampleKind::Int24 => {
            let b = std::slice::from_raw_parts(sp, 3);
            let raw = ((b[0] as i32) << 8 | (b[1] as i32) << 16 | (b[2] as i32) << 24) >> 8;
            raw as f32 / 8_388_608.0
        }
        SampleKind::Int32 => {
            let b = std::slice::from_raw_parts(sp, 4);
            i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0
        }
    }
}

unsafe fn drain_wasapi_to_ring(
    cap_client: *mut c_void,
    channels: usize,
    block_align: usize,
    kind: SampleKind,
    mixer: &mut StereoHealthMixer,
    ring: &SpscRing,
) {
    type FnGetBuffer = unsafe extern "system" fn(
        *mut c_void,
        *mut *mut u8,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32;
    type FnReleaseBuffer = unsafe extern "system" fn(*mut c_void, u32) -> i32;
    type FnGetNextPacketSize = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;

    let vtbl = com_vtbl(cap_client);
    let get_buffer: FnGetBuffer = std::mem::transmute(*vtbl.add(3));
    let release_buffer: FnReleaseBuffer = std::mem::transmute(*vtbl.add(4));
    let get_next_packet: FnGetNextPacketSize = std::mem::transmute(*vtbl.add(5));

    let bytes_per_sample = match kind {
        SampleKind::Float32 | SampleKind::Int32 => 4usize,
        SampleKind::Int24 => 3usize,
        SampleKind::Int16 => 2usize,
    };

    // Zero-heap-allocation stack scratch buffer inside capture loop
    let mut stack_buf = [0.0f32; 1024];

    loop {
        let mut packet_frames: u32 = 0;
        if get_next_packet(cap_client, &mut packet_frames) < 0 || packet_frames == 0 {
            break;
        }
        let mut data_ptr: *mut u8 = null_mut();
        let mut num_frames: u32 = 0;
        let mut flags: u32 = 0;
        if get_buffer(
            cap_client,
            &mut data_ptr,
            &mut num_frames,
            &mut flags,
            null_mut(),
            null_mut(),
        ) < 0
        {
            break;
        }

        let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data_ptr.is_null();
        let total = num_frames as usize;
        let mut offset = 0usize;
        while offset < total {
            let chunk = (total - offset).min(stack_buf.len());
            if silent {
                stack_buf[..chunk].fill(0.0);
            } else {
                for i in 0..chunk {
                    let fp = data_ptr.add((offset + i) * block_align);
                    let mono = if channels == 1 {
                        read_sample(fp, kind)
                    } else if channels == 2 {
                        let a = read_sample(fp, kind);
                        let b = read_sample(fp.add(bytes_per_sample), kind);
                        mixer.mix(a, b)
                    } else {
                        let mut sum = 0.0f32;
                        for ch in 0..channels {
                            sum += read_sample(fp.add(ch * bytes_per_sample), kind);
                        }
                        sum / channels as f32
                    };
                    stack_buf[i] = mono;
                }
            }
            ring.push_slice(&stack_buf[..chunk]);
            offset += chunk;
        }
        let _ = release_buffer(cap_client, num_frames);
    }
}

unsafe fn run_wasapi_producer(
    stop_event: HANDLE,
    capture_ready: HANDLE,
    ring: &SpscRing,
    capture_rate: &AtomicU32,
    has_mic: &AtomicBool,
    running: &AtomicBool,
    device_selector: &str,
    mix_format_out: Option<&Mutex<String>>,
) -> bool {
    let hr_co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
    let need_uninit = hr_co == 0 || hr_co == 1;
    if hr_co < 0 && hr_co != 0x8001_0106u32 as i32 {
        return false;
    }

    let mut enum_ptr: *mut c_void = null_mut();
    let mut dev_ptr: *mut c_void = null_mut();
    let mut client_ptr: *mut c_void = null_mut();
    let mut cap_ptr: *mut c_void = null_mut();
    let mut fmt_ptr: *mut u8 = null_mut();
    let mut audio_event: HANDLE = 0;

    let mut ok = false;

    'init: {
        if CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut enum_ptr,
        ) < 0
            || enum_ptr.is_null()
        {
            break 'init;
        }

        dev_ptr = open_selected_capture_device(enum_ptr, device_selector);
        if dev_ptr.is_null() {
            break 'init;
        }
        let _ = mix_format_out;

        type FnActivate = unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32;
        let activate: FnActivate = std::mem::transmute(*com_vtbl(dev_ptr).add(3));
        if activate(dev_ptr, &IID_IAUDIO_CLIENT, CLSCTX_ALL, null_mut(), &mut client_ptr) < 0
            || client_ptr.is_null()
        {
            break 'init;
        }

        let client_vtbl = com_vtbl(client_ptr);
        type FnGetMixFormat = unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> i32;
        let get_mix_format: FnGetMixFormat = std::mem::transmute(*client_vtbl.add(8));
        if get_mix_format(client_ptr, &mut fmt_ptr) < 0 || fmt_ptr.is_null() {
            break 'init;
        }

        let Some((sample_rate, channels, kind, block_align)) = detect_sample_format(fmt_ptr) else {
            break 'init;
        };

        // Probe IAudioClient2 raw audio category before Initialize if supported by the audio driver.
        let mut prop_label = "Default";
        type FnQueryInterface =
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        let query_interface: FnQueryInterface = std::mem::transmute(*client_vtbl.add(0));
        let mut client2: *mut c_void = null_mut();
        if query_interface(client_ptr, &IID_IAUDIO_CLIENT2, &mut client2) >= 0 && !client2.is_null()
        {
            type FnSetClientProperties =
                unsafe extern "system" fn(*mut c_void, *const AUDIO_CLIENT_PROPERTIES) -> i32;
            let set_props: FnSetClientProperties =
                std::mem::transmute(*com_vtbl(client2).add(16));
            let attempts = [
                (
                    AUDIO_CATEGORY_VOICE_TYPING,
                    AUDCLNT_STREAMOPTIONS_RAW,
                    "VoiceTyping+RAW",
                ),
                (AUDIO_CATEGORY_SPEECH, AUDCLNT_STREAMOPTIONS_RAW, "Speech+RAW"),
                (AUDIO_CATEGORY_SPEECH, AUDCLNT_STREAMOPTIONS_NONE, "Speech"),
            ];
            for (cat, opt, lbl) in attempts {
                let props = AUDIO_CLIENT_PROPERTIES {
                    cbSize: std::mem::size_of::<AUDIO_CLIENT_PROPERTIES>() as u32,
                    bIsOffload: 0,
                    eCategory: cat,
                    Options: opt,
                };
                if set_props(client2, &props) >= 0 {
                    prop_label = lbl;
                    break;
                }
            }
            com_release(client2);
        }

        type FnInitialize = unsafe extern "system" fn(
            *mut c_void,
            i32,
            u32,
            i64,
            i64,
            *const c_void,
            *const GUID,
        ) -> i32;
        let initialize: FnInitialize = std::mem::transmute(*client_vtbl.add(3));

        let mut use_event = true;
        if initialize(
            client_ptr,
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            800_000, // 80ms shared buffer
            0,
            fmt_ptr as *const c_void,
            null(),
        ) < 0
        {
            use_event = false;
            if initialize(
                client_ptr,
                AUDCLNT_SHAREMODE_SHARED,
                0,
                800_000,
                0,
                fmt_ptr as *const c_void,
                null(),
            ) < 0
            {
                break 'init;
            }
        }

        log_audio_event(&format!(
            "WASAPI open: rate={sample_rate} Hz channels={channels} fmt={kind:?} stream={} props={prop_label}",
            if use_event { "EVENTCALLBACK" } else { "POLL" }
        ));

        if use_event {
            audio_event = CreateEventW(null_mut(), 0, 0, null());
            if audio_event == 0 {
                break 'init;
            }
            type FnSetEventHandle = unsafe extern "system" fn(*mut c_void, HANDLE) -> i32;
            let set_event_handle: FnSetEventHandle = std::mem::transmute(*client_vtbl.add(13));
            if set_event_handle(client_ptr, audio_event) < 0 {
                break 'init;
            }
        }

        type FnGetService =
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        let get_service: FnGetService = std::mem::transmute(*client_vtbl.add(14));
        if get_service(client_ptr, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap_ptr) < 0
            || cap_ptr.is_null()
        {
            break 'init;
        }

        type FnStart = unsafe extern "system" fn(*mut c_void) -> i32;
        let start: FnStart = std::mem::transmute(*client_vtbl.add(10));
        if start(client_ptr) < 0 {
            break 'init;
        }

        has_mic.store(true, Ordering::Relaxed);
        capture_rate.store(sample_rate, Ordering::Release);
        if capture_ready != 0 {
            SetEvent(capture_ready);
        }
        ok = true;

        let mut mixer = StereoHealthMixer::new();
        while running.load(Ordering::Acquire) {
            if use_event {
                let handles = [audio_event, stop_event];
                let wait = WaitForMultipleObjects(2, handles.as_ptr(), 0, 30);
                drain_wasapi_to_ring(cap_ptr, channels, block_align, kind, &mut mixer, ring);
                if let Some(health) = mixer.take_health_log() {
                    log_audio_event(&health);
                }
                if wait == WAIT_OBJECT_0_WIN + 1 || !running.load(Ordering::Acquire) {
                    break;
                }
            } else {
                let handles = [stop_event];
                let wait = WaitForMultipleObjects(1, handles.as_ptr(), 0, 10);
                drain_wasapi_to_ring(cap_ptr, channels, block_align, kind, &mut mixer, ring);
                if let Some(health) = mixer.take_health_log() {
                    log_audio_event(&health);
                }
                if wait == WAIT_OBJECT_0_WIN || !running.load(Ordering::Acquire) {
                    break;
                }
            }
        }

        // Flush packets already in the driver buffer before stopping
        drain_wasapi_to_ring(cap_ptr, channels, block_align, kind, &mut mixer, ring);

        type FnStop = unsafe extern "system" fn(*mut c_void) -> i32;
        let stop: FnStop = std::mem::transmute(*client_vtbl.add(11));
        let _ = stop(client_ptr);
    }

    if !fmt_ptr.is_null() {
        CoTaskMemFree(fmt_ptr as *mut c_void);
    }
    if audio_event != 0 {
        CloseHandle(audio_event);
    }
    com_release(cap_ptr);
    com_release(client_ptr);
    com_release(dev_ptr);
    com_release(enum_ptr);
    if need_uninit {
        CoUninitialize();
    }
    ok
}

unsafe fn run_winmm_producer(
    stop_event: HANDLE,
    capture_ready: HANDLE,
    ring: &SpscRing,
    capture_rate: &AtomicU32,
    has_mic: &AtomicBool,
    running: &AtomicBool,
) {
    let audio_event = CreateEventW(null_mut(), 0, 0, null());
    if audio_event == 0 {
        has_mic.store(false, Ordering::Relaxed);
        running.store(false, Ordering::Relaxed);
        return;
    }

    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM,
        nChannels: 1,
        nSamplesPerSec: TARGET_SAMPLE_RATE,
        nAvgBytesPerSec: TARGET_SAMPLE_RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    let mut hwi: isize = 0;
    let res = waveInOpen(
        &mut hwi,
        WAVE_MAPPER,
        &wfx,
        audio_event as usize,
        0,
        CALLBACK_EVENT,
    );
    if res != 0 || hwi == 0 {
        CloseHandle(audio_event);
        has_mic.store(false, Ordering::Relaxed);
        running.store(false, Ordering::Relaxed);
        return;
    }

    has_mic.store(true, Ordering::Relaxed);
    capture_rate.store(TARGET_SAMPLE_RATE, Ordering::Release);
    if capture_ready != 0 {
        SetEvent(capture_ready);
    }

    let mut bufs: Vec<Vec<i16>> = (0..WINMM_NUM_BUFS)
        .map(|_| vec![0i16; WINMM_FRAME_SAMPLES])
        .collect();
    let byte_len = (WINMM_FRAME_SAMPLES * 2) as u32;

    let mut hdrs: Vec<WAVEHDR> = bufs
        .iter_mut()
        .map(|b| WAVEHDR {
            lpData: b.as_mut_ptr() as *mut u8,
            dwBufferLength: byte_len,
            dwBytesRecorded: 0,
            dwUser: 0,
            dwFlags: 0,
            dwLoops: 0,
            lpNext: null_mut(),
            reserved: 0,
        })
        .collect();

    let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
    for hdr in &mut hdrs {
        waveInPrepareHeader(hwi, hdr, hdr_size);
        waveInAddBuffer(hwi, hdr, hdr_size);
    }
    waveInStart(hwi);

    let mut head = 0usize;
    let mut stack_buf = [0.0f32; WINMM_FRAME_SAMPLES];

    let mut drain_in_order = |hdrs: &mut [WAVEHDR],
                          bufs: &[Vec<i16>],
                          head: &mut usize,
                          requeue: bool| {
        for _ in 0..WINMM_NUM_BUFS {
            let idx = *head;
            let hdr = &mut hdrs[idx];
            if (hdr.dwFlags & WHDR_DONE) == 0 {
                break;
            }
            let sample_count = (hdr.dwBytesRecorded as usize / 2).min(WINMM_FRAME_SAMPLES);
            if sample_count > 0 {
                for (i, &s) in bufs[idx][..sample_count].iter().enumerate() {
                    stack_buf[i] = s as f32 / 32768.0;
                }
                ring.push_slice(&stack_buf[..sample_count]);
            }
            hdr.dwBytesRecorded = 0;
            if requeue {
                waveInAddBuffer(hwi, hdr, hdr_size);
            } else {
                hdr.dwFlags &= !WHDR_DONE;
            }
            *head = (idx + 1) % WINMM_NUM_BUFS;
        }
    };

    let handles = [audio_event, stop_event];
    while running.load(Ordering::Acquire) {
        let wait = WaitForMultipleObjects(2, handles.as_ptr(), 0, 50);
        drain_in_order(&mut hdrs, &bufs, &mut head, running.load(Ordering::Acquire));
        if wait == WAIT_OBJECT_0_WIN + 1 || !running.load(Ordering::Acquire) {
            break;
        }
    }

    drain_in_order(&mut hdrs, &bufs, &mut head, false);
    waveInReset(hwi);
    drain_in_order(&mut hdrs, &bufs, &mut head, false);

    for hdr in &mut hdrs {
        waveInUnprepareHeader(hwi, hdr, hdr_size);
    }
    waveInClose(hwi);
    CloseHandle(audio_event);
}

/// Offline helper for unit tests: downmixes channels safely and resamples to 16 kHz.
pub fn downsample_and_downmix_to_16k(channels: &[Vec<f32>], src_rate: u32) -> Vec<f32> {
    if channels.is_empty() || src_rate == 0 {
        return Vec::new();
    }
    let len = channels.iter().map(|c| c.len()).min().unwrap_or(0);
    if len == 0 {
        return Vec::new();
    }

    let mono: Vec<f32> = if channels.len() == 1 {
        channels[0][..len].to_vec()
    } else if channels.len() == 2 {
        let mut mixer = StereoHealthMixer::new();
        (0..len)
            .map(|i| mixer.mix(channels[0][i], channels[1][i]))
            .collect()
    } else {
        let inv = 1.0 / channels.len() as f32;
        (0..len)
            .map(|i| channels.iter().map(|c| c[i]).sum::<f32>() * inv)
            .collect()
    };

    let mut resampler = StreamingResampler::new(src_rate);
    let mut out = Vec::with_capacity((len as u64 * 16_000 / src_rate as u64) as usize + 64);
    resampler.process(&mono, &mut out);
    resampler.flush(&mut out);
    let target_len = (len as f64 * TARGET_SAMPLE_RATE as f64 / src_rate as f64).floor() as usize;
    out.truncate(target_len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn spsc_ring_preserves_order_across_wraparound() {
        let ring = SpscRing::new(1024);
        let a: Vec<f32> = (0..700).map(|i| i as f32).collect();
        assert_eq!(ring.push_slice(&a), 700);
        let mut popped = Vec::new();
        assert_eq!(ring.pop_into(&mut popped), 700);
        assert_eq!(popped, a);

        // Wrap around capacity 1024
        let b: Vec<f32> = (700..1500).map(|i| i as f32).collect();
        assert_eq!(ring.push_slice(&b), 800);
        popped.clear();
        assert_eq!(ring.pop_into(&mut popped), 800);
        assert_eq!(popped, b);
    }

    #[test]
    fn streaming_resampler_matches_48k_to_16k_without_aliasing() {
        let n = 48_000;
        let mut mono = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / 48_000.0;
            mono.push(
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.3 * (2.0 * std::f32::consts::PI * 18_000.0 * t).sin(),
            );
        }

        let mut streaming = StreamingResampler::new(48_000);
        let mut out = Vec::new();
        for chunk in mono.chunks(960) {
            streaming.process(chunk, &mut out);
        }
        streaming.flush(&mut out);
        out.truncate(16_000);

        let mut cos_440 = 0.0f64;
        let mut sin_440 = 0.0f64;
        let mut cos_2k = 0.0f64;
        let mut sin_2k = 0.0f64;
        for (i, &v) in out.iter().enumerate() {
            let t = i as f64 / 16_000.0;
            cos_440 += v as f64 * (2.0 * std::f64::consts::PI * 440.0 * t).cos();
            sin_440 += v as f64 * (2.0 * std::f64::consts::PI * 440.0 * t).sin();
            cos_2k += v as f64 * (2.0 * std::f64::consts::PI * 2000.0 * t).cos();
            sin_2k += v as f64 * (2.0 * std::f64::consts::PI * 2000.0 * t).sin();
        }
        let mag_440 = (cos_440 * cos_440 + sin_440 * sin_440).sqrt() * 2.0 / 16_000.0;
        let mag_2k = (cos_2k * cos_2k + sin_2k * sin_2k).sqrt() * 2.0 / 16_000.0;
        assert!(mag_440 > 0.35, "440Hz attenuated: {mag_440}");
        assert!(mag_2k < 0.02, "18kHz aliased to 2kHz: {mag_2k}");
    }

    #[test]
    fn guards_against_antiphase_or_dead_second_mic_channel() {
        let len = 4800;
        let ch0: Vec<f32> = (0..len)
            .map(|i| 0.3 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect();
        let anti: Vec<f32> = ch0.iter().map(|&v| -v).collect();
        let out_anti = downsample_and_downmix_to_16k(&[ch0.clone(), anti], 16_000);
        let rms: f32 =
            (out_anti[3000..].iter().map(|&x| x * x).sum::<f32>() / (len - 3000) as f32).sqrt();
        assert!(rms > 0.15, "anti-phase cancelled out! rms={rms}");

        let dead = vec![0.0f32; len];
        let out_dead = downsample_and_downmix_to_16k(&[ch0, dead], 16_000);
        let rms_dead: f32 =
            (out_dead[3000..].iter().map(|&x| x * x).sum::<f32>() / (len - 3000) as f32).sqrt();
        assert!(rms_dead > 0.15, "dead channel halved level! rms={rms_dead}");
    }

    #[test]
    fn streaming_agc_boosts_quiet_speech_without_amplifying_subfloor_fan_noise() {
        let mut agc = StreamingAgc::new();

        // Seed 600ms of steady low-level fan noise (~0.002 RMS)
        let mut fan = vec![0.002f32; VAD_FRAME_SAMPLES * 18];
        for (i, s) in fan.iter_mut().enumerate() {
            *s = if i % 2 == 0 { 0.002 } else { -0.002 };
        }
        let above_fan = agc.process_block_in_place(&mut fan);
        assert!(!above_fan, "steady ambient floor must not trip speech gate");
        assert!(
            agc.current_gain() <= 1.05,
            "sub-floor fan noise must not be boosted: gain={}",
            agc.current_gain()
        );

        // Now feed quiet speech at 0.015 RMS (> floor * 1.4)
        let mut speech = [0.015f32; VAD_FRAME_SAMPLES * 4];
        for (i, s) in speech.iter_mut().enumerate() {
            *s = 0.021 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / 16_000.0).sin();
        }
        let above_speech = agc.process_block_in_place(&mut speech);
        assert!(above_speech, "quiet speech must exceed noise_floor * 1.4");
        assert!(
            agc.current_gain() > 2.5 && agc.current_gain() <= 6.0,
            "expected smooth gain in (2.5, 6.0], got {}",
            agc.current_gain()
        );
    }

    #[test]
    fn batched_pipeline_bypasses_subfloor_and_commits_voiced_speech() {
        let mut vad = EnergyVadGate::new();
        let mut agc = StreamingAgc::new();
        let mut seg = SpeechSegmenter::new(true);
        let mut accum = Vec::new();
        let mut probs = Vec::new();
        let mut chunks = Vec::new();

        // Feed quiet noise < floor -> energy bypass keeps chunk empty
        let noise: Vec<f32> = (0..(16_000))
            .map(|i| 0.0015 * (i as f32 * 0.25).sin())
            .collect();
        accum.extend_from_slice(&noise);
        process_pre_agc_batches(
            &mut accum,
            &mut agc,
            &mut vad,
            &mut seg,
            &mut probs,
            false,
            |emit| chunks.push((emit.chunk_seq, emit.pcm_16k)),
        );
        assert!(chunks.is_empty());

        // Feed clear speech -> crosses noise floor, enters speech, and flushes clean chunk
        let speech: Vec<f32> = (0..16_000)
            .map(|i| 0.12 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin())
            .collect();
        accum.extend_from_slice(&speech);
        process_pre_agc_batches(
            &mut accum,
            &mut agc,
            &mut vad,
            &mut seg,
            &mut probs,
            true,
            |emit| chunks.push((emit.chunk_seq, emit.pcm_16k)),
        );
        let tail = seg.finish(true);
        assert!(tail.is_some() || !chunks.is_empty(), "speech should produce at least one chunk");
    }

    #[test]
    fn streaming_wasapi_pipeline_smoke_test() {
        let mut rec = MicRecorder::new();
        if !rec.is_live_mic() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel::<AudioEvent>(16);
        let busy = Arc::new(AtomicBool::new(false));
        assert!(rec.start_streaming(1, false, tx, busy));
        thread::sleep(std::time::Duration::from_millis(120));
        rec.stop();
        assert!(rec.is_live_mic());
        let mut saw_end = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, AudioEvent::EndOfUtterance { utterance_id: 1, .. }) {
                saw_end = true;
            }
        }
        assert!(saw_end, "Audio worker should emit EndOfUtterance on stop");
    }
}
