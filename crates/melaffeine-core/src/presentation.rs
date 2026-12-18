//! Pure popover presentation model: duration presets, awake modes, and control projection.

use std::time::Duration;

/// SF Symbol name displayed while no session is running.
pub const ICON_INACTIVE: &str = "cup.and.saucer";
/// SF Symbol name displayed during an active session.
pub const ICON_ACTIVE: &str = "cup.and.saucer.fill";
/// Idle primary action title.
pub const TITLE_START: &str = "Start";
/// Active primary action title.
pub const TITLE_STOP: &str = "Stop";
/// Accessible name and tooltip of the unlimited preset.
pub const TITLE_NO_TIME_LIMIT: &str = "No time limit";
/// Idle hint explaining why lid-closed mode is unavailable without a time limit.
pub const HINT_LID_NEEDS_LIMIT: &str = "Lid closed needs a time limit.";
/// Active headline for a session without a deadline.
pub const HEADLINE_UNLIMITED: &str = "Awake until you stop";
/// Active headline for a finite session whose deadline has just passed.
pub const HEADLINE_ENDING: &str = "Ending now";

/// Duration choices offered as one segmented control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DurationPreset {
    /// Thirty minutes.
    HalfHour,
    /// One hour.
    OneHour,
    /// Two hours.
    #[default]
    TwoHours,
    /// Four hours.
    FourHours,
    /// Runs until stopped.
    Unlimited,
    /// Uses the custom duration field and unit.
    Custom,
}

impl DurationPreset {
    /// Presets in segment order.
    pub const ALL: [Self; 6] = [
        Self::HalfHour,
        Self::OneHour,
        Self::TwoHours,
        Self::FourHours,
        Self::Unlimited,
        Self::Custom,
    ];

    /// Short segment label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::HalfHour => "30m",
            Self::OneHour => "1h",
            Self::TwoHours => "2h",
            Self::FourHours => "4h",
            Self::Unlimited => "∞",
            Self::Custom => "Custom",
        }
    }

    /// Fixed duration of a timed preset; `None` for unlimited and custom.
    #[must_use]
    pub const fn fixed_duration(self) -> Option<Duration> {
        match self {
            Self::HalfHour => Some(Duration::from_mins(30)),
            Self::OneHour => Some(Duration::from_hours(1)),
            Self::TwoHours => Some(Duration::from_hours(2)),
            Self::FourHours => Some(Duration::from_hours(4)),
            Self::Unlimited | Self::Custom => None,
        }
    }

    /// Whether the preset yields a finite session.
    #[must_use]
    pub const fn time_limit(self) -> TimeLimit {
        match self {
            Self::Unlimited => TimeLimit::Unlimited,
            Self::HalfHour | Self::OneHour | Self::TwoHours | Self::FourHours | Self::Custom => {
                TimeLimit::Finite
            }
        }
    }

    /// Position of this preset in [`Self::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::HalfHour => 0,
            Self::OneHour => 1,
            Self::TwoHours => 2,
            Self::FourHours => 3,
            Self::Unlimited => 4,
            Self::Custom => 5,
        }
    }

    /// Preset at `index` in [`Self::ALL`], if any.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// Awake mode selection among exclusive options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AwakeMode {
    /// Allow the screen to turn off while keeping the system awake.
    #[default]
    SystemOnly,
    /// Keep the screen turned on.
    Display,
    /// Keep the system awake even when the laptop lid is closed.
    LidClosed,
}

impl AwakeMode {
    /// Modes in segment order.
    pub const ALL: [Self; 3] = [Self::SystemOnly, Self::Display, Self::LidClosed];

    /// Short segment label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SystemOnly => "Screen off",
            Self::Display => "Screen on",
            Self::LidClosed => "Lid closed",
        }
    }

    /// Full sentence describing the mode, used for tooltips and the active card.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::SystemOnly => "Let the screen turn off",
            Self::Display => "Keep the screen on",
            Self::LidClosed => "Keep running with lid closed",
        }
    }

    /// Position of this mode in [`Self::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::SystemOnly => 0,
            Self::Display => 1,
            Self::LidClosed => 2,
        }
    }

    /// Mode at `index` in [`Self::ALL`], if any.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// Whether the session has a finite end time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeLimit {
    /// The session ends after a chosen duration.
    Finite,
    /// The session runs until stopped.
    Unlimited,
}

/// Remaining time of an active session, already formatted for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveTime {
    /// The session has no deadline.
    Unlimited,
    /// The session ends at `ends_at` with `left` remaining.
    Remaining {
        /// Localized wall-clock end time.
        ends_at: String,
        /// Compact remaining duration.
        left: String,
    },
    /// The deadline has passed and the expiry timer is about to stop the session.
    Ending,
}

/// Model state that the popover renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionView {
    /// No session is running; the setup controls are shown.
    Idle {
        /// Currently selected duration preset.
        preset: DurationPreset,
    },
    /// A session is running; the status card is shown.
    Active {
        /// Mode the running session uses.
        mode: AwakeMode,
        /// Remaining time of the running session.
        time: ActiveTime,
    },
}

/// Text of the active-session status card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusCard {
    /// Large primary line.
    pub headline: String,
    /// Secondary lines under the headline.
    pub detail: String,
}

/// A projection representing the state of all UI elements in the popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiProjection {
    /// Title of the start/stop button ("Start" or "Stop").
    pub start_stop_title: &'static str,
    /// SF Symbol icon name for the status item ("cup.and.saucer" or "cup.and.saucer.fill").
    pub status_icon: &'static str,
    /// Whether the idle setup section (presets and modes) is visible.
    pub setup_visible: bool,
    /// Whether the custom duration field and unit popup are visible.
    pub custom_duration_visible: bool,
    /// Whether the lid-closed mode segment is enabled.
    pub lid_enabled: bool,
    /// Optional hint under the mode control.
    pub mode_hint: Option<&'static str>,
    /// Status card shown while a session is active.
    pub status: Option<StatusCard>,
}

/// Computes the declarative UI projection for `view`.
#[must_use]
pub fn compute_ui_projection(view: SessionView) -> UiProjection {
    match view {
        SessionView::Active { mode, time } => UiProjection {
            start_stop_title: TITLE_STOP,
            status_icon: ICON_ACTIVE,
            setup_visible: false,
            custom_duration_visible: false,
            lid_enabled: false,
            mode_hint: None,
            status: Some(status_card(mode, time)),
        },
        SessionView::Idle { preset } => {
            let finite = preset.time_limit() == TimeLimit::Finite;
            UiProjection {
                start_stop_title: TITLE_START,
                status_icon: ICON_INACTIVE,
                setup_visible: true,
                custom_duration_visible: preset == DurationPreset::Custom,
                lid_enabled: finite,
                mode_hint: (!finite).then_some(HINT_LID_NEEDS_LIMIT),
                status: None,
            }
        }
    }
}

fn status_card(mode: AwakeMode, time: ActiveTime) -> StatusCard {
    let description = mode.description();
    match time {
        ActiveTime::Unlimited => StatusCard {
            headline: String::from(HEADLINE_UNLIMITED),
            detail: format!("{TITLE_NO_TIME_LIMIT}\n{description}"),
        },
        ActiveTime::Remaining { ends_at, left } => StatusCard {
            headline: format!("{left} left"),
            detail: format!("Ends at {ends_at}\n{description}"),
        },
        ActiveTime::Ending => StatusCard {
            headline: String::from(HEADLINE_ENDING),
            detail: String::from(description),
        },
    }
}
