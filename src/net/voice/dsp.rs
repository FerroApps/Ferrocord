//! Optional processing of the microphone, applied after "Input Volume" and
//! before voice activity and encoding. Everything is off by default and
//! costs nothing while off.

use nnnoiseless::DenoiseState;

use super::VoiceControl;

/// Samples per channel the denoiser takes (10 ms at 48 kHz).
const BLOCK: usize = 480;

/// Per-stream processing state.
#[derive(Default)]
pub struct Processor {
    /// RNNoise, created when noise suppression is first used.
    denoise: Option<Box<DenoiseState<'static>>>,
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
    use super::super::mixer::{FRAME_LEN, level_db};
    use super::*;

    fn noise(rng: &mut fastrand::Rng, amp: f32) -> Vec<f32> {
        (0..FRAME_LEN / 2)
            .flat_map(|_| {
                let v = (rng.f32() * 2.0 - 1.0) * amp;
                [v, v]
            })
            .collect()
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
