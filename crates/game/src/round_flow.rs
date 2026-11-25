use golf_sim::{DT, Round, RoundInput};
use golf_view::round::{self, Screen, Ui};
use golf_view::sfx::UiTransition;
use macroquad::prelude::*;

use crate::{Content, Game, Gesture, Ptr, SEED, records::Records};

pub(crate) const HOLED_SECS: f32 = 2.0;

impl Content {
    pub(crate) fn round(&self) -> Round {
        Round::new(
            self.holes.iter().map(|(_, hole)| hole.clone()).collect(),
            self.clubs.clone(),
            SEED,
        )
        .expect("content loader requires at least one hole")
    }
}

impl Game {
    pub(crate) fn reset_round(&mut self, screen: Screen) {
        self.run = None;
        self.run_screen = None;
        self.round = self.content.round();
        self.reset_hole();
        self.show(screen);
    }

    pub(crate) fn show(&mut self, screen: Screen) {
        self.round_screen = Some(screen);
        self.score_page = 0;
        self.gesture = Gesture::Idle;
        self.holed_left = HOLED_SECS;
        match screen {
            Screen::Scorecard => self.audio.emit(&[], &[UiTransition::ScorecardPage]),
            Screen::Summary => self.audio.emit(&[], &[UiTransition::SummaryShown]),
            _ => {}
        }
    }

    pub(crate) fn round_ui<'a>(
        round: &'a Round,
        records: &'a Records,
        screen: Screen,
        page: usize,
        muted: bool,
    ) -> Ui<'a> {
        Ui {
            screen,
            index: round.index(),
            scores: round.scores().into(),
            total: round.total(),
            best_round: records.best_round,
            best_holes: records.best_holes.as_slice().into(),
            page,
            muted,
        }
    }

    /// Layout controls all menu hit targets. Consume an input once, even if a
    /// keyboard press and a pointer event arrive in the same frame.
    pub(crate) fn update_round_screen(&mut self, screen: Screen, dt: f32) {
        let ui = Self::round_ui(
            &self.round,
            &self.records,
            screen,
            self.score_page,
            self.audio.muted(),
        );
        let layout = round::layout(self.display.ui.w, self.display.ui.h, &ui);
        self.score_page = layout.page;
        let pointer = self
            .pointer_events()
            .into_iter()
            .find_map(|event| match event {
                Ptr::Down(p) => Some(self.display.ui.native(p.x, p.y)),
                _ => None,
            });
        let hit = |r: golf_view::hud::Rect| pointer.is_some_and(|(x, y)| r.contains(x, y));
        if hit(layout.sound) && !is_key_pressed(KeyCode::M) {
            self.audio.toggle_mute();
        }
        if layout.play_run.is_some_and(hit) || (screen == Screen::Title && is_key_pressed(KeyCode::G)) {
            self.start_run();
            return;
        }
        if screen == Screen::Holed {
            self.holed_left -= dt;
            self.acc += dt;
            while self.acc >= DT {
                let events = self.round.step(None);
                self.scene.on_step(self.round.world(), &events);
                self.acc -= DT;
            }
        }
        let pressed =
            is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Space) || hit(layout.action);
        if pressed || (screen == Screen::Holed && self.holed_left <= 0.0) {
            if pressed {
                self.audio.emit(&[], &[UiTransition::RoundAction]);
            }
            match screen {
                Screen::Title => self.show(Screen::Intro),
                Screen::Intro => {
                    self.round_screen = None;
                    self.gesture = Gesture::Idle;
                }
                Screen::Holed => self.show(if self.round.is_complete() {
                    Screen::Summary
                } else {
                    Screen::Scorecard
                }),
                Screen::Scorecard => {
                    let previous = self.round.index();
                    self.round.step(Some(RoundInput::Advance));
                    if self.round.index() != previous {
                        self.reset_hole();
                        self.show(Screen::Intro);
                    }
                }
                Screen::Summary => self.reset_round(Screen::Title),
            }
        } else if layout
            .previous
            .is_some_and(|r| hit(r) || is_key_pressed(KeyCode::Left))
        {
            self.score_page -= 1;
            self.audio.emit(&[], &[UiTransition::ScorecardPage]);
        } else if layout
            .next
            .is_some_and(|r| hit(r) || is_key_pressed(KeyCode::Right))
        {
            self.score_page += 1;
            self.audio.emit(&[], &[UiTransition::ScorecardPage]);
        }
    }

    pub(crate) fn finish_hole(&mut self, strokes: u32) {
        self.records.finish_hole(&self.round, strokes);
        if self.round.is_complete() {
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = self.save_round_replay() {
                eprintln!("round replay could not be saved: {e}");
            }
        }
        self.show(Screen::Holed);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_round_replay(&self) -> std::io::Result<()> {
        use golf_sim::RoundReplay;

        let replay = RoundReplay {
            version: RoundReplay::VERSION,
            holes: self
                .content
                .holes
                .iter()
                .map(|(file, _)| format!("content/holes/{file}"))
                .collect(),
            seed: self.round.world().seed,
            inputs: self.round.inputs().to_vec(),
        };
        let dir = crate::disk::root().join("replays");
        std::fs::create_dir_all(&dir)?;
        let contents = serde_json::to_vec_pretty(&replay)?;
        let temp = dir.join(format!(".latest-round-{}.tmp", std::process::id()));
        std::fs::write(&temp, contents)?;
        std::fs::rename(temp, dir.join("latest-round.json"))
    }
}
