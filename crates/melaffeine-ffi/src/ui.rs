//! Popover layout constants, copy, and the programmatic `AppKit` view hierarchy.
//!
//! Controls are arranged with `NSStackView` and Auto Layout so they keep their
//! intrinsic heights on every macOS release; only widths are pinned.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBezelStyle, NSButton, NSColor, NSControlSize, NSFont, NSFontWeightSemibold,
    NSLayoutAttribute, NSPopUpButton, NSSegmentDistribution, NSSegmentSwitchTracking,
    NSSegmentedControl, NSStackView, NSStackViewDistribution, NSTextField,
    NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSInteger, NSSize, NSString};

use melaffeine_core::presentation::{AwakeMode, DurationPreset, TITLE_NO_TIME_LIMIT, TITLE_START};

/// Popover content width in points.
pub const MENU_WIDTH: f64 = 300.0;
/// Outer content padding in points.
pub const PADDING_OUTER: f64 = 16.0;
/// Width available to controls after outer padding, in points.
pub const CONTENT_WIDTH: f64 = PADDING_OUTER.mul_add(-2.0, MENU_WIDTH);
/// Gap between popover sections in points.
pub const SPACING_SECTION: f64 = 16.0;
/// Gap between rows inside a section in points.
pub const SPACING_ROW: f64 = 8.0;
/// Gap between the Start/Stop button and the message label in points.
pub const SPACING_FOOTER: f64 = 10.0;
/// Custom duration text field width in points.
pub const DURATION_FIELD_WIDTH: f64 = 72.0;
/// Status card headline font size in points.
pub const HEADLINE_FONT_SIZE: f64 = 22.0;

/// Countdown refresh interval in seconds.
pub const COUNTDOWN_UPDATE_INTERVAL: f64 = 60.0;
/// Countdown timer scheduling tolerance in seconds.
pub const COUNTDOWN_TIMER_TOLERANCE: f64 = 15.0;
/// Active lid-session thermal check interval in seconds.
pub const THERMAL_CHECK_INTERVAL: f64 = 30.0;

/// Context menu termination title.
pub const TITLE_QUIT: &str = "Quit";
/// Duration section heading.
pub const TITLE_SECTION_DURATION: &str = "Keep awake for";
/// Awake-mode section heading.
pub const TITLE_SECTION_MODE: &str = "While active";
/// Placeholder for an empty duration input.
pub const DURATION_PLACEHOLDER: &str = "Duration";
/// Initial custom duration input; interpreted using the selected unit.
pub const DEFAULT_DURATION_TEXT: &str = "2";
/// Minutes unit menu title.
pub const UNIT_MINUTES_TITLE: &str = "Minutes";
/// Hours unit menu title.
pub const UNIT_HOURS_TITLE: &str = "Hours";
/// Days unit menu title.
pub const UNIT_DAYS_TITLE: &str = "Days";
/// Validation message for rejected duration input.
pub const ERROR_DURATION_INVALID: &str = "Enter a whole number from 1 to 365 days.";
/// Notice retained after thermal protection stops lid mode.
pub const NOTICE_THERMAL_CUTOFF: &str = "Mac is too hot — lid-closed mode turned off.";

/// Minutes entry index in the unit popup.
pub const UNIT_MINUTES_INDEX: isize = 0;
/// Hours entry index in the unit popup.
pub const UNIT_HOURS_INDEX: isize = 1;
/// Days entry index in the unit popup.
pub const UNIT_DAYS_INDEX: isize = 2;

/// Container owning all `AppKit` UI controls created for the popover content view.
#[derive(Debug)]
pub struct PopoverControls {
    /// Root view hosted by the popover; sized to the content stack's fitting height.
    pub view: Retained<NSView>,
    /// Content stack containing every section, pinned to the top of [`Self::view`].
    pub content: Retained<NSStackView>,
    /// Idle-only setup section: duration presets and awake modes.
    pub setup_view: Retained<NSStackView>,
    /// Duration preset segments (30m, 1h, 2h, 4h, ∞, Custom).
    pub preset_control: Retained<NSSegmentedControl>,
    /// Custom duration row, visible only for the Custom preset.
    pub custom_row: Retained<NSStackView>,
    /// Numeric custom duration input text field.
    pub duration_field: Retained<NSTextField>,
    /// Custom duration unit popup button (Minutes / Hours / Days).
    pub unit_popup: Retained<NSPopUpButton>,
    /// Awake mode segments (Screen off, Screen on, Lid closed).
    pub mode_control: Retained<NSSegmentedControl>,
    /// Hint shown under the mode segments when lid-closed mode is unavailable.
    pub mode_hint_label: Retained<NSTextField>,
    /// Active-session status card.
    pub status_view: Retained<NSStackView>,
    /// Status card headline, such as remaining time.
    pub headline_label: Retained<NSTextField>,
    /// Status card detail lines: end time and mode.
    pub detail_label: Retained<NSTextField>,
    /// Primary Start / Stop action button.
    pub start_stop_button: Retained<NSButton>,
    /// Error or notice message label.
    pub error_label: Retained<NSTextField>,
}

impl PopoverControls {
    /// Returns the selected duration preset.
    #[must_use]
    pub fn preset(&self) -> DurationPreset {
        segment_index(&self.preset_control)
            .and_then(DurationPreset::from_index)
            .unwrap_or_default()
    }

    /// Selects `preset` in the preset segments.
    pub fn set_preset(&self, preset: DurationPreset) {
        select_segment(&self.preset_control, preset.index());
    }

    /// Returns the selected awake mode.
    #[must_use]
    pub fn awake_mode(&self) -> AwakeMode {
        segment_index(&self.mode_control)
            .and_then(AwakeMode::from_index)
            .unwrap_or_default()
    }

    /// Selects `mode` in the awake-mode segments.
    pub fn set_awake_mode(&self, mode: AwakeMode) {
        select_segment(&self.mode_control, mode.index());
    }

    /// Whether the lid-closed segment can be selected.
    #[must_use]
    pub fn lid_enabled(&self) -> bool {
        mode_segment(AwakeMode::LidClosed)
            .is_some_and(|index| self.mode_control.isEnabledForSegment(index))
    }

    /// Lays out the visible controls, sizes the root view to fit, and returns its height.
    #[must_use]
    pub fn fitted_height(&self) -> f64 {
        // Measure the content stack, not the root: a window pins its content view's
        // size, so the root's fitting size would echo the current window size.
        let height = self.content.fittingSize().height;
        self.view.setFrameSize(NSSize::new(MENU_WIDTH, height));
        self.view.layoutSubtreeIfNeeded();
        height
    }
}

/// Segment index of `mode` in the awake-mode control.
#[must_use]
pub fn mode_segment(mode: AwakeMode) -> Option<NSInteger> {
    segment(mode.index())
}

fn segment(index: usize) -> Option<NSInteger> {
    NSInteger::try_from(index).ok()
}

fn segment_index(control: &NSSegmentedControl) -> Option<usize> {
    usize::try_from(control.selectedSegment()).ok()
}

fn select_segment(control: &NSSegmentedControl, index: usize) {
    if let Some(index) = segment(index) {
        control.setSelectedSegment(index);
    }
}

fn pin_width(view: &NSView, width: f64) {
    view.widthAnchor()
        .constraintEqualToConstant(width)
        .setActive(true);
}

fn stack(
    mtm: MainThreadMarker,
    orientation: NSUserInterfaceLayoutOrientation,
    spacing: f64,
    views: &[&NSView],
) -> Retained<NSStackView> {
    let stack = NSStackView::new(mtm);
    stack.setOrientation(orientation);
    stack.setAlignment(
        if orientation == NSUserInterfaceLayoutOrientation::Vertical {
            NSLayoutAttribute::Leading
        } else {
            NSLayoutAttribute::CenterY
        },
    );
    stack.setSpacing(spacing);
    for view in views {
        stack.addArrangedSubview(view);
    }
    stack
}

fn heading(mtm: MainThreadMarker, title: &str) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(title), mtm);
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label
}

fn wrapping_label(mtm: MainThreadMarker, color: &NSColor) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
    label.setTextColor(Some(color));
    label.setPreferredMaxLayoutWidth(CONTENT_WIDTH);
    label.setSelectable(false);
    label.setHidden(true);
    pin_width(&label, CONTENT_WIDTH);
    label
}

fn segmented_control<'a>(
    mtm: MainThreadMarker,
    segments: impl ExactSizeIterator<Item = (&'a str, &'a str)>,
) -> Retained<NSSegmentedControl> {
    let control = NSSegmentedControl::new(mtm);
    control.setSegmentCount(NSInteger::try_from(segments.len()).unwrap_or_default());
    for (index, (label, tool_tip)) in (0..).zip(segments) {
        control.setLabel_forSegment(&NSString::from_str(label), index);
        if !tool_tip.is_empty() {
            control.setToolTip_forSegment(Some(&NSString::from_str(tool_tip)), index);
        }
    }
    control.setTrackingMode(NSSegmentSwitchTracking::SelectOne);
    control.setSegmentDistribution(NSSegmentDistribution::FillEqually);
    pin_width(&control, CONTENT_WIDTH);
    control
}

fn build_custom_row(
    mtm: MainThreadMarker,
) -> (
    Retained<NSStackView>,
    Retained<NSTextField>,
    Retained<NSPopUpButton>,
) {
    let duration_field =
        NSTextField::textFieldWithString(&NSString::from_str(DEFAULT_DURATION_TEXT), mtm);
    duration_field.setPlaceholderString(Some(&NSString::from_str(DURATION_PLACEHOLDER)));
    pin_width(&duration_field, DURATION_FIELD_WIDTH);

    let unit_popup = NSPopUpButton::new(mtm);
    unit_popup.addItemsWithTitles(&NSArray::from_retained_slice(&[
        NSString::from_str(UNIT_MINUTES_TITLE),
        NSString::from_str(UNIT_HOURS_TITLE),
        NSString::from_str(UNIT_DAYS_TITLE),
    ]));
    unit_popup.selectItemAtIndex(UNIT_HOURS_INDEX);

    let row = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Horizontal,
        SPACING_ROW,
        &[&duration_field, &unit_popup],
    );
    // The field keeps its pinned width; Fill gives the popup the rest of the row.
    row.setDistribution(NSStackViewDistribution::Fill);
    pin_width(&row, CONTENT_WIDTH);
    (row, duration_field, unit_popup)
}

fn build_start_stop_button(mtm: MainThreadMarker) -> Retained<NSButton> {
    #[expect(
        unsafe_code,
        reason = "AppKit control construction accepts optional target/action pointers"
    )]
    // SAFETY: buttonWithTitle_target_action is called on the main thread. Both target and action are None, so no callback ABI is required.
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(&NSString::from_str(TITLE_START), None, None, mtm)
    };
    button.setBezelStyle(NSBezelStyle::Push);
    // Return makes it the default button, which macOS tints with the accent color.
    button.setKeyEquivalent(&NSString::from_str("\r"));
    button.setControlSize(if objc2::available!(macos = 26.0) {
        NSControlSize::ExtraLarge
    } else {
        NSControlSize::Large
    });
    pin_width(&button, CONTENT_WIDTH);
    button
}

fn build_status_view(
    mtm: MainThreadMarker,
) -> (
    Retained<NSStackView>,
    Retained<NSTextField>,
    Retained<NSTextField>,
) {
    let headline_label = wrapping_label(mtm, &NSColor::labelColor());
    #[expect(
        unsafe_code,
        reason = "AppKit exports font weights as immutable foreign statics"
    )]
    // SAFETY: NSFontWeightSemibold is an immutable AppKit constant read on the main thread.
    let weight = unsafe { NSFontWeightSemibold };
    headline_label.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        HEADLINE_FONT_SIZE,
        weight,
    )));
    headline_label.setHidden(false);
    let detail_label = wrapping_label(mtm, &NSColor::secondaryLabelColor());
    detail_label.setHidden(false);
    let status_view = stack(
        mtm,
        NSUserInterfaceLayoutOrientation::Vertical,
        2.0,
        &[&headline_label, &detail_label],
    );
    status_view.setHidden(true);
    (status_view, headline_label, detail_label)
}

/// Hosts `content` in a plain root view, padded and pinned to the top-leading corner.
fn host_content(mtm: MainThreadMarker, content: &NSStackView) -> Retained<NSView> {
    content.setEdgeInsets(NSEdgeInsets {
        top: PADDING_OUTER,
        left: PADDING_OUTER,
        bottom: PADDING_OUTER,
        right: PADDING_OUTER,
    });
    let view = NSView::new(mtm);
    view.addSubview(content);
    content.setTranslatesAutoresizingMaskIntoConstraints(false);
    // Pin only the top edge so extra height never stretches the stack's spacing.
    content
        .topAnchor()
        .constraintEqualToAnchor(&view.topAnchor())
        .setActive(true);
    content
        .leadingAnchor()
        .constraintEqualToAnchor(&view.leadingAnchor())
        .setActive(true);
    view
}

/// Builds the popover content view hierarchy and initializes all controls.
#[must_use]
pub fn build_content_view(mtm: MainThreadMarker) -> PopoverControls {
    let vertical = NSUserInterfaceLayoutOrientation::Vertical;

    let preset_control = segmented_control(
        mtm,
        DurationPreset::ALL.iter().map(|preset| {
            let tool_tip = if *preset == DurationPreset::Unlimited {
                TITLE_NO_TIME_LIMIT
            } else {
                ""
            };
            (preset.label(), tool_tip)
        }),
    );
    let (custom_row, duration_field, unit_popup) = build_custom_row(mtm);
    let duration_header = heading(mtm, TITLE_SECTION_DURATION);
    let duration_section = stack(
        mtm,
        vertical,
        SPACING_ROW,
        &[&duration_header, &preset_control, &custom_row],
    );

    let mode_control = segmented_control(
        mtm,
        AwakeMode::ALL
            .iter()
            .map(|mode| (mode.label(), mode.description())),
    );
    let mode_hint_label = wrapping_label(mtm, &NSColor::secondaryLabelColor());
    mode_hint_label.setFont(Some(&NSFont::systemFontOfSize(
        NSFont::smallSystemFontSize(),
    )));
    let mode_header = heading(mtm, TITLE_SECTION_MODE);
    let mode_section = stack(
        mtm,
        vertical,
        SPACING_ROW,
        &[&mode_header, &mode_control, &mode_hint_label],
    );

    let setup_view = stack(
        mtm,
        vertical,
        SPACING_SECTION,
        &[&duration_section, &mode_section],
    );
    let (status_view, headline_label, detail_label) = build_status_view(mtm);
    let start_stop_button = build_start_stop_button(mtm);
    let error_label = wrapping_label(mtm, &NSColor::systemRedColor());

    let content = stack(
        mtm,
        vertical,
        SPACING_SECTION,
        &[&setup_view, &status_view, &start_stop_button, &error_label],
    );
    content.setCustomSpacing_afterView(SPACING_FOOTER, &start_stop_button);
    let view = host_content(mtm, &content);

    let controls = PopoverControls {
        view,
        content,
        setup_view,
        preset_control,
        custom_row,
        duration_field,
        unit_popup,
        mode_control,
        mode_hint_label,
        status_view,
        headline_label,
        detail_label,
        start_stop_button,
        error_label,
    };
    controls.set_preset(DurationPreset::default());
    controls.set_awake_mode(AwakeMode::default());
    controls.custom_row.setHidden(true);
    let _height = controls.fitted_height();
    controls
}
