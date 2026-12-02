//! Round and run menus: what a tap or key does on each screen, and when the
//! game moves between them.

use std::borrow::Cow;

use golf_sim::run::{Run, RunInput, RunPhase};
use golf_sim::{RoundInput, RoundReplay, RoundTotal};
use golf_view::round::{self, Screen as RoundScreen};
use golf_view::run::{self, Screen as RunScreen};
use golf_view::sfx::UiTransition;

use crate::{App, DailyDate, DailyResult, DailyRun, DT, Gesture, HOLED_SECS, Key, Play, Request};

/// A menu press, from a tap or a key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuPress {
    Sound,
    PlayRun,
    PlayDaily,
    Stamps,
    Action,
    Rest,
    Previous,
    Next,
    Back,
    /// A numbered offer or route choice (zero-based).
    Card(usize),
}

impl App {
    pub(crate) fn reset_round(&mut self, screen: RoundScreen) {
        self.daily_run = None;
        self.run_fx = Default::default();
        self.play = Play::Round(self.content.round());
        self.run_screen = None;
        self.reset_hole();
        self.show(screen);
    }

    /// Open a round screen.
    pub fn show(&mut self, screen: RoundScreen) {
        self.round_screen = Some(screen);
        self.score_page = 0;
        self.gesture = Gesture::Idle;
        self.holed_left = HOLED_SECS;
        match screen {
            RoundScreen::Scorecard => self.emit(&[], &[UiTransition::ScorecardPage]),
            RoundScreen::Summary => self.emit(&[], &[UiTransition::SummaryShown]),
            _ => {}
        }
    }

    /// The round menu's data, owned so it can be drawn while the scene is borrowed.
    pub fn round_ui(&self, screen: RoundScreen) -> round::Ui<'static> {
        let (index, scores, best_holes, best_round) = match (&self.stage.scores, &self.play) {
            (Some(s), _) => (s.index, s.scores.clone(), s.best_holes.clone(), s.best_round),
            (None, Play::Round(r)) => (r.index(), r.scores().to_vec(), self.bests.holes.clone(), self.bests.round),
            (None, Play::Run(r)) => (r.index(), r.scores().to_vec(), Vec::new(), None),
            (None, Play::Hole { .. }) => (0, Vec::new(), Vec::new(), None),
        };
        round::Ui {
            screen,
            index,
            total: RoundTotal::from_scores(&scores),
            scores: Cow::Owned(scores),
            best_round,
            best_holes: Cow::Owned(best_holes),
            page: self.score_page,
            muted: self.muted,
            daily_date: self.today.filter(|_| screen == RoundScreen::Title).map(|date| date.to_string()),
        }
    }

    pub(crate) fn round_layout(&self, screen: RoundScreen) -> round::Layout {
        round::layout(self.display.ui.w, self.display.ui.h, &self.round_ui(screen))
    }

    pub(crate) fn run_layout(&self, screen: RunScreen) -> run::Layout {
        let (w, h) = (self.display.ui.w, self.display.ui.h);
        match self.run() {
            Some(run) => run::layout_for_run(w, h, screen, run, self.daily_end(run, screen).as_ref()),
            None => run::layout(w, h, screen, 0),
        }
    }

    pub(crate) fn daily_end(&self, run: &Run, screen: RunScreen) -> Option<run::DailyEnd> {
        (screen == RunScreen::End).then_some(())?;
        let daily = self.daily_run.as_ref()?;
        let best = self.daily_bests.get(&daily.date)?;
        Some(run::DailyEnd {
            label: if self.today == Some(daily.date) { "TODAY'S BEST" } else { "DAILY BEST" },
            result: format!("HOLE {}  {} VS PAR  {} ACORNS",
                best.holes_reached, round::par_label(best.vs_par), best.acorns),
            new_stamps: run.new_stamps().filter(|stamp| !daily.starting_stamps.earned.contains(stamp)).collect(),
        })
    }

    /// A pointer press (UI native px) on a round screen.
    pub(crate) fn round_tap(&mut self, screen: RoundScreen, x: f32, y: f32) {
        if screen == RoundScreen::Stamps {
            if golf_view::stamps::back_button(self.display.ui.w, self.display.ui.h).contains(x, y) {
                self.round_press(screen, MenuPress::Action);
            }
            return;
        }
        let layout = self.round_layout(screen);
        self.score_page = layout.page;
        let hit = |r: golf_view::hud::Rect| r.contains(x, y);
        let press = if hit(layout.sound) {
            MenuPress::Sound
        } else if layout.play_run.is_some_and(hit) {
            MenuPress::PlayRun
        } else if layout.daily.is_some_and(hit) {
            MenuPress::PlayDaily
        } else if layout.stamps.is_some_and(hit) {
            MenuPress::Stamps
        } else if hit(layout.action) {
            MenuPress::Action
        } else if layout.previous.is_some_and(hit) {
            MenuPress::Previous
        } else if layout.next.is_some_and(hit) {
            MenuPress::Next
        } else {
            return;
        };
        self.round_press(screen, press);
    }

    pub(crate) fn round_key(&mut self, screen: RoundScreen, key: Key) {
        let layout = self.round_layout(screen);
        self.score_page = layout.page;
        let press = match key {
            Key::D if layout.daily.is_some() => MenuPress::PlayDaily,
            Key::G if screen == RoundScreen::Title => MenuPress::PlayRun,
            Key::B if screen == RoundScreen::Title => MenuPress::Stamps,
            Key::B | Key::Escape if screen == RoundScreen::Stamps => MenuPress::Action,
            Key::Enter | Key::Space => MenuPress::Action,
            Key::Left if layout.previous.is_some() => MenuPress::Previous,
            Key::Right if layout.next.is_some() => MenuPress::Next,
            _ => return,
        };
        self.round_press(screen, press);
    }

    fn round_press(&mut self, screen: RoundScreen, press: MenuPress) {
        match press {
            MenuPress::Sound => self.toggle_mute(),
            MenuPress::PlayRun => self.start_run(None),
            MenuPress::PlayDaily => {
                if let Some(date) = self.today {
                    self.start_run(Some(date));
                }
            }
            MenuPress::Stamps => {
                self.emit(&[], &[UiTransition::RoundAction]);
                self.show(RoundScreen::Stamps);
            }
            MenuPress::Action => {
                self.emit(&[], &[UiTransition::RoundAction]);
                self.round_action(screen);
            }
            MenuPress::Previous => {
                self.score_page = self.score_page.saturating_sub(1);
                self.emit(&[], &[UiTransition::ScorecardPage]);
            }
            MenuPress::Next => {
                self.score_page += 1;
                self.emit(&[], &[UiTransition::ScorecardPage]);
            }
            MenuPress::Card(_) | MenuPress::Rest | MenuPress::Back => {}
        }
    }

    fn round_action(&mut self, screen: RoundScreen) {
        match screen {
            RoundScreen::Title => self.show(RoundScreen::Intro),
            RoundScreen::Stamps => self.show(RoundScreen::Title),
            RoundScreen::Intro => {
                self.round_screen = None;
                self.gesture = Gesture::Idle;
            }
            RoundScreen::Holed => {
                let complete = self.round().is_some_and(golf_sim::Round::is_complete);
                self.show(if complete { RoundScreen::Summary } else { RoundScreen::Scorecard });
            }
            RoundScreen::Scorecard => {
                self.advance_hole();
            }
            RoundScreen::Summary => self.reset_round(RoundScreen::Title),
        }
    }

    /// Move a scored round to its next hole and show the intro card.
    pub fn advance_hole(&mut self) -> bool {
        let Play::Round(round) = &mut self.play else { return false };
        let previous = round.index();
        round.step(Some(RoundInput::Advance));
        if round.index() == previous {
            return false;
        }
        self.reset_hole();
        self.show(RoundScreen::Intro);
        true
    }

    /// The holed card animates the ball drop, then gives way to the scorecard.
    pub(crate) fn tick_holed(&mut self, dt: f32) -> Vec<golf_sim::Event> {
        self.holed_left -= dt;
        self.acc += dt;
        let mut all = Vec::new();
        while self.acc >= DT {
            let events = self.step_play(None);
            all.extend(events);
            self.acc -= DT;
        }
        if self.holed_left <= 0.0 {
            self.round_action(RoundScreen::Holed);
        }
        all
    }

    pub(crate) fn finish_hole(&mut self, strokes: u32) {
        let Play::Round(round) = &self.play else { return };
        let index = round.index();
        let best = &mut self.bests.holes[index];
        *best = Some(best.map_or(strokes, |n| n.min(strokes)));
        if round.is_complete() {
            let total = round.total().strokes;
            self.bests.round = Some(self.bests.round.map_or(total, |n| n.min(total)));
            let replay = RoundReplay {
                version: RoundReplay::VERSION,
                holes: self.content.holes.iter().map(|(file, _)| format!("content/holes/{file}")).collect(),
                seed: round.world().seed,
                inputs: round.inputs().to_vec(),
            };
            self.requests.push(Request::SaveBests(self.bests.clone()));
            self.requests.push(Request::SaveRoundReplay(replay));
        } else {
            self.requests.push(Request::SaveBests(self.bests.clone()));
        }
        self.show(RoundScreen::Holed);
    }

    pub(crate) fn toggle_mute(&mut self) {
        self.muted = !self.muted;
    }

    fn start_run(&mut self, daily: Option<DailyDate>) {
        let Some(rules) = self.content.run.clone() else {
            self.requests.push(Request::Log("no Acorn Trail content loaded".into()));
            return;
        };
        let run = if let Some(date) = daily {
            Run::daily(date.seed(), &self.content.clubs, rules)
        } else {
            Run::with_stamp_book(self.run_seed, &self.content.clubs, rules, self.stamp_book.clone())
        };
        match run {
            Ok(run) => {
                self.daily_run = daily.map(|date| DailyRun { date, starting_stamps: self.stamp_book.clone() });
                self.run_fx = Default::default();
                self.play = Play::Run(Box::new(run));
                self.round_screen = None;
                self.run_screen = Some(RunScreen::Caddie);
                self.reset_hole();
                self.emit(&[], &[UiTransition::RoundAction]);
            }
            Err(diags) => {
                for diag in diags {
                    self.requests.push(Request::Log(diag.to_string()));
                }
            }
        }
    }

    /// Enter the next menu once the sim has posted the score or spent the budget.
    pub(crate) fn follow_run_phase(&mut self) -> bool {
        let Play::Run(run) = &self.play else { return false };
        let screen = match run.phase() {
            RunPhase::Caddie => RunScreen::Caddie,
            RunPhase::Offer => RunScreen::Offer,
            RunPhase::AcornsSpent | RunPhase::Complete => {
                if run.phase() == RunPhase::Complete && run.grove_twist().is_some() {
                    self.run_fx.celebrate(run.world().seed);
                }
                let replay = run.replay();
                if let Some(date) = self.daily_run.as_ref().map(|daily| daily.date) {
                    let result = DailyResult::from_run(run);
                    let best = self.merge_daily_best(date, result);
                    self.requests.push(Request::SaveDailyBest(date, best));
                }
                self.emit(&[], &[UiTransition::SummaryShown]);
                self.requests.push(Request::SaveRunReplay(replay));
                RunScreen::End
            }
            _ => return false,
        };
        self.gesture = Gesture::Idle;
        self.run_screen = Some(screen);
        true
    }

    pub(crate) fn run_tap(&mut self, screen: RunScreen, x: f32, y: f32) {
        if self.run_fx.skip_walk() {
            return;
        }
        let layout = self.run_layout(screen);
        let press = if layout.action.is_some_and(|r| r.contains(x, y)) {
            MenuPress::Action
        } else if layout.rest.is_some_and(|r| r.contains(x, y)) {
            MenuPress::Rest
        } else if layout.rung_buttons.is_some_and(|buttons| buttons[0].contains(x, y)) {
            MenuPress::Previous
        } else if layout.rung_buttons.is_some_and(|buttons| buttons[1].contains(x, y)) {
            MenuPress::Next
        } else if let Some(i) = layout.cards().iter().position(|r| r.contains(x, y)) {
            MenuPress::Card(i)
        } else {
            return;
        };
        self.run_press(screen, press);
    }

    pub(crate) fn run_key(&mut self, screen: RunScreen, key: Key) {
        let press = match key {
            Key::Enter | Key::Space => MenuPress::Action,
            Key::Escape if screen == RunScreen::Caddie => MenuPress::Back,
            Key::Left if screen == RunScreen::Caddie => MenuPress::Previous,
            Key::Right if screen == RunScreen::Caddie => MenuPress::Next,
            Key::Escape if screen == RunScreen::Clubhouse => MenuPress::Action,
            Key::R if screen == RunScreen::Clubhouse => MenuPress::Rest,
            Key::Digit1 => MenuPress::Card(0),
            Key::Digit2 => MenuPress::Card(1),
            Key::Digit3 => MenuPress::Card(2),
            _ => return,
        };
        if !self.run_fx.skip_walk() {
            self.run_press(screen, press);
        }
    }

    fn run_press(&mut self, screen: RunScreen, press: MenuPress) {
        match (screen, press) {
            (RunScreen::Start, MenuPress::Action) if self.run().is_some_and(|run| run.phase() == RunPhase::Caddie) => {
                self.run_screen = Some(RunScreen::Caddie);
            }
            (RunScreen::Start | RunScreen::Intro, MenuPress::Action) => self.run_screen = None,
            (RunScreen::Caddie, MenuPress::Back) => self.reset_round(RoundScreen::Title),
            (RunScreen::Caddie, MenuPress::Previous | MenuPress::Next) => {
                let Play::Run(run) = &mut self.play else { return };
                let current = run.rung();
                let next = if press == MenuPress::Next {
                    (current + 1).min(run.highest_selectable_rung())
                } else {
                    current.saturating_sub(1)
                };
                if next == current {
                    return;
                }
                if let Err(diags) = run.select_rung(next) {
                    self.requests.extend(diags.into_iter().map(|diag| Request::Log(diag.to_string())));
                    return;
                }
            }
            (RunScreen::End, MenuPress::Action) => self.reset_round(RoundScreen::Title),
            (RunScreen::Clubhouse, _) | (RunScreen::Caddie | RunScreen::Offer | RunScreen::Route | RunScreen::Meadow, MenuPress::Card(_)) => {
                let Play::Run(run) = &mut self.play else { return };
                let input = match (screen, press) {
                    (RunScreen::Caddie, MenuPress::Card(index)) => {
                        if !run.caddies().nth(index).is_some_and(|(_, lock)| lock.is_none()) {
                            return;
                        }
                        RunInput::ChooseCaddie { index }
                    }
                    (RunScreen::Offer, MenuPress::Card(index)) if index < run.offers().len() => {
                        RunInput::Choose { index }
                    }
                    (RunScreen::Route, MenuPress::Card(index)) => {
                        let Some(input) = run.route_input(index) else { return };
                        input
                    }
                    (RunScreen::Meadow, MenuPress::Card(choice)) => {
                        if !run.event_card(choice).is_some_and(|card| card.unavailable.is_none()) {
                            return;
                        }
                        RunInput::ChooseEvent { choice }
                    }
                    (RunScreen::Clubhouse, MenuPress::Card(slot)) => RunInput::Buy { slot },
                    (RunScreen::Clubhouse, MenuPress::Rest) => RunInput::Rest,
                    (RunScreen::Clubhouse, MenuPress::Action) => RunInput::Leave,
                    _ => return,
                };
                let walk = matches!(input, RunInput::ChooseNode { .. });
                let acorns_before = run.acorns();
                if let Err(e) = run.apply(input) {
                    self.requests.push(Request::Log(format!("run choice rejected: {e}")));
                    return;
                }
                self.run_screen = match run.phase() {
                    RunPhase::Clubhouse => Some(RunScreen::Clubhouse),
                    RunPhase::Meadow => Some(RunScreen::Meadow),
                    RunPhase::Route => Some(RunScreen::Route),
                    RunPhase::Playing => {
                        self.reset_hole();
                        if walk {
                            self.run_fx.walk();
                        }
                        Some(RunScreen::Intro)
                    }
                    _ => self.run_screen,
                };
                self.animate_acorns(acorns_before);
            }
            _ => return,
        }
        self.emit(&[], &[UiTransition::RoundAction]);
    }

    /// Leave any menu and show play (driver staging and scripts).
    pub fn close_menus(&mut self) {
        self.round_screen = None;
        self.run_screen = None;
        self.run_fx.skip_walk();
        self.gesture = Gesture::Idle;
    }

    /// Open a run menu (driver staging).
    pub fn show_run(&mut self, screen: RunScreen) {
        self.run_fx.skip_walk();
        self.run_screen = Some(screen);
        self.gesture = Gesture::Idle;
    }
}
