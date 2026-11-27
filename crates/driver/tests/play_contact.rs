use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// `play --contact` on the example meter script; returns the report's
/// `contact` object.
fn contact(out: &Path) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_golf-driver"))
        .current_dir(root)
        .args(["play", "--script", "content/scripts/01_meter_swing.json", "--contact"])
        .arg(out)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    report["contact"].clone()
}

#[test]
fn play_contact_sheet_is_deterministic() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (a, b) = (contact(&dir.join("play_contact_a.png")), contact(&dir.join("play_contact_b.png")));

    // 9.35 s of script at the default 30-tick spacing: 18 samples, plus the
    // start frame and the script's four png steps, 8 across.
    let frames = a["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 23);
    assert_eq!(frames[0], "0 start T0");
    assert_eq!(frames[22], "13 png rest T561");
    assert_eq!(a["size"], serde_json::json!([8 * (195 + 4) + 4, 3 * (422 + 14 + 4) + 4]));
    assert!(a["size"][0].as_u64().unwrap() < 2000);

    assert_eq!(a["hash"], b["hash"]);
    assert_eq!(a["frames"], b["frames"]);
    let bytes = |p: &str| std::fs::read(dir.join(p)).unwrap();
    assert_eq!(bytes("play_contact_a.png"), bytes("play_contact_b.png"));
}
