//! `AppKit` `NSApplicationDelegate` implementation and lifecycle coordinator.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::time::{Duration, SystemTime};

use crate::environment::AppEnvironment;
use crate::iokit::IOKitProvider;
use crate::ipc_server::IpcServer;
use crate::ui::{
    COUNTDOWN_TIMER_TOLERANCE, COUNTDOWN_UPDATE_INTERVAL, ERROR_DURATION_INVALID, MENU_WIDTH,
    NOTICE_THERMAL_CUTOFF, PopoverControls, THERMAL_CHECK_INTERVAL, TITLE_QUIT, UNIT_DAYS_INDEX,
    UNIT_MINUTES_INDEX, build_content_view, mode_segment,
};
use block2::RcBlock;
use melaffeine_core::duration::{
    DurationError, DurationUnit, format_compact_duration, parse_duration,
};
use melaffeine_core::ipc::{IpcCommand, IpcResponse, SessionStatus};
use melaffeine_core::power::{AssertionKind, PowerController, PowerError};
use melaffeine_core::presentation::{
    ActiveTime, AwakeMode, DurationPreset, SessionView, TimeLimit, UiProjection,
    compute_ui_projection,
};
use objc2::encode::RefEncode;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSButton, NSControl, NSEvent, NSEventMask, NSEventType,
    NSImage, NSMenu, NSMenuItem, NSPopover, NSPopoverBehavior, NSPopoverDelegate,
    NSSegmentedControl, NSStatusBar, NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
    NSViewController,
};
use objc2_foundation::{
    NSDate, NSDateFormatter, NSDateFormatterStyle, NSNotification, NSObject, NSObjectProtocol,
    NSRectEdge, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};

const ERROR_SLEEP_RESTORE_PREFIX: &str = "Couldn't restore normal sleep: ";
const ERROR_THERMAL_TOO_HOT: &str =
    "Mac is too hot to keep running with the lid closed. Let it cool down and try again.";

/// Who requested a start or stop, which decides whether prompts may be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    /// A user clicked the popover and may answer an administrator prompt.
    Interactive,
    /// A remote IPC client; administrator prompts are refused.
    Remote,
}

/// Whether a scheduled run-loop timer fires once or repeatedly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimerRepeat {
    Once,
    Repeating,
}

/// Result of toggling the session from the popover or a remote toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionChange {
    /// Sleep prevention started.
    Started,
    /// Sleep prevention stopped.
    Stopped,
}

/// Failure to start, stop, release, or install an application sleep-prevention session.
///
/// Display text is shown verbatim in the popover and IPC responses.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SessionError {
    /// Normal sleep restoration failed.
    #[error(
        "Couldn't restore normal sleep: {source}. Run `sudo pmset -a disablesleep 0` in Terminal."
    )]
    Restore {
        /// Guardian restoration failure.
        #[source]
        source: crate::lid::LidError,
    },
    /// State is busy or has not been initialized.
    #[error("App state is busy or unavailable")]
    StateUnavailable,
    /// The duration field does not hold a whole number from one minute to 365 days.
    #[error("{}", ERROR_DURATION_INVALID)]
    InvalidDuration(#[source] DurationError),
    /// Lid-closed mode was refused because the Mac is too hot.
    #[error("{}", ERROR_THERMAL_TOO_HOT)]
    ThermalTooHot,
    /// A remote client requested lid-closed mode before its one-time interactive setup.
    #[error("Open Melaffeine and click Start once to set up lid-closed mode.")]
    LidSetupRequired,
    /// Administrator authorization for lid-closed mode failed.
    #[error(transparent)]
    Authorize(#[from] crate::lid::AuthorizeError),
    /// Lid-closed mode could not be started.
    #[error(transparent)]
    LidStart(crate::lid::LidError),
    /// The power assertion could not be started.
    #[error(transparent)]
    Power(#[from] PowerError),
    /// A failed operation also failed to roll back a newly acquired session.
    #[error("{source} {rollback}")]
    Rollback {
        /// Initial session failure.
        #[source]
        source: Box<Self>,
        /// Additional cleanup failure.
        rollback: Box<Self>,
    },
}

/// Owned `AppKit` state and controllers for the status item, popover, and timers.
#[derive(Debug)]
pub struct AppState {
    /// Native status item in the menu bar.
    pub status_item: Retained<NSStatusItem>,
    /// Transient popover containing application controls.
    pub popover: Retained<NSPopover>,
    /// Controls container owning all popover subviews.
    pub controls: PopoverControls,
    /// Active power management controller.
    pub power: PowerController<IOKitProvider>,
    /// Active lid-closed mode session, if enabled for the current finite run.
    pub lid: Option<crate::lid::LidSession>,
    /// Repeating timer checking thermal state while lid-closed mode is active.
    pub thermal_timer: Option<Retained<NSTimer>>,
    /// Retained global event monitor token for clicks outside the popover.
    pub outside_click_monitor: Option<Retained<AnyObject>>,
    /// Repeating timer for updating countdown text while popover is open.
    pub countdown_timer: Option<Retained<NSTimer>>,
    /// Active IPC server handling CLI commands over Unix domain socket.
    pub ipc_server: Option<IpcServer>,
    /// Single-shot timer to terminate power assertion upon duration expiry.
    pub expiry_timer: Option<Retained<NSTimer>>,
    /// Cached external sleep-prevention application conflict notice.
    pub conflict_notice: Option<&'static str>,
    /// Persisted validation or runtime error message.
    pub error_message: Option<String>,
}

/// Immutable platform boundary alongside independently borrowed application state.
#[derive(Debug)]
pub struct DelegateIvars {
    /// Paths and platform effects fixed at delegate construction.
    pub environment: AppEnvironment,
    /// Mutable UI and session state.
    pub state: RefCell<Option<AppState>>,
}

define_class!(
    /// Main application delegate coordinating AppKit events, popovers, and power assertions.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSPopoverDelegate for AppDelegate {
        #[unsafe(method(popoverDidClose:))]
        fn popover_did_close(&self, _notification: &NSNotification) {
            self.remove_outside_click_monitor();
            self.stop_countdown_timer();
        }
    }

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn application_did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = MainThreadMarker::from(self);
            self.init_app_state(mtm);
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _notification: &NSNotification) {
            self.teardown();
        }

        #[unsafe(method(applicationDidResignActive:))]
        fn application_did_resign_active(&self, _notification: &NSNotification) {
            self.close_popover();
        }
    }

    impl AppDelegate {
        /// Handles left and right clicks on the status item button.
        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, sender: &NSStatusBarButton) {
            let app = NSApplication::sharedApplication(MainThreadMarker::from(self));
            if let Some(ev) = app.currentEvent()
                && ev.r#type() == NSEventType::RightMouseUp
            {
                self.show_context_menu();
                return;
            }
            self.toggle_popover_relative_to(sender);
        }

        /// Handles awake mode segment selection changes.
        #[unsafe(method(awakeModeChanged:))]
        fn awake_mode_changed(&self, _sender: &NSSegmentedControl) {
            self.clear_error();
        }

        /// Handles duration preset selection changes.
        #[unsafe(method(presetChanged:))]
        fn preset_changed(&self, _sender: &NSSegmentedControl) {
            let custom = self.with_state(|state| {
                let preset = state.controls.preset();
                if preset.time_limit() == TimeLimit::Unlimited
                    && state.controls.awake_mode() == AwakeMode::LidClosed
                {
                    state.controls.set_awake_mode(AwakeMode::SystemOnly);
                }
                preset == DurationPreset::Custom
            });
            self.clear_error();
            if custom == Some(true) {
                self.focus_custom_duration();
            }
        }

        /// Handles clicks on the primary Start / Stop button.
        #[unsafe(method(startStopClicked:))]
        fn start_stop_clicked(&self, _sender: &NSButton) {
            if let Err(_displayed_error) = self.handle_start_stop(Interaction::Interactive) {
                // handle_start_stop displays failures at the UI boundary.
            }
        }
        /// Terminates the application when Quit is clicked in the context menu.
        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            match self.stop_session() {
                Ok(()) => self.terminate_app(),
                Err(error) => self.report_session_error(&error),
            }
        }
    }
);

impl AppDelegate {
    /// Creates and initializes a new retained instance of `AppDelegate`.
    #[must_use]
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        Self::allocate(mtm, AppEnvironment::system())
    }

    fn allocate(mtm: MainThreadMarker, environment: AppEnvironment) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(DelegateIvars {
            environment,
            state: RefCell::new(None),
        });
        #[expect(
            unsafe_code,
            reason = "NSObject superclass initialization requires the Objective-C message ABI"
        )]
        // SAFETY: MainThreadMarker allocated this valid NSObject subclass with initialized ivars;
        // NSObject init has the expected retained-object return ABI.
        unsafe {
            msg_send![super(this), init]
        }
    }
    /// Creates a delegate and initializes its UI with isolated platform effects.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn new_with_environment(
        mtm: MainThreadMarker,
        environment: AppEnvironment,
    ) -> Retained<Self> {
        let delegate = Self::allocate(mtm, environment);
        delegate.init_app_state(mtm);
        delegate
    }

    /// Initializes native `AppKit` UI elements and controllers.
    pub fn init_app_state(&self, mtm: MainThreadMarker) {
        let environment = &self.ivars().environment;
        let status_bar = NSStatusBar::systemStatusBar();
        let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);

        if let Some(button) = status_item.button(mtm) {
            Self::connect_button(&button, self, sel!(statusItemClicked:));
            // sendActionOn is safe and only configures the event mask.
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
            button.setToolTip(Some(&NSString::from_str("Melaffeine")));
        } else {
            tracing::error!("failed to obtain NSStatusBarButton");
        }
        let popover = NSPopover::new(mtm);
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setDelegate(Some(ProtocolObject::from_ref(self)));
        let controls = build_content_view(mtm);
        let height = controls.fitted_height();
        popover.setContentSize(NSSize::new(MENU_WIDTH, height));

        Self::connect_button(&controls.preset_control, self, sel!(presetChanged:));
        Self::connect_button(&controls.mode_control, self, sel!(awakeModeChanged:));
        Self::connect_button(&controls.start_stop_button, self, sel!(startStopClicked:));
        let view_controller = NSViewController::new(mtm);
        view_controller.setView(&controls.view);
        popover.setContentViewController(Some(&view_controller));

        let recovery = environment.recover_stale();
        let ipc_socket = environment.ipc_socket().map(std::path::Path::to_path_buf);
        let app_state = AppState {
            status_item,
            popover,
            controls,
            power: PowerController::new(IOKitProvider),
            lid: None,
            thermal_timer: None,
            outside_click_monitor: None,
            ipc_server: None,
            countdown_timer: None,
            expiry_timer: None,
            conflict_notice: None,
            error_message: None,
        };

        match self.ivars().state.try_borrow_mut() {
            Ok(mut state) => *state = Some(app_state),
            Err(error) => {
                tracing::error!(%error, "App state is busy");
                return;
            }
        }
        if let Err(error) = recovery {
            tracing::error!(%error, "failed to restore stale sleep suppression");
            self.show_error(&Self::sleep_restore_message(&error));
        }
        let weak_self: Weak<Self> = Weak::from_retained(&Retained::from(self));
        let server = ipc_socket.as_deref().and_then(|path| {
            IpcServer::start(mtm, path, move |cmd| {
                weak_self.load().map_or_else(
                    || IpcResponse::Err(String::from("App unavailable")),
                    |delegate| delegate.execute_ipc_command(cmd),
                )
            })
        });
        if server.is_none() {
            tracing::warn!("IPC server failed to start; CLI control unavailable");
        }
        self.with_state_mut(|state| state.ipc_server = server);
        self.update_ui();
    }

    fn connect_button(button: &NSControl, target: &Self, action: objc2::runtime::Sel) {
        #[expect(
            unsafe_code,
            reason = "AppKit target pointers must remain valid for action dispatch"
        )]
        // SAFETY: target is the main-thread delegate owning these controls, so it outlives them.
        unsafe {
            button.setTarget(Some(target));
        };
        #[expect(
            unsafe_code,
            reason = "AppKit action selectors must match the target callback ABI"
        )]
        // SAFETY: all callers pass this class's registered action with one object sender argument;
        // target outlives the controls it owns, and MainThreadOnly constrains both objects.
        unsafe {
            button.setAction(Some(action));
        };
    }

    /// Toggles popover visibility relative to the status bar button.
    pub fn toggle_popover_relative_to(&self, button: &NSStatusBarButton) {
        let is_shown = self.with_state(|s| s.popover.isShown()).unwrap_or(false);

        if is_shown {
            self.close_popover();
            return;
        }

        let conflict = crate::conflicts::detect_external_conflict(crate::conflicts::is_running);
        self.with_state_mut(|state| state.conflict_notice = conflict);
        self.update_ui();
        let mtm = MainThreadMarker::from(self);
        let app = NSApplication::sharedApplication(mtm);
        #[expect(
            deprecated,
            reason = "activateIgnoringOtherApps ensures popover keyboard focus; cooperative NSApplication::activate may not take focus"
        )]
        app.activateIgnoringOtherApps(true);
        self.with_state(|state| {
            let bounds = button.bounds();
            state
                .popover
                .showRelativeToRect_ofView_preferredEdge(bounds, button, NSRectEdge::MinY);
            if let Some(vc) = state.popover.contentViewController()
                && let Some(window) = vc.view().window()
            {
                // Clearing the responder is best-effort; AppKit may refuse a focus change.
                if !window.makeFirstResponder(None) {
                    tracing::debug!("popover window refused to clear its first responder");
                }
            }
        });

        self.install_outside_click_monitor();
        self.start_countdown_timer_if_needed();
    }

    /// Closes the popover, stops countdown timers, and removes event monitors.
    pub fn close_popover(&self) {
        self.remove_outside_click_monitor();
        self.stop_countdown_timer();

        let popover = self.with_state(|state| state.popover.clone());
        if let Some(popover) = popover
            && popover.isShown()
        {
            #[expect(
                unsafe_code,
                reason = "AppKit performClose sends an action with an optional object sender"
            )]
            // SAFETY: the retained popover is live on the main thread and None supplies no sender pointer.
            unsafe {
                popover.performClose(None);
            };
        }
    }

    /// Displays the ephemeral right-click context menu containing Quit.
    pub fn show_context_menu(&self) {
        let mtm = MainThreadMarker::from(self);
        let menu = NSMenu::new(mtm);
        #[expect(
            unsafe_code,
            reason = "AppKit menu action selector must match its target callback ABI"
        )]
        // SAFETY: MainThreadMarker proves the main thread; quit: is registered with a single
        // optional object sender argument, and the title and key-equivalent strings are live.
        let quit_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(TITLE_QUIT),
                Some(sel!(quit:)),
                &NSString::from_str(""),
            )
        };
        menu.addItem(&quit_item);

        let status_item =
            self.with_state(|state| (state.status_item.clone(), state.status_item.button(mtm)));
        if let Some((item, button)) = status_item {
            item.setMenu(Some(&menu));
            if let Some(btn) = button {
                #[expect(
                    unsafe_code,
                    reason = "AppKit performClick sends an action with an optional object sender"
                )]
                // SAFETY: the retained button is live on the main thread and None supplies no sender pointer.
                unsafe {
                    btn.performClick(None);
                };
            }
            item.setMenu(None);
        }
    }

    /// Installs a global mouse down event monitor to close transient popovers.
    pub fn install_outside_click_monitor(&self) {
        self.remove_outside_click_monitor();

        let block = self.weak_block::<NSEvent>(Self::close_popover);

        let monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown,
            &block,
        );

        self.with_state_mut(|state| state.outside_click_monitor = monitor);
    }

    /// Removes and drops the active global event monitor if present.
    pub fn remove_outside_click_monitor(&self) {
        self.with_state_mut(|state| {
            if let Some(monitor) = state.outside_click_monitor.take() {
                #[expect(
                    unsafe_code,
                    reason = "AppKit event monitor removal requires an owned live monitor token"
                )]
                // SAFETY: this live retained token came from addGlobalMonitor; taking it from state
                // ensures exactly one removal, and the delegate runs only on the main thread.
                unsafe {
                    NSEvent::removeMonitor(&monitor);
                };
            }
        });
    }

    /// Starts or updates power assertion based on UI inputs.
    ///
    /// Returns `Ok(true)` if sleep prevention was started, `Ok(false)` if stopped.
    ///
    /// # Errors
    /// Returns a typed error, also displayed inline, if inputs, authorization, or session
    /// startup fail.
    pub fn handle_start_stop(
        &self,
        interaction: Interaction,
    ) -> Result<SessionChange, SessionError> {
        let result = self.try_start_stop(interaction);
        if let Err(error) = &result {
            self.show_error(&error.to_string());
        }
        result
    }

    fn try_start_stop(&self, interaction: Interaction) -> Result<SessionChange, SessionError> {
        let (is_active, duration, mode) = self
            .with_state(
                |state| -> Result<(bool, Option<Duration>, AwakeMode), SessionError> {
                    let is_active = state.power.is_active();
                    if is_active {
                        return Ok((true, None, AwakeMode::SystemOnly));
                    }

                    let preset = state.controls.preset();
                    let mode = state.controls.awake_mode();

                    if preset.time_limit() == TimeLimit::Unlimited {
                        let effective_mode = if mode == AwakeMode::LidClosed {
                            AwakeMode::SystemOnly
                        } else {
                            mode
                        };
                        Ok((false, None, effective_mode))
                    } else if let Some(duration) = preset.fixed_duration() {
                        Ok((false, Some(duration), mode))
                    } else {
                        let input = state.controls.duration_field.stringValue().to_string();
                        let unit = match state.controls.unit_popup.indexOfSelectedItem() {
                            UNIT_MINUTES_INDEX => DurationUnit::Minutes,
                            UNIT_DAYS_INDEX => DurationUnit::Days,
                            _ => DurationUnit::Hours,
                        };
                        let duration = parse_duration(input.trim(), unit)
                            .map_err(SessionError::InvalidDuration)?;
                        Ok((false, Some(duration), mode))
                    }
                },
            )
            .ok_or(SessionError::StateUnavailable)??;

        if is_active {
            self.stop_session().inspect_err(|error| {
                self.report_session_error(error);
            })?;
            Ok(SessionChange::Stopped)
        } else {
            let use_lid = duration.is_some() && mode == AwakeMode::LidClosed;
            let kind = if mode == AwakeMode::Display {
                AssertionKind::PreventDisplaySleep
            } else {
                AssertionKind::PreventSystemSleep
            };

            let lid_session = if use_lid {
                Some(self.acquire_lid(interaction)?)
            } else {
                None
            };

            if let Err(power_err) = self.start_session(duration, kind) {
                return match Self::release_lid(lid_session) {
                    Ok(()) => Err(power_err),
                    Err(restore_err) => {
                        self.report_session_error(&restore_err);
                        Err(SessionError::Rollback {
                            source: Box::new(power_err),
                            rollback: Box::new(restore_err),
                        })
                    }
                };
            }

            if let Some(session) = lid_session {
                self.install_lid_session(session).inspect_err(|error| {
                    self.report_session_error(error);
                })?;
            }

            Ok(SessionChange::Started)
        }
    }

    /// Starts lid-closed mode, prompting once for authorization only when interactive.
    fn acquire_lid(
        &self,
        interaction: Interaction,
    ) -> Result<crate::lid::LidSession, SessionError> {
        let environment = &self.ivars().environment;
        if environment.thermal_too_hot() {
            return Err(SessionError::ThermalTooHot);
        }
        match environment.start_lid() {
            Ok(session) => Ok(session),
            Err(_start_err) => {
                if interaction == Interaction::Remote {
                    return Err(SessionError::LidSetupRequired);
                }
                environment.authorize()?;
                environment.start_lid().map_err(SessionError::LidStart)
            }
        }
    }

    /// Installs a lid session only after the previous guardian has finished resetting.
    fn install_lid_session(&self, session: crate::lid::LidSession) -> Result<(), SessionError> {
        let previous = self.with_state_mut(Self::take_lid_session);
        let restore = previous
            .ok_or(SessionError::StateUnavailable)
            .and_then(Self::release_lid);
        if let Err(mut source) = restore {
            if let Err(rollback) = Self::release_lid(Some(session)) {
                source = SessionError::Rollback {
                    source: Box::new(source),
                    rollback: Box::new(rollback),
                };
            }
            // Stop ordinary assertions even if restoring the new guardian also failed.
            if let Err(rollback) = self.stop_session() {
                source = SessionError::Rollback {
                    source: Box::new(source),
                    rollback: Box::new(rollback),
                };
            }
            return Err(source);
        }
        let timer = self.schedule_timer(
            THERMAL_CHECK_INTERVAL,
            TimerRepeat::Repeating,
            Self::check_thermal_state,
        );
        let mut session = Some(session);
        if self
            .with_state_mut(|state| {
                state.lid = session.take();
                state.thermal_timer = Some(timer.clone());
            })
            .is_none()
        {
            timer.invalidate();
            return match Self::release_lid(session) {
                Ok(()) => Err(SessionError::StateUnavailable),
                Err(rollback) => Err(SessionError::Rollback {
                    source: Box::new(SessionError::StateUnavailable),
                    rollback: Box::new(rollback),
                }),
            };
        }
        // The status card derives its mode from the lid guard installed just above.
        self.update_ui();
        Ok(())
    }

    /// Starts a power assertion session of the given kind for the specified duration.
    ///
    /// # Errors
    /// Returns a typed error if state is uninitialized, previous sleep restoration fails,
    /// the clock overflows, or assertion acquisition fails.
    pub fn start_session(
        &self,
        duration_opt: Option<Duration>,
        kind: AssertionKind,
    ) -> Result<(), SessionError> {
        let lid = self
            .with_state_mut(|state| {
                state.error_message = None;
                let lid = Self::invalidate_timers(state);
                state.power.stop();
                lid
            })
            .ok_or(SessionError::StateUnavailable)?;
        if let Err(error) = Self::release_lid(lid) {
            self.report_session_error(&error);
            return Err(error);
        }
        let start_result = self
            .with_state_mut(|state| state.power.start(duration_opt, kind, SystemTime::now()))
            .ok_or(SessionError::StateUnavailable)?;

        if let Err(error) = start_result {
            self.update_ui();
            return Err(SessionError::Power(error));
        }

        if duration_opt.is_some() {
            self.schedule_expiry_timer();
        }
        self.update_ui();
        Ok(())
    }

    /// Executes an incoming IPC command and generates a structured response.
    pub fn execute_ipc_command(&self, command: &IpcCommand) -> IpcResponse {
        match command {
            IpcCommand::Status => self
                .with_state(|state| {
                    let Some(kind) = state.power.kind() else {
                        return IpcResponse::Status(None);
                    };
                    let remaining_compact = state.power.ends_at().map(|ends_at| {
                        let remaining = ends_at
                            .duration_since(SystemTime::now())
                            .unwrap_or(Duration::ZERO);
                        format_compact_duration(remaining)
                    });
                    IpcResponse::Status(Some(SessionStatus {
                        kind,
                        remaining_compact,
                    }))
                })
                .unwrap_or_else(|| IpcResponse::Err(SessionError::StateUnavailable.to_string())),
            IpcCommand::Stop => match self.stop_session() {
                Ok(()) => IpcResponse::Ok(String::from("Stopped sleep prevention")),
                Err(error) => {
                    self.report_session_error(&error);
                    IpcResponse::Err(error.to_string())
                }
            },
            // Toggle when inactive intentionally starts from the current UI control
            // state (duration field, unit popup, radios), so remote toggling
            // reflects what the user last configured in the popover.
            IpcCommand::Toggle => match self.handle_start_stop(Interaction::Remote) {
                Ok(SessionChange::Started) => {
                    IpcResponse::Ok(String::from("Started sleep prevention"))
                }
                Ok(SessionChange::Stopped) => {
                    IpcResponse::Ok(String::from("Stopped sleep prevention"))
                }
                Err(error) => IpcResponse::Err(error.to_string()),
            },
            IpcCommand::Start { duration, kind } => {
                let target_mode = match kind {
                    AssertionKind::PreventDisplaySleep => AwakeMode::Display,
                    AssertionKind::PreventSystemSleep => AwakeMode::SystemOnly,
                };
                self.with_state(|state| {
                    state.controls.set_awake_mode(target_mode);
                });
                match self.start_session(*duration, *kind) {
                    Ok(()) => {
                        let desc = duration.map_or_else(
                            || String::from("Started indefinite session"),
                            |d| format!("Started finite session ({})", format_compact_duration(d)),
                        );
                        IpcResponse::Ok(desc)
                    }
                    Err(error) => IpcResponse::Err(error.to_string()),
                }
            }
            IpcCommand::Quit => match self.stop_session() {
                Ok(()) => {
                    self.schedule_timer(0.05, TimerRepeat::Once, Self::terminate_app);
                    IpcResponse::Ok(String::from("Terminating"))
                }
                Err(error) => {
                    self.report_session_error(&error);
                    IpcResponse::Err(error.to_string())
                }
            },
        }
    }

    /// Stops the active session (power assertion and timers) and updates UI.
    ///
    /// # Errors
    /// Returns a typed error if state is unavailable or normal sleep cannot be restored.
    pub fn stop_session(&self) -> Result<(), SessionError> {
        let lid = self
            .with_state_mut(|state| {
                let lid = Self::invalidate_timers(state);
                state.power.stop();
                lid
            })
            .ok_or(SessionError::StateUnavailable)?;
        let result = Self::release_lid(lid);
        self.update_ui();
        result
    }

    fn report_session_error(&self, error: &SessionError) {
        // Borrow helpers already report access conflicts at the failing borrow.
        if !matches!(error, SessionError::StateUnavailable) {
            tracing::error!(%error, "session operation failed");
        }
        self.show_error(&error.to_string());
    }

    fn sleep_restore_message(error: &crate::lid::LidError) -> String {
        format!(
            "{ERROR_SLEEP_RESTORE_PREFIX}{error}. Run `sudo pmset -a disablesleep 0` in Terminal."
        )
    }

    fn release_lid(lid: Option<crate::lid::LidSession>) -> Result<(), SessionError> {
        if let Some(lid) = lid {
            lid.stop()
                .map_err(|source| SessionError::Restore { source })?;
        }
        Ok(())
    }

    /// Schedules a one-shot expiry timer that re-checks the wall-clock end time on
    /// each fire, rescheduling for the true remainder if the run loop paused during
    /// system sleep. Stops the session when `ends_at` is absent or already past.
    fn schedule_expiry_timer(&self) {
        let remaining_opt = self.with_state_mut(|state| {
            if let Some(timer) = state.expiry_timer.take() {
                timer.invalidate();
            }
            state
                .power
                .ends_at()
                .and_then(|ends_at| ends_at.duration_since(SystemTime::now()).ok())
                .filter(|remaining| !remaining.is_zero())
        });

        match remaining_opt {
            Some(Some(remaining)) => {
                let timer = self.schedule_timer(
                    remaining.as_secs_f64(),
                    TimerRepeat::Once,
                    Self::schedule_expiry_timer,
                );
                self.with_state_mut(|state| state.expiry_timer = Some(timer));
            }
            Some(None) => {
                if let Err(error) = self.stop_session() {
                    self.report_session_error(&error);
                }
            }
            None => {}
        }
    }
    /// Synchronizes all native UI elements to match current power and settings projection.
    pub fn update_ui(&self) {
        let updated = self.with_state(|state| {
            let active = state.power.is_active();
            let view = if active {
                SessionView::Active {
                    mode: Self::active_mode(state),
                    time: self.active_time(state.power.ends_at()),
                }
            } else {
                SessionView::Idle {
                    preset: state.controls.preset(),
                }
            };
            let projection = compute_ui_projection(view);

            Self::apply_controls_projection(&state.controls, &projection);

            if let Some(err) = &state.error_message {
                state
                    .controls
                    .error_label
                    .setStringValue(&NSString::from_str(err));
                state.controls.error_label.setHidden(false);
            } else if !active && let Some(conflict_app) = &state.conflict_notice {
                state
                    .controls
                    .error_label
                    .setStringValue(&NSString::from_str(&format!(
                        "Note: {conflict_app} is also running."
                    )));
                state.controls.error_label.setHidden(false);
            } else {
                state
                    .controls
                    .error_label
                    .setStringValue(&NSString::from_str(""));
                state.controls.error_label.setHidden(true);
            }

            let height = state.controls.fitted_height();
            if (state.popover.contentSize().height - height).abs() > f64::EPSILON {
                state
                    .popover
                    .setContentSize(NSSize::new(MENU_WIDTH, height));
            }

            if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(projection.status_icon),
                Some(&NSString::from_str("Melaffeine")),
            ) {
                image.setTemplate(true);
                if let Some(button) = state.status_item.button(MainThreadMarker::from(self)) {
                    button.setImage(Some(&image));
                    button.setTitle(&NSString::from_str(""));
                }
            }
        });
        if updated.is_some() {
            self.start_countdown_timer_if_needed();
        }
    }

    fn apply_controls_projection(controls: &PopoverControls, projection: &UiProjection) {
        controls
            .start_stop_button
            .setTitle(&NSString::from_str(projection.start_stop_title));
        controls.setup_view.setHidden(!projection.setup_visible);
        controls
            .custom_row
            .setHidden(!projection.custom_duration_visible);
        if let Some(lid) = mode_segment(AwakeMode::LidClosed) {
            controls
                .mode_control
                .setEnabled_forSegment(projection.lid_enabled, lid);
        }
        controls
            .mode_hint_label
            .setStringValue(&NSString::from_str(projection.mode_hint.unwrap_or("")));
        controls
            .mode_hint_label
            .setHidden(projection.mode_hint.is_none());
        if let Some(card) = &projection.status {
            controls
                .headline_label
                .setStringValue(&NSString::from_str(&card.headline));
            controls
                .detail_label
                .setStringValue(&NSString::from_str(&card.detail));
            controls.status_view.setHidden(false);
        } else {
            controls.status_view.setHidden(true);
        }
    }

    /// Mode of the running session, derived from the held assertion and lid guard.
    fn active_mode(state: &AppState) -> AwakeMode {
        if state.lid.is_some() {
            AwakeMode::LidClosed
        } else if state.power.kind() == Some(AssertionKind::PreventDisplaySleep) {
            AwakeMode::Display
        } else {
            AwakeMode::SystemOnly
        }
    }

    /// Formats the remaining time of an active session ending at `ends_at`.
    pub fn active_time(&self, ends_at: Option<SystemTime>) -> ActiveTime {
        let Some(ends_at) = ends_at else {
            return ActiveTime::Unlimited;
        };
        let Some(remaining) = ends_at
            .duration_since(SystemTime::now())
            .ok()
            .filter(|remaining| !remaining.is_zero())
        else {
            return ActiveTime::Ending;
        };
        let Ok(elapsed_since_epoch) = ends_at.duration_since(SystemTime::UNIX_EPOCH) else {
            return ActiveTime::Ending;
        };

        let _mtm = MainThreadMarker::from(self);
        let formatter = NSDateFormatter::new();
        formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
        formatter.setDateStyle(NSDateFormatterStyle::NoStyle);
        let ns_date = NSDate::dateWithTimeIntervalSince1970(elapsed_since_epoch.as_secs_f64());

        ActiveTime::Remaining {
            ends_at: formatter.stringFromDate(&ns_date).to_string(),
            left: format_compact_duration(remaining),
        }
    }

    /// Moves keyboard focus to the custom duration field when the popover is shown.
    fn focus_custom_duration(&self) {
        self.with_state(|state| {
            if let Some(window) = state.controls.duration_field.window()
                && !window.makeFirstResponder(Some(&state.controls.duration_field))
            {
                tracing::debug!("popover window refused focus for the custom duration field");
            }
        });
    }

    /// Displays an inline error and refreshes the popover layout.
    pub fn show_error(&self, message: &str) {
        self.with_state_mut(|state| {
            state.error_message = Some(message.to_string());
        });
        self.update_ui();
    }

    /// Clears any displayed error message and updates UI.
    pub fn clear_error(&self) {
        self.with_state_mut(|state| {
            if state.error_message.as_deref() != Some(NOTICE_THERMAL_CUTOFF) {
                state.error_message = None;
            }
        });
        self.update_ui();
    }

    /// Starts countdown updates only for an open popover with an active finite session.
    pub fn start_countdown_timer_if_needed(&self) {
        let should_start = self
            .with_state(|s| {
                s.countdown_timer.is_none()
                    && s.popover.isShown()
                    && s.power.is_active()
                    && s.power.ends_at().is_some()
            })
            .unwrap_or(false);

        if !should_start {
            return;
        }

        let timer = self.schedule_timer(
            COUNTDOWN_UPDATE_INTERVAL,
            TimerRepeat::Repeating,
            Self::update_ui,
        );
        timer.setTolerance(COUNTDOWN_TIMER_TOLERANCE);

        self.with_state_mut(|state| state.countdown_timer = Some(timer));
    }

    /// Stops and releases the active countdown timer.
    pub fn stop_countdown_timer(&self) {
        self.with_state_mut(|state| {
            if let Some(timer) = state.countdown_timer.take() {
                timer.invalidate();
            }
        });
    }

    /// Tears down all timers, monitors, and active power assertions upon quit.
    pub fn teardown(&self) {
        self.with_state_mut(|state| {
            if let Some(server) = state.ipc_server.take() {
                server.stop();
            }
        });
        self.remove_outside_click_monitor();
        let lid = self
            .with_state_mut(|state| {
                let lid = Self::invalidate_timers(state);
                state.power.stop();
                lid
            })
            .ok_or(SessionError::StateUnavailable)
            .and_then(Self::release_lid);
        if let Err(error) = lid {
            tracing::error!(%error, "failed to restore normal sleep during termination");
        }
        self.update_ui();
    }

    /// Runs `f` with a shared borrow of the app state, if initialized.
    fn with_state<R>(&self, f: impl FnOnce(&AppState) -> R) -> Option<R> {
        match self.ivars().state.try_borrow() {
            Ok(state) => state.as_ref().map(f),
            Err(error) => {
                tracing::error!(%error, "App state is busy");
                None
            }
        }
    }

    /// Runs `f` with an exclusive borrow of the app state, if initialized.
    fn with_state_mut<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        match self.ivars().state.try_borrow_mut() {
            Ok(mut state) => state.as_mut().map(f),
            Err(error) => {
                tracing::error!(%error, "App state is busy");
                None
            }
        }
    }

    /// Schedules an `NSTimer` on the main run loop invoking `action` on a weakly-held delegate.
    fn schedule_timer(
        &self,
        interval: f64,
        repeat: TimerRepeat,
        action: fn(&Self),
    ) -> Retained<NSTimer> {
        let block = self.weak_block::<NSTimer>(action);
        let repeats = repeat == TimerRepeat::Repeating;
        #[expect(
            unsafe_code,
            reason = "NSTimer construction requires a valid callback block"
        )]
        // SAFETY: the block is retained by the timer and only invoked on the main run loop;
        // its weak delegate access stays on the main thread, including during menu tracking.
        let timer =
            unsafe { NSTimer::timerWithTimeInterval_repeats_block(interval, repeats, &block) };
        #[expect(
            unsafe_code,
            reason = "Foundation exports the common-mode name as a foreign static"
        )]
        // SAFETY: Foundation provides this immutable, process-lifetime mode name.
        let common_modes = unsafe { NSRunLoopCommonModes };
        #[expect(
            unsafe_code,
            reason = "Adding an NSTimer requires keeping its callback on the owning run loop"
        )]
        // SAFETY: this main-thread delegate schedules its timer exclusively on the main run loop.
        unsafe {
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, common_modes);
        };
        timer
    }

    /// Builds a block that invokes `f` on a weakly-held delegate, no-op after dealloc.
    fn weak_block<T: RefEncode>(&self, f: impl Fn(&Self) + 'static) -> RcBlock<dyn Fn(NonNull<T>)> {
        let weak_self: Weak<Self> = Weak::from_retained(&Retained::from(self));
        RcBlock::new(move |_: NonNull<T>| {
            if let Some(this) = weak_self.load() {
                f(&this);
            }
        })
    }

    /// Checks system thermal state and disables lid-closed mode if the Mac is too hot.
    fn check_thermal_state(&self) {
        let has_lid = self.with_state(|s| s.lid.is_some()).unwrap_or(false);
        if !has_lid {
            let result = self
                .with_state_mut(Self::take_lid_session)
                .ok_or(SessionError::StateUnavailable)
                .and_then(Self::release_lid);
            if let Err(error) = result {
                self.report_session_error(&error);
            }
            return;
        }
        if self.ivars().environment.thermal_too_hot() {
            let lid = self
                .with_state_mut(|state| {
                    let lid = Self::take_lid_session(state);
                    state.controls.set_awake_mode(AwakeMode::SystemOnly);
                    state.error_message = Some(String::from(NOTICE_THERMAL_CUTOFF));
                    lid
                })
                .ok_or(SessionError::StateUnavailable)
                .and_then(Self::release_lid);
            if let Err(error) = lid {
                tracing::error!(%error, "thermal cutoff restoration failed");
                self.show_error(&format!("{NOTICE_THERMAL_CUTOFF} {error}"));
            }
            self.update_ui();
        }
    }

    /// Runs the thermal timer callback immediately for isolated lifecycle tests.
    #[cfg(feature = "test-util")]
    pub fn check_thermal_state_for_test(&self) {
        self.check_thermal_state();
    }

    /// Takes the active lid-closed session and invalidates its thermal guard timer.
    fn take_lid_session(state: &mut AppState) -> Option<crate::lid::LidSession> {
        if let Some(timer) = state.thermal_timer.take() {
            timer.invalidate();
        }
        state.lid.take()
    }

    /// Invalidates the expiry, countdown, and thermal timers, returning any lid session.
    fn invalidate_timers(state: &mut AppState) -> Option<crate::lid::LidSession> {
        let lid = Self::take_lid_session(state);
        if let Some(timer) = state.expiry_timer.take() {
            timer.invalidate();
        }
        if let Some(timer) = state.countdown_timer.take() {
            timer.invalidate();
        }
        lid
    }

    /// Tears down app state and terminates the shared application.
    fn terminate_app(&self) {
        self.teardown();
        let mtm = MainThreadMarker::from(self);
        let app = NSApplication::sharedApplication(mtm);
        app.terminate(None);
    }
}
