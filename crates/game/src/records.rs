//! Personal bests are host data, keyed by the hole and ordered course.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;

use golf_sim::{Hole, Round};
#[cfg(not(target_arch = "wasm32"))]
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default, Deserialize, Serialize)]
struct Scores {
    holes: BTreeMap<String, u32>,
    rounds: BTreeMap<String, u64>,
}

#[cfg(not(target_arch = "wasm32"))]
fn keep_best<T: Ord + Copy>(scores: &mut BTreeMap<String, T>, key: &str, strokes: T) {
    let best = scores.entry(key.to_owned()).or_insert(strokes);
    *best = (*best).min(strokes);
}

pub struct Records {
    #[cfg(not(target_arch = "wasm32"))]
    hole_keys: Vec<String>,
    #[cfg(not(target_arch = "wasm32"))]
    course_key: String,
    pub best_holes: Vec<Option<u32>>,
    pub best_round: Option<u64>,
}

impl Records {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(holes: &[(String, Hole)]) -> Self {
        let hole_keys: Vec<_> = holes
            .iter()
            .map(|(file, h)| {
                format!(
                    "{file}:{:016x}:{}:{},{}:{},{}",
                    h.fingerprint(),
                    h.par,
                    h.tee.x.to_bits(),
                    h.tee.y.to_bits(),
                    h.cup.x.to_bits(),
                    h.cup.y.to_bits(),
                )
            })
            .collect();
        let course_key = serde_json::to_string(&hole_keys).expect("serializable strings");
        let mut records = Self {
            best_holes: vec![None; holes.len()],
            best_round: None,
            hole_keys,
            course_key,
        };
        match disk::load() {
            Ok(scores) => records.read(&scores),
            Err(e) => eprintln!("personal bests could not be loaded: {e}"),
        }
        records
    }

    #[cfg(target_arch = "wasm32")]
    pub fn load(holes: &[(String, Hole)]) -> Self {
        Self {
            best_holes: vec![None; holes.len()],
            best_round: None,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read(&mut self, scores: &Scores) {
        for (key, best) in self.hole_keys.iter().zip(&mut self.best_holes) {
            *best = scores.holes.get(key).copied();
        }
        self.best_round = scores.rounds.get(&self.course_key).copied();
    }

    pub fn finish_hole(&mut self, round: &Round, strokes: u32) {
        let index = round.index();
        let round_strokes = round.is_complete().then(|| round.total().strokes);
        let best = &mut self.best_holes[index];
        *best = Some(best.map_or(strokes, |n| n.min(strokes)));
        if let Some(strokes) = round_strokes {
            self.best_round = Some(self.best_round.map_or(strokes, |n| n.min(strokes)));
        }

        #[cfg(not(target_arch = "wasm32"))]
        let saved = disk::update(|scores| {
            for (key, best) in self.hole_keys.iter().zip(&self.best_holes) {
                if let Some(strokes) = best {
                    keep_best(&mut scores.holes, key, *strokes);
                }
            }
            if let Some(strokes) = self.best_round {
                keep_best(&mut scores.rounds, &self.course_key, strokes);
            }
        });
        #[cfg(not(target_arch = "wasm32"))]
        match saved {
            Ok(scores) => self.read(&scores),
            Err(e) => eprintln!("personal bests could not be saved: {e}"),
        }
        // TODO: persist bests across web sessions with browser storage.
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use std::fs::{self, OpenOptions};
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};

    use super::Scores;

    fn data_dir() -> io::Result<PathBuf> {
        let env_path = |var| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let home = || env_path("HOME");
        let root = if cfg!(target_os = "windows") {
            env_path("LOCALAPPDATA")
        } else if cfg!(target_os = "macos") {
            home().map(|p| p.join("Library/Application Support"))
        } else {
            env_path("XDG_DATA_HOME").or_else(|| home().map(|p| p.join(".local/share")))
        };
        root.map(|p| p.join("cozy-golf"))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no local data directory"))
    }

    fn read(path: &Path) -> io::Result<Scores> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Scores::default()),
            Err(e) => Err(e),
        }
    }

    pub(super) fn load() -> io::Result<Scores> {
        read(&data_dir()?.join("records.json"))
    }

    pub(super) fn update(change: impl FnOnce(&mut Scores)) -> io::Result<Scores> {
        let dir = data_dir()?;
        fs::create_dir_all(&dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("records.lock"))?;
        lock.lock()?;

        let path = dir.join("records.json");
        let temp = dir.join("records.json.tmp");
        let mut scores = read(&path)?;
        change(&mut scores);
        let mut file = fs::File::create(&temp)?;
        serde_json::to_writer_pretty(&mut file, &scores)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, path)?;
        Ok(scores)
    }
}
