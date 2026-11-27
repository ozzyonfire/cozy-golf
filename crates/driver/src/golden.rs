//! `golden`: render a fixed list of staged scenes and compare each frame
//! with a checked-in hash. A mismatch writes an expected | actual | diff
//! sheet to `out/golden/<name>.png`; `--bless` accepts the new frames.
//!
//! Scenes live in `content/golden/scenes.json`. Each one is an ordinary
//! driver command line (`run`, `play` or `round` plus its staging flags),
//! rendered in-process with PNG writes captured instead of saved. The
//! manifest `hashes.json` is the authority; the PNGs beside it are the
//! expected images for the diff sheet.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use golf_view::palette::{CREAM, INK};
use golf_view::raster::Canvas;
use serde::Deserialize;

use super::{Args, CAPTURE, cmd_run, play, print_json, read, round, write_png};

/// Where a scene's final frame is "written"; only ever captured.
const MARKER: &str = "<golden>";
const SHEET_DIR: &str = "out/golden";
/// Flags that write files other than the captured frame.
const FORBIDDEN: [&str; 6] = ["png", "frames", "contact", "trace", "dump-state", "out"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    name: String,
    /// What the scene is for; documentation only.
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    args: Vec<String>,
}

pub fn run(args: &Args) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    let dir = PathBuf::from(args.get("content").unwrap_or("content")).join("golden");
    let scenes_path = dir.join("scenes.json");
    let mut scenes: Vec<Scene> =
        serde_json::from_str(&read(&scenes_path)?).map_err(|e| format!("{}: {e}", scenes_path.display()))?;
    check_names(&scenes, &scenes_path)?;
    if let Some(only) = args.get("scene") {
        let wanted: Vec<&str> = only.split(',').collect();
        scenes.retain(|s| wanted.contains(&s.name.as_str()));
        if scenes.len() != wanted.len() {
            return Err(format!("--scene: unknown scene in '{only}'"));
        }
    }
    let bless = args.get("bless") == Some("true");
    let partial = args.get("scene").is_some();

    let frames = render_all(&scenes, args.get("content"))?;

    let manifest_path = dir.join("hashes.json");
    let mut manifest: BTreeMap<String, String> = match std::fs::read_to_string(&manifest_path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", manifest_path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(format!("{}: {e}", manifest_path.display())),
    };

    let _ = std::fs::remove_dir_all(SHEET_DIR);
    let (mut changed, mut added, mut missing_images) = (Vec::new(), Vec::new(), Vec::new());
    for (scene, frame) in scenes.iter().zip(&frames) {
        let hash = hash(frame);
        let image = dir.join(format!("{}.png", scene.name));
        match manifest.get(&scene.name) {
            Some(old) if *old == hash => {
                if !image.exists() {
                    missing_images.push(scene.name.clone());
                }
                continue;
            }
            Some(_) => changed.push(scene.name.clone()),
            None => added.push(scene.name.clone()),
        }
        if !bless {
            let expected = image.exists().then(|| read_png(&image)).transpose()?;
            let sheet = diff_sheet(expected.as_ref(), frame);
            write_png(&Path::new(SHEET_DIR).join(format!("{}.png", scene.name)), &sheet)?;
        }
    }
    let stale: Vec<String> = if partial {
        Vec::new()
    } else {
        manifest.keys().filter(|k| !scenes.iter().any(|s| &s.name == *k)).cloned().collect()
    };

    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    if bless {
        for (scene, frame) in scenes.iter().zip(&frames) {
            manifest.insert(scene.name.clone(), hash(frame));
            write_expected(&dir.join(format!("{}.png", scene.name)), frame)?;
        }
        for name in &stale {
            manifest.remove(name);
            let _ = std::fs::remove_file(dir.join(format!("{name}.png")));
        }
        let json = serde_json::to_string_pretty(&manifest).expect("serializable") + "\n";
        std::fs::write(&manifest_path, json).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
        print_json(&serde_json::json!({
            "verdict": "blessed", "scenes": scenes.len(), "changed": changed, "new": added,
            "removed": stale, "ms": ms,
        }));
        return Ok(());
    }

    let ok = changed.is_empty() && added.is_empty() && stale.is_empty() && missing_images.is_empty();
    print_json(&serde_json::json!({
        "verdict": if ok { "ok" } else { "changed" }, "scenes": scenes.len(), "changed": changed,
        "new": added, "stale": stale, "missing_images": missing_images,
        "sheets": (!changed.is_empty() || !added.is_empty()).then_some(SHEET_DIR), "ms": ms,
    }));
    if ok {
        return Ok(());
    }
    let mut problems = Vec::new();
    if !changed.is_empty() {
        problems.push(format!("changed: {}", changed.join(", ")));
    }
    if !added.is_empty() {
        problems.push(format!("not in the manifest: {}", added.join(", ")));
    }
    if !stale.is_empty() {
        problems.push(format!("in the manifest but not in scenes.json: {}", stale.join(", ")));
    }
    if !missing_images.is_empty() {
        problems.push(format!("expected image missing: {}", missing_images.join(", ")));
    }
    Err(format!(
        "golden: {}\n  sheets in {SHEET_DIR}/ (expected | actual | diff); if the change is intended, run `cargo drive golden --bless` and review them",
        problems.join("; ")
    ))
}

fn check_names(scenes: &[Scene], path: &Path) -> Result<(), String> {
    let mut seen = HashMap::new();
    for (i, s) in scenes.iter().enumerate() {
        let valid = !s.name.is_empty()
            && s.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !valid {
            return Err(format!("{}: scene {}: name '{}' must use a-z, 0-9, _ or -", path.display(), i + 1, s.name));
        }
        if let Some(first) = seen.insert(s.name.as_str(), i) {
            return Err(format!("{}: scene {}: '{}' repeats scene {}", path.display(), i + 1, s.name, first + 1));
        }
    }
    Ok(())
}

/// Render every scene, spreading them over the available cores.
fn render_all(scenes: &[Scene], content: Option<&str>) -> Result<Vec<Canvas>, String> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(scenes.len()).max(1);
    let mut results: Vec<(usize, Result<Canvas, String>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(scene) = scenes.get(i) else { break out };
                        out.push((i, render(scene, content).map_err(|e| format!("scene '{}': {e}", scene.name))));
                    }
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("golden worker panicked")).collect()
    });
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, r)| r).collect()
}

/// Run one scene's command line with file output captured.
fn render(scene: &Scene, content: Option<&str>) -> Result<Canvas, String> {
    let (cmd, rest) = scene.args.split_first().ok_or("args is empty")?;
    let mut raw = rest.to_vec();
    for flag in FORBIDDEN {
        if raw.iter().any(|a| a.strip_prefix("--").and_then(|a| a.split('=').next()) == Some(flag)) {
            return Err(format!("--{flag} writes files; golden captures the final frame itself"));
        }
    }
    if !raw.iter().any(|a| a == "--scale" || a.starts_with("--scale=")) {
        raw.extend(["--scale".into(), "1".into()]);
    }
    if let Some(content) = content.filter(|_| !raw.iter().any(|a| a == "--content")) {
        raw.extend(["--content".into(), content.into()]);
    }
    raw.extend(["--png".into(), MARKER.into()]);
    let args = Args::parse(&raw)?;
    CAPTURE.set(Some(HashMap::new()));
    let result = match cmd.as_str() {
        "run" => cmd_run(&args),
        "play" => play::cmd_play(&args),
        "round" => round::replay(&args),
        other => Err(format!("unsupported command '{other}' (use run, play or round)")),
    };
    let mut frames = CAPTURE.take().unwrap_or_default();
    result?;
    frames.remove(Path::new(MARKER)).ok_or_else(|| "the command wrote no frame".into())
}

/// FNV-1a over the size and RGBA bytes. Stable across platforms and runs.
fn hash(c: &Canvas) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let size = [(c.w as u32).to_le_bytes(), (c.h as u32).to_le_bytes()];
    for b in size.iter().flatten().chain(&c.px) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}x{}:{h:016x}", c.w, c.h)
}

/// Expected images are checked in, so keep them small: frames stay on the
/// palette, so most fit an indexed PNG; the rest fall back to RGBA.
fn write_expected(path: &Path, c: &Canvas) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let mut colors: Vec<[u8; 4]> = Vec::new();
    let mut lookup: HashMap<[u8; 4], u8> = HashMap::new();
    let mut indices = Vec::with_capacity(c.w * c.h);
    for p in c.px.chunks_exact(4) {
        let p = [p[0], p[1], p[2], p[3]];
        let next = colors.len();
        let i = *lookup.entry(p).or_insert_with(|| {
            colors.push(p);
            next.min(255) as u8
        });
        indices.push(i);
    }
    let file = std::fs::File::create(path).map_err(|e| err(&e))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), c.w as u32, c.h as u32);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Best);
    enc.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
    let data = if colors.len() <= 256 {
        enc.set_color(png::ColorType::Indexed);
        enc.set_palette(colors.iter().flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>());
        if colors.iter().any(|p| p[3] != 255) {
            enc.set_trns(colors.iter().map(|p| p[3]).collect::<Vec<_>>());
        }
        indices
    } else {
        enc.set_color(png::ColorType::Rgba);
        c.px.clone()
    };
    let mut w = enc.write_header().map_err(|e| err(&e))?;
    w.write_image_data(&data).map_err(|e| err(&e))
}

fn read_png(path: &Path) -> Result<Canvas, String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| err(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| err(&e))?;
    let mut px = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut px).map_err(|e| err(&e))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(err(&"expected 8-bit RGBA"));
    }
    px.truncate(info.buffer_size());
    Ok(Canvas { w: info.width as usize, h: info.height as usize, px })
}

fn pixel(c: &Canvas, x: usize, y: usize) -> Option<[u8; 4]> {
    (x < c.w && y < c.h).then(|| {
        let i = (y * c.w + x) * 4;
        [c.px[i], c.px[i + 1], c.px[i + 2], c.px[i + 3]]
    })
}

/// Expected | actual | diff, labelled. The diff dims the actual frame and
/// marks every changed pixel in magenta. Native-size frames are doubled.
fn diff_sheet(expected: Option<&Canvas>, actual: &Canvas) -> Canvas {
    let empty = Canvas::new(0, 0, INK);
    let exp = expected.unwrap_or(&empty);
    let (w, h) = (exp.w.max(actual.w), exp.h.max(actual.h));
    let mut diff = Canvas::new(w, h, INK);
    let mut changed = 0usize;
    for y in 0..h {
        for x in 0..w {
            let (a, e) = (pixel(actual, x, y), pixel(exp, x, y));
            let i = (y * w + x) * 4;
            let out = if a != e {
                changed += 1;
                [255, 0, 255, 255]
            } else {
                let [r, g, b, _] = a.unwrap_or([0, 0, 0, 255]);
                let dim = |v: u8| (u16::from(v) * 3 / 10 + 20) as u8;
                [dim(r), dim(g), dim(b), 255]
            };
            diff.px[i..i + 4].copy_from_slice(&out);
        }
    }

    let k = if w < 600 { 2 } else { 1 };
    let (gap, header) = (6 * k, 14 * k);
    let panels: [(&Canvas, String); 3] = [
        (exp, if expected.is_some() { "expected".into() } else { "expected: none".into() }),
        (actual, "actual".into()),
        (&diff, format!("diff {changed} px")),
    ];
    let mut sheet = Canvas::new(3 * w * k + 4 * gap, h * k + header + 2 * gap, INK);
    for (n, (panel, label)) in panels.iter().enumerate() {
        let ox = gap + n * (w * k + gap);
        let oy = gap + header;
        let scaled;
        let src = if k > 1 && panel.w > 0 {
            scaled = panel.upscaled(k);
            &scaled
        } else {
            *panel
        };
        for y in 0..src.h {
            let row = &src.px[y * src.w * 4..(y + 1) * src.w * 4];
            let d = ((oy + y) * sheet.w + ox) * 4;
            sheet.px[d..d + row.len()].copy_from_slice(row);
        }
        golf_view::font::draw(&mut sheet, ox as i32, (gap + 2) as i32, label, CREAM, k as i32);
    }
    sheet
}
