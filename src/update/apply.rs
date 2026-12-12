//! Installing a downloaded release by a helper, the app's binary started with `FLAG`, once the app exits.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{App, Error, Install, Manifest, Release};

const FLAG: &str = "--scramble-ui-update";

/// Who signs every app's releases, as their certificates name it.
const SIGNER: &str = "Scramble Tools LLC";

/// How the app starts again after an update.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restart {
    /// The command that starts the app, in place of its binary.
    pub relaunch: Option<Vec<String>>,
    /// A command run after a successful install, before the app starts.
    pub after_install: Option<Vec<String>>,
}

/// How the last update went, for the app to show after it restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finished {
    pub version: String,
    pub result: Result<(), Error>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Plan {
    version: String,
    install: Install,
    exe: PathBuf,
    pid: u32,
    manifest: String,
    signature: String,
    target: String,
    restart: Restart,
}

/// Where an app keeps its downloads, its helper and the last update's result: a folder only the user can write.
pub(super) fn folder(name: &str) -> PathBuf {
    let cache = if cfg!(target_os = "linux") {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
    } else {
        None
    };
    match cache {
        Some(cache) => cache.join(name).join("update"),
        None => std::env::temp_dir().join(format!("{name}-update")),
    }
}

pub(super) fn downloads(name: &str) -> PathBuf {
    folder(name).join("files")
}

pub(super) fn make_private(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Starts the helper that installs `release` once the app exits; after `Ok`, the app should save and quit.
pub fn start(
    app: &App,
    install: &Install,
    release: &Release,
    restart: &Restart,
) -> Result<(), Error> {
    let target = release.target.as_ref().ok_or(Error::Malformed)?;
    let exe = std::env::current_exe()?;
    let exe = super::install::without_verbatim(exe.canonicalize().unwrap_or(exe));
    let folder = folder(app.name);
    make_private(&folder)?;
    let plan = Plan {
        version: release.version.to_string(),
        install: install.clone(),
        exe: exe.clone(),
        pid: std::process::id(),
        manifest: release.manifest.clone(),
        signature: release.signature.clone(),
        target: target.name.clone(),
        restart: restart.clone(),
    };
    let plan = serde_json::to_vec(&plan).map_err(|error| Error::Io(error.to_string()))?;
    std::fs::write(folder.join("plan.json"), plan)?;
    let _ = std::fs::remove_file(folder.join("result.json"));
    let helper = helper_program(install, &exe, &folder)?;
    let log = std::fs::File::create(folder.join("helper.log"))?;
    let mut command = Command::new(helper);
    command
        .arg(FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log);
    detach(&mut command);
    let mut child = command.spawn()?;
    // The helper reads to the end of this pipe, which comes when the app exits.
    std::mem::forget(child.stdin.take());
    Ok(())
}

/// The program that runs the helper, so that nothing it replaces is in use.
fn helper_program(install: &Install, exe: &Path, folder: &Path) -> Result<PathBuf, Error> {
    let copies = folder.join("helper");
    match install {
        Install::AppImage { file } => Ok(file.clone()),
        Install::WindowsMsi { .. } | Install::WindowsZip { .. } => {
            let _ = std::fs::remove_dir_all(&copies);
            std::fs::create_dir_all(&copies)?;
            let source = exe.parent().ok_or(Error::Malformed)?;
            for entry in std::fs::read_dir(source)? {
                let path = entry?.path();
                let library = path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("dll"));
                if (library || path == exe)
                    && let Some(name) = path.file_name()
                {
                    std::fs::copy(&path, copies.join(name))?;
                }
            }
            Ok(copies.join(exe.file_name().ok_or(Error::Malformed)?))
        }
        Install::MacDiskImage { bundle, .. } | Install::MacPackage { bundle } => {
            let _ = std::fs::remove_dir_all(&copies);
            std::fs::create_dir_all(&copies)?;
            let name = bundle.file_name().ok_or(Error::Malformed)?;
            let inside = exe.strip_prefix(bundle).map_err(|_| Error::Malformed)?;
            succeed(tool(
                "ditto",
                [bundle.as_os_str(), copies.join(name).as_os_str()],
            )?)?;
            Ok(copies.join(name).join(inside))
        }
        _ => Ok(exe.to_path_buf()),
    }
}

/// Runs the helper when the app was started as one, giving its exit code; call it first in `main`.
pub fn run_helper(app: &App) -> Option<i32> {
    if std::env::args_os().nth(1).as_deref() != Some(OsStr::new(FLAG)) {
        return None;
    }
    Some(helper(app))
}

fn helper(app: &App) -> i32 {
    let folder = folder(app.name);
    let plan: Plan = match std::fs::read(folder.join("plan.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        Some(plan) => plan,
        None => return 1,
    };
    let _ = std::fs::remove_file(folder.join("plan.json"));
    if !wait_for_exit(plan.pid) {
        eprintln!("the app didn't quit");
        return 1;
    }
    let result = install(app, &plan, &folder);
    eprintln!("install: {result:?}");
    if result.is_ok()
        && let Some(mut command) = plan.restart.after_install.as_deref().and_then(program)
    {
        let status = command.stdin(Stdio::null()).status();
        eprintln!("after install: {status:?}");
    }
    let finished = Finished {
        version: plan.version.clone(),
        result,
    };
    if let Ok(json) = serde_json::to_vec(&finished) {
        let _ = std::fs::write(folder.join("result.json"), json);
    }
    let _ = std::fs::remove_dir_all(folder.join("unpacked"));
    relaunch(&plan);
    0
}

/// Takes the last update's result, once, and clears its downloads and the helper's copy of the app.
pub fn finished(app: &App) -> Option<Finished> {
    let folder = folder(app.name);
    let path = folder.join("result.json");
    let finished = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(folder.join("files"));
    if finished.is_some() {
        let _ = std::fs::remove_dir_all(folder.join("helper"));
    }
    finished
}

/// Waits for the app to close its end of the helper's stdin, at most ten minutes.
fn wait_for_exit(pid: u32) -> bool {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = sender.send(());
    });
    if receiver.recv_timeout(Duration::from_secs(600)).is_err() {
        return false;
    }
    wait_for_process(pid);
    true
}

/// On Windows the app's files stay locked until its process is gone.
#[cfg(windows)]
fn wait_for_process(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: the handle is checked, waited on and closed here.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            WaitForSingleObject(handle, 30_000);
            CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_process(_pid: u32) {}

fn install(app: &App, plan: &Plan, folder: &Path) -> Result<(), Error> {
    let manifest =
        Manifest::verified(plan.manifest.as_bytes(), plan.signature.as_bytes(), app.key)?;
    if manifest.app != app.name || manifest.version != plan.version {
        return Err(Error::Malformed);
    }
    let files = manifest.targets.get(&plan.target).ok_or(Error::Malformed)?;
    let mut paths = Vec::new();
    for file in files {
        let path = folder.join("files").join(&file.name);
        let (size, sha256) = super::net::hash(&path)?;
        if size != file.size || !sha256.eq_ignore_ascii_case(&file.sha256) {
            return Err(Error::Damaged);
        }
        paths.push(path);
    }
    let first = paths.first().ok_or(Error::Malformed)?;
    match &plan.install {
        Install::Deb { .. } | Install::Rpm { .. } => packages(&plan.install, &paths),
        Install::AppImage { file } => replace_file(file, first),
        Install::Tarball { exe, prefix, .. } => {
            tarball(app.name, first, folder, exe, prefix.as_deref())
        }
        Install::MacDiskImage { bundle, .. } => disk_image(first, folder, bundle),
        Install::MacPackage { bundle } => package(first, bundle, &plan.version),
        Install::WindowsMsi { .. } => msi(first),
        Install::WindowsZip { exe } => zip(app.name, first, folder, exe),
        _ => Err(Error::Malformed),
    }
}

fn relaunch(plan: &Plan) {
    let command = plan.restart.relaunch.as_deref().and_then(program);
    let mut command = command.unwrap_or_else(|| match &plan.install {
        Install::MacDiskImage { bundle, .. } => {
            let mut command = Command::new("open");
            command.arg(bundle);
            command
        }
        Install::MacPackage { bundle } => {
            let mut command = Command::new("open");
            command.arg(installed_bundle(bundle));
            command
        }
        Install::AppImage { file } => Command::new(file),
        _ => Command::new(&plan.exe),
    });
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    let spawned = command.spawn();
    eprintln!("relaunch: {:?}", spawned.map(|child| child.id()));
}

fn program(words: &[String]) -> Option<Command> {
    let (name, args) = words.split_first()?;
    let mut command = Command::new(name);
    command.args(args);
    Some(command)
}

/// Keeps a started process running after the app, and out of its terminal.
fn detach(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, NEW_GROUP | NO_WINDOW);
}

#[cfg(windows)]
const NEW_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// Runs a command-line tool and gives its output, without a console window on Windows.
fn tool<I, S>(program: impl AsRef<OsStr>, args: I) -> Result<Output, Error>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = Command::new(program.as_ref());
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, NO_WINDOW);
    command
        .output()
        .map_err(|error| Error::Install(format!("{}: {error}", program.as_ref().to_string_lossy())))
}

fn succeed(output: Output) -> Result<Output, Error> {
    if output.status.success() {
        Ok(output)
    } else {
        Err(Error::Install(last_line(&output)))
    }
}

fn last_line(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(|| format!("exit status {}", output.status), str::to_owned)
}

/// The full path of `name` on `PATH`.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

/// Installs .deb or .rpm files with the system's package tool, which asks for the password.
fn packages(install: &Install, files: &[PathBuf]) -> Result<(), Error> {
    let tools: &[&[&str]] = match install {
        Install::Deb { .. } => &[&["apt-get", "install", "-y", "-o", "DPkg::Lock::Timeout=120"]],
        _ => &[
            &["dnf", "install", "-y"],
            &[
                "zypper",
                "--non-interactive",
                "install",
                "--allow-unsigned-rpm",
            ],
        ],
    };
    let (path, args) = tools
        .iter()
        .find_map(|words| Some((on_path(words[0])?, &words[1..])))
        .ok_or_else(|| Error::Install("no package tool found".to_owned()))?;
    let pkexec =
        on_path("pkexec").ok_or_else(|| Error::Install("pkexec isn't installed".to_owned()))?;
    let mut words = vec![path.into_os_string()];
    words.extend(args.iter().map(Into::into));
    words.extend(files.iter().map(|file| file.clone().into_os_string()));
    let output = tool(pkexec, words)?;
    // pkexec exits 126 when the password dialog is dismissed and 127 when it's refused.
    match output.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err(Error::Canceled),
        _ => Err(Error::Install(last_line(&output))),
    }
}

/// Replaces `target` with a copy of `new` by a rename in its own folder, keeping its permissions.
fn replace_file(target: &Path, new: &Path) -> Result<(), Error> {
    let folder = target.parent().ok_or(Error::Malformed)?;
    let name = target
        .file_name()
        .ok_or(Error::Malformed)?
        .to_string_lossy();
    let staged = folder.join(format!(".{name}.update"));
    std::fs::copy(new, &staged)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            std::fs::metadata(target).map_or(0o755, |metadata| metadata.permissions().mode());
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(mode | 0o755))?;
    }
    std::fs::rename(&staged, target).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })?;
    Ok(())
}

/// The folder in an unpacked archive that holds `bin/NAME`: its top, `usr`, or either inside one folder.
pub(super) fn source_root(unpacked: &Path, name: &str) -> Option<PathBuf> {
    let mut candidates = vec![unpacked.to_path_buf(), unpacked.join("usr")];
    if let Ok(entries) = std::fs::read_dir(unpacked) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                candidates.push(entry.path());
                candidates.push(entry.path().join("usr"));
            }
        }
    }
    candidates
        .into_iter()
        .find(|root| root.join("bin").join(name).is_file())
}

/// Installs a tarball's tree over `prefix`, or just its binary over `exe` when the binary isn't in a `bin` folder.
pub(super) fn tarball(
    name: &str,
    archive: &Path,
    folder: &Path,
    exe: &Path,
    prefix: Option<&Path>,
) -> Result<(), Error> {
    let unpacked = folder.join("unpacked");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    succeed(tool(
        "tar",
        [
            OsStr::new("-xzf"),
            archive.as_os_str(),
            OsStr::new("-C"),
            unpacked.as_os_str(),
        ],
    )?)?;
    let root = source_root(&unpacked, name).ok_or(Error::Malformed)?;
    let Some(prefix) = prefix else {
        return replace_file(exe, &root.join("bin").join(name));
    };
    let mut files = Vec::new();
    collect(&root, &mut files)?;
    for file in files {
        let relative = file.strip_prefix(&root).map_err(|_| Error::Malformed)?;
        let target = prefix.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let desktop = file
            .extension()
            .is_some_and(|extension| extension == "desktop");
        if desktop {
            let new = std::fs::read_to_string(&file)?;
            let old = std::fs::read_to_string(&target).ok();
            std::fs::write(&file, desktop_entry(&new, old.as_deref(), name, exe))?;
        }
        replace_file(&target, &file)?;
    }
    Ok(())
}

fn collect(folder: &Path, files: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// A new desktop entry that runs `exe` by its full path when the installed one did.
pub(super) fn desktop_entry(new: &str, old: Option<&str>, name: &str, exe: &Path) -> String {
    let full_path = old.is_some_and(|old| {
        old.lines().any(|line| {
            line.strip_prefix("Exec=")
                .is_some_and(|value| value.starts_with('/'))
        })
    });
    if !full_path {
        return new.to_owned();
    }
    let exe = exe.to_string_lossy();
    let exe = if exe.contains(char::is_whitespace) {
        format!("\"{exe}\"")
    } else {
        exe.into_owned()
    };
    let mut entry: String = new
        .lines()
        .map(|line| {
            for key in ["Exec=", "TryExec="] {
                if let Some(value) = line.strip_prefix(key) {
                    let (program, rest) = value.split_at(value.find(' ').unwrap_or(value.len()));
                    if program == name {
                        return format!("{key}{exe}{rest}");
                    }
                }
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    if new.ends_with('\n') {
        entry.push('\n');
    }
    entry
}

/// The identifier and team ID a Mac bundle is signed with.
fn mac_signing(bundle: &Path) -> Option<(String, String)> {
    let output = tool(
        "codesign",
        [
            OsStr::new("-dv"),
            OsStr::new("--verbose=2"),
            bundle.as_os_str(),
        ],
    )
    .ok()?;
    let details = String::from_utf8_lossy(&output.stderr);
    let field = |name: &str| {
        details
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(str::to_owned)
            .filter(|value| !value.is_empty() && value != "not set")
    };
    Some((field("Identifier=")?, field("TeamIdentifier=")?))
}

/// Swaps in the bundle from a disk image, once it is signed like the installed one and notarized.
fn disk_image(image: &Path, folder: &Path, bundle: &Path) -> Result<(), Error> {
    let mount = folder.join("mount");
    std::fs::create_dir_all(&mount)?;
    let attach = [
        OsStr::new("attach"),
        OsStr::new("-nobrowse"),
        OsStr::new("-readonly"),
        OsStr::new("-noautoopen"),
        OsStr::new("-mountpoint"),
        mount.as_os_str(),
        image.as_os_str(),
    ];
    succeed(tool("hdiutil", attach)?)?;
    let result = swap_bundle(&mount, bundle);
    let _ = tool("hdiutil", [OsStr::new("detach"), mount.as_os_str()]);
    result
}

fn swap_bundle(mount: &Path, bundle: &Path) -> Result<(), Error> {
    let name = bundle.file_name().ok_or(Error::Malformed)?;
    let new = mount.join(name);
    let (identifier, team) = mac_signing(bundle).ok_or(Error::Unsigned)?;
    let requirement = format!(
        "=anchor apple generic and identifier \"{identifier}\" and certificate leaf[subject.OU] = \"{team}\""
    );
    let verify = [
        OsStr::new("--verify"),
        OsStr::new("--deep"),
        OsStr::new("--strict"),
        OsStr::new("-R"),
        OsStr::new(&requirement),
        new.as_os_str(),
    ];
    succeed(tool("codesign", verify)?).map_err(|_| Error::Unsigned)?;
    let assessed = tool(
        "spctl",
        [
            OsStr::new("--assess"),
            OsStr::new("--type"),
            OsStr::new("execute"),
            OsStr::new("-v"),
            new.as_os_str(),
        ],
    )?;
    if !assessed.status.success()
        || !String::from_utf8_lossy(&assessed.stderr).contains("Notarized Developer ID")
    {
        return Err(Error::Unsigned);
    }
    let parent = bundle.parent().ok_or(Error::Malformed)?;
    let name = name.to_string_lossy();
    let staged = parent.join(format!(".{name}.update"));
    let old = parent.join(format!(".{name}.old"));
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&old);
    succeed(tool("ditto", [new.as_os_str(), staged.as_os_str()])?)?;
    std::fs::rename(bundle, &old)?;
    if let Err(error) = std::fs::rename(&staged, bundle) {
        let _ = std::fs::rename(&old, bundle);
        return Err(error.into());
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Where a .pkg puts the app: /Applications when it's there, otherwise the copy that ran.
fn installed_bundle(bundle: &Path) -> PathBuf {
    bundle
        .file_name()
        .map(|name| Path::new("/Applications").join(name))
        .filter(|installed| installed.exists())
        .unwrap_or_else(|| bundle.to_path_buf())
}

/// Installs a signed, notarized .pkg through Apple's Installer, which asks for the password itself.
fn package(file: &Path, bundle: &Path, version: &str) -> Result<(), Error> {
    let (_, team) = mac_signing(bundle).ok_or(Error::Unsigned)?;
    let checked = tool(
        "pkgutil",
        [OsStr::new("--check-signature"), file.as_os_str()],
    )?;
    let report = String::from_utf8_lossy(&checked.stdout);
    let signed = report.contains(&format!("Developer ID Installer: {SIGNER} ({team})"));
    if !checked.status.success()
        || !signed
        || !report.contains("trusted by the Apple notary service")
    {
        return Err(Error::Unsigned);
    }
    let installer = ["-W", "-b", "com.apple.installer"].map(OsStr::new);
    succeed(tool(
        "open",
        installer.into_iter().chain([file.as_os_str()]),
    )?)?;
    // Installer quits the same way whether it installed or not, so the installed app's version tells.
    let plist = installed_bundle(bundle).join("Contents").join("Info.plist");
    let key = ["-extract", "CFBundleShortVersionString", "raw", "-o", "-"].map(OsStr::new);
    let read = tool("plutil", key.into_iter().chain([plist.as_os_str()]))?;
    if read.status.success() && String::from_utf8_lossy(&read.stdout).trim() == version {
        Ok(())
    } else {
        Err(Error::Canceled)
    }
}

/// Whether Windows finds `file` validly signed by `SIGNER`.
fn authenticode(file: &Path) -> Result<(), Error> {
    let script = "$s = Get-AuthenticodeSignature -LiteralPath $env:SCRAMBLE_UI_FILE; \"$($s.Status)|$($s.SignerCertificate.Subject)\"";
    let mut command = Command::new("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("SCRAMBLE_UI_FILE", file)
        .stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, NO_WINDOW);
    let output = command.output()?;
    let report = String::from_utf8_lossy(&output.stdout);
    if signed_by_us(report.trim()) {
        Ok(())
    } else {
        Err(Error::Unsigned)
    }
}

pub(super) fn signed_by_us(report: &str) -> bool {
    report.split_once('|').is_some_and(|(status, subject)| {
        status == "Valid"
            && subject
                .split(", ")
                .any(|part| part == format!("CN={SIGNER}") || part == format!("O={SIGNER}"))
    })
}

fn msi(file: &Path) -> Result<(), Error> {
    authenticode(file)?;
    let output = tool(
        "msiexec",
        [
            OsStr::new("/i"),
            file.as_os_str(),
            OsStr::new("/passive"),
            OsStr::new("/norestart"),
        ],
    )?;
    match output.status.code() {
        Some(0 | 3010) => Ok(()),
        Some(1602) => Err(Error::Canceled),
        code => Err(Error::Install(format!("msiexec exit code {code:?}"))),
    }
}

/// Replaces the files in the app's folder with the zip's, putting the old ones back if one fails.
fn zip(name: &str, archive: &Path, folder: &Path, exe: &Path) -> Result<(), Error> {
    let unpacked = folder.join("unpacked");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir_all(&unpacked)?;
    succeed(tool(
        "tar",
        [
            OsStr::new("-xf"),
            archive.as_os_str(),
            OsStr::new("-C"),
            unpacked.as_os_str(),
        ],
    )?)?;
    let program = format!("{name}.exe");
    let mut roots = vec![unpacked.clone()];
    for entry in std::fs::read_dir(&unpacked)?.flatten() {
        roots.push(entry.path());
    }
    let root = roots
        .into_iter()
        .find(|root| root.join(&program).is_file())
        .ok_or(Error::Malformed)?;
    authenticode(&root.join(&program))?;
    let target = exe.parent().ok_or(Error::Malformed)?;
    let mut files = Vec::new();
    collect(&root, &mut files)?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut placed: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<(), Error> {
        for file in &files {
            let relative = file.strip_prefix(&root).map_err(|_| Error::Malformed)?;
            let destination = target.join(relative);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if destination.exists() {
                let mut old = destination.clone().into_os_string();
                old.push(".old");
                let old = PathBuf::from(old);
                let _ = std::fs::remove_file(&old);
                std::fs::rename(&destination, &old)?;
                moved.push((destination.clone(), old));
            }
            std::fs::copy(file, &destination)?;
            placed.push(destination);
        }
        Ok(())
    })();
    if result.is_err() {
        for path in &placed {
            if !moved.iter().any(|(destination, _)| destination == path) {
                let _ = std::fs::remove_file(path);
            }
        }
        for (destination, old) in moved.iter().rev() {
            let _ = std::fs::remove_file(destination);
            let _ = std::fs::rename(old, destination);
        }
    } else {
        for (_, old) in &moved {
            let _ = std::fs::remove_file(old);
        }
    }
    result
}
