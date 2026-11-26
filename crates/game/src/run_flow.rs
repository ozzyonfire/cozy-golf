use golf_sim::content::{ItemEffect, Reward};
use golf_sim::run::{Run, RunInput, RunPhase};
use golf_sim::{Event, Round, RoundInput, World};
use golf_view::{
    round,
    run::{self, Screen},
    sfx::UiTransition,
};
use macroquad::prelude::*;

use crate::{Game, Gesture, Ptr};

impl Game {
    pub(crate) fn active_world<'a>(round: &'a Round, run: Option<&'a Run>) -> &'a World {
        run.map_or_else(|| round.world(), Run::world)
    }

    pub(crate) fn world(&self) -> &World {
        Self::active_world(&self.round, self.run.as_ref())
    }

    pub(crate) fn step_play(&mut self, input: Option<RoundInput>) -> Vec<Event> {
        let events = if let Some(run) = &mut self.run {
            run.step(input.map(|input| match input {
                RoundInput::Swing(swing) => RunInput::Swing(swing),
                RoundInput::DeclareUnplayable => RunInput::DeclareUnplayable,
                RoundInput::Relief(choice) => RunInput::Relief(choice),
                RoundInput::Advance => RunInput::Advance,
            }))
        } else {
            self.round.step(input)
        };
        let world = Self::active_world(&self.round, self.run.as_ref());
        self.scene.on_step(world, &events);
        events
    }

    pub(crate) fn press_pouch(&mut self, slot: usize) {
        let Some(run) = self.run.as_mut() else { return };
        let Some(card) = run.pouch().nth(slot) else {
            return;
        };
        let Reward::Item { effect } = card.reward else {
            return;
        };
        if self.pouch_focus != Some(slot) || run.world().can_use_item(effect).is_err() {
            self.pouch_focus = Some(slot);
            return;
        }
        if let Err(reason) = run.apply(RunInput::UseItem { slot }) {
            self.toast(reason);
            return;
        }
        self.pouch_focus = None;
        self.preview = None;
        self.audio.emit(&[], &[UiTransition::RoundAction]);
        if effect == ItemEffect::Mulligan {
            self.scene.rig.recenter();
            self.reset_target();
            self.toast("Shot undone");
        } else if self.selection.is_auto() {
            self.selection
                .reset(run.world(), self.target, self.spin, self.shot_type);
        }
    }

    pub(crate) fn start_run(&mut self) {
        let seed = (macroquad::miniquad::date::now() * 1_000_000.0) as u64;
        match Run::new(seed, &self.content.clubs, self.content.run.clone()) {
            Ok(run) => {
                self.run = Some(run);
                self.round_screen = None;
                self.run_screen = Some(Screen::Start);
                self.reset_hole();
                self.audio.emit(&[], &[UiTransition::RoundAction]);
            }
            Err(diags) => {
                for diag in diags {
                    eprintln!("{diag}");
                }
            }
        }
    }

    /// Enter the next menu once the sim has posted the score or spent the budget.
    pub(crate) fn follow_run_phase(&mut self) -> bool {
        let Some(run) = &self.run else { return false };
        let screen = match run.phase() {
            RunPhase::Offer => Screen::Offer,
            RunPhase::AcornsSpent | RunPhase::Complete => {
                self.audio.emit(&[], &[UiTransition::SummaryShown]);
                #[cfg(not(target_arch = "wasm32"))]
                if let Err(e) = save_run_replay(run) {
                    eprintln!("run replay could not be saved: {e}");
                }
                Screen::End
            }
            _ => return false,
        };
        self.gesture = Gesture::Idle;
        self.run_screen = Some(screen);
        true
    }

    pub(crate) fn update_run_screen(&mut self, screen: Screen) {
        let ui = self.display.ui;
        let route_count = self.run.as_ref().map_or(0, |run| run.routes().len());
        let layout = run::layout(ui.w, ui.h, screen, route_count);
        let pointer = self
            .pointer_events()
            .into_iter()
            .find_map(|event| match event {
                Ptr::Down(p) => Some(ui.native(p.x, p.y)),
                _ => None,
            });
        let hit = |r: golf_view::hud::Rect| pointer.is_some_and(|(x, y)| r.contains(x, y));
        let action = || {
            is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space) || hit(layout.action)
        };
        match screen {
            Screen::Start | Screen::Intro if action() => self.run_screen = None,
            Screen::End if action() => self.reset_round(round::Screen::Title),
            Screen::Offer | Screen::Route => {
                let keys = [KeyCode::Key1, KeyCode::Key2, KeyCode::Key3];
                let count = if screen == Screen::Route {
                    route_count
                } else {
                    keys.len()
                };
                let Some(index) = layout
                    .offers
                    .into_iter()
                    .zip(keys)
                    .take(count)
                    .position(|(r, key)| hit(r) || is_key_pressed(key))
                else {
                    return;
                };
                if let Some(run) = &mut self.run {
                    let input = if screen == Screen::Offer {
                        RunInput::Choose { index }
                    } else {
                        RunInput::ChooseRoute { index }
                    };
                    if let Err(e) = run.apply(input) {
                        eprintln!("run choice rejected: {e}");
                        return;
                    }
                    self.run_screen = if screen == Screen::Offer {
                        Some(Screen::Route)
                    } else {
                        self.reset_hole();
                        Some(Screen::Intro)
                    };
                }
            }
            _ => return,
        }
        self.audio.emit(&[], &[UiTransition::RoundAction]);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_run_replay(run: &Run) -> std::io::Result<()> {
    let dir = crate::disk::root().join("replays");
    std::fs::create_dir_all(&dir)?;
    let temp = dir.join(format!(".latest-run-{}.tmp", std::process::id()));
    std::fs::write(&temp, serde_json::to_vec_pretty(&run.replay())?)?;
    std::fs::rename(temp, dir.join("latest-run.json"))
}
