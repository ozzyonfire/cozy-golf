//! Versioned, file-independent save states. Hosts supply content and serialize
//! the snapshot. Terrain and preview caches are rebuilt on load.

use golf_sim::aim::{ClubSelection, Target};
use golf_sim::content::{Reward, Upgrade};
use golf_sim::round::RoundPosition;
use golf_sim::run::{Run, RunPosition};
use golf_sim::world::RestState;
use golf_sim::stamps::StampBook;
use golf_sim::{RoundInput, ShotType, Spin, V3, World};
use golf_view::camera::Rig;
use golf_view::fx::{Fx, RunFx};
use serde::{Deserialize, Serialize};

use crate::{App, Bests, Content, DailyDate, DailyResult, DailyRun, Play, Request, RoundScreen, RunScreen, ScoreStage, Viewport};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    pub source: StateSource,
    world: RestState,
    club: String,
    auto_club: bool,
    target: Target,
    spin: Spin,
    shot_type: ShotType,
    // The open panel itself is represented by the world's relief phase.
    relief_distance: f32,
    pouch_focus: Option<usize>,
    toast: Option<(String, f32)>,
    round_screen: Option<RoundScreen>,
    run_screen: Option<RunScreen>,
    score_page: usize,
    holed_left: f32,
    tick_remainder: f32,
    pending: Option<RoundInput>,
    bests: Bests,
    #[serde(default, skip_serializing_if = "StampBook::is_empty")]
    stamp_book: StampBook,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    today: Option<DailyDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    daily_run: Option<DailyRun>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    daily_bests: std::collections::BTreeMap<DailyDate, DailyResult>,
    run_seed: u64,
    viewport: Viewport,
    touch: bool,
    muted: bool,
    zoom: i32,
    putt_zoom: Option<i32>,
    rig: Rig,
    fx: Fx,
    #[serde(default, skip_serializing_if = "RunFx::is_snapshot_empty")]
    run_fx: RunFx,
    staged_hud: bool,
    staged_power: Option<f32>,
    staged_pouch: Option<Vec<Upgrade>>,
    staged_scores: Option<ScoreStage>,
    staged_zoom: Option<i32>,
    wind_override: Option<V3>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateSource {
    Hole {
        path: String,
        pouch: Vec<Upgrade>,
    },
    Round {
        files: Vec<String>,
        position: RoundPosition,
    },
    Run {
        position: Box<RunPosition>,
    },
}

impl State {
    pub const VERSION: u32 = 1;
}

impl App {
    /// Snapshot the current lie, including any pending relief decision.
    pub fn snapshot(&self) -> Result<State, String> {
        let world = self.world().rest_state()?;
        let source = match &self.play {
            Play::Hole { pouch, .. } => StateSource::Hole {
                path: self
                    .content
                    .holes
                    .first()
                    .ok_or("state requires a hole content path")?
                    .0
                    .clone(),
                pouch: pouch.clone(),
            },
            Play::Round(round) => StateSource::Round {
                files: self
                    .content
                    .holes
                    .iter()
                    .map(|(file, _)| file.clone())
                    .collect(),
                position: round.position(),
            },
            Play::Run(run) => StateSource::Run {
                position: Box::new(run.position()),
            },
        };
        Ok(State {
            version: State::VERSION,
            source,
            world,
            club: self.club().id.clone(),
            auto_club: self.selection.is_auto(),
            target: self.target,
            spin: self.spin,
            shot_type: self.shot_type,
            relief_distance: self.relief_distance,
            pouch_focus: self.pouch_focus,
            toast: self.toast.clone(),
            round_screen: self.round_screen,
            run_screen: self.run_screen,
            score_page: self.score_page,
            holed_left: self.holed_left,
            tick_remainder: self.acc,
            pending: self.pending.clone(),
            bests: self.bests.clone(),
            stamp_book: self.stamp_book.clone(),
            today: self.today,
            daily_run: self.daily_run.clone(),
            daily_bests: self.daily_bests.clone(),
            run_seed: self.run_seed,
            viewport: self.viewport,
            touch: self.touch_mode,
            muted: self.muted,
            zoom: self.zoom,
            putt_zoom: self.putt_zoom,
            rig: self.scene.rig.clone(),
            fx: self.scene.fx.clone(),
            run_fx: self.run_fx.clone(),
            staged_hud: self.stage.hud,
            staged_power: self.stage.power,
            staged_pouch: self.stage.pouch.clone(),
            staged_scores: self.stage.scores.clone(),
            staged_zoom: self.stage.zoom,
            wind_override: self.stage.wind,
        })
    }

    pub fn from_state(state: State, mut content: Content) -> Result<Self, String> {
        if state.version != State::VERSION {
            return Err(format!("unsupported state version {}", state.version));
        }
        if content.clubs.is_empty() {
            return Err("state requires at least one club".into());
        }
        if !(1..=8192).contains(&state.viewport.w)
            || !(1..=8192).contains(&state.viewport.h)
            || state.viewport.dpi.is_some_and(|dpi| dpi <= 0.0)
        {
            return Err("invalid state viewport".into());
        }
        let play = match state.source {
            StateSource::Hole { path, pouch } => {
                let index = content
                    .holes
                    .iter()
                    .position(|(file, _)| *file == path)
                    .ok_or_else(|| format!("missing hole content '{path}'"))?;
                let file = content.holes.swap_remove(index);
                let hole = file.1.clone();
                content.holes = vec![file];
                if pouch
                    .iter()
                    .any(|card| !matches!(card.reward, Reward::Item { .. }))
                {
                    return Err("invalid item in state pouch".into());
                }
                let mut world = World::new(hole, content.clubs.clone(), state.world.seed);
                world.restore_rest(state.world)?;
                Play::Hole {
                    world: Box::new(world),
                    pouch,
                }
            }
            StateSource::Round { files, position } => {
                if !files.iter().eq(content.holes.iter().map(|(file, _)| file)) {
                    return Err("state hole files do not match the supplied course".into());
                }
                let hole = content
                    .holes
                    .get(position.index)
                    .ok_or("invalid round hole index")?
                    .1
                    .clone();
                let mut world = World::new(hole, content.clubs.clone(), state.world.seed);
                world.restore_rest(state.world)?;
                let mut round = content.round();
                round.restore_position(position, world)?;
                Play::Round(round)
            }
            StateSource::Run { position } => Play::Run(Box::new(Run::from_position(
                *position,
                state.world,
                &content.clubs,
                content
                    .run
                    .clone()
                    .ok_or("state requires Acorn Trail content")?,
            )?)),
        };
        if state.run_screen.is_some() && !matches!(play, Play::Run(_)) {
            return Err("run screen requires an Acorn Trail state".into());
        }
        let mut app = App::with_play(content, play);
        let index = app
            .world()
            .clubs
            .iter()
            .position(|club| club.id == state.club)
            .ok_or_else(|| format!("unknown selected club '{}'", state.club))?;
        app.selection = ClubSelection::with_index(index, state.auto_club);
        app.target = state.target;
        app.spin = state.spin;
        app.shot_type = state.shot_type;
        app.relief_distance = state.relief_distance;
        app.pouch_focus = state.pouch_focus;
        app.toast = state.toast;
        app.run_fx = state.run_fx;
        app.round_screen = state.round_screen;
        app.run_screen = state.run_screen;
        app.score_page = state.score_page;
        app.holed_left = state.holed_left;
        app.acc = state.tick_remainder;
        app.pending = state.pending;
        app.bests = state.bests;
        app.stamp_book = state.stamp_book;
        app.bests.holes.resize(app.content.holes.len(), None);
        app.today = state.today;
        app.daily_run = state.daily_run;
        app.daily_bests = state.daily_bests;
        app.run_seed = state.run_seed;
        app.viewport = state.viewport;
        app.touch_mode = state.touch;
        app.muted = state.muted;
        app.zoom = state.zoom;
        app.putt_zoom = state.putt_zoom;
        app.stage.hud = state.staged_hud;
        app.stage.power = state.staged_power;
        app.stage.pouch = state.staged_pouch;
        app.stage.scores = state.staged_scores;
        app.stage.zoom = state.staged_zoom;
        app.stage.wind = state.wind_override;
        app.fit();
        app.scene.rig = state.rig;
        app.scene.fx = state.fx;
        Ok(app)
    }

    /// The host can resume numbering from files already on disk.
    pub fn set_state_number(&mut self, number: u64) {
        self.state_number = number;
    }

    pub(crate) fn request_state(&mut self) {
        match self.snapshot() {
            Ok(state) => {
                self.state_number = self.state_number.saturating_add(1);
                let path = format!("out/state-{}.json", self.state_number);
                self.requests.push(Request::SaveState {
                    path,
                    state: Box::new(state),
                });
            }
            Err(reason) => self.requests.push(Request::Log(reason)),
        }
    }
}
