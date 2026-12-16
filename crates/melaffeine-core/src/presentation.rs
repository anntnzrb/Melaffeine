//! Pure popover presentation model: awake modes, session state, and control projection.

/// SF Symbol name displayed while no session is running.
pub const ICON_INACTIVE: &str = "cup.and.saucer";
/// SF Symbol name displayed during an active session.
pub const ICON_ACTIVE: &str = "cup.and.saucer.fill";
/// Idle primary action title.
pub const TITLE_START: &str = "Start";
/// Active primary action title.
pub const TITLE_STOP: &str = "Stop";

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

/// Whether a sleep prevention session is currently running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionActivity {
    /// A session holds a power assertion.
    Active,
    /// No session is running.
    Idle,
}

/// Whether the session has a finite end time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeLimit {
    /// The session ends after a chosen duration.
    Finite,
    /// The session runs until stopped.
    Unlimited,
}

/// A projection representing the state of all UI elements in the popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiProjection {
    /// Title of the start/stop button ("Start" or "Stop").
    pub start_stop_title: &'static str,
    /// SF Symbol icon name for the status item ("cup.and.saucer" or "cup.and.saucer.fill").
    pub status_icon: &'static str,
    /// Whether general inputs (no time limit checkbox, system/display radios) are enabled.
    pub inputs_enabled: bool,
    /// Whether finite-session duration inputs (duration field, unit popup) are enabled.
    pub duration_enabled: bool,
    /// Whether the lid-closed radio button is enabled.
    pub lid_enabled: bool,
    /// Optional formatted countdown text if an active finite session is running.
    pub countdown_text: Option<String>,
}

/// Computes the declarative UI projection given the session activity,
/// selected time limit, and optional formatted countdown text.
#[must_use]
pub fn compute_ui_projection(
    activity: SessionActivity,
    time_limit: TimeLimit,
    countdown_text: Option<String>,
) -> UiProjection {
    match activity {
        SessionActivity::Active => UiProjection {
            start_stop_title: TITLE_STOP,
            status_icon: ICON_ACTIVE,
            inputs_enabled: false,
            duration_enabled: false,
            lid_enabled: false,
            countdown_text,
        },
        SessionActivity::Idle => {
            let finite = time_limit == TimeLimit::Finite;
            UiProjection {
                start_stop_title: TITLE_START,
                status_icon: ICON_INACTIVE,
                inputs_enabled: true,
                duration_enabled: finite,
                lid_enabled: finite,
                countdown_text: None,
            }
        }
    }
}
