//! Echo cancelling (WebRTC AEC3): what the speaker plays is given as the far end, and the microphone's sound comes back
//! with it taken away, so the voice helper does not hear itself on loud speakers while the user is still heard over
//! it. Mono, samples in [-1, 1], frames of 10 ms.

use std::ffi::c_void;

unsafe extern "C" {
    fn jagnar_aec_new(rate: i32) -> *mut c_void;
    fn jagnar_aec_render(aec: *mut c_void, frame: *const f32) -> i32;
    fn jagnar_aec_capture(aec: *mut c_void, frame: *mut f32) -> i32;
    fn jagnar_aec_free(aec: *mut c_void);
}

pub struct Aec {
    ptr: *mut c_void,
    rate: i32,
}

// The canceller is used from one thread at a time (the caller holds it behind a lock or owns it).
unsafe impl Send for Aec {}

impl Aec {
    /// 16000, 32000 or 48000 samples a second; None for other rates.
    pub fn new(rate: i32) -> Option<Aec> {
        let ptr = unsafe { jagnar_aec_new(rate) };
        (!ptr.is_null()).then_some(Aec { ptr, rate })
    }

    pub fn rate(&self) -> i32 {
        self.rate
    }

    /// Samples in one 10 ms frame.
    pub fn frame_len(&self) -> usize {
        (self.rate / 100) as usize
    }

    /// One frame of what the speaker played.
    pub fn render(&mut self, frame: &[f32]) {
        assert_eq!(frame.len(), self.frame_len());
        unsafe {
            jagnar_aec_render(self.ptr, frame.as_ptr());
        }
    }

    /// One frame of the microphone, cleaned in place.
    pub fn capture(&mut self, frame: &mut [f32]) {
        assert_eq!(frame.len(), self.frame_len());
        unsafe {
            jagnar_aec_capture(self.ptr, frame.as_mut_ptr());
        }
    }
}

impl Drop for Aec {
    fn drop(&mut self) {
        unsafe { jagnar_aec_free(self.ptr) }
    }
}

/// Speech-like test sound for this crate's and the voice helper's tests: a voiced pitch (pulses with a gliding
/// pitch, a little breath noise) shaped by a few formant-like resonances, switched on and off like syllables. Voiced,
/// so noise removers (RNNoise) keep it as speech. The same seed always gives the same sound.
pub fn test_voice(seed: u32, rate: i32, secs: f32, syllables_per_sec: f32) -> Vec<f32> {
    let n = (rate as f32 * secs) as usize;
    let mut x = seed.wrapping_mul(2654435761).max(1);
    let mut noise = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    // Two-pole resonators at formant-like places, moved a little by the seed.
    let shift = 1.0 + (seed % 7) as f32 * 0.04;
    let mut res: Vec<(f32, f32, f32, f32)> = [500.0f32, 1500.0, 2500.0]
        .iter()
        .map(|f| {
            let w = 2.0 * std::f32::consts::PI * f * shift / rate as f32;
            let r = 0.97f32;
            (2.0 * r * w.cos(), -r * r, 0.0, 0.0)
        })
        .collect();
    let base_pitch = 110.0 + (seed % 5) as f32 * 20.0;
    let mut phase = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let env = (0.5 - 0.5 * (2.0 * std::f32::consts::PI * syllables_per_sec * t).cos()).powi(2);
            // The pitch glides up and down within each syllable, as in talk.
            let pitch = base_pitch * (1.0 + 0.15 * (2.0 * std::f32::consts::PI * syllables_per_sec * 0.5 * t).sin());
            phase += pitch / rate as f32;
            let pulse = if phase >= 1.0 {
                phase -= 1.0;
                1.0
            } else {
                0.0
            };
            let e = pulse * 8.0 + noise() * 0.1;
            let mut s = 0.0;
            for (a1, a2, y1, y2) in res.iter_mut() {
                let y = e + *a1 * *y1 + *a2 * *y2;
                *y2 = *y1;
                *y1 = y;
                s += y;
            }
            s * env * 0.02
        })
        .collect()
}

/// A room: the speaker's sound reaches the microphone after `delay_ms`, then fades through a few reflections.
pub fn test_room(far: &[f32], rate: i32, delay_ms: usize, gain: f32) -> Vec<f32> {
    let d = rate as usize * delay_ms / 1000;
    let taps: [(usize, f32); 5] = [(0, 1.0), (23, 0.45), (71, -0.3), (160, 0.18), (330, -0.08)];
    let mut out = vec![0.0f32; far.len()];
    for (i, o) in out.iter_mut().enumerate() {
        for (t, g) in taps {
            let k = i as isize - (d + t * rate as usize / 16000) as isize;
            if k >= 0 {
                *o += far[k as usize] * g * gain;
            }
        }
    }
    out
}

pub fn energy_db(x: &[f32]) -> f32 {
    let e = x.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / x.len().max(1) as f64;
    (10.0 * (e + 1e-20).log10()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the canceller over whole sounds, frame by frame, far end first (as the speaker plays it before the
    /// microphone hears it).
    fn run(rate: i32, far: &[f32], mic: &[f32]) -> Vec<f32> {
        let mut aec = Aec::new(rate).unwrap();
        let n = aec.frame_len();
        let mut out = Vec::with_capacity(mic.len());
        for (f, m) in far.chunks_exact(n).zip(mic.chunks_exact(n)) {
            aec.render(f);
            let mut frame = m.to_vec();
            aec.capture(&mut frame);
            out.extend(frame);
        }
        out
    }

    fn clip(peak: f32, x: &mut [f32]) {
        let max = x.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if max > 0.0 {
            for s in x.iter_mut() {
                *s *= peak / max;
            }
        }
    }

    #[test]
    fn only_these_rates() {
        assert!(Aec::new(16000).is_some());
        assert!(Aec::new(48000).is_some());
        assert!(Aec::new(44100).is_none());
    }

    #[test]
    fn its_own_voice_from_the_speaker_is_taken_out_of_the_microphone() {
        for rate in [16000, 48000] {
            let mut far = test_voice(1, rate, 10.0, 3.5);
            clip(0.5, &mut far);
            let mic = test_room(&far, rate, 60, 0.7);
            let out = run(rate, &far, &mic);
            // After it has settled (3 s), the echo must be at least 25 dB down.
            let from = rate as usize * 3;
            let before = energy_db(&mic[from..]);
            let after = energy_db(&out[from..]);
            eprintln!("{rate} Hz: echo {before:.1} dB -> {after:.1} dB ({:.1} dB less)", before - after);
            assert!(before - after >= 25.0, "{rate} Hz: only {:.1} dB less", before - after);
        }
    }

    #[test]
    fn the_user_talking_over_it_stays_heard() {
        let rate = 16000;
        let mut far = test_voice(1, rate, 12.0, 3.5);
        clip(0.5, &mut far);
        let echo = test_room(&far, rate, 60, 0.7);
        // The user starts at 6 s, about as loud as the echo.
        let mut user = test_voice(5, rate, 12.0, 2.7);
        clip(0.4, &mut user);
        for s in user[..rate as usize * 6].iter_mut() {
            *s = 0.0;
        }
        let mic: Vec<f32> = echo.iter().zip(&user).map(|(e, u)| e + u).collect();
        let out = run(rate, &far, &mic);
        let from = rate as usize * 6;
        let kept = energy_db(&out[from..]) - energy_db(&user[from..]);
        // How much of what comes out is the user: their sound against what is left of the echo. The processing may
        // hold the sound back a few milliseconds, so the best match within 20 ms counts.
        let to = out.len() - rate as usize / 50;
        let (lag, likeness) = (0..rate as usize / 50)
            .map(|lag| {
                let a = &out[from + lag..to + lag];
                let b = &user[from..to];
                let dot: f64 = a.iter().zip(b).map(|(x, y)| (*x as f64) * (*y as f64)).sum();
                let na: f64 = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
                let nb: f64 = b.iter().map(|y| (*y as f64).powi(2)).sum::<f64>().sqrt();
                (lag, dot / (na * nb + 1e-20))
            })
            .fold((0, f64::MIN), |m, x| if x.1 > m.1 { x } else { m });
        eprintln!("user kept: {kept:.1} dB, likeness to the user {likeness:.2} (held back {lag} samples)");
        assert!(kept > -8.0, "the user's voice lost {kept:.1} dB");
        assert!(likeness > 0.7, "what comes out is only {likeness:.2} like the user");
    }
}
