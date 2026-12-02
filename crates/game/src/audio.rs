//! Playback and mute preference for the macroquad host.

mod synth;

use golf_sim::Surface;
use golf_view::sfx::Cue;
use macroquad::audio::{PlaySoundParams, Sound, load_sound_from_bytes, play_sound, stop_sound};
use synth::Clip;

pub struct Audio {
    sounds: Vec<(Clip, Sound)>,
    muted: bool,
}

impl Audio {
    pub async fn load() -> Self {
        let mut sounds = Vec::new();
        for clip in Clip::ALL {
            match load_sound_from_bytes(&clip.wav()).await {
                Ok(sound) => sounds.push((clip, sound)),
                Err(err) => eprintln!("could not load {clip:?}: {err}"),
            }
        }
        Self {
            sounds,
            muted: preference::load(),
        }
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Follow the app's mute toggle: store it and silence playing sounds.
    pub fn set_muted(&mut self, muted: bool) {
        if muted == self.muted {
            return;
        }
        self.muted = muted;
        preference::save(self.muted);
        if self.muted {
            for (_, sound) in &self.sounds {
                stop_sound(sound);
            }
        }
    }

    /// Play the app's queued cues.
    pub fn play(&self, cues: &[Cue]) {
        if self.muted {
            return;
        }
        for &cue in cues {
            let (clip, volume) = match cue {
                Cue::SwingWhoosh { strength } => (Clip::Swing, 0.14 + 0.42 * strength),
                Cue::Bounce {
                    surface: Surface::Green | Surface::Rough | Surface::ThickRough,
                } => (Clip::SoftBounce, 0.35),
                Cue::Bounce { .. } => (Clip::Bounce, 0.42),
                Cue::Splash => (Clip::Splash, 0.6),
                Cue::SandThud => (Clip::Sand, 0.48),
                Cue::TreeKnock => (Clip::Bounce, 0.65),
                Cue::Brush => (Clip::Brush, 0.47),
                Cue::CupRattle => (Clip::Cup, 0.5),
                Cue::Holed { score } if score <= -2 => (Clip::Eagle, 0.56),
                Cue::Holed { score: -1 } => (Clip::Birdie, 0.56),
                Cue::Holed { .. } => (Clip::Finish, 0.56),
                Cue::MeterTick => (Clip::Tick, 0.30),
                Cue::MeterLock => (Clip::Lock, 0.36),
                Cue::ClubSwitch => (Clip::Club, 0.34),
                Cue::ButtonTap => (Clip::Button, 0.34),
                Cue::PageTurn => (Clip::Page, 0.43),
                Cue::RoundChime => (Clip::Round, 0.52),
                Cue::AcornsChanged { gain: true } => (Clip::Lock, 0.40),
                Cue::AcornsChanged { gain: false } => (Clip::Bounce, 0.34),
            };
            if let Some((_, sound)) = self.sounds.iter().find(|(sample, _)| *sample == clip) {
                play_sound(
                    sound,
                    PlaySoundParams {
                        looped: false,
                        volume,
                    },
                );
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod preference {
    use std::{env, fs, path::PathBuf};

    fn path() -> Option<PathBuf> {
        let config = if cfg!(target_os = "windows") {
            env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
        } else {
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        };
        config.map(|dir| dir.join("cozy-golf/mute"))
    }

    pub fn load() -> bool {
        path()
            .and_then(|file| fs::read_to_string(file).ok())
            .is_some_and(|value| value.trim() == "1")
    }

    pub fn save(muted: bool) {
        if let Some(file) = path()
            && let Some(dir) = file.parent()
        {
            let _ = fs::create_dir_all(dir)
                .and_then(|_| fs::write(&file, if muted { "1\n" } else { "0\n" }));
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod preference {
    #[unsafe(no_mangle)]
    pub extern "C" fn cozy_golf_preferences_crate_version() -> i32 {
        1
    }

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        fn cozy_golf_load_mute() -> i32;
        fn cozy_golf_save_mute(muted: i32);
    }

    pub fn load() -> bool {
        unsafe { cozy_golf_load_mute() != 0 }
    }

    pub fn save(muted: bool) {
        unsafe { cozy_golf_save_mute(i32::from(muted)) }
    }
}
