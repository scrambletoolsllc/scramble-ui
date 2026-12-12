//! Updates from an app's GitHub releases, when the user asks; see docs/UPDATES.md.

mod apply;
mod install;
mod manifest;
mod net;
mod row;
mod text;

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use apply::{Finished, Restart, finished, run_helper, start};
pub use install::{Install, Kind, Notice, detect};
pub use manifest::{File, Manifest, Target};
pub use row::{Effect, Event, Updater};
pub use text::set_language;

/// What the app tells the updater about itself.
#[derive(Debug, Clone, Copy)]
pub struct App {
    /// The name of its binary and release files, such as "prev".
    pub name: &'static str,
    /// The GitHub repository its releases are published in, as "owner/repo".
    pub repo: &'static str,
    pub version: &'static str,
    /// Dev builds never update, or they would install the release over themselves.
    pub production: bool,
    /// The Ed25519 public key its manifests are signed with, in hex.
    pub key: &'static str,
    /// What it ships on macOS.
    pub mac: MacFormat,
    /// The kinds of install it updates itself; the others get a notice.
    pub installs: &'static [Kind],
    /// The command that updates it from the AUR, when `yay -S PACKAGE` isn't it.
    pub arch: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacFormat {
    DiskImage,
    Package,
}

/// A release newer than the running app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: semver::Version,
    pub tag: String,
    /// The release's page, for its notes.
    pub notes: String,
    /// The files to install, or `None` when this install updates another way.
    pub target: Option<Target>,
    /// The signed manifest, which the helper checks again before installing.
    manifest: String,
    signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Error {
    DevBuild,
    /// The latest release has no update manifest.
    NoManifest,
    Network(String),
    /// The manifest's signature is missing or wrong.
    Unsigned,
    /// The manifest is signed but made for another app, or unreadable.
    Malformed,
    /// A download doesn't match the size or hash the manifest gives.
    Damaged,
    /// The user dismissed the password prompt or the installer.
    Canceled,
    /// An installer or tool failed, with its last words.
    Install(String),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::DevBuild => write!(formatter, "dev builds don't update"),
            Error::NoManifest => write!(formatter, "the latest release has no update manifest"),
            Error::Network(error) => write!(formatter, "network: {error}"),
            Error::Unsigned => write!(
                formatter,
                "the update manifest isn't signed with the app's key"
            ),
            Error::Malformed => write!(formatter, "the update manifest doesn't fit this app"),
            Error::Damaged => write!(formatter, "a download doesn't match the manifest"),
            Error::Canceled => write!(formatter, "the installation was canceled"),
            Error::Install(error) | Error::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error.to_string())
    }
}

/// Looks for a release newer than the running app; blocking, so run it off the UI thread.
pub fn check(app: &App, install: &Install) -> Result<Option<Release>, Error> {
    if !app.production {
        return Err(Error::DevBuild);
    }
    let latest = format!("https://github.com/{}/releases/latest/download", app.repo);
    let manifest = net::get(&format!("{latest}/update.json"), MANIFEST_LIMIT)?;
    let signature = net::get(&format!("{latest}/update.json.sig"), SIGNATURE_LIMIT)?;
    let verified = Manifest::verified(&manifest, &signature, app.key)?;
    Ok(newer(app, install, &verified)?.map(|release| Release {
        manifest: String::from_utf8_lossy(&manifest).into_owned(),
        signature: String::from_utf8_lossy(&signature).into_owned(),
        ..release
    }))
}

fn newer(app: &App, install: &Install, manifest: &Manifest) -> Result<Option<Release>, Error> {
    let version = semver::Version::parse(&manifest.version).map_err(|_| Error::Malformed)?;
    let running = semver::Version::parse(app.version).map_err(|_| Error::Malformed)?;
    if manifest.app != app.name {
        return Err(Error::Malformed);
    }
    if version <= running {
        return Ok(None);
    }
    let target = if app.installs.contains(&install.kind()) && install.updatable() {
        manifest.pick(&install.targets())
    } else {
        None
    };
    Ok(Some(Release {
        version,
        tag: manifest.tag.clone(),
        notes: format!(
            "https://github.com/{}/releases/tag/{}",
            app.repo, manifest.tag
        ),
        target,
        manifest: String::new(),
        signature: String::new(),
    }))
}

/// Downloads the release's files into a fresh folder, checking each against the manifest.
pub fn download(
    app: &App,
    release: &Release,
    mut progress: impl FnMut(u64, u64),
) -> Result<Vec<PathBuf>, Error> {
    let Some(target) = &release.target else {
        return Ok(Vec::new());
    };
    let folder = apply::downloads(app.name);
    let _ = std::fs::remove_dir_all(&folder);
    apply::make_private(&folder)?;
    let total = target.files.iter().map(|file| file.size).sum();
    let mut done = 0;
    let mut paths = Vec::new();
    for file in &target.files {
        let url = format!(
            "https://github.com/{}/releases/download/{}/{}",
            app.repo, release.tag, file.name
        );
        let path = folder.join(&file.name);
        let (size, sha256) = net::save(&url, &path, file.size, |received| {
            progress(done + received, total)
        })?;
        if size != file.size || !sha256.eq_ignore_ascii_case(&file.sha256) {
            let _ = std::fs::remove_file(&path);
            return Err(Error::Damaged);
        }
        done += size;
        paths.push(path);
    }
    Ok(paths)
}

const MANIFEST_LIMIT: u64 = 1 << 20;
const SIGNATURE_LIMIT: u64 = 1 << 10;

#[cfg(test)]
mod tests;
