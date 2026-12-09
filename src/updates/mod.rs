//! Keeping Jellocal up to date from its GitHub releases, the way Postden does.
//!
//! - [`check`]: whether a release newer than the running version is out, with what changed in
//!   every release since ([`Available::changelog`]). On the nightly [`Track`], so are the
//!   nightly builds leading up to the next release.
//! - [`Install`]: how the running copy was installed, which decides whether Jellocal can
//!   update it or the user does, through their package manager.
//! - [`install`]: downloads the newest release, checks it against the release's `SHA256SUMS`
//!   (and on macOS, its Developer ID signature and notarization, from the same team as the
//!   running app), and puts it in place of the running copy, which picks it up once restarted.
//!
//! CI compiles in the repository (`JELLOCAL_REPOSITORY`) and the version it built
//! (`JELLOCAL_VERSION`, which a nightly's tag sets). A build without the repository, such as any
//! local one, never updates itself.

mod install;
mod release;
mod version;

use std::io::Read as _;
use std::time::Duration;

pub use install::{Install, clean_up};
pub use release::{Available, Track};
pub use version::Version;

/// Where releases are published, `owner/name`.
pub const REPOSITORY: Option<&str> = match option_env!("JELLOCAL_REPOSITORY") {
    Some(r) if !r.is_empty() => Some(r),
    _ => None,
};

/// How many releases [`check`] reads: enough to gather every changelog since an old version.
const LISTED: usize = 30;

/// How often a running app looks for a new release.
pub const CHECK_EVERY: Duration = Duration::from_hours(6);

/// The running version: the one CI built it as, such as a nightly's, else the crate's.
pub fn current() -> Version {
    option_env!("JELLOCAL_VERSION")
        .filter(|v| !v.is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .parse()
        .unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
            nightly: None,
        })
}

/// Why checking for or installing an update failed, phrased for the user.
#[derive(Debug)]
pub enum Error {
    Http(String),
    Json(String),
    Io(std::io::Error),
    NoAsset,
    /// The release is gone from GitHub, as an older nightly is once newer ones are out.
    Gone,
    NoChecksum(String),
    ChecksumMismatch,
    NotWritable {
        path: String,
        source: std::io::Error,
    },
    CantInstall,
    Install(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(e) => write!(f, "couldn't reach GitHub: {e}"),
            Self::Json(e) => write!(f, "GitHub sent releases Jellocal can't read: {e}"),
            Self::Io(e) => write!(f, "{e}"),
            Self::NoAsset => write!(f, "this release has no download for this computer"),
            Self::Gone => write!(
                f,
                "this update is no longer available; check for updates again"
            ),
            Self::NoChecksum(name) => write!(f, "the release has no checksum for {name}"),
            Self::ChecksumMismatch => {
                write!(
                    f,
                    "the download was corrupted or tampered with: its checksum doesn't match"
                )
            }
            Self::NotWritable { path, source } => write!(f, "can't write to {path}: {source}"),
            Self::CantInstall => write!(f, "this copy of Jellocal can't update itself"),
            Self::Install(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl Error {
    fn not_writable(path: &std::path::Path, source: std::io::Error) -> Self {
        Self::NotWritable {
            path: path.display().to_string(),
            source,
        }
    }

    /// A failed request: [`Error::Gone`] when GitHub no longer has the file.
    fn request(e: ureq::Error) -> Self {
        match e {
            ureq::Error::StatusCode(404) => Self::Gone,
            other => Self::Http(other.to_string()),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

fn agent(timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        // GitHub's API refuses requests without one.
        .user_agent(concat!("Jellocal/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(timeout)
        .timeout_per_read(Some(Duration::from_mins(2)))
        .build()
        .new_agent()
}

/// The newest release on `track` if it's newer than `current`, with every changelog since
/// `current`. `None` when `current` is the newest, or this build doesn't know its repository.
/// Blocks; call off the UI thread.
pub fn check(current: Version, track: Track) -> Result<Option<Available>> {
    let Some(repository) = REPOSITORY else {
        return Ok(None);
    };
    check_repository(repository, current, track)
}

fn check_repository(repository: &str, current: Version, track: Track) -> Result<Option<Available>> {
    let url = format!("https://api.github.com/repos/{repository}/releases?per_page={LISTED}");
    let body = agent(Some(Duration::from_secs(30)))
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(Error::request)?
        .body_mut()
        .read_to_vec()
        .map_err(Error::request)?;
    let listed = serde_json::from_slice(&body).map_err(|e| Error::Json(e.to_string()))?;
    Ok(release::newer(listed, current, track))
}

/// Downloads `available`'s newest release for this computer, checks it, and puts it in place of
/// the running copy. `progress` hears the share downloaded so far, 0 to 100, when the size is
/// known. Restart the app to run the new version. Blocks; call off the UI thread.
pub fn install(available: &Available, install: &Install, progress: impl Fn(u8)) -> Result<()> {
    if !install.can_install() {
        return Err(Error::CantInstall);
    }
    let release = &available.latest;
    let name = install::Platform::CURRENT
        .and_then(|p| install::asset_name(release.version, p))
        .ok_or(Error::NoAsset)?;
    let archive = download_verified(release, &name, progress)?;
    install::replace(install, &archive)
}

/// Downloads `release`'s asset `name` and checks it against the release's `SHA256SUMS`.
fn download_verified(
    release: &release::Release,
    name: &str,
    progress: impl Fn(u8),
) -> Result<Vec<u8>> {
    let asset = release.asset(name).ok_or(Error::NoAsset)?;
    let sums = release
        .asset("SHA256SUMS")
        .ok_or_else(|| Error::NoChecksum(name.to_owned()))?;

    let agent = agent(None);
    let sums = agent
        .get(&sums.url)
        .call()
        .map_err(Error::request)?
        .body_mut()
        .read_to_string()
        .map_err(Error::request)?;
    let expected = install::expected_sum(&sums, name)
        .ok_or_else(|| Error::NoChecksum(name.to_owned()))?
        .to_ascii_lowercase();

    let response = agent.get(&asset.url).call().map_err(Error::request)?;
    let size = response.body().content_length().filter(|&n| n > 0);
    let mut reader = response.into_body().into_reader();
    let mut archive = Vec::with_capacity(size.and_then(|n| usize::try_from(n).ok()).unwrap_or(0));
    let mut buffer = vec![0; 256 * 1024];
    let mut reported = None;
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        archive.extend_from_slice(&buffer[..n]);
        if let Some(size) = size {
            let done = u64::try_from(archive.len()).unwrap_or(u64::MAX);
            let percent = u8::try_from((done.saturating_mul(100) / size).min(100)).unwrap_or(100);
            if reported != Some(percent) {
                reported = Some(percent);
                progress(percent);
            }
        }
    }
    if install::sha256(&archive) != expected {
        return Err(Error::ChecksumMismatch);
    }
    Ok(archive)
}

/// Starts the installed copy again; the caller then quits this one.
pub fn relaunch(install: &Install) -> std::io::Result<()> {
    match install {
        Install::App { bundle } => std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .spawn()
            .map(drop),
        Install::Binary { exe } => std::process::Command::new(exe).spawn().map(drop),
        _ => Err(std::io::Error::other("this copy can't restart itself")),
    }
}

/// Against a real repository that publishes releases the same way (Postden's, for one). Skipped
/// unless `JELLOCAL_TEST_UPDATE_REPOSITORY` is set, such as to `mattsverse/postden`.
#[cfg(test)]
mod live_tests {
    use super::*;

    fn has_extension(name: &str, ext: &str) -> bool {
        std::path::Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    }

    #[test]
    fn finds_a_release_and_downloads_a_verified_asset() {
        let Ok(repository) = std::env::var("JELLOCAL_TEST_UPDATE_REPOSITORY") else {
            eprintln!("skipped: JELLOCAL_TEST_UPDATE_REPOSITORY not set");
            return;
        };
        let old: Version = "0.0.1".parse().unwrap();
        let available = check_repository(&repository, old, Track::Stable)
            .unwrap()
            .expect("a release");
        let latest = &available.latest;
        eprintln!(
            "latest {} with {} changelogs",
            latest.version,
            available.changes.len()
        );
        assert!(
            !latest.version.is_nightly(),
            "the stable track offers releases only"
        );
        assert!(
            latest.asset("SHA256SUMS").is_some(),
            "releases carry their checksums"
        );
        let again = check_repository(&repository, latest.version, Track::Stable).unwrap();
        assert!(again.is_none(), "the newest release is up to date");

        let name = latest
            .assets
            .iter()
            .map(|a| a.name.clone())
            .find(|n| has_extension(n, "deb"))
            .expect("a .deb asset");
        let percents = std::sync::Mutex::new(Vec::new());
        let bytes = download_verified(latest, &name, |p| percents.lock().unwrap().push(p)).unwrap();
        eprintln!("downloaded and verified {name}: {} bytes", bytes.len());
        assert_eq!(
            percents.into_inner().unwrap().last(),
            Some(&100),
            "progress reaches 100%"
        );

        // A download that doesn't match its checksum is refused: fetch another file in its place.
        let mut tampered = latest.clone();
        let other = tampered
            .assets
            .iter()
            .find(|a| has_extension(&a.name, "rpm"))
            .cloned();
        let asset = tampered.assets.iter_mut().find(|a| a.name == name);
        if let (Some(asset), Some(other)) = (asset, other) {
            asset.url = other.url;
            let result = download_verified(&tampered, &name, |_| {});
            assert!(matches!(result, Err(Error::ChecksumMismatch)), "{result:?}");
        }
    }
}
