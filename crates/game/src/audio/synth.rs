//! The original sound bank, synthesized once at startup as mono PCM WAVs.

use std::f32::consts::TAU;

const RATE: u32 = 44_100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clip {
    Swing,
    Bounce,
    SoftBounce,
    Splash,
    Sand,
    Brush,
    Cup,
    Finish,
    Birdie,
    Eagle,
    Tick,
    Lock,
    Club,
    Button,
    Page,
    Round,
}

impl Clip {
    pub const ALL: [Self; 16] = [
        Self::Swing,
        Self::Bounce,
        Self::SoftBounce,
        Self::Splash,
        Self::Sand,
        Self::Brush,
        Self::Cup,
        Self::Finish,
        Self::Birdie,
        Self::Eagle,
        Self::Tick,
        Self::Lock,
        Self::Club,
        Self::Button,
        Self::Page,
        Self::Round,
    ];

    pub fn wav(self) -> Vec<u8> {
        use Clip::*;
        let mut s = Synth::default();
        match self {
            Swing => {
                s.noise(0.0, 0.16, 0.28, 0.12, 0.065);
                s.tone(0.088, 0.074, 190.0, -78.0, 0.32);
                s.noise(0.088, 0.055, 0.23, 0.22, 0.004);
            }
            Bounce => {
                s.tone(0.0, 0.086, 214.0, -94.0, 0.44);
                s.noise(0.0, 0.046, 0.26, 0.16, 0.004);
            }
            SoftBounce => {
                s.tone(0.0, 0.068, 156.0, -80.0, 0.32);
                s.noise(0.0, 0.048, 0.18, 0.10, 0.006);
            }
            Splash => {
                s.noise(0.0, 0.26, 0.49, 0.21, 0.013);
                for (at, hz) in [(0.0, 362.0), (0.040, 510.0), (0.095, 682.0), (0.147, 418.0)] {
                    s.tone(at, 0.11, hz, hz * 0.55, 0.19);
                }
            }
            Sand => {
                s.tone(0.0, 0.10, 139.0, -66.0, 0.46);
                s.noise(0.0, 0.14, 0.45, 0.12, 0.009);
            }
            Brush => {
                s.noise(0.0, 0.20, 0.43, 0.10, 0.020);
                s.noise(0.083, 0.12, 0.27, 0.21, 0.023);
            }
            Cup => {
                for (at, hz, gain) in [
                    (0.0, 375.0, 0.40),
                    (0.042, 510.0, 0.26),
                    (0.072, 275.0, 0.18),
                ] {
                    s.tone(at, 0.084, hz, -72.0, gain);
                    s.noise(at, 0.030, gain * 0.54, 0.29, 0.003);
                }
            }
            Finish => s.chime(&[67, 72, 76]),
            Birdie => s.chime(&[67, 72, 76, 79, 81]),
            Eagle => s.chime(&[60, 67, 72, 76, 79, 84, 88]),
            Tick => s.tone(0.0, 0.078, 550.0, -30.0, 0.27),
            Lock => {
                s.tone(0.0, 0.12, 523.25, 0.0, 0.36);
                s.tone(0.026, 0.14, 783.99, 0.0, 0.19);
            }
            Club => {
                s.noise(0.0, 0.086, 0.25, 0.14, 0.010);
                s.tone(0.016, 0.072, 330.0, -59.0, 0.25);
            }
            Button => {
                s.tone(0.0, 0.075, 410.0, -44.0, 0.30);
                s.noise(0.0, 0.048, 0.16, 0.19, 0.005);
            }
            Page => {
                s.noise(0.0, 0.22, 0.48, 0.27, 0.030);
                s.noise(0.079, 0.16, 0.30, 0.14, 0.044);
            }
            Round => {
                s.chime(&[60, 64, 67, 71, 74, 76, 79, 84]);
                // Low notes under the two phrases and a soft final harmony.
                s.tone(0.145, 0.50, 130.81, 0.0, 0.18);
                s.tone(0.565, 0.44, 196.00, 0.0, 0.14);
                s.tone(0.880, 0.67, 261.63, 0.0, 0.17);
                s.tone(0.900, 0.54, 659.25, 0.0, 0.10);
            }
        }
        s.wav()
    }
}

#[derive(Default)]
struct Synth {
    samples: Vec<f32>,
}

impl Synth {
    fn layer(&mut self, start: f32, duration: f32, mut sample: impl FnMut(f32) -> f32) {
        let start = (start * RATE as f32) as usize;
        let count = (duration * RATE as f32) as usize;
        self.samples
            .resize(self.samples.len().max(start + count), 0.0);
        for (i, out) in self.samples[start..start + count].iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            let release = ((duration - t) / 0.018).min(1.0);
            *out += sample(t) * release;
        }
    }

    fn tone(&mut self, start: f32, duration: f32, hz: f32, glide: f32, gain: f32) {
        self.layer(start, duration, |t| {
            let phase = TAU * t * (hz + 0.5 * glide * t / duration);
            let attack = (t / 0.008).min(1.0);
            let decay = (-4.0 * t / duration).exp();
            let overtone = 0.14 * (phase * 2.01).sin() * decay;
            gain * attack * decay * (phase.sin() + overtone)
        });
    }

    fn noise(&mut self, start: f32, duration: f32, gain: f32, filter: f32, attack: f32) {
        let mut seed = 812_033_u32 ^ start.to_bits();
        let mut smooth = 0.0;
        self.layer(start, duration, |t| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
            smooth += filter * (white - smooth);
            gain * smooth * (t / attack).min(1.0) * (-3.0 * t / duration).exp()
        });
    }

    fn chime(&mut self, notes: &[u8]) {
        for (i, &midi) in notes.iter().enumerate() {
            let hz = 440.0 * 2.0_f32.powf((f32::from(midi) - 69.0) / 12.0);
            // Leave the cup rattle space before the first note.
            let start = 0.145 + i as f32 * 0.105;
            let tail = if i + 1 == notes.len() { 0.49 } else { 0.32 };
            self.tone(start, tail, hz, 0.0, 0.27);
            self.tone(start + 0.009, tail * 0.65, hz * 3.0, 0.0, 0.037);
        }
    }

    fn wav(self) -> Vec<u8> {
        let bytes = self.samples.len() as u32 * 2;
        let mut wav = Vec::with_capacity(44 + bytes as usize);
        wav.extend(b"RIFF");
        wav.extend((36 + bytes).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes()); // PCM format chunk length
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(1u16.to_le_bytes()); // Mono
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes()); // Bytes per frame
        wav.extend(16u16.to_le_bytes()); // Bits per sample
        wav.extend(b"data");
        wav.extend(bytes.to_le_bytes());
        for s in self.samples {
            wav.extend(((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        wav
    }
}
