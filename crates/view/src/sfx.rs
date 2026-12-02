//! Pure cue mapping shared by the game and headless driver.

use golf_sim::{Event, Surface};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    SwingWhoosh {
        strength: f32,
    },
    Bounce {
        surface: Surface,
    },
    Splash,
    SandThud,
    Brush,
    TreeKnock,
    CupRattle,
    /// Strokes relative to par.
    Holed {
        score: i64,
    },
    MeterTick,
    MeterLock,
    ClubSwitch,
    ButtonTap,
    PageTurn,
    RoundChime,
    AcornsChanged { gain: bool },
}

#[derive(Clone, Copy, Debug)]
pub enum UiTransition {
    MeterStarted,
    PowerLocked,
    ClubChanged,
    RoundAction,
    ScorecardPage,
    SummaryShown,
    AcornsChanged { gain: bool },
}

/// UI transitions precede physics events when both occur together.
pub fn cues<'a>(events: &'a [Event], ui: &'a [UiTransition]) -> impl Iterator<Item = Cue> + 'a {
    let ui = ui.iter().map(|transition| match transition {
        UiTransition::MeterStarted => Cue::MeterTick,
        UiTransition::PowerLocked => Cue::MeterLock,
        UiTransition::ClubChanged => Cue::ClubSwitch,
        UiTransition::RoundAction => Cue::ButtonTap,
        UiTransition::ScorecardPage => Cue::PageTurn,
        UiTransition::SummaryShown => Cue::RoundChime,
        UiTransition::AcornsChanged { gain } => Cue::AcornsChanged { gain: *gain },
    });
    let shot = events.iter().flat_map(|event| match *event {
        Event::Swing { speed, .. } => [
            Some(Cue::SwingWhoosh {
                strength: (speed / 16.0).clamp(0.0, 1.0),
            }),
            None,
        ],
        Event::Bounce {
            surface: Surface::Sand,
            ..
        } => [Some(Cue::SandThud), None],
        Event::Tree { kind: golf_sim::trees::TreeHit::Trunk, .. } => [Some(Cue::TreeKnock), None],
        Event::Tree { .. } => [Some(Cue::Brush), None],
        Event::Bounce { surface, .. } => [Some(Cue::Bounce { surface }), None],
        Event::Penalty {
            surface: Surface::Water,
            ..
        } => [Some(Cue::Splash), None],
        Event::Penalty { .. } => [Some(Cue::Brush), None],
        Event::Holed { strokes, par } => [
            Some(Cue::CupRattle),
            Some(Cue::Holed {
                score: i64::from(strokes) - i64::from(par),
            }),
        ],
        Event::GoalAchieved | Event::Rest { .. } | Event::Relief(_) | Event::Rejected { .. } | Event::Relic { .. } => [None, None],
    });
    ui.chain(shot.flatten())
}

#[cfg(test)]
mod tests {
    use super::*;
    use golf_sim::V3;

    #[test]
    fn maps_ui_and_shot_cues_in_order() {
        let events = [
            Event::Swing {
                club: "driver".into(),
                speed: 8.0,
            },
            Event::Bounce {
                surface: Surface::Fairway,
                at: V3::ZERO,
            },
            Event::Bounce {
                surface: Surface::Sand,
                at: V3::ZERO,
            },
            Event::Penalty {
                surface: Surface::Water,
                at: V3::ZERO,
                strokes: 2,
            },
            Event::Holed { strokes: 3, par: 4 },
        ];
        let ui = [
            UiTransition::ClubChanged,
            UiTransition::MeterStarted,
            UiTransition::PowerLocked,
            UiTransition::RoundAction,
            UiTransition::ScorecardPage,
            UiTransition::SummaryShown,
        ];
        assert_eq!(
            cues(&events, &ui).collect::<Vec<_>>(),
            [
                Cue::ClubSwitch,
                Cue::MeterTick,
                Cue::MeterLock,
                Cue::ButtonTap,
                Cue::PageTurn,
                Cue::RoundChime,
                Cue::SwingWhoosh { strength: 0.5 },
                Cue::Bounce {
                    surface: Surface::Fairway
                },
                Cue::SandThud,
                Cue::Splash,
                Cue::CupRattle,
                Cue::Holed { score: -1 },
            ]
        );
    }
}
