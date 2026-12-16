//! Detection of external running sleep-prevention applications.

use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;

/// Known third-party sleep prevention application bundle identifiers and names.
const COMPETING_APPS: &[(&str, &str)] = &[
    ("com.lightheadsw.caffeine", "Caffeine"),
    ("com.if.Amphetamine", "Amphetamine"),
    ("info.marcel-dierkes.KeepingYouAwake", "KeepingYouAwake"),
    ("com.lowtechguys.theine", "Theine"),
    ("com.maclife.lungo", "Lungo"),
];

/// Returns the display name of a known third-party sleep prevention utility that is running.
#[must_use]
pub fn detect_external_conflict() -> Option<&'static str> {
    first_running(COMPETING_APPS, is_running)
}

/// Returns whether any process with this bundle identifier is running in the user session.
#[must_use]
pub fn is_running(bundle_id: &str) -> bool {
    let bundle_ns = NSString::from_str(bundle_id);
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&bundle_ns).count() > 0
}

/// Returns the name of the first `(bundle id, name)` entry whose bundle is running.
fn first_running(
    apps: &[(&str, &'static str)],
    running: impl Fn(&str) -> bool,
) -> Option<&'static str> {
    apps.iter()
        .find(|(bundle_id, _)| running(bundle_id))
        .map(|&(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_running_reports_the_first_running_app_in_order() {
        assert_eq!(
            first_running(COMPETING_APPS, |id| id == "com.if.Amphetamine"
                || id == "com.maclife.lungo"),
            Some("Amphetamine"),
            "the earliest running entry wins"
        );
        assert_eq!(
            first_running(COMPETING_APPS, |_| false),
            None,
            "nothing is reported when no competitor runs"
        );
    }
}
