use std::path::{Path, PathBuf};

use ring::signature::{Ed25519KeyPair, KeyPair};

use super::install::{Probe, classify, deb_flavor, rpm_flavor, without_verbatim};
use super::manifest::hex_encode;
use super::*;

const HASH: &str = "4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba";

fn key_pair() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

fn public_key() -> String {
    hex_encode(key_pair().public_key().as_ref())
}

fn sign(bytes: &[u8]) -> Vec<u8> {
    hex_encode(key_pair().sign(bytes).as_ref()).into_bytes()
}

fn manifest_json(app: &str, version: &str, file: &str) -> Vec<u8> {
    let arch = std::env::consts::ARCH;
    format!(
        r#"{{"app":"{app}","version":"{version}","tag":"v{version}","targets":{{
            "linux-{arch}-tarball":[{{"name":"{file}","size":10,"sha256":"{HASH}"}}],
            "linux-{arch}-deb-ubuntu24.04":[
                {{"name":"plaa.deb","size":10,"sha256":"{HASH}"}},
                {{"name":"avb-endpointd.deb","size":20,"sha256":"{HASH}"}}]}}}}"#
    )
    .into_bytes()
}

fn app(installs: &'static [Kind]) -> App {
    App {
        name: "prev",
        repo: "scrambletools/prev",
        version: "2.4.2",
        production: true,
        key: "",
        mac: MacFormat::DiskImage,
        installs,
        arch: None,
    }
}

#[test]
fn a_signed_manifest_reads() {
    let bytes = manifest_json("prev", "2.4.3", "prev.tar.gz");
    let manifest = Manifest::verified(&bytes, &sign(&bytes), &public_key()).unwrap();
    assert_eq!(manifest.version, "2.4.3");
    assert_eq!(manifest.targets.len(), 2);
}

#[test]
fn a_changed_manifest_or_another_key_is_refused() {
    let bytes = manifest_json("prev", "2.4.3", "prev.tar.gz");
    let signature = sign(&bytes);
    let mut changed = bytes.clone();
    changed[10] ^= 1;
    assert_eq!(
        Manifest::verified(&changed, &signature, &public_key()),
        Err(Error::Unsigned)
    );
    let other = hex_encode(
        Ed25519KeyPair::from_seed_unchecked(&[8; 32])
            .unwrap()
            .public_key()
            .as_ref(),
    );
    assert_eq!(
        Manifest::verified(&bytes, &signature, &other),
        Err(Error::Unsigned)
    );
    assert_eq!(
        Manifest::verified(&bytes, b"not hex", &public_key()),
        Err(Error::Unsigned)
    );
    assert_eq!(
        Manifest::verified(&bytes, &signature, "abcd"),
        Err(Error::Unsigned)
    );
}

#[test]
fn a_file_name_must_stay_in_its_folder() {
    for name in ["../prev", "dir/prev", ".prev", "C:prev", ""] {
        let bytes = manifest_json("prev", "2.4.3", name);
        assert_eq!(
            Manifest::verified(&bytes, &sign(&bytes), &public_key()),
            Err(Error::Malformed),
            "{name}"
        );
    }
}

#[test]
fn only_a_newer_release_for_this_app_counts() {
    let bytes = manifest_json("prev", "2.4.3", "prev.tar.gz");
    let manifest = Manifest::verified(&bytes, &sign(&bytes), &public_key()).unwrap();
    let tarball = Install::Tarball {
        exe: PathBuf::from("/home/user/.local/bin/prev"),
        prefix: Some(PathBuf::from("/home/user/.local")),
        writable: true,
    };
    let release = newer(&app(&[Kind::Tarball]), &tarball, &manifest)
        .unwrap()
        .unwrap();
    assert_eq!(release.version, semver::Version::new(2, 4, 3));
    assert_eq!(
        release.notes,
        "https://github.com/scrambletools/prev/releases/tag/v2.4.3"
    );
    let target = release.target.unwrap();
    assert_eq!(target.files[0].name, "prev.tar.gz");

    let mut current = app(&[Kind::Tarball]);
    current.version = "2.4.3";
    assert_eq!(newer(&current, &tarball, &manifest), Ok(None));
    current.version = "2.10.0";
    assert_eq!(newer(&current, &tarball, &manifest), Ok(None));

    let mut plaa = app(&[Kind::Tarball]);
    plaa.name = "plaa";
    assert_eq!(newer(&plaa, &tarball, &manifest), Err(Error::Malformed));
}

#[test]
fn an_install_the_app_doesnt_update_gets_no_files() {
    let bytes = manifest_json("prev", "2.4.3", "prev.tar.gz");
    let manifest = Manifest::verified(&bytes, &sign(&bytes), &public_key()).unwrap();
    let tarball = Install::Tarball {
        exe: PathBuf::from("/usr/bin/prev"),
        prefix: Some(PathBuf::from("/usr")),
        writable: false,
    };
    let release = newer(&app(&[Kind::Tarball]), &tarball, &manifest)
        .unwrap()
        .unwrap();
    assert_eq!(release.target, None);
    let release = newer(&app(&[Kind::Deb]), &Install::Homebrew, &manifest)
        .unwrap()
        .unwrap();
    assert_eq!(release.target, None);
}

#[test]
fn a_lone_binary_updates_only_for_an_app_that_lists_it() {
    let bytes = manifest_json("prev", "2.4.3", "prev.tar.gz");
    let manifest = Manifest::verified(&bytes, &sign(&bytes), &public_key()).unwrap();
    let lone = Install::Tarball {
        exe: PathBuf::from("/home/user/apps/prev"),
        prefix: None,
        writable: true,
    };
    assert_eq!(lone.kind(), Kind::Binary);
    let release = newer(&app(&[Kind::Tarball]), &lone, &manifest)
        .unwrap()
        .unwrap();
    assert_eq!(release.target, None);
    let release = newer(&app(&[Kind::Tarball, Kind::Binary]), &lone, &manifest)
        .unwrap()
        .unwrap();
    assert_eq!(release.target.unwrap().files[0].name, "prev.tar.gz");
}

#[test]
fn a_deb_takes_its_own_flavor_and_every_file_of_it() {
    let bytes = manifest_json("prev", "2.4.3", "prev.tar.gz");
    let manifest = Manifest::verified(&bytes, &sign(&bytes), &public_key()).unwrap();
    let installs = &[Kind::Deb];
    let ubuntu = Install::Deb {
        flavor: Some("ubuntu24.04".to_owned()),
    };
    let target = newer(&app(installs), &ubuntu, &manifest)
        .unwrap()
        .unwrap()
        .target
        .unwrap();
    assert_eq!(target.files.len(), 2);
    let debian = Install::Deb {
        flavor: Some("debian13".to_owned()),
    };
    let release = newer(&app(installs), &debian, &manifest).unwrap().unwrap();
    assert_eq!(release.target, None);
}

#[test]
fn flavors_come_from_package_versions() {
    assert_eq!(
        deb_flavor("0.7.1-1~ubuntu24.04").as_deref(),
        Some("ubuntu24.04")
    );
    assert_eq!(deb_flavor("2.4.2-1"), None);
    assert_eq!(rpm_flavor("1.fc44").as_deref(), Some("fc44"));
    assert_eq!(rpm_flavor("1"), None);
}

struct System {
    os: &'static str,
    exe: &'static str,
    env: Vec<(&'static str, &'static str)>,
    exists: Vec<&'static str>,
    writable: bool,
    /// Commands that succeed, as "program first-argument", with their output.
    commands: Vec<(&'static str, &'static str)>,
}

impl System {
    fn new(os: &'static str, exe: &'static str) -> Self {
        Self {
            os,
            exe,
            env: Vec::new(),
            exists: Vec::new(),
            writable: true,
            commands: Vec::new(),
        }
    }

    fn classify(&self, app: &App) -> Install {
        let env = |name: &str| {
            self.env
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        let exists = |path: &Path| self.exists.iter().any(|known| Path::new(known) == path);
        let writable = |_: &Path| self.writable;
        let run = |program: &str, args: &[&str]| {
            let call = format!("{program} {}", args.first().unwrap_or(&""));
            self.commands
                .iter()
                .find(|(known, _)| *known == call)
                .map(|(_, output)| output.to_string())
        };
        classify(
            app,
            &Probe {
                os: self.os,
                exe: PathBuf::from(self.exe),
                env: &env,
                exists: &exists,
                writable: &writable,
                run: &run,
            },
        )
    }
}

#[test]
fn linux_installs_are_told_apart_by_who_owns_the_binary() {
    let prev = app(&[]);
    let mut system = System::new("linux", "/usr/bin/prev");
    system.commands = vec![
        ("dpkg -S", "prev: /usr/bin/prev"),
        ("dpkg-query -W", "0.7.1-1~ubuntu24.04"),
    ];
    assert_eq!(
        system.classify(&prev),
        Install::Deb {
            flavor: Some("ubuntu24.04".to_owned())
        }
    );

    system.commands = vec![("rpm -qf", "1.fc44")];
    assert_eq!(
        system.classify(&prev),
        Install::Rpm {
            flavor: Some("fc44".to_owned())
        }
    );

    system.commands = vec![("pacman -Qo", "/usr/bin/prev is owned by prev-bin 2.4.2-1")];
    let aur = system.classify(&prev);
    assert_eq!(
        aur,
        Install::Pacman {
            package: "prev-bin".to_owned(),
            repo: false
        }
    );
    assert_eq!(
        aur.notice(&prev),
        Notice::Arch("yay -S prev-bin".to_owned())
    );
    system.commands.push(("pacman -Si", "Repository : omarchy"));
    assert_eq!(
        system.classify(&prev).notice(&prev),
        Notice::Arch("sudo pacman -Syu".to_owned())
    );

    system.commands = Vec::new();
    system.writable = false;
    assert_eq!(
        system.classify(&prev),
        Install::Tarball {
            exe: PathBuf::from("/usr/bin/prev"),
            prefix: Some(PathBuf::from("/usr")),
            writable: false,
        }
    );
}

#[test]
fn appimage_flatpak_and_unpacked_copies() {
    let prev = app(&[]);
    let mut system = System::new("linux", "/tmp/.mount_prevXyz/usr/bin/prev");
    system.env = vec![("APPIMAGE", "/home/user/Apps/prev.AppImage")];
    assert_eq!(
        system.classify(&prev),
        Install::AppImage {
            file: PathBuf::from("/home/user/Apps/prev.AppImage")
        }
    );
    system.env = vec![("FLATPAK_ID", "run.prev.Prev")];
    let flatpak = system.classify(&prev);
    assert_eq!(
        flatpak.notice(&prev),
        Notice::Flatpak("flatpak update run.prev.Prev".to_owned())
    );

    let system = System::new("linux", "/home/user/apps/prev");
    assert_eq!(
        system.classify(&prev),
        Install::Tarball {
            exe: PathBuf::from("/home/user/apps/prev"),
            prefix: None,
            writable: true
        }
    );
}

#[test]
fn windows_msi_installs_are_in_programs() {
    let prev = app(&[]);
    let mut system = System::new("windows", "/Users/Pat/AppData/Local/Programs/PREV/prev.exe");
    system.env = vec![("LOCALAPPDATA", "/Users/Pat/AppData/Local")];
    assert!(matches!(system.classify(&prev), Install::WindowsMsi { .. }));
    system.exe = "/portable/prev/prev.exe";
    assert!(matches!(system.classify(&prev), Install::WindowsZip { .. }));
}

#[test]
fn windows_paths_lose_the_verbatim_prefix_canonicalize_adds() {
    let plain = |text: &str| without_verbatim(PathBuf::from(text));
    assert_eq!(
        plain(r"\\?\C:\Users\Pat\AppData\Local\Programs\prev\prev.exe"),
        PathBuf::from(r"C:\Users\Pat\AppData\Local\Programs\prev\prev.exe")
    );
    assert_eq!(
        plain(r"\\?\UNC\server\share\prev\prev.exe"),
        PathBuf::from(r"\\server\share\prev\prev.exe")
    );
    assert_eq!(
        plain(r"\\?\Volume{1234}\prev.exe"),
        PathBuf::from(r"\\?\Volume{1234}\prev.exe")
    );
    assert_eq!(plain("/usr/bin/prev"), PathBuf::from("/usr/bin/prev"));
}

#[cfg(windows)]
#[test]
fn a_verbatim_path_in_programs_is_still_an_msi_install() {
    let prev = app(&[]);
    let mut system = System::new(
        "windows",
        r"\\?\C:\Users\Pat\AppData\Local\Programs\prev\prev.exe",
    );
    system.env = vec![("LOCALAPPDATA", r"C:\Users\Pat\AppData\Local")];
    assert!(matches!(system.classify(&prev), Install::WindowsMsi { .. }));
}

#[test]
fn mac_installs_follow_what_the_app_ships_unless_homebrew_has_it() {
    let mut prev = app(&[]);
    let system = System::new("macos", "/Applications/prev.app/Contents/MacOS/prev");
    assert_eq!(
        system.classify(&prev),
        Install::MacDiskImage {
            bundle: PathBuf::from("/Applications/prev.app"),
            writable: true,
        }
    );
    prev.mac = MacFormat::Package;
    assert!(matches!(system.classify(&prev), Install::MacPackage { .. }));
    let mut system = System::new("macos", "/Applications/prev.app/Contents/MacOS/prev");
    system.exists = vec!["/opt/homebrew/Caskroom/prev"];
    assert_eq!(system.classify(&prev), Install::Homebrew);
    let system = System::new("macos", "/Users/pat/prev/target/release/prev");
    assert_eq!(system.classify(&prev), Install::Unknown);
}

#[test]
fn dev_builds_never_update() {
    let mut prev = app(&[Kind::Tarball]);
    prev.production = false;
    let system = System::new("linux", "/home/user/Development/prev/target/debug/prev");
    assert_eq!(system.classify(&prev), Install::Unknown);
    assert_eq!(check(&prev, &Install::Unknown), Err(Error::DevBuild));
}

#[test]
fn targets_name_the_processor() {
    let arch = std::env::consts::ARCH;
    let deb = Install::Deb { flavor: None };
    assert_eq!(deb.targets(), vec![format!("linux-{arch}-deb")]);
    let pkg = Install::MacPackage {
        bundle: PathBuf::new(),
    };
    assert_eq!(pkg.targets(), vec![format!("macos-{arch}-pkg")]);
    assert!(Install::Homebrew.targets().is_empty());
}

#[test]
fn the_release_script_signs_what_the_app_reads() {
    let key = include_str!("fixture/key.hex").trim();
    let manifest = Manifest::verified(
        include_bytes!("fixture/update.json"),
        include_bytes!("fixture/update.json.sig"),
        key,
    )
    .unwrap();
    assert_eq!(manifest.tag, "v2.4.3");
    assert_eq!(manifest.targets["linux-x86_64-deb"].len(), 2);
}

/// Each message's key and the `{ $variables }` its text uses.
fn messages(
    source: &str,
) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
    let mut messages = std::collections::BTreeMap::new();
    for line in source.lines().filter(|line| !line.starts_with('#')) {
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let variables = value
            .split("{ $")
            .skip(1)
            .filter_map(|rest| rest.split_once(' ').map(|(name, _)| name.to_owned()))
            .collect();
        messages.insert(key.to_owned(), variables);
    }
    messages
}

#[test]
fn every_language_folder_is_built_in_and_matches_english() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n");
    let mut folders: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    folders.sort();
    let mut listed: Vec<String> = super::text::CATALOGS
        .iter()
        .map(|(tag, _)| tag.to_string())
        .collect();
    listed.sort();
    assert_eq!(folders, listed);
    let english = messages(include_str!("../../i18n/en/update.ftl"));
    for (tag, source) in super::text::CATALOGS {
        let resource = fluent_bundle::FluentResource::try_new(source.to_string());
        assert!(resource.is_ok(), "{tag} doesn't parse");
        let translated = messages(source);
        if *tag != "en-GB" {
            assert_eq!(
                translated.keys().collect::<Vec<_>>(),
                english.keys().collect::<Vec<_>>(),
                "{tag}"
            );
        }
        for (key, variables) in translated {
            assert_eq!(Some(&variables), english.get(&key), "{tag} {key}");
        }
    }
}

#[test]
fn text_follows_the_language_and_falls_back_to_english() {
    super::text::set_language("en");
    assert_eq!(
        super::text::text(
            "update-available",
            &[("app", "prev".into()), ("version", "2.4.3".into())]
        ),
        "prev 2.4.3 is available."
    );
    assert_eq!(super::text::text("update-check", &[]), "Check for Updates");
    super::text::set_language("en-GB");
    assert_eq!(super::text::text("update-check", &[]), "Check for Updates");
    super::text::set_language("xx");
    assert_eq!(super::text::text("update-section", &[]), "Updates");
    super::text::set_language("en");
}

#[test]
fn a_desktop_entry_keeps_the_full_path_it_had() {
    let new = "[Desktop Entry]\nName=prev\nExec=prev %F\nTryExec=prev\n";
    let exe = Path::new("/home/pat/.local/bin/prev");
    let old = "[Desktop Entry]\nExec=/home/pat/.local/bin/prev %F\n";
    assert_eq!(
        super::apply::desktop_entry(new, Some(old), "prev", exe),
        "[Desktop Entry]\nName=prev\nExec=/home/pat/.local/bin/prev %F\nTryExec=/home/pat/.local/bin/prev\n"
    );
    assert_eq!(
        super::apply::desktop_entry(new, Some("Exec=prev %F"), "prev", exe),
        new
    );
    assert_eq!(super::apply::desktop_entry(new, None, "prev", exe), new);
    let spaced = Path::new("/home/pat/my apps/bin/prev");
    assert!(
        super::apply::desktop_entry(new, Some(old), "prev", spaced)
            .contains("Exec=\"/home/pat/my apps/bin/prev\" %F")
    );
}

#[test]
fn only_a_valid_signature_by_the_company_passes_on_windows() {
    let subject = "CN=Scramble Tools LLC, O=Scramble Tools LLC, L=Austin, S=Texas, C=US";
    assert!(super::apply::signed_by_us(&format!("Valid|{subject}")));
    assert!(!super::apply::signed_by_us(&format!(
        "HashMismatch|{subject}"
    )));
    assert!(!super::apply::signed_by_us(
        "Valid|CN=Scramble Tools LLC Fake, O=Other"
    ));
    assert!(!super::apply::signed_by_us("NotSigned|"));
}

#[test]
fn a_finished_update_survives_the_restart() {
    let finished = Finished {
        version: "2.4.3".to_owned(),
        result: Err(Error::Install("dpkg: error".to_owned())),
    };
    let json = serde_json::to_vec(&finished).unwrap();
    assert_eq!(serde_json::from_slice::<Finished>(&json).unwrap(), finished);
}

#[cfg(unix)]
#[test]
fn a_tarball_replaces_the_files_under_its_prefix() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree/usr");
    std::fs::create_dir_all(tree.join("bin")).unwrap();
    std::fs::create_dir_all(tree.join("share/applications")).unwrap();
    std::fs::write(tree.join("bin/prev"), "new binary").unwrap();
    std::fs::set_permissions(
        tree.join("bin/prev"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(
        tree.join("share/applications/run.prev.Prev.desktop"),
        "[Desktop Entry]\nExec=prev %F\n",
    )
    .unwrap();
    let archive = scratch.path().join("prev.tar.gz");
    let packed = std::process::Command::new("tar")
        .arg("-C")
        .arg(scratch.path().join("tree"))
        .args(["-czf"])
        .arg(&archive)
        .arg("usr")
        .status()
        .unwrap();
    assert!(packed.success());

    let prefix = scratch.path().join("home/.local");
    std::fs::create_dir_all(prefix.join("bin")).unwrap();
    std::fs::create_dir_all(prefix.join("share/applications")).unwrap();
    let exe = prefix.join("bin/prev");
    std::fs::write(&exe, "old binary").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let entry = prefix.join("share/applications/run.prev.Prev.desktop");
    std::fs::write(
        &entry,
        format!("[Desktop Entry]\nExec={} %F\n", exe.display()),
    )
    .unwrap();
    std::fs::write(prefix.join("share/keep.txt"), "untouched").unwrap();

    let work = scratch.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    super::apply::tarball("prev", &archive, &work, &exe, Some(&prefix)).unwrap();
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new binary");
    let mode = std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755);
    assert_eq!(
        std::fs::read_to_string(&entry).unwrap(),
        format!("[Desktop Entry]\nExec={} %F\n", exe.display())
    );
    assert_eq!(
        std::fs::read_to_string(prefix.join("share/keep.txt")).unwrap(),
        "untouched"
    );
    let leftovers: Vec<_> = std::fs::read_dir(prefix.join("bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, vec![std::ffi::OsString::from("prev")]);
}

#[test]
fn an_unpacked_tree_is_found_at_its_top_in_usr_or_one_folder_down() {
    let scratch = tempfile::tempdir().unwrap();
    let nested = scratch.path().join("dreem-0.2.0/usr/bin");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("dreem"), "").unwrap();
    assert_eq!(
        super::apply::source_root(scratch.path(), "dreem"),
        Some(scratch.path().join("dreem-0.2.0/usr"))
    );
    assert_eq!(super::apply::source_root(scratch.path(), "prev"), None);
}

#[test]
#[ignore = "needs the network"]
fn fetches_over_tls_with_the_system_roots() {
    let page = super::net::get("https://github.com/scrambletools/scramble-ui", 4 << 20).unwrap();
    assert!(!page.is_empty());
}
