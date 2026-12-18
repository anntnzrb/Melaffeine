//! Behavioral integration tests for power.
#![cfg(test)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use melaffeine_core::power::{AssertionKind, AssertionProvider, PowerController, PowerError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MockEvent {
    Acquired(usize, AssertionKind),
    Released(usize),
}

#[derive(Default)]
struct MockState {
    next_id: usize,
    active_count: usize,
    events: Vec<MockEvent>,
    should_fail: bool,
    fail_code: i32,
}

#[derive(Clone, Default)]
struct MockAssertionProvider {
    state: Rc<RefCell<MockState>>,
}

impl MockAssertionProvider {
    fn events(&self) -> Vec<MockEvent> {
        self.state.borrow().events.clone()
    }

    fn active_count(&self) -> usize {
        self.state.borrow().active_count
    }

    fn set_fail_code(&self, code: i32) {
        let mut state = self.state.borrow_mut();
        state.should_fail = true;
        state.fail_code = code;
    }
}

struct MockHandle {
    id: usize,
    state: Rc<RefCell<MockState>>,
}

impl Drop for MockHandle {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        state.active_count = state.active_count.saturating_sub(1);
        state.events.push(MockEvent::Released(self.id));
    }
}

impl AssertionProvider for MockAssertionProvider {
    type Handle = MockHandle;

    fn acquire(&self, kind: AssertionKind) -> Result<Self::Handle, PowerError> {
        let mut state = self.state.borrow_mut();
        if state.should_fail {
            return Err(PowerError::AcquisitionFailed(state.fail_code));
        }
        state.next_id = state
            .next_id
            .checked_add(1)
            .expect("mock assertion IDs must fit usize");
        let id = state.next_id;
        state.active_count = state
            .active_count
            .checked_add(1)
            .expect("mock active assertion count must fit usize");
        state.events.push(MockEvent::Acquired(id, kind));
        Ok(MockHandle {
            id,
            state: Rc::clone(&self.state),
        })
    }
}

// ---------------------------------------------------------------------------
// PowerError Tests
// ---------------------------------------------------------------------------
#[test]
fn kind_reports_the_active_assertion_only_while_running() {
    let mut controller = PowerController::new(MockAssertionProvider::default());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    assert_eq!(
        controller.kind(),
        None,
        "an idle controller holds no assertion"
    );
    for kind in [
        AssertionKind::PreventDisplaySleep,
        AssertionKind::PreventSystemSleep,
    ] {
        assert_eq!(controller.start(None, kind, now), Ok(()), "start {kind:?}");
        assert_eq!(
            controller.kind(),
            Some(kind),
            "kind follows the latest start"
        );
    }
    controller.stop();
    assert_eq!(controller.kind(), None, "stop releases the assertion");
}

#[test]
fn debug_reports_assertion_kind() {
    let mut controller = PowerController::new(MockAssertionProvider::default());
    let inactive_debug = format!("{controller:?}");
    assert!(
        inactive_debug.contains("kind: None"),
        "inactive debug output must report no assertion kind: {inactive_debug}"
    );
    assert!(
        !inactive_debug.contains("keep_display_awake"),
        "debug output must use the assertion kind field: {inactive_debug}"
    );

    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    assert_eq!(
        controller.start(None, AssertionKind::PreventDisplaySleep, now),
        Ok(()),
        "start display assertion"
    );
    let active_debug = format!("{controller:?}");
    assert!(
        active_debug.contains("kind: Some(PreventDisplaySleep)"),
        "active debug output must report the display assertion kind: {active_debug}"
    );
}

#[test]
fn power_error_display_contains_code() {
    let err_neg1 = PowerError::AcquisitionFailed(-1);
    assert!(
        format!("{err_neg1}").contains("-1"),
        "Displayed acquisition failure must include its return code: {err_neg1}"
    );

    let err_0 = PowerError::AcquisitionFailed(0);
    assert!(
        format!("{err_0}").contains('0'),
        "Displayed acquisition failure must include its return code: {err_0}"
    );

    let err_100 = PowerError::AcquisitionFailed(100);
    assert!(
        format!("{err_100}").contains("100"),
        "Displayed acquisition failure must include its return code: {err_100}"
    );
}

// ---------------------------------------------------------------------------
// PowerController Tests
// ---------------------------------------------------------------------------

#[test]
fn power_controller_debug_reports_session_projection() {
    let mut controller = PowerController::new(MockAssertionProvider::default());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

    let idle_debug = format!("{controller:?}");
    assert!(
        idle_debug.contains("is_active: false"),
        "idle debug output must report inactivity: {idle_debug}"
    );
    assert!(
        idle_debug.contains("kind: None"),
        "idle debug output must report no assertion kind: {idle_debug}"
    );
    assert!(
        idle_debug.contains("ends_at: None"),
        "idle debug output must report no deadline: {idle_debug}"
    );

    assert_eq!(
        controller.start(
            Some(Duration::from_mins(30)),
            AssertionKind::PreventDisplaySleep,
            now
        ),
        Ok(()),
        "finite display session must start"
    );
    let active_debug = format!("{controller:?}");
    assert!(
        active_debug.contains("is_active: true"),
        "active debug output must report activity: {active_debug}"
    );
    assert!(
        active_debug.contains("kind: Some(PreventDisplaySleep)"),
        "display session debug output must report display prevention: {active_debug}"
    );
    assert!(
        active_debug.contains("ends_at: Some"),
        "finite session debug output must report a deadline: {active_debug}"
    );
}

#[test]
fn power_controller_new_initializes_inactive_controller() {
    let mock = MockAssertionProvider::default();
    let controller = PowerController::new(mock.clone());

    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    assert_eq!(
        controller.kind(),
        None,
        "an inactive controller holds no assertion"
    );
    assert_eq!(
        controller.ends_at(),
        None,
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );
    assert!(
        mock.events().is_empty(),
        "Expected condition: mock.events().is_empty()"
    );
}

#[test]
fn start_configures_session_parameters() {
    let cases = [
        (
            Some(Duration::from_hours(1)),
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_003_600)),
            AssertionKind::PreventSystemSleep,
        ),
        (
            Some(Duration::from_mins(30)),
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_001_800)),
            AssertionKind::PreventDisplaySleep,
        ),
        (None, None, AssertionKind::PreventSystemSleep),
    ];

    for (duration, expected_ends_at, expected_kind) in cases {
        let mock = MockAssertionProvider::default();
        let mut controller = PowerController::new(mock.clone());
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

        let result = controller.start(duration, expected_kind, now);
        assert_eq!(result, Ok(()), "Unexpected value for result");
        assert!(
            controller.is_active(),
            "Expected condition: controller.is_active()"
        );
        assert_eq!(
            controller.kind(),
            Some(expected_kind),
            "controller must hold the requested assertion kind"
        );
        assert_eq!(
            controller.ends_at(),
            expected_ends_at,
            "Unexpected value for controller.ends_at()"
        );

        let events = mock.events();
        assert_eq!(
            events,
            vec![MockEvent::Acquired(1, expected_kind)],
            "Unexpected value for events"
        );
    }
}

#[test]
fn start_with_zero_duration_is_active_with_ends_at_equal_to_start() {
    let mock = MockAssertionProvider::default();
    let mut controller = PowerController::new(mock.clone());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

    let result = controller.start(Some(Duration::ZERO), AssertionKind::PreventSystemSleep, now);
    assert_eq!(result, Ok(()), "Unexpected value for result");
    assert!(
        controller.is_active(),
        "Expected condition: controller.is_active()"
    );
    assert_eq!(
        controller.ends_at(),
        Some(now),
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.events(),
        vec![MockEvent::Acquired(1, AssertionKind::PreventSystemSleep)],
        "Unexpected value for mock.events()"
    );
}

#[test]
fn start_replaces_existing_session_before_acquiring_new() {
    let mock = MockAssertionProvider::default();
    let mut controller = PowerController::new(mock.clone());
    let now1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let now2 = SystemTime::UNIX_EPOCH + Duration::from_mins(16_675);

    assert_eq!(
        controller.start(
            Some(Duration::from_hours(1)),
            AssertionKind::PreventSystemSleep,
            now1
        ),
        Ok(()),
        "Unexpected value for controller .start(Some(Duration::from_hours(1)), AssertionKind::PreventSystemSleep, now1)"
    );
    assert_eq!(
        mock.active_count(),
        1,
        "Unexpected value for mock.active_count()"
    );

    assert_eq!(
        controller.start(
            Some(Duration::from_hours(2)),
            AssertionKind::PreventDisplaySleep,
            now2
        ),
        Ok(()),
        "Unexpected value for controller .start(Some(Duration::from_hours(2)), AssertionKind::PreventDisplaySleep, now2)"
    );
    assert_eq!(
        mock.active_count(),
        1,
        "Unexpected value for mock.active_count()"
    );
    assert_eq!(
        controller.ends_at(),
        Some(now2 + Duration::from_hours(2)),
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        controller.kind(),
        Some(AssertionKind::PreventDisplaySleep),
        "the replacement session must hold the display assertion"
    );

    // Proves old handle (1) is released before new (2) is acquired
    let events = mock.events();
    assert_eq!(
        events,
        vec![
            MockEvent::Acquired(1, AssertionKind::PreventSystemSleep),
            MockEvent::Released(1),
            MockEvent::Acquired(2, AssertionKind::PreventDisplaySleep),
        ],
        "Unexpected value for events"
    );
}

#[test]
fn stop_releases_assertion_and_clears_timestamps() {
    let mock = MockAssertionProvider::default();
    let mut controller = PowerController::new(mock.clone());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

    assert_eq!(
        controller.start(
            Some(Duration::from_hours(1)),
            AssertionKind::PreventSystemSleep,
            now
        ),
        Ok(()),
        "Unexpected value for controller .start(Some(Duration::from_hours(1)), AssertionKind::PreventSystemSleep, now)"
    );
    assert!(
        controller.is_active(),
        "Expected condition: controller.is_active()"
    );
    assert_eq!(
        mock.active_count(),
        1,
        "Unexpected value for mock.active_count()"
    );

    controller.stop();
    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    assert_eq!(
        controller.kind(),
        None,
        "an inactive controller holds no assertion"
    );
    assert_eq!(
        controller.ends_at(),
        None,
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );

    let events = mock.events();
    assert_eq!(
        events,
        vec![
            MockEvent::Acquired(1, AssertionKind::PreventSystemSleep),
            MockEvent::Released(1),
        ],
        "Unexpected value for events"
    );
}

#[test]
fn stop_on_inactive_session_is_safe_noop() {
    let mock = MockAssertionProvider::default();
    let mut controller = PowerController::new(mock.clone());

    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    controller.stop();
    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    assert_eq!(
        controller.ends_at(),
        None,
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );
    assert!(
        mock.events().is_empty(),
        "Expected condition: mock.events().is_empty()"
    );
}

#[test]
fn controller_drop_releases_active_assertion() {
    let mock = MockAssertionProvider::default();
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

    {
        let mut controller = PowerController::new(mock.clone());
        assert_eq!(
            controller.start(
                Some(Duration::from_hours(1)),
                AssertionKind::PreventSystemSleep,
                now
            ),
            Ok(()),
            "Unexpected value for controller .start(Some(Duration::from_hours(1)), AssertionKind::PreventSystemSleep, now)"
        );
        assert!(
            controller.is_active(),
            "Expected condition: controller.is_active()"
        );
        assert_eq!(
            mock.active_count(),
            1,
            "Unexpected value for mock.active_count()"
        );
    }

    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );
    let events = mock.events();
    assert_eq!(
        events,
        vec![
            MockEvent::Acquired(1, AssertionKind::PreventSystemSleep),
            MockEvent::Released(1),
        ],
        "Unexpected value for events"
    );
}

#[test]
fn controller_drop_on_inactive_is_safe_noop() {
    let mock = MockAssertionProvider::default();

    {
        let _controller = PowerController::new(mock.clone());
    }

    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );
    assert!(
        mock.events().is_empty(),
        "Expected condition: mock.events().is_empty()"
    );
}

#[test]
fn failed_acquisition_leaves_controller_inactive_and_returns_error() {
    let mock = MockAssertionProvider::default();
    mock.set_fail_code(-1);
    let mut controller = PowerController::new(mock.clone());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

    let result = controller.start(
        Some(Duration::from_hours(1)),
        AssertionKind::PreventSystemSleep,
        now,
    );
    assert_eq!(
        result,
        Err(PowerError::AcquisitionFailed(-1)),
        "Unexpected value for result"
    );
    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    assert_eq!(
        controller.kind(),
        None,
        "an inactive controller holds no assertion"
    );
    assert_eq!(
        controller.ends_at(),
        None,
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );

    let events = mock.events();
    assert!(events.is_empty(), "Expected condition: events.is_empty()");
}

#[test]
fn failed_acquisition_after_active_session_stops_previous_and_leaves_inactive() {
    let mock = MockAssertionProvider::default();
    let mut controller = PowerController::new(mock.clone());
    let now1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let now2 = SystemTime::UNIX_EPOCH + Duration::from_mins(16_675);

    assert_eq!(
        controller.start(
            Some(Duration::from_hours(1)),
            AssertionKind::PreventSystemSleep,
            now1
        ),
        Ok(()),
        "Unexpected value for controller .start(Some(Duration::from_hours(1)), AssertionKind::PreventSystemSleep, now1)"
    );
    assert!(
        controller.is_active(),
        "Expected condition: controller.is_active()"
    );

    // Make next acquisition fail with code 100
    mock.set_fail_code(100);

    let result = controller.start(
        Some(Duration::from_mins(30)),
        AssertionKind::PreventDisplaySleep,
        now2,
    );
    assert_eq!(
        result,
        Err(PowerError::AcquisitionFailed(100)),
        "Unexpected value for result"
    );
    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    assert_eq!(
        controller.kind(),
        None,
        "an inactive controller holds no assertion"
    );
    assert_eq!(
        controller.ends_at(),
        None,
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );

    let events = mock.events();
    assert_eq!(
        events,
        vec![
            MockEvent::Acquired(1, AssertionKind::PreventSystemSleep),
            MockEvent::Released(1),
        ],
        "Unexpected value for events"
    );
}

#[test]
fn duration_overflow_leaves_controller_inactive() {
    let mock = MockAssertionProvider::default();
    let mut controller = PowerController::new(mock.clone());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);

    let result = controller.start(Some(Duration::MAX), AssertionKind::PreventSystemSleep, now);
    assert_eq!(
        result,
        Err(PowerError::DurationOverflow),
        "Unexpected value for result"
    );
    assert!(
        !controller.is_active(),
        "Expected condition: !controller.is_active()"
    );
    assert_eq!(
        controller.ends_at(),
        None,
        "Unexpected value for controller.ends_at()"
    );
    assert_eq!(
        mock.active_count(),
        0,
        "Unexpected value for mock.active_count()"
    );
    assert!(
        mock.events().is_empty(),
        "Expected condition: mock.events().is_empty()"
    );
}
