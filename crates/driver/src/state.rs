//! Filesystem side of app snapshots.

use std::path::Path;

use golf_app::{App, Content, State, StateSource};

use super::{Args, load_clubs, load_hole, play, read, run};

pub fn load(args: &Args) -> Result<Option<App>, String> {
    let Some(path) = args.get("state") else {
        return Ok(None);
    };
    if args.get("hole").is_some() || args.get("replay").is_some() {
        return Err("--state already identifies the hole or run; omit --hole and --replay".into());
    }

    let app = (|| {
        let text = read(Path::new(path))?;
        // Check the version before expecting the current schema.
        #[derive(serde::Deserialize)]
        struct Header {
            version: u32,
        }
        let header: Header = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if header.version != State::VERSION {
            return Err(format!("unsupported state version {}", header.version));
        }
        let state: State = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let clubs = load_clubs(args)?;
        let content = match &state.source {
            StateSource::Hole { path, .. } => Content {
                holes: vec![(path.clone(), load_hole(path)?)],
                clubs,
                run: None,
            },
            StateSource::Round { files, .. } => {
                let root = Path::new(args.get("content").unwrap_or("content")).join("holes");
                let holes = files
                    .iter()
                    .map(|file| {
                        load_hole(&root.join(file).to_string_lossy())
                            .map(|hole| (file.clone(), hole))
                    })
                    .collect::<Result<_, _>>()?;
                let rules = run::load_content(args, &clubs)?;
                Content {
                    holes,
                    clubs,
                    run: Some(rules),
                }
            }
            StateSource::Run { .. } => {
                let rules = run::load_content(args, &clubs)?;
                Content {
                    holes: play::load_holes(args)?,
                    clubs,
                    run: Some(rules),
                }
            }
        };
        App::from_state(state, content)
    })()
    .map_err(|e| format!("--state {path}: {e}"))?;
    Ok(Some(app))
}

pub fn dump(app: &App, args: &Args) -> Result<(), String> {
    let Some(path) = args.get("dump-state") else {
        return Ok(());
    };
    let write = || {
        let state = app.snapshot()?;
        let json = serde_json::to_vec_pretty(&state).map_err(|e| e.to_string())?;
        if let Some(dir) = Path::new(path).parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, json).map_err(|e| e.to_string())
    };
    write().map_err(|e| format!("--dump-state {path}: {e}"))
}

pub fn stage_screen(app: &mut App, name: &str) -> Result<(), String> {
    use golf_view::round::Screen as Round;
    use golf_view::run::Screen as Run;

    app.close_menus();
    let round = match name {
        "title" => Round::Title,
        "stamps" => Round::Stamps,
        "intro" => Round::Intro,
        "holed" => Round::Holed,
        "scorecard" => Round::Scorecard,
        "summary" => Round::Summary,
        name => {
            let screen = match name {
                "runstart" => Some(Run::Start),
                "offer" => Some(Run::Offer),
                "route" | "map" => Some(Run::Route),
                "clubhouse" => Some(Run::Clubhouse),
                "meadow" => Some(Run::Meadow),
                "caddie" => Some(Run::Caddie),
                "runintro" => Some(Run::Intro),
                "runend" => Some(Run::End),
                "runstatus" => None,
                _ => return Err(format!("--screen: unknown screen '{name}'")),
            };
            if app.run().is_none() {
                return Err(format!("--screen {name}: requires an Acorn Trail snapshot"));
            }
            if let Some(screen) = screen {
                app.show_run(screen);
            }
            return Ok(());
        }
    };
    app.show(round);
    Ok(())
}
