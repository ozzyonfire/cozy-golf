//! Personal bests are host data, keyed by the hole and ordered course. The
//! app keeps the bests in memory; this file stores them.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;

use golf_app::{Bests, DailyDate, DailyResult};
use golf_sim::{Hole, stamps::StampBook};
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
    #[cfg(target_arch = "wasm32")]
    holes: usize,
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
        Self { hole_keys, course_key }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn load(holes: &[(String, Hole)]) -> Self {
        Self { holes: holes.len() }
    }

    /// The stored bests for this course.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bests(&self) -> Bests {
        match disk::load() {
            Ok(scores) => self.read(&scores),
            Err(e) => {
                eprintln!("personal bests could not be loaded: {e}");
                Bests { holes: vec![None; self.hole_keys.len()], round: None }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn bests(&self) -> Bests {
        Bests { holes: vec![None; self.holes], round: None }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read(&self, scores: &Scores) -> Bests {
        Bests {
            holes: self.hole_keys.iter().map(|key| scores.holes.get(key).copied()).collect(),
            round: scores.rounds.get(&self.course_key).copied(),
        }
    }

    /// Merge the app's bests into storage and return what is stored now.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&self, bests: &Bests) -> Option<Bests> {
        let saved = disk::update("records", disk::read_scores, |scores| {
            for (key, best) in self.hole_keys.iter().zip(&bests.holes) {
                if let Some(strokes) = best {
                    keep_best(&mut scores.holes, key, *strokes);
                }
            }
            if let Some(strokes) = bests.round {
                keep_best(&mut scores.rounds, &self.course_key, strokes);
            }
        });
        match saved {
            Ok(scores) => Some(self.read(&scores)),
            Err(e) => {
                eprintln!("personal bests could not be saved: {e}");
                None
            }
        }
    }

    // TODO: persist bests across web sessions with browser storage.
    #[cfg(target_arch = "wasm32")]
    pub fn save(&self, _bests: &Bests) -> Option<Bests> {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_stamps() -> StampBook {
    match disk::load_stamps() {
        Ok(book) => return book,
        Err(e) => eprintln!("stamp book could not be loaded: {e}"),
    }
    StampBook::default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_stamps(book: &StampBook) -> Option<StampBook> {
    match disk::update("stamps", disk::read_stamps, |stored| {
        stored.earned.extend(book.earned.iter().copied());
    }) {
        Ok(stored) => return Some(stored),
        Err(e) => eprintln!("stamp book could not be saved: {e}"),
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_daily_best(date: DailyDate) -> Option<DailyResult> {
    disk::load_daily_best(date).unwrap_or_else(|e| {
        eprintln!("daily best could not be loaded: {e}");
        None
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_daily_best(date: DailyDate, result: DailyResult) -> Option<DailyResult> {
    match disk::save_daily_best(date, result) {
        Ok(best) => best,
        Err(e) => {
            eprintln!("daily best could not be saved: {e}");
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::{load_daily_best, load_stamps, save_daily_best, save_stamps};

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{DailyDate, DailyResult, StampBook};

    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        fn cozy_golf_load_stamps(bytes: *mut u8, capacity: usize) -> usize;
        fn cozy_golf_save_stamps(bytes: *const u8, len: usize) -> i32;
        fn cozy_golf_load_daily(date: u32, bytes: *mut u8, capacity: usize) -> usize;
        fn cozy_golf_save_daily(date: u32, bytes: *const u8, len: usize) -> i32;
    }

    pub fn load_daily_best(date: DailyDate) -> Option<DailyResult> {
        let mut bytes = [0; 128];
        let result = unsafe { cozy_golf_load_daily(date.yyyymmdd(), bytes.as_mut_ptr(), bytes.len()) };
        serde_json::from_slice(bytes.get(..result)?).ok()
    }

    pub fn save_daily_best(date: DailyDate, result: DailyResult) -> Option<DailyResult> {
        if let Some(best) = load_daily_best(date).filter(|&best| !result.beats(best)) {
            return Some(best);
        }
        let bytes = serde_json::to_vec(&result).ok()?;
        let saved = unsafe { cozy_golf_save_daily(date.yyyymmdd(), bytes.as_ptr(), bytes.len()) };
        (saved != 0).then_some(result)
    }

    pub fn load_stamps() -> StampBook {
        // Compact JSON for a full book fits comfortably in this buffer.
        let mut bytes = [0; 1024];
        let len = unsafe { cozy_golf_load_stamps(bytes.as_mut_ptr(), bytes.len()) };
        bytes.get(..len).and_then(|json| serde_json::from_slice(json).ok()).unwrap_or_default()
    }

    pub fn save_stamps(book: &StampBook) -> Option<StampBook> {
        let mut stored = load_stamps();
        stored.earned.extend(book.earned.iter().copied());
        let bytes = serde_json::to_vec(&stored).ok()?;
        let saved = unsafe { cozy_golf_save_stamps(bytes.as_ptr(), bytes.len()) };
        (saved != 0).then_some(stored)
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use std::fs::{self, OpenOptions};
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};

    use super::{DailyDate, DailyResult, Scores, StampBook};
    use serde::Serialize;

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

    pub(super) fn read_scores(path: &Path) -> io::Result<Scores> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Scores::default()),
            Err(e) => Err(e),
        }
    }

    pub(super) fn load() -> io::Result<Scores> {
        read_scores(&data_dir()?.join("records.json"))
    }

    pub(super) fn read_stamps(path: &Path) -> io::Result<StampBook> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(StampBook::default()),
            Err(e) => Err(e),
        }
    }

    pub(super) fn load_stamps() -> io::Result<StampBook> {
        read_stamps(&data_dir()?.join("stamps.json"))
    }

    pub(super) fn load_daily_best(date: DailyDate) -> io::Result<Option<DailyResult>> {
        read_daily_best(&data_dir()?.join(format!("daily-{date}.json")))
    }

    fn read_daily_best(path: &Path) -> io::Result<Option<DailyResult>> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) fn save_daily_best(date: DailyDate, result: DailyResult) -> io::Result<Option<DailyResult>> {
        update_daily_best(&data_dir()?, date, result)
    }

    fn update_daily_best(dir: &Path, date: DailyDate, result: DailyResult) -> io::Result<Option<DailyResult>> {
        update_in(dir, &format!("daily-{date}"), read_daily_best, |best| {
            if best.is_none_or(|best| result.beats(best)) {
                *best = Some(result);
            }
        })
    }

    pub(super) fn update<T: Serialize>(
        name: &str,
        read: impl FnOnce(&Path) -> io::Result<T>,
        change: impl FnOnce(&mut T),
    ) -> io::Result<T> {
        update_in(&data_dir()?, name, read, change)
    }

    fn update_in<T: Serialize>(
        dir: &Path,
        name: &str,
        read: impl FnOnce(&Path) -> io::Result<T>,
        change: impl FnOnce(&mut T),
    ) -> io::Result<T> {
        fs::create_dir_all(dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(format!("{name}.lock")))?;
        lock.lock()?;

        let path = dir.join(format!("{name}.json"));
        let temp = dir.join(format!("{name}.json.tmp"));
        let mut data = read(&path)?;
        change(&mut data);
        let mut file = fs::File::create(&temp)?;
        serde_json::to_writer_pretty(&mut file, &data)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, path)?;
        Ok(data)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn daily_best_persists_and_keeps_one_result_per_date() {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
            fs::create_dir_all(&root).unwrap();
            let dir = root.join(format!("daily-record-test-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let date = "2026-12-02".parse().unwrap();
            let next = "2026-12-03".parse().unwrap();
            let path = dir.join(format!("daily-{date}.json"));
            let result = DailyResult { holes_reached: 4, vs_par: 3, acorns: 2 };
            assert_eq!(read_daily_best(&path).unwrap(), None);
            fs::write(&path, b"{ broken").unwrap();
            assert_eq!(read_daily_best(&path).unwrap(), None);
            assert_eq!(update_daily_best(&dir, date, result).unwrap(), Some(result));
            assert_eq!(read_daily_best(&path).unwrap(), Some(result));

            for worse in [
                DailyResult { holes_reached: 3, vs_par: -1, acorns: 7 },
                DailyResult { vs_par: 4, acorns: 12, ..result },
                DailyResult { acorns: 1, ..result },
            ] {
                assert_eq!(update_daily_best(&dir, date, worse).unwrap(), Some(result));
            }
            let better = DailyResult { acorns: 3, ..result };
            assert_eq!(update_daily_best(&dir, date, better).unwrap(), Some(better));
            let next_path = dir.join(format!("daily-{next}.json"));
            assert_eq!(read_daily_best(&next_path).unwrap(), None);
            assert_eq!(update_daily_best(&dir, next, result).unwrap(), Some(result));
            assert_eq!(read_daily_best(&path).unwrap(), Some(better));
            assert_eq!(read_daily_best(&next_path).unwrap(), Some(result));

            for date in [date, next] {
                fs::remove_file(dir.join(format!("daily-{date}.json"))).unwrap();
                fs::remove_file(dir.join(format!("daily-{date}.lock"))).unwrap();
            }
            fs::remove_dir(dir).unwrap();
        }
    }
}
