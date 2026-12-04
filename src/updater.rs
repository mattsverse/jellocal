//! Where checking for and installing an update has got to, and what each step's result changes.
//! The work itself is in `updates`; `app.rs` runs it off the UI thread.

use crate::updates::{Available, Install, Track, Version};

/// What the updater is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Nothing yet this session.
    Idle,
    /// Asking GitHub; `manual` when the user pressed Check for updates.
    Checking { manual: bool },
    /// The newest release is the one running.
    UpToDate,
    /// The last check failed.
    CheckFailed(String),
    /// [`Updater::available`] is newer than the running version.
    Available,
    /// Downloading it: the share done, when the size is known.
    Downloading(Option<u8>),
    /// Installed; it runs once the app restarts.
    Ready,
    /// Installing failed; the release is still available.
    InstallFailed(String),
}

#[derive(Debug)]
pub struct Updater {
    /// How this copy was installed, which decides whether it updates itself.
    pub install: Install,
    pub phase: Phase,
    /// The newest release, once a check found one newer than the running version.
    pub available: Option<Available>,
    /// Whether the update dialog is open.
    pub dialog: bool,
    /// The version whose dialog was closed this session: a later check finding the same one
    /// doesn't open it again.
    pub dismissed: Option<Version>,
}

impl Default for Updater {
    fn default() -> Self {
        Self {
            install: Install::Unsupported,
            phase: Phase::Idle,
            available: None,
            dialog: false,
            dismissed: None,
        }
    }
}

impl Updater {
    pub fn new() -> Self {
        Self {
            install: Install::detect(),
            ..Self::default()
        }
    }

    /// Whether this build looks for updates at all: a release build that knows its repository.
    pub const fn enabled() -> bool {
        !cfg!(debug_assertions) && crate::updates::REPOSITORY.is_some()
    }

    /// Whether a check can start: not while one runs, nor once an update is downloading or in.
    pub const fn can_check(&self) -> bool {
        !matches!(
            self.phase,
            Phase::Checking { .. } | Phase::Downloading(_) | Phase::Ready
        )
    }

    /// Whether the update can be downloaded and installed now.
    pub const fn can_install(&self) -> bool {
        self.install.can_install()
            && self.available.is_some()
            && matches!(self.phase, Phase::Available | Phase::InstallFailed(_))
    }

    /// Takes in a check's result. A newer release opens the dialog, unless it was closed for that
    /// release already and nobody asked for this check.
    pub fn checked(&mut self, result: Result<Option<Available>, String>) {
        let manual = matches!(self.phase, Phase::Checking { manual: true });
        match result {
            Ok(Some(available)) => {
                if manual || self.dismissed != Some(available.latest.version) {
                    self.dialog = true;
                }
                self.available = Some(available);
                self.phase = Phase::Available;
            }
            Ok(None) => {
                self.available = None;
                self.dialog = false;
                self.phase = Phase::UpToDate;
            }
            Err(error) => {
                // A release found earlier can still be installed.
                self.phase = if self.available.is_some() {
                    Phase::Available
                } else {
                    Phase::CheckFailed(error)
                };
            }
        }
    }

    /// Closes the dialog; the same release won't open it again this session.
    pub fn dismiss(&mut self) {
        self.dialog = false;
        self.dismissed = self.available.as_ref().map(|a| a.latest.version);
    }

    /// The version on offer, if any.
    pub fn latest(&self) -> Option<String> {
        self.available
            .as_ref()
            .map(|a| a.latest.version.to_string())
    }

    /// What the settings say about updates.
    pub fn status(&self) -> String {
        match (&self.phase, self.latest()) {
            (Phase::Idle, _) => String::new(),
            (Phase::Checking { .. }, _) => "Checking for updates…".into(),
            (Phase::UpToDate, _) => "Jellocal is up to date.".into(),
            (Phase::CheckFailed(error), _) => format!("Couldn't check for updates: {error}"),
            (Phase::Downloading(Some(percent)), Some(v)) => {
                format!("Downloading Jellocal {v}… {percent}%")
            }
            (Phase::Downloading(_), Some(v)) => format!("Downloading Jellocal {v}…"),
            (Phase::Ready, Some(v)) => {
                format!("Jellocal {v} is installed. Restart to start using it.")
            }
            (Phase::InstallFailed(error), _) => format!("Couldn't install the update: {error}"),
            (_, Some(v)) => format!("Jellocal {v} is available."),
            (_, None) => String::new(),
        }
    }
}

/// The track a build follows until one is picked in Settings: a nightly build stays on
/// nightlies, anything else on releases.
pub fn default_track() -> Track {
    if crate::updates::current().is_nightly() {
        Track::Nightly
    } else {
        Track::Stable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available(version: &str) -> Available {
        let listed = serde_json::json!([{
            "tag_name": format!("v{version}"),
            "body": "",
            "html_url": "https://github.com/owner/jellocal/releases",
            "draft": false,
            "prerelease": false,
            "assets": [],
        }]);
        Available::from_listing_for_tests(listed)
    }

    #[test]
    fn a_failed_check_keeps_an_update_found_earlier() {
        let mut u = Updater {
            phase: Phase::Checking { manual: false },
            ..Updater::default()
        };
        u.checked(Err("offline".into()));
        assert_eq!(
            u.phase,
            Phase::CheckFailed("offline".into()),
            "nothing found yet"
        );

        let mut u = Updater {
            available: Some(available("0.2.0")),
            ..Updater::default()
        };
        u.checked(Err("offline".into()));
        assert_eq!(u.phase, Phase::Available, "the earlier find stays");
    }

    #[test]
    fn a_new_release_opens_the_dialog_once() {
        let mut u = Updater {
            phase: Phase::Checking { manual: false },
            ..Updater::default()
        };
        u.checked(Ok(Some(available("0.2.0"))));
        assert!(u.dialog, "a new release opens it");

        u.dismiss();
        u.phase = Phase::Checking { manual: false };
        u.checked(Ok(Some(available("0.2.0"))));
        assert!(
            !u.dialog,
            "a background check finding it again leaves it closed"
        );

        u.phase = Phase::Checking { manual: true };
        u.checked(Ok(Some(available("0.2.0"))));
        assert!(u.dialog, "Check for updates shows it again");

        u.dismiss();
        u.phase = Phase::Checking { manual: false };
        u.checked(Ok(Some(available("0.3.0"))));
        assert!(u.dialog, "a newer release opens it");

        u.phase = Phase::Checking { manual: false };
        u.checked(Ok(None));
        assert!(!u.dialog, "a release gone from GitHub closes it");
    }

    #[test]
    fn checks_wait_for_an_install() {
        let mut u = Updater::default();
        assert!(u.can_check(), "idle");
        for phase in [
            Phase::Checking { manual: true },
            Phase::Downloading(None),
            Phase::Ready,
        ] {
            u.phase = phase;
            assert!(!u.can_check(), "{:?}", u.phase);
        }
    }

    #[test]
    fn only_copies_that_update_themselves_install() {
        let mut u = Updater {
            phase: Phase::Available,
            available: Some(available("0.2.0")),
            ..Updater::default()
        };
        assert!(!u.can_install(), "unsupported install");
        u.install = Install::App {
            bundle: "/Applications/Jellocal.app".into(),
        };
        assert!(u.can_install(), "app bundle");
        u.phase = Phase::Downloading(None);
        assert!(!u.can_install(), "already downloading");
    }

    #[test]
    fn status_names_the_version() {
        let mut u = Updater {
            phase: Phase::Downloading(Some(42)),
            available: Some(available("0.2.0")),
            ..Updater::default()
        };
        assert_eq!(u.status(), "Downloading Jellocal 0.2.0… 42%");
        u.phase = Phase::Ready;
        assert_eq!(
            u.status(),
            "Jellocal 0.2.0 is installed. Restart to start using it."
        );
    }
}
