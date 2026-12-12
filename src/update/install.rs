use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::{App, MacFormat};

/// How the running app was installed, which decides how it updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Install {
    WindowsMsi {
        exe: PathBuf,
    },
    WindowsZip {
        exe: PathBuf,
    },
    MacDiskImage {
        bundle: PathBuf,
        writable: bool,
    },
    MacPackage {
        bundle: PathBuf,
    },
    AppImage {
        file: PathBuf,
    },
    /// `prefix` is the folder above `bin`, holding `share`, when there is one.
    Tarball {
        exe: PathBuf,
        prefix: Option<PathBuf>,
        writable: bool,
    },
    Deb {
        flavor: Option<String>,
    },
    Rpm {
        flavor: Option<String>,
    },
    Homebrew,
    Pacman {
        package: String,
        /// Whether a pacman repository has it, or else the AUR.
        repo: bool,
    },
    Flatpak {
        id: String,
    },
    /// A dev build, or a binary no install would put where it is.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    WindowsMsi,
    WindowsZip,
    MacDiskImage,
    MacPackage,
    AppImage,
    /// A tarball's tree, under the folder above its `bin`.
    Tarball,
    /// A binary outside a `bin` folder, so an update replaces only the binary.
    Binary,
    Deb,
    Rpm,
    Homebrew,
    Pacman,
    Flatpak,
    Unknown,
}

impl Install {
    pub fn kind(&self) -> Kind {
        match self {
            Install::WindowsMsi { .. } => Kind::WindowsMsi,
            Install::WindowsZip { .. } => Kind::WindowsZip,
            Install::MacDiskImage { .. } => Kind::MacDiskImage,
            Install::MacPackage { .. } => Kind::MacPackage,
            Install::AppImage { .. } => Kind::AppImage,
            Install::Tarball { prefix: None, .. } => Kind::Binary,
            Install::Tarball { .. } => Kind::Tarball,
            Install::Deb { .. } => Kind::Deb,
            Install::Rpm { .. } => Kind::Rpm,
            Install::Homebrew => Kind::Homebrew,
            Install::Pacman { .. } => Kind::Pacman,
            Install::Flatpak { .. } => Kind::Flatpak,
            Install::Unknown => Kind::Unknown,
        }
    }

    /// Whether the user can replace this install's files.
    pub fn updatable(&self) -> bool {
        !matches!(
            self,
            Install::Tarball {
                writable: false,
                ..
            } | Install::MacDiskImage {
                writable: false,
                ..
            }
        )
    }

    /// Whether installing asks for an administrator's password.
    pub fn needs_password(&self) -> bool {
        matches!(
            self,
            Install::Deb { .. } | Install::Rpm { .. } | Install::MacPackage { .. }
        )
    }

    /// What tells the user how to update an install the app doesn't update itself.
    pub fn notice(&self, app: &App) -> Notice {
        match self {
            Install::Homebrew => Notice::Homebrew(format!("brew upgrade --cask {}", app.name)),
            Install::Flatpak { id } => Notice::Flatpak(format!("flatpak update {id}")),
            Install::Pacman { package, repo } => Notice::Arch(match (repo, app.arch) {
                (true, _) => "sudo pacman -Syu".to_owned(),
                (false, Some(steps)) => steps.to_owned(),
                (false, None) => format!("yay -S {package}"),
            }),
            _ => Notice::Elsewhere,
        }
    }

    /// The manifest targets this install takes, best first.
    pub fn targets(&self) -> Vec<String> {
        let arch = std::env::consts::ARCH;
        let flavored = |kind: &str, flavor: &Option<String>| match flavor {
            Some(flavor) => format!("linux-{arch}-{kind}-{flavor}"),
            None => format!("linux-{arch}-{kind}"),
        };
        match self {
            Install::WindowsMsi { .. } => vec![format!("windows-{arch}-msi")],
            Install::WindowsZip { .. } => vec![format!("windows-{arch}-zip")],
            Install::MacDiskImage { .. } => vec![format!("macos-{arch}-dmg")],
            Install::MacPackage { .. } => vec![format!("macos-{arch}-pkg")],
            Install::AppImage { .. } => vec![format!("linux-{arch}-appimage")],
            Install::Tarball { .. } => vec![format!("linux-{arch}-tarball")],
            Install::Deb { flavor } => vec![flavored("deb", flavor)],
            Install::Rpm { flavor } => vec![flavored("rpm", flavor)],
            Install::Homebrew
            | Install::Pacman { .. }
            | Install::Flatpak { .. }
            | Install::Unknown => Vec::new(),
        }
    }
}

/// How to update an install by hand, with the command to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Homebrew(String),
    Flatpak(String),
    Arch(String),
    Elsewhere,
}

/// What finding the kind of install reads from the system, replaceable in tests.
pub(super) struct Probe<'a> {
    pub os: &'a str,
    pub exe: PathBuf,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub exists: &'a dyn Fn(&Path) -> bool,
    pub writable: &'a dyn Fn(&Path) -> bool,
    /// The trimmed output of a command that succeeded.
    pub run: &'a dyn Fn(&str, &[&str]) -> Option<String>,
}

/// Drops the `\\?\` prefix Windows' canonicalize adds, so a path compares as Windows usually writes it.
pub(super) fn without_verbatim(path: PathBuf) -> PathBuf {
    let plain = path.to_str().and_then(|text| {
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return Some(PathBuf::from(format!(r"\\{share}")));
        }
        text.strip_prefix(r"\\?\")
            .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
            .map(PathBuf::from)
    });
    plain.unwrap_or(path)
}

/// Finds how the running app was installed; it may run package tools, so keep it off the UI thread.
pub fn detect(app: &App) -> Install {
    let Ok(exe) = std::env::current_exe() else {
        return Install::Unknown;
    };
    let exe = without_verbatim(exe.canonicalize().unwrap_or(exe));
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let exists = |path: &Path| path.exists();
    let writable = |folder: &Path| {
        let probe = folder.join(format!(".{}-update-probe", std::process::id()));
        let made = std::fs::File::create_new(&probe).is_ok();
        let _ = std::fs::remove_file(&probe);
        made
    };
    let run = |program: &str, args: &[&str]| {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    classify(
        app,
        &Probe {
            os: std::env::consts::OS,
            exe,
            env: &env,
            exists: &exists,
            writable: &writable,
            run: &run,
        },
    )
}

pub(super) fn classify(app: &App, probe: &Probe) -> Install {
    if !app.production {
        return Install::Unknown;
    }
    let exe = without_verbatim(probe.exe.clone());
    match probe.os {
        "windows" => {
            let programs = (probe.env)("LOCALAPPDATA")
                .map(|local| Path::new(&local).join("Programs").join(app.name));
            let from_msi = programs.is_some_and(|programs| {
                exe.parent().is_some_and(|folder| {
                    folder.to_string_lossy().to_lowercase()
                        == programs.to_string_lossy().to_lowercase()
                })
            });
            if from_msi {
                Install::WindowsMsi { exe }
            } else {
                Install::WindowsZip { exe }
            }
        }
        "macos" => {
            let Some(bundle) = exe
                .ancestors()
                .find(|path| path.extension().is_some_and(|extension| extension == "app"))
                .map(Path::to_path_buf)
            else {
                return Install::Unknown;
            };
            let cask = ["/opt/homebrew/Caskroom", "/usr/local/Caskroom"]
                .iter()
                .any(|caskroom| (probe.exists)(&Path::new(caskroom).join(app.name)));
            if cask {
                Install::Homebrew
            } else {
                match app.mac {
                    MacFormat::DiskImage => {
                        let writable = bundle
                            .parent()
                            .is_some_and(|folder| (probe.writable)(folder));
                        Install::MacDiskImage { bundle, writable }
                    }
                    MacFormat::Package => Install::MacPackage { bundle },
                }
            }
        }
        "linux" => {
            if let Some(id) = (probe.env)("FLATPAK_ID") {
                return Install::Flatpak { id };
            }
            if let Some(file) = (probe.env)("APPIMAGE") {
                return Install::AppImage {
                    file: PathBuf::from(file),
                };
            }
            let path = exe.to_string_lossy();
            if let Some(owner) = (probe.run)("dpkg", &["-S", &path]) {
                let package = owner.split(": ").next().unwrap_or(app.name);
                let version = (probe.run)("dpkg-query", &["-W", "-f", "${Version}", package]);
                return Install::Deb {
                    flavor: version.as_deref().and_then(deb_flavor),
                };
            }
            if let Some(release) = (probe.run)("rpm", &["-qf", "--qf", "%{RELEASE}", &path]) {
                return Install::Rpm {
                    flavor: rpm_flavor(&release),
                };
            }
            if let Some(owner) = (probe.run)("pacman", &["-Qo", &path]) {
                let package = owner
                    .rsplit_once(" is owned by ")
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    .unwrap_or(app.name)
                    .to_owned();
                let repo = (probe.run)("pacman", &["-Si", &package]).is_some();
                return Install::Pacman { package, repo };
            }
            let folder = exe.parent().map(Path::to_path_buf);
            let prefix = folder
                .as_deref()
                .filter(|folder| folder.file_name().is_some_and(|name| name == "bin"))
                .and_then(Path::parent)
                .map(Path::to_path_buf);
            let writable = folder
                .as_deref()
                .is_some_and(|folder| (probe.writable)(folder));
            Install::Tarball {
                exe,
                prefix,
                writable,
            }
        }
        _ => Install::Unknown,
    }
}

/// The distribution a .deb was built for, from a version such as `0.7.1-1~ubuntu24.04`.
pub(super) fn deb_flavor(version: &str) -> Option<String> {
    version
        .rsplit_once('~')
        .map(|(_, flavor)| flavor.to_owned())
        .filter(|flavor| !flavor.is_empty())
}

/// The distribution an .rpm was built for, from a release such as `1.fc44`.
pub(super) fn rpm_flavor(release: &str) -> Option<String> {
    release
        .split_once('.')
        .map(|(_, flavor)| flavor.to_owned())
        .filter(|flavor| !flavor.is_empty())
}
