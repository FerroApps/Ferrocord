//! Optional processing of the microphone, applied after "Input Volume" and
//! before voice activity and encoding. Everything is off by default and
//! costs nothing while off.

use nnnoiseless::DenoiseState;

use super::VoiceControl;
use super::mixer::{apply_gain, level_db};

/// Samples per channel the denoiser takes (10 ms at 48 kHz).
const BLOCK: usize = 480;

/// Level automatic gain control aims for (dBFS RMS).
const AGC_TARGET_DB: f32 = -18.0;
/// Quieter frames are taken for background and do not move the gain.
const AGC_GATE_DB: f32 = -50.0;
/// Gain range (dB).
const AGC_MIN_DB: f32 = -12.0;
const AGC_MAX_DB: f32 = 24.0;
/// Gain change per 20 ms frame: slow up, fast down.
const AGC_UP_DB: f32 = 0.1;
const AGC_DOWN_DB: f32 = 1.0;
/// Highest sample after the gain.
const PEAK: f32 = 0.98;

/// Automatic sensitivity: how far above the noise floor voice starts (dB).
const SENSE_MARGIN_DB: f32 = 10.0;
/// Range of the automatic threshold (dB).
const SENSE_MIN_DB: f32 = -70.0;
const SENSE_MAX_DB: f32 = -30.0;
/// How fast the noise floor estimate rises (1 dB/s); it falls at once, so
/// the pauses in speech keep it down.
const FLOOR_RISE_DB: f32 = 0.02;

/// Per-stream processing state.
#[derive(Default)]
pub struct Processor {
    /// RNNoise, created when noise suppression is first used.
    denoise: Option<Box<DenoiseState<'static>>>,
    /// Current automatic gain (dB).
    gain_db: f32,
    /// Estimated background level (dB) for automatic sensitivity.
    noise_floor: Option<f32>,
}

impl Processor {
    /// Processes one frame of interleaved stereo in place.
    pub fn process(&mut self, frame: &mut [f32], control: &VoiceControl) {
        if control.noise_suppression() {
            let state = self.denoise.get_or_insert_with(DenoiseState::new);
            suppress(state, frame);
        } else {
            self.denoise = None;
        }
        if control.auto_gain() {
            self.level(frame);
        } else {
            self.gain_db = 0.0;
        }
    }

    /// The voice activity threshold for a frame at `level` dB: the
    /// slider, or one that follows the background noise. Stored in
    /// `control` for the settings meter.
    pub fn threshold(&mut self, level: f32, control: &VoiceControl) -> f32 {
        let threshold = if control.auto_sensitivity() {
            let floor = match self.noise_floor {
                Some(floor) => level.min(floor + FLOOR_RISE_DB),
                None => level.min(SENSE_MIN_DB + SENSE_MARGIN_DB),
            };
            self.noise_floor = Some(floor);
            (floor + SENSE_MARGIN_DB).clamp(SENSE_MIN_DB, SENSE_MAX_DB)
        } else {
            self.noise_floor = None;
            control.threshold_db()
        };
        control.set_active_threshold(threshold);
        threshold
    }

    /// Brings speech towards [`AGC_TARGET_DB`] without ever clipping.
    fn level(&mut self, frame: &mut [f32]) {
        let level = level_db(frame);
        if level > AGC_GATE_DB {
            let wanted = (AGC_TARGET_DB - level).clamp(AGC_MIN_DB, AGC_MAX_DB);
            self.gain_db += (wanted - self.gain_db).clamp(-AGC_DOWN_DB, AGC_UP_DB);
        }
        apply_gain(frame, 10f32.powf(self.gain_db / 20.0));
        let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if peak > PEAK {
            apply_gain(frame, PEAK / peak);
        }
    }
}

/// RNNoise works on mono blocks in the 16-bit range; both channels get the
/// cleaned signal.
fn suppress(state: &mut DenoiseState<'static>, frame: &mut [f32]) {
    let mut input = [0.0f32; BLOCK];
    let mut output = [0.0f32; BLOCK];
    let (blocks, _) = frame.as_chunks_mut::<{ BLOCK * 2 }>();
    for block in blocks {
        let (pairs, _) = block.as_chunks_mut::<2>();
        for (i, pair) in input.iter_mut().zip(pairs.iter()) {
            *i = (pair[0] + pair[1]) * 0.5 * 32768.0;
        }
        state.process_frame(&mut output, &input);
        for (pair, o) in pairs.iter_mut().zip(output) {
            *pair = [o / 32768.0; 2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::mixer::FRAME_LEN;
    use super::*;

    fn noise(rng: &mut fastrand::Rng, amp: f32) -> Vec<f32> {
        (0..FRAME_LEN / 2)
            .flat_map(|_| {
                let v = (rng.f32() * 2.0 - 1.0) * amp;
                [v, v]
            })
            .collect()
    }

    /// A square wave: its RMS level is its amplitude.
    fn square(amp: f32) -> Vec<f32> {
        (0..FRAME_LEN)
            .map(|i| {
                if (i / 96).is_multiple_of(2) {
                    amp
                } else {
                    -amp
                }
            })
            .collect()
    }

    fn run(p: &mut Processor, control: &VoiceControl, amp: f32, frames: usize) -> f32 {
        let mut last = Vec::new();
        for _ in 0..frames {
            last = square(amp);
            p.process(&mut last, control);
        }
        level_db(&last)
    }

    #[test]
    fn automatic_gain_evens_out_levels() {
        let control = VoiceControl::new();
        control.set_auto_gain(true);
        let mut p = Processor::default();
        // Quiet speech (-34 dB) is raised to the target.
        let out = run(&mut p, &control, 0.02, 400);
        assert!((out - AGC_TARGET_DB).abs() < 0.5, "{out}");
        // Background below the gate keeps the gain where it was.
        let before = p.gain_db;
        run(&mut p, &control, 0.001, 50);
        assert_eq!(p.gain_db, before);
        // A shout right after quiet speech does not clip.
        let mut loud = square(0.9);
        p.process(&mut loud, &control);
        assert!(loud.iter().all(|s| s.abs() <= PEAK + 1e-4));
        // Loud input settles at the lowest gain.
        let out = run(&mut p, &control, 0.9, 100);
        assert!(out < -12.0, "{out}");
        control.set_auto_gain(false);
        let out = run(&mut p, &control, 0.02, 1);
        assert!((out + 34.0).abs() < 0.2, "{out}");
    }

    #[test]
    fn automatic_sensitivity_follows_the_noise_floor() {
        let control = VoiceControl::new();
        let mut p = Processor::default();
        control.set_threshold_db(-42.0);
        assert_eq!(p.threshold(-20.0, &control), -42.0);
        control.set_auto_sensitivity(true);
        // Speech from the first frame still opens the gate.
        assert!(p.threshold(-20.0, &control) < -20.0);
        // A noisy room: the threshold ends just above the noise.
        let mut t = 0.0;
        for _ in 0..2000 {
            t = p.threshold(-48.0, &control);
        }
        assert!((t + 38.0).abs() < 0.1, "{t}");
        assert_eq!(control.active_threshold(), t);
        // A quieter room is picked up at once, within bounds.
        assert_eq!(p.threshold(-100.0, &control), SENSE_MIN_DB);
    }

    #[test]
    fn noise_suppression_attenuates_steady_noise() {
        let control = VoiceControl::new();
        let mut p = Processor::default();
        let mut rng = fastrand::Rng::with_seed(7);
        // Off: the frame is untouched.
        let mut frame = noise(&mut rng, 0.05);
        let before = frame.clone();
        p.process(&mut frame, &control);
        assert_eq!(frame, before);
        control.set_noise_suppression(true);
        let (mut dry, mut wet) = (0.0, 0.0);
        for i in 0..100 {
            let mut frame = noise(&mut rng, 0.05);
            let level = level_db(&frame);
            p.process(&mut frame, &control);
            assert!(frame.iter().all(|s| s.is_finite()));
            if i >= 80 {
                dry += level / 20.0;
                wet += level_db(&frame) / 20.0;
            }
        }
        assert!(wet < dry - 8.0, "dry {dry} dB, wet {wet} dB");
    }
}
