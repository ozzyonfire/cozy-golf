//! Embeds every content/holes/*.json (sorted) so the wasm build needs no file I/O.
//! Adding a hole file is enough; no code change needed.

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        // quad-snd declares these JS functions as plain externs. Import only
        // the audio plugin symbols, so unrelated linker errors still surface.
        let imports = manifest.join("wasm-audio-imports.txt");
        println!("cargo:rerun-if-changed={}", imports.display());
        println!("cargo:rustc-link-arg-bin=golf=--allow-undefined-file={}", imports.display());
    }
    let content = manifest.join("../../content").canonicalize().expect("content/ dir");
    let holes_dir = content.join("holes");
    println!("cargo:rerun-if-changed={}", holes_dir.display());
    println!("cargo:rerun-if-changed={}", content.join("clubs.json").display());

    let mut holes: Vec<PathBuf> = fs::read_dir(&holes_dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    holes.sort();

    let mut src = String::from("pub const HOLES: &[(&str, &str)] = &[\n");
    for p in &holes {
        println!("cargo:rerun-if-changed={}", p.display());
        let name = p.file_name().unwrap().to_string_lossy();
        src += &format!("    ({name:?}, include_str!({:?})),\n", p.display().to_string());
    }
    src += "];\n";
    src += &format!("pub const CLUBS: &str = include_str!({:?});\n", content.join("clubs.json").display().to_string());
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("content.rs"), src).unwrap();
}
