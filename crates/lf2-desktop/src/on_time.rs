//! Asks macOS not to slow the program down. After about a minute without a visible window, App Nap
//! lets its timers go off only ten times a second or less. In a match against others that is too
//! late: their games stop and wait for the buttons of this one. The other systems have nothing like
//! it that a game would notice.

#[cfg(target_os = "macos")]
use objc2::{rc::Retained, runtime::ProtocolObject};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, NSString};

/// While it lives, the timers of the program go off on time. The computer may still go to sleep.
pub struct OnTime {
    /// The system ends the activity together with this object.
    #[cfg(target_os = "macos")]
    _activity: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl OnTime {
    pub fn begin() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            _activity: NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                // Without the second one they are up to a few milliseconds late in the background.
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
                    | NSActivityOptions::LatencyCritical,
                &NSString::from_str("A match with other players"),
            ),
        }
    }
}
