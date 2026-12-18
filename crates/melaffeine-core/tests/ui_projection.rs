//! Behavioral integration tests for ui projection.
#![cfg(test)]

use std::time::Duration;

use melaffeine_core::presentation::{
    ActiveTime, AwakeMode, DurationPreset, HINT_LID_NEEDS_LIMIT, ICON_ACTIVE, ICON_INACTIVE,
    SessionView, StatusCard, TITLE_START, TITLE_STOP, TimeLimit, UiProjection,
    compute_ui_projection,
};

fn idle(preset: DurationPreset) -> UiProjection {
    compute_ui_projection(SessionView::Idle { preset })
}

fn active(mode: AwakeMode, time: ActiveTime) -> UiProjection {
    compute_ui_projection(SessionView::Active { mode, time })
}

#[test]
fn compute_ui_projection_table() {
    let finite_idle = |custom: bool| UiProjection {
        start_stop_title: TITLE_START,
        status_icon: ICON_INACTIVE,
        setup_visible: true,
        custom_duration_visible: custom,
        lid_enabled: true,
        mode_hint: None,
        status: None,
    };
    let cases = [
        (DurationPreset::HalfHour, finite_idle(false)),
        (DurationPreset::OneHour, finite_idle(false)),
        (DurationPreset::TwoHours, finite_idle(false)),
        (DurationPreset::FourHours, finite_idle(false)),
        (DurationPreset::Custom, finite_idle(true)),
        (
            DurationPreset::Unlimited,
            UiProjection {
                start_stop_title: TITLE_START,
                status_icon: ICON_INACTIVE,
                setup_visible: true,
                custom_duration_visible: false,
                lid_enabled: false,
                mode_hint: Some(HINT_LID_NEEDS_LIMIT),
                status: None,
            },
        ),
    ];
    for (preset, expected) in cases {
        assert_eq!(idle(preset), expected, "idle projection for {preset:?}");
    }
}

#[test]
fn active_projection_hides_setup_and_shows_status_card() {
    let projection = active(
        AwakeMode::Display,
        ActiveTime::Remaining {
            ends_at: String::from("18:30"),
            left: String::from("1h 59m"),
        },
    );
    assert_eq!(
        projection,
        UiProjection {
            start_stop_title: TITLE_STOP,
            status_icon: ICON_ACTIVE,
            setup_visible: false,
            custom_duration_visible: false,
            lid_enabled: false,
            mode_hint: None,
            status: Some(StatusCard {
                headline: String::from("1h 59m left"),
                detail: String::from("Ends at 18:30\nKeep the screen on"),
            }),
        },
        "finite active projection"
    );
}

#[test]
fn status_card_text_covers_every_active_time() {
    let card = |mode, time| active(mode, time).status;
    assert_eq!(
        card(AwakeMode::SystemOnly, ActiveTime::Unlimited),
        Some(StatusCard {
            headline: String::from("Awake until you stop"),
            detail: String::from("No time limit\nLet the screen turn off"),
        }),
        "unlimited card"
    );
    assert_eq!(
        card(AwakeMode::LidClosed, ActiveTime::Ending),
        Some(StatusCard {
            headline: String::from("Ending now"),
            detail: String::from("Keep running with lid closed"),
        }),
        "ending card"
    );
}

#[test]
fn presets_round_trip_and_map_to_durations() {
    for (index, preset) in DurationPreset::ALL.into_iter().enumerate() {
        assert_eq!(preset.index(), index, "{preset:?} index");
        assert_eq!(
            DurationPreset::from_index(index),
            Some(preset),
            "{preset:?} round trip"
        );
    }
    assert_eq!(
        DurationPreset::from_index(DurationPreset::ALL.len()),
        None,
        "out-of-range preset"
    );
    let expected = [
        ("30m", Some(Duration::from_mins(30)), TimeLimit::Finite),
        ("1h", Some(Duration::from_hours(1)), TimeLimit::Finite),
        ("2h", Some(Duration::from_hours(2)), TimeLimit::Finite),
        ("4h", Some(Duration::from_hours(4)), TimeLimit::Finite),
        ("∞", None, TimeLimit::Unlimited),
        ("Custom", None, TimeLimit::Finite),
    ];
    for (preset, (label, duration, limit)) in DurationPreset::ALL.into_iter().zip(expected) {
        assert_eq!(preset.label(), label, "{preset:?} label");
        assert_eq!(preset.fixed_duration(), duration, "{preset:?} duration");
        assert_eq!(preset.time_limit(), limit, "{preset:?} time limit");
    }
    assert_eq!(
        DurationPreset::default(),
        DurationPreset::TwoHours,
        "default preset keeps the previous two-hour default"
    );
}

#[test]
fn awake_modes_round_trip_with_labels() {
    let expected = [
        ("Screen off", "Let the screen turn off"),
        ("Screen on", "Keep the screen on"),
        ("Lid closed", "Keep running with lid closed"),
    ];
    for (index, (mode, (label, description))) in
        AwakeMode::ALL.into_iter().zip(expected).enumerate()
    {
        assert_eq!(mode.index(), index, "{mode:?} index");
        assert_eq!(
            AwakeMode::from_index(index),
            Some(mode),
            "{mode:?} round trip"
        );
        assert_eq!(mode.label(), label, "{mode:?} label");
        assert_eq!(mode.description(), description, "{mode:?} description");
    }
    assert_eq!(
        AwakeMode::from_index(AwakeMode::ALL.len()),
        None,
        "out-of-range mode"
    );
}
