use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn runsim(seed: u64, policy: &str) -> Value {
    single(seed, "casual", policy)
}

fn single(seed: u64, skill: &str, policy: &str) -> Value {
    let output = runsim_output("--seed", &seed.to_string(), skill, policy);
    serde_json::from_slice(&output).unwrap()
}

fn runsim_output(seed_flag: &str, seeds: &str, skill: &str, policy: &str) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_golf-driver"))
        .current_dir(root)
        .args([
            "runsim", seed_flag, seeds, "--skill", skill, "--picks", policy,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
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

#[test]
fn run_end_and_hole_ledger_match_the_final_state() {
    let completed = runsim(2, "item");
    let failed = single(1, "novice", "first");
    for (report, reason) in [(&completed, "completed"), (&failed, "out_of_acorns")] {
        assert_eq!(report["end"]["reason"], reason);
        let end = report["end"]["hole"].as_u64().unwrap() as usize;
        let holes = report["holes"].as_array().unwrap();
        assert_eq!(report["end"]["name"], holes[end - 1]["name"]);
        assert_eq!(report["end"]["acorns"], report["acorns"]);

        let mut acorns = i64::from(golf_sim::run::START_ACORNS);
        let mut vs_par = 0;
        for hole in &holes[..end] {
            let score = hole["strokes"].as_i64().unwrap() - hole["par"].as_i64().unwrap();
            assert_eq!(hole["vs_par"], score);
            vs_par += score;
            acorns +=
                hole["acorns_earned"].as_i64().unwrap() - hole["acorns_spent"].as_i64().unwrap();
            assert!((0..=i64::from(golf_sim::run::MAX_ACORNS)).contains(&acorns));
        }
        assert_eq!(report["total_vs_par"], vs_par);
        assert_eq!(report["acorns"], acorns);
        for hole in &holes[end..] {
            assert!(hole["vs_par"].is_null());
            assert!(hole["acorns_earned"].is_null());
            assert!(hole["acorns_spent"].is_null());
        }
        let mut rewards: Vec<_> = report["relics"]
            .as_array()
            .unwrap()
            .iter()
            .chain(report["clubs"].as_array().unwrap())
            .chain(
                report["items_gained"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| &item["id"]),
            )
            .map(|id| id.as_str().unwrap())
            .collect();
        let mut picks: Vec<_> = report["picks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pick| pick["picked"].as_str().unwrap())
            .collect();
        rewards.sort_unstable();
        picks.sort_unstable();
        assert_eq!(rewards, picks);
    }
    assert_eq!(failed["acorns"], 0);
    assert_eq!(failed["holes"][5]["holed"], false);
    assert!(
        completed["items_gained"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
}

#[test]
fn batch_matches_single_runs_and_is_byte_deterministic() {
    for (skill, policy) in [("casual", "random"), ("novice", "item")] {
        let output = runsim_output("--seeds", "1..5", skill, policy);
        assert_eq!(output, runsim_output("--seeds", "1..5", skill, policy));
        assert_eq!(output.iter().filter(|&&b| b == b'\n').count(), 1);
        let batch: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(batch["runs"], 5);
        assert_eq!(batch["seeds"], serde_json::json!({ "first": 1, "last": 5 }));

        let mut ends = BTreeMap::new();
        let mut offers = BTreeMap::new();
        let mut picks = BTreeMap::new();
        let mut scores = Vec::new();
        let mut completed = 0;
        let mut acorns = 0;
        for seed in 1..=5 {
            let run = single(seed, skill, policy);
            completed += usize::from(run["end"]["reason"] == "completed");
            acorns += run["end"]["acorns"].as_u64().unwrap();
            *ends
                .entry(run["end"]["hole"].as_u64().unwrap())
                .or_insert(0) += 1;
            scores.push(run["total_vs_par"].as_f64().unwrap());
            for choice in run["picks"].as_array().unwrap() {
                *picks
                    .entry(choice["picked"].as_str().unwrap().to_owned())
                    .or_insert(0) += 1;
                for offer in choice["offers"].as_array().unwrap() {
                    *offers
                        .entry(offer.as_str().unwrap().to_owned())
                        .or_insert(0) += 1;
                }
            }
        }
        assert_eq!(batch["completed"], completed);
        assert_eq!(batch["completion_rate"], completed as f64 / 5.0);
        assert_eq!(batch["end_holes"], serde_json::to_value(ends).unwrap());
        assert_eq!(batch["mean_acorns"], acorns as f64 / 5.0);
        scores.sort_by(f64::total_cmp);
        let distribution = &batch["score_vs_par"];
        assert_eq!(distribution["mean"], scores.iter().sum::<f64>() / 5.0);
        assert_eq!(distribution["p50"], scores[2]);
        assert!(
            (distribution["p10"].as_f64().unwrap() - (0.6 * scores[0] + 0.4 * scores[1])).abs()
                < 1e-9
        );
        assert!(
            (distribution["p90"].as_f64().unwrap() - (0.4 * scores[3] + 0.6 * scores[4])).abs()
                < 1e-9
        );
        let rates = batch["upgrade_pick_rates"].as_object().unwrap();
        assert!(offers.keys().all(|id| rates.contains_key(id)));
        for (id, rate) in rates {
            let picked = picks.get(id).copied().unwrap_or(0);
            let offered = offers.get(id).copied().unwrap_or(0);
            assert_eq!(rate["picked"], picked);
            assert_eq!(rate["offered"], offered);
            let expected = (offered > 0).then(|| picked as f64 / offered as f64);
            assert_eq!(rate["rate"].as_f64(), expected);
        }
    }
}
