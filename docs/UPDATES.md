# Updates

The apps built on scramble-ui (prev, plaa, triib, dreem and foon) can
update themselves from their GitHub releases when the user asks. The
code is the `update` feature of scramble-ui: the check, the signed
manifest, the download, the install for each kind of install, and the
row in Settings that shows it all.

## What the user sees

Settings has a Check for Updates button in the General tab. After a
check, the row says one of these:

- The app is up to date.
- A newer version is out, with a link to its release notes and an
  Update and Restart button. While the file downloads, the row shows
  its progress.
- A newer version is out, but this install updates another way, with the
  command or steps for it.
- The check or the update failed, and why. A failed update leaves the
  installed version as it was, and the app starts again.

Only production builds have the row. A dev build would otherwise
install the release over itself. The app can also dim Update and
Restart and say why, as foon does during a call, and add a line about
what the update restarts, as triib does for the AVB entities.

For pictures of the row, such as a website's, `Updater::example` shows
a newer version as a given kind of install would find it, whether that
install updates itself or gets a notice. It is shown in any build, and
its buttons do nothing.

Nothing goes online until the user clicks. A later "Check
automatically" switch would start off. Each app's privacy statement
names the check.

The row's text comes from scramble-ui, translated once into the 38
languages the apps share, in `i18n/LANG/update.ftl`. The app tells it
the language in use. Text that only one app needs, such as triib's AVB
line or its Arch steps, comes from that app.

## Releases

Each release carries `update.json` and `update.json.sig`. The manifest
has the app's name, its version, its tag and a list of targets. A
target names a system, a processor and a kind of install, such as
`linux-x86_64-deb-ubuntu24.04` or `macos-aarch64-pkg`, and lists the
files to install, each with its size and SHA-256. Most targets have one
file. plaa's .deb and .rpm targets also list the avb-endpointd and gptpd
packages from the same release, since plaa depends on them and they
have no repository.

The signature is Ed25519 over the manifest, in hex, made by
`scripts/update-manifest.py` with the app's own update key. Each app
has its own key, so a key leaked from one repository can't sign
another app's updates. The private key is the `UPDATE_SIGNING_KEY`
secret: in the `release` environment for plaa, beside the Mac signing
secrets, and in the app's own repository for the others. The owner
keeps an offline copy. The app has the public key built in.

The release job writes the manifest from the files it uploads, after
any renaming (plaa's release.yml turns `~` into `.`), the same files
SHA256SUMS lists. Releases are drafted and published by hand. The
manifest is signed when the draft is made, so a draft's files must not
be swapped afterwards. dreem builds in its private repository and
uploads to scrambletools/dreem-releases; that is the repository its
updates come from. Workflows fetch the script from scramble-ui at the
pinned commit.

## How it works

1. Check: two requests, with no token and nothing about the user, for
   `https://github.com/OWNER/REPO/releases/latest/download/update.json`
   and its signature. GitHub's "latest" leaves out drafts and
   prereleases. The app refuses a manifest that is unsigned or wrongly
   signed, made for another app, or not newer than the running
   version.
2. Kind of install, found at the check, since it may ask the package
   tools:
   - Windows: the MSI's folder under `%LOCALAPPDATA%\Programs`, or else
     a folder unpacked from the zip.
   - macOS: Homebrew if the app has a Caskroom entry. Otherwise a
     `.pkg` install for the apps that ship one (plaa and triib, with the
     receipts run.plaa and run.triib), or an app bundle for the apps
     that ship a disk image (prev and foon).
   - Linux: Flatpak when `FLATPAK_ID` is set, an AppImage when
     `APPIMAGE` is set. Otherwise the owner of the binary, asked of
     `dpkg -S`, `rpm -qf` or `pacman -Qo`, decides: a .deb, an .rpm or
     an Arch package. A binary that no package owns came from a
     tarball; its prefix is the folder above its `bin`.
   - A .deb or .rpm's flavor comes from the installed package's version:
     `dpkg-query -W -f '${Version}'` gives `0.7.1-1~ubuntu24.04` and
     `rpm -q --qf '%{RELEASE}'` gives `1.fc44`. A package without a suffix,
     like prev's, has the plain target. When no target matches, after a
     distribution upgrade for instance, the row shows the notice instead
     of guessing from os-release.
3. Download: the target's files go to a fresh folder only the user can
   write, `~/.cache/APP/update` on Linux and the user's own temporary
   folder elsewhere, through ureq on a background thread. A file whose
   size or hash doesn't match the manifest stops the update.
4. Install: the app saves its state and quits. A helper, the app's
   binary started with an update flag, waits for it to exit, checks the
   manifest's signature and the files' hashes again, installs as the
   table below says, then starts the app again. On Windows and macOS
   the helper runs from a copy, so nothing it replaces is in use; an
   AppImage runs it from the AppImage file; elsewhere every install
   replaces files by renaming, so the helper runs in place. The app can
   give its own way to start (foon goes through D-Bus, and in the
   background if it ran there) and its own step after the install
   (triib restarts the avb-endpointd@ user services). If the install
   fails or is canceled, the helper still starts the app, which shows
   what went wrong.

| Kind | Install |
|---|---|
| Windows MSI | Check that Windows finds the MSI signed by Scramble Tools LLC, then run it with `/passive`. Every app's MSI is per-user with a fixed upgrade code, so there's no password and the old version is replaced. |
| Windows zip | Replace the files in the app's folder. |
| macOS app bundle (prev, foon) | Mount the disk image and check the new bundle: its Developer ID must be Scramble Tools LLC with the app's team ID, and Apple must have notarized it. A file the app downloads has no quarantine flag, so Gatekeeper wouldn't check it. Then swap the bundle in with a rename, which keeps foon's login item and its camera and microphone permissions. |
| macOS `.pkg` (plaa, triib) | Check `pkgutil --check-signature`: "Developer ID Installer: Scramble Tools LLC" with the team ID, and "trusted by the Apple notary service". Then open it in Apple's Installer, which asks for the password itself, and wait for Installer to quit; the package's postinstall runs as with a fresh install. The update is done when the app's Info.plist shows the new version, read from `/Applications/APP.app` when that exists and from the copy that ran otherwise, and the app reopens from the same place. |
| Homebrew | Notice: `brew upgrade --cask APP`. |
| AppImage | Replace the file at `APPIMAGE` with a rename. |
| Lone binary | A tarball's binary outside any `bin` folder: replace just that file, for the apps that list it (prev). The others give a notice. |
| Tarball | Replace `bin/APP` and the files under `share/` with renames, keeping a desktop entry's full path to the binary. Files the new release dropped stay. Only when the user can write the prefix; otherwise, and for an app that says so, a notice. triib's tarball is unpacked into `/` as root and needs `setcap`, so it always gets the notice with its README's commands. |
| `.deb` or `.rpm` | Install all of the target's files with one `apt-get install`, or `dnf install` (`zypper` on openSUSE), through `pkexec`, which asks for the password. Both take unsigned local packages. Without `pkexec`, the update fails and says so. |
| Arch | Notice with the app's own steps; triib's are `makepkg -si` with the PKGBUILD and triib.install from the release. |
| Flatpak | Notice. |

## Per app

| App | Updates itself | Notice |
|---|---|---|
| prev | MSI, zip, app bundle, AppImage, tarball, lone binary, .deb, .rpm | Homebrew, Arch, Flatpak |
| plaa | MSI, zip, .pkg, .deb and .rpm with avb-endpointd and gptpd | Homebrew, Arch, and a copy outside a package |
| triib | MSI, zip, .pkg, .deb, .rpm | Homebrew, Arch, tarball |
| dreem | tarball (its usr/ tree), .deb, .rpm | Arch (dreem-bin), lone binary |
| foon | app bundle, tarball (by prefix) | Arch, and any package |

foon has no Windows build. Its disk image, notarization and stapling
would be new in its release workflow.

## Outside the updater

- avb-endpointd and gptpd update with plaa's packages, or with triib's,
  which carry both inside them on a computer with triib. foon checks the
  daemon's features and copes with an older one.
- foon's internet call mailbox is a Cloudflare Worker that maintainers
  deploy. Users update foon when they like, so each deploy has to keep
  working with the oldest foon in use; a protocol version in foon's
  requests would make that easy.
- Each app's privacy text names the check: prev's specs page, plaa.run
  (one block in 37 catalogs), dreem.run, and foon's README until it has
  a site.
- dreem restarts itself when its binary changes. Its helper replaces
  the binary only after dreem has quit, so the two don't overlap.

## Open questions

- Whether `spctl` calls a notarized bundle "Notarized Developer ID" on
  every macOS the apps support; to try on the Mac mini.

## Order of work

1. scramble-ui: the `update` feature, with tests for manifests, version
   order and finding the kind of install, and the Settings row.
2. prev: its key, the release step and the row; then a test of each kind
   on Linux here, the Windows mini PC and the Mac mini.
3. plaa, triib, dreem and foon, each in its own session: bump
   scramble-ui, add the key, the release step and the row.

An app's first release with the updater can only be updated by the next
one. Anyone on an older version, such as dreem 0.1.0, updates by hand
once.
