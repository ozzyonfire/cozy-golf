//! Staging: put the app straight into a state a player could reach, so the
//! driver can screenshot it without playing up to it. Everything here sets
//! the same fields that input sets; nothing draws differently.

use golf_sim::aim::{ClubSelection, Target};
use golf_sim::content::Upgrade;
use golf_sim::meter::{Meter, Stage as MeterStage};
use golf_sim::{HoleScore, RoundInput, ShotType, Spin, Swing, V3};

use crate::{App, Play, TOAST_SECS};

/// Presentation overrides that only the driver sets.
pub(crate) struct Stage {
    pub hud: bool,
    /// Preview this power instead of solving the target's power.
    pub power: Option<f32>,
    /// Show these items in the pouch instead of the play's own.
    pub pouch: Option<Vec<Upgrade>>,
    pub scores: Option<ScoreStage>,
    /// A fixed course zoom, also used on the green.
    pub zoom: Option<i32>,
    pub wind: Option<V3>,
}

impl Default for Stage {
    fn default() -> Self {
        Stage { hud: true, power: None, pouch: None, scores: None, zoom: None, wind: None }
    }
}

/// Sample scores for the round menus.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScoreStage {
    pub index: usize,
    pub scores: Vec<HoleScore>,
    pub best_holes: Vec<Option<u32>>,
    pub best_round: Option<u64>,
}

/// A shot set up as the player would: club (None = AUTO), aim, spin and type.
#[derive(Clone, Debug)]
pub struct StagedShot {
    pub club: Option<String>,
    pub aim_deg: f32,
    /// Target distance; None aims as far as the cup.
    pub distance: Option<f32>,
    /// Preview this power instead of the power that reaches the target.
    pub power: Option<f32>,
    pub spin: Spin,
    pub shot_type: ShotType,
}

impl App {
    pub fn stage_wind(&mut self, wind: V3) {
        self.override_wind(wind);
        self.reset_target();
    }

    pub fn override_wind(&mut self, wind: V3) {
        self.stage.wind = Some(wind);
        self.apply_wind_override();
    }

    pub(crate) fn apply_wind_override(&mut self) {
        if let Some(wind) = self.stage.wind {
            match &mut self.play {
                Play::Hole { world, .. } => world.wind = wind,
                Play::Round(round) => round.set_wind(wind),
                Play::Run(run) => run.set_wind(wind),
            }
        }
    }

    /// Put the camera where it comes to rest instead of partway through
    /// easing there, so a staged screenshot shows the settled framing.
    pub fn stage_camera_settled(&mut self) {
        if !self.scene.rig.manual {
            let world = crate::world_of(&self.play);
            self.scene.rig.snap(world);
        }
    }

    pub fn stage_hud(&mut self, visible: bool) {
        self.stage.hud = visible;
    }

    pub fn stage_touch(&mut self, touch: bool) {
        self.touch_mode = touch;
    }

    pub fn stage_toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), TOAST_SECS));
    }

    pub fn stage_zoom(&mut self, zoom: Option<i32>) {
        self.stage.zoom = zoom;
        self.fit();
    }

    pub fn stage_pouch(&mut self, cards: Option<Vec<Upgrade>>) {
        self.stage.pouch = cards;
    }

    pub fn stage_items(&mut self, cards: Vec<Upgrade>) {
        if let Play::Hole { pouch, .. } = &mut self.play {
            *pouch = cards;
        } else {
            self.stage_pouch(Some(cards));
        }
    }

    pub fn stage_pouch_focus(&mut self, slot: Option<usize>) {
        self.pouch_focus = slot;
    }

    pub fn stage_relief_distance(&mut self, distance: f32) {
        self.relief_distance = distance;
    }

    pub fn stage_scores(&mut self, scores: ScoreStage) {
        self.stage.scores = Some(scores);
    }

    pub fn stage_page(&mut self, page: usize) {
        self.score_page = page;
    }

    /// Put the ball at a world position on a single-hole stage.
    pub fn stage_ball(&mut self, x: f32, y: f32) -> Result<(), String> {
        let Play::Hole { world, .. } = &mut self.play else {
            return Err("the ball can only be placed on a single hole".into());
        };
        if world.hole.surface_at(x, y).params().hazard {
            return Err("choose a playable position inside the hole".into());
        }
        world.ball.pos = world.hole.on_ground(x, y);
        world.last_rest = world.ball.pos;
        self.reset_target();
        Ok(())
    }

    /// Set up the next shot. An unknown club id is an error.
    pub fn stage_shot(&mut self, shot: &StagedShot) -> Result<(), String> {
        let world = self.world();
        let target = Target {
            aim_deg: shot.aim_deg,
            distance: shot.distance.unwrap_or_else(|| Target::cup(world).distance),
        };
        let mut selection = ClubSelection::default();
        match &shot.club {
            Some(id) => {
                let index = world.clubs.iter().position(|c| &c.id == id)
                    .ok_or_else(|| format!("unknown club '{id}'"))?;
                selection.override_with(index);
            }
            None => selection.reset(world, target, shot.spin, shot.shot_type),
        }
        self.selection = selection;
        self.target = target;
        self.spin = shot.spin;
        self.shot_type = shot.shot_type.for_loft(self.club().launch_deg);
        self.stage.power = shot.power;
        Ok(())
    }

    /// Set up `swing` as the next shot and queue it for the next tick.
    pub fn stage_swing(&mut self, swing: &Swing, automatic: bool) -> Result<(), String> {
        self.stage_shot(&StagedShot {
            club: (!automatic).then(|| swing.club.clone()),
            aim_deg: swing.aim_deg,
            distance: None,
            power: None,
            spin: swing.spin,
            shot_type: swing.shot_type,
        })?;
        self.submit(RoundInput::Swing(swing.clone()));
        Ok(())
    }

    /// Show the swing meter mid-swing. `power` locks it; `putt` forces the
    /// two-tap putting meter (default: putter selected).
    pub fn stage_meter(&mut self, cursor: f32, power: Option<f32>, putt: Option<bool>) {
        let club = self.club();
        let meter = if putt.unwrap_or(club.launch_deg == 0.0) {
            Meter::putt()
        } else {
            Meter::start_with(self.world().stance(club.launch_deg, self.target.aim_deg, self.shot_type).lie.window)
        };
        let stage = power.map_or(MeterStage::Rising, |power| MeterStage::Locked { power });
        self.meter = Some(Meter { cursor, stage, ..meter });
    }
}
