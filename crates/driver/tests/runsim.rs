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

        let mut acorns = report["starting_acorns"].as_i64().unwrap();
        let mut vs_par = 0;
        let purchases = report["purchases"].as_array().unwrap();
        let rests = report["rests"].as_array().unwrap();
        for (index, hole) in holes[..end].iter().enumerate() {
            let score = hole["strokes"].as_i64().unwrap() - hole["par"].as_i64().unwrap();
            assert_eq!(hole["vs_par"], score);
            vs_par += score;
            acorns +=
                hole["acorns_earned"].as_i64().unwrap() - hole["acorns_spent"].as_i64().unwrap();
            for purchase in purchases.iter().filter(|p| p["after_hole"] == index + 1) {
                acorns -= purchase["price"].as_i64().unwrap();
            }
            for rest in rests.iter().filter(|r| r["after_hole"] == index + 1) {
                acorns += rest["acorns"].as_i64().unwrap();
            }
            for event in report["events"].as_array().unwrap().iter()
                .filter(|event| event["after_hole"] == index + 1)
            {
                acorns += event["acorns_gained"].as_i64().unwrap();
            }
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
            .chain(
                report["purchases"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|purchase| purchase["id"].as_str().unwrap()),
            )
            .chain(report["events"].as_array().unwrap().iter()
                .filter_map(|event| event["relic_gained"].as_str()))
            .collect();
        rewards.sort_unstable();
        picks.sort_unstable();
        assert_eq!(rewards, picks);
    }
    assert_eq!(failed["acorns"], 0);
    let final_hole = failed["end"]["hole"].as_u64().unwrap() as usize;
    assert_eq!(failed["holes"][final_hole - 1]["holed"], false);
    assert!(
        completed["items_gained"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
}

#[test]
fn clubhouse_purchases_and_rests_replay_with_the_same_stock_and_scores() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(root.join("out")).unwrap();
    let path = root
        .join("out")
        .join(format!("clubhouse-test-{}.json", std::process::id()));
    let drive = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_golf-driver"))
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let path = path.to_str().unwrap();
    let original = drive(&[
        "runsim", "--seed", "2", "--skill", "casual", "--picks", "relic", "--out", path,
    ]);
    use golf_sim::run::{Run, RunInput, RunPhase, RunReplay};
    let replay: RunReplay = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(replay.version, RunReplay::VERSION);
    assert!(
        replay
            .inputs
            .iter()
            .any(|input| matches!(input, RunInput::Buy { slot: 0 }))
    );
    assert!(replay.inputs.contains(&RunInput::Rest));
    assert_eq!(original, drive(&["runsim", "--replay", path]));
    let report: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(report["purchases"][0]["price"], 3);
    assert!(report["goals_offered"].as_u64().unwrap() > 0);
    assert!(report["goals_met"].as_u64().unwrap() > 0);
    assert!(report["purchases"][0]["id"].is_string());

    let clubs =
        golf_sim::parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
    let content = golf_sim::content::parse_run_content(
        "run.json",
        include_str!("../../../content/run.json"),
        &clubs,
    )
    .unwrap();
    let mut run = Run::new(replay.seed, &clubs, content.clone()).unwrap();
    for input in replay.inputs {
        let left = input == RunInput::Leave;
        let previous = run.index();
        run.apply(input).unwrap();
        let entered_grove = run.index() != previous && run.grove_twist().is_some();
        if left || run.phase() == RunPhase::Clubhouse || entered_grove {
            let position = serde_json::to_vec(&run.position()).unwrap();
            let restored = Run::from_position(
                serde_json::from_slice(&position).unwrap(),
                run.world().rest_state().unwrap(),
                &clubs,
                content.clone(),
            )
            .unwrap();
            assert_eq!(restored.trail_path(), run.trail_path());
            assert_eq!(restored.reachable_nodes(), run.reachable_nodes());
            assert_eq!(restored.world().hole.fingerprint(), run.world().hole.fingerprint());
            assert_eq!(serde_json::to_vec(&restored.position()).unwrap(), position);
            run = restored;
        }
    }
    assert_eq!(run.phase(), RunPhase::Complete);
    assert!(run.grove_twist().is_some());
    std::fs::remove_file(path).unwrap();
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
        let mut events = BTreeMap::<String, BTreeMap<u64, usize>>::new();
        let mut goals = BTreeMap::<String, (usize, usize)>::new();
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
            let offered = run["goals"].as_array().unwrap();
            assert_eq!(run["goals_offered"], offered.len());
            assert_eq!(run["goals_met"], offered.iter().filter(|goal| goal["met"] == true).count());
            for goal in offered {
                assert!(goal["hole"].as_u64().unwrap() > 1);
                let (offers, met) = goals.entry(goal["id"].as_str().unwrap().to_owned()).or_default();
                *offers += 1;
                *met += usize::from(goal["met"].as_bool().unwrap());
            }
            for event in run["events"].as_array().unwrap() {
                let id = event["event"].as_str().unwrap().to_owned();
                let choice = event["choice"].as_u64().unwrap();
                *events.entry(id).or_default().entry(choice).or_default() += 1;
            }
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
        assert_eq!(batch["event_choices"], serde_json::to_value(events).unwrap());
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
        for (id, report) in batch["goal_met_rates"].as_object().unwrap() {
            let (offered, met) = goals.remove(id).unwrap_or_default();
            assert_eq!(report["offered"], offered);
            assert_eq!(report["met"], met);
            if offered == 0 {
                assert!(report["rate"].is_null());
            } else {
                assert!((report["rate"].as_f64().unwrap() - met as f64 / offered as f64).abs() < 1e-12);
            }
        }
        assert!(goals.is_empty());
        let rates = batch["upgrade_pick_rates"].as_object().unwrap();
        assert!(offers.keys().all(|id| rates.contains_key(id)));
        for (id, rate) in rates {
            let picked = picks.get(id).copied().unwrap_or(0);
            let offered = offers.get(id).copied().unwrap_or(0);
            assert_eq!(rate["picked"], picked);
            assert_eq!(rate["offered"], offered);
            let expected = (offered > 0).then(|| picked as f64 / offered as f64);
            // serde_json parses floats without exact round trips, so allow an ulp or two.
            match (rate["rate"].as_f64(), expected) {
                (Some(actual), Some(expected)) => assert!((actual - expected).abs() < 1e-12),
                (actual, expected) => assert_eq!(actual, expected),
            }
        }
    }
}

#[test]
fn meadow_choices_survive_replay_and_snapshots() {
    use golf_app::{App, Content, Input, Key, Play};
    use golf_sim::run::{Run, RunInput, RunPhase, RunReplay, TrailNodeKind};
    use golf_view::run::Screen;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(root.join("out")).unwrap();
    let path = root.join("out").join(format!("meadow-test-{}.json", std::process::id()));
    let path_arg = path.to_str().unwrap();
    let drive = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_golf-driver"))
            .current_dir(&root).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    };
    let clubs = golf_sim::parse_clubs("clubs.json", include_str!("../../../content/clubs.json")).unwrap();
    let content = golf_sim::content::parse_run_content("run.json", include_str!("../../../content/run.json"), &clubs).unwrap();
    let mut effects = std::collections::BTreeSet::new();
    for seed in ["1", "46", "55"] {
        let original = drive(&["runsim", "--seed", seed, "--skill", "casual", "--picks", "random", "--out", path_arg]);
        let replay: RunReplay = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(replay.version, RunReplay::VERSION);
        assert_eq!(original, drive(&["runsim", "--replay", path_arg]));
        let report: Value = serde_json::from_slice(&original).unwrap();
        for event in report["events"].as_array().unwrap() {
            effects.insert(event["effect"].as_str().unwrap().to_owned());
        }

        let mut run = Run::from_replay_start(&replay, &clubs, content.clone()).unwrap();
        let restore = |run: &Run| {
            let position = serde_json::to_vec(&run.position()).unwrap();
            let rest = run.world().rest_state().unwrap();
            let restored = Run::from_position(
                serde_json::from_slice(&position).unwrap(), rest, &clubs, content.clone(),
            ).unwrap();
            assert_eq!(restored.trail(), run.trail());
            assert_eq!(restored.trail_path(), run.trail_path());
            assert_eq!(restored.clubhouse_rest_blocked(), run.clubhouse_rest_blocked());
            assert_eq!(restored.world().hole.fingerprint(), run.world().hole.fingerprint());
            assert_eq!(serde_json::to_vec(&restored.position()).unwrap(), position);
            restored
        };
        let mut app = None;
        for input in replay.inputs {
            let entering_meadow = seed == "1" && matches!(input, RunInput::ChooseNode { .. })
                && matches!(run.trail().unwrap()[run.trail_row() + 1][0].kind, TrailNodeKind::Meadow { .. });
            if entering_meadow {
                let content = Content { holes: Vec::new(), clubs: clubs.clone(), run: Some(content.clone()) };
                let mut player = App::with_play(content, Play::Run(Box::new(restore(&run))));
                player.show_run(Screen::Route);
                player.input(Input::KeyDown { key: Key::Digit1 });
                assert_eq!(player.run_screen(), Some(Screen::Meadow));
                app = Some(player);
            }
            let replaying_choice = matches!(input, RunInput::ChooseEvent { .. });
            run.apply(input).unwrap();
            if replaying_choice && let Some(mut player) = app.take() {
                let (x, y) = player.named_target("card1").unwrap();
                player.input(Input::PointerDown { id: 1, x, y });
                player.input(Input::PointerUp { id: 1, x, y });
                assert_eq!(player.run_screen(), Some(Screen::Route));
                assert_eq!(player.run().unwrap().replay(), run.replay());
                assert_eq!(player.run().unwrap().trail(), run.trail());
            }
            if replaying_choice || matches!(run.phase(), RunPhase::Meadow | RunPhase::Clubhouse) {
                run = restore(&run);
            }
        }
        assert_eq!(run.phase(), RunPhase::Complete);
    }
    for effect in ["soggy_next_hole", "reroll_modifiers", "skip_next_rest", "picnic", "trade_item_for_relic"] {
        assert!(effects.contains(effect), "missing recorded effect {effect}");
    }
    std::fs::remove_file(path).unwrap();
}
