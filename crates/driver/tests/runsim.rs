use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn runsim(seed: u64, policy: &str) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_golf-driver"))
        .current_dir(root)
        .args([
            "runsim",
            "--seed",
            &seed.to_string(),
            "--skill",
            "casual",
            "--picks",
            policy,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn runsim_completes_seeded_routes_and_reports_each_modifier() {
    let first = runsim(10, "first");
    let random = runsim(1, "random");
    assert_eq!(random, runsim(1, "random"));

    for report in [&first, &random] {
        assert_eq!(report["phase"], "complete");
        assert_eq!(report["holes_completed"], 9);
        let routes = report["routes"].as_array().unwrap();
        assert_eq!(routes.len(), 8);
        for pick in routes {
            let hole = &report["holes"][pick["hole"].as_u64().unwrap() as usize - 1];
            assert_eq!(hole["seed"], pick["route"]["seed"]);
            assert_eq!(hole["modifier"], pick["route"]["modifier"]);
            assert!(hole["modifier"].is_string());
        }
    }
    assert!(
        first["routes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|pick| pick["index"] == 0)
    );
    assert!(
        random["routes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pick| pick["index"] != 0)
    );
}
