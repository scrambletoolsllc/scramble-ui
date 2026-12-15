//! The Updates row in an app's Settings, and the work behind its buttons.

use fluent_bundle::FluentValue;
use iced::futures::channel::mpsc;
use iced::widget::{container, progress_bar, text};
use iced::{Alignment, Element, Fill, Font, Task};

use super::text::text as say;
use super::{App, Error, File, Finished, Install, Manifest, Notice, Release, Restart};
use crate::button::{Kind, button, icon_button};
use crate::component::tip;
use crate::font::{Type, aligned, styled};
use crate::{Icon, dir, style};

/// What the row shows and does, kept by the app beside its settings.
pub struct Updater {
    app: App,
    state: State,
    install: Option<Install>,
    restart: Restart,
    held: Option<String>,
    note: Option<String>,
    /// Made by `example`, which never checks or installs.
    example: bool,
}

#[derive(Debug, Clone)]
enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading { release: Release, percent: u8 },
    Restarting,
    CheckFailed(Error),
    Failed(Error),
    Installed(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    Check,
    Checked(Box<Result<(Install, Option<Release>), Error>>),
    Notes,
    Install,
    Progress(u64, u64),
    /// The download is done and the helper waits for the app to quit, or this failed.
    Ready(Result<(), Error>),
    Copy(String),
}

/// What the app does after an event.
pub enum Effect {
    Task(Task<Event>),
    /// The helper installs once the app exits: save the app's state and quit.
    Quit,
}

impl Updater {
    /// The row for `app`, saying how an update before this start went.
    pub fn new(app: App) -> Self {
        let state = match app.production.then(|| super::finished(&app)).flatten() {
            Some(Finished {
                version,
                result: Ok(()),
            }) => State::Installed(version),
            Some(Finished {
                result: Err(error), ..
            }) => State::Failed(error),
            None => State::Idle,
        };
        Self {
            app,
            state,
            install: None,
            restart: Restart::default(),
            held: None,
            note: None,
            example: false,
        }
    }

    /// The row as `install` would find `version` newer, for pictures such as a website's; its buttons do nothing.
    pub fn example(app: App, version: &str, install: Install) -> Self {
        let file = File {
            name: format!("{}-{version}", app.name),
            size: 0,
            sha256: String::new(),
        };
        let manifest = Manifest {
            app: app.name.to_owned(),
            version: version.to_owned(),
            tag: format!("v{version}"),
            targets: install
                .targets()
                .into_iter()
                .map(|target| (target, vec![file.clone()]))
                .collect(),
        };
        let oldest = App {
            version: "0.0.0",
            ..app
        };
        let release = super::newer(&oldest, &install, &manifest)
            .ok()
            .flatten()
            .expect("a release number such as 1.2.3");
        Self {
            app,
            state: State::Available(release),
            install: Some(install),
            restart: Restart::default(),
            held: None,
            note: None,
            example: true,
        }
    }

    /// Whether Settings shows the row; dev builds don't update.
    pub fn shown(&self) -> bool {
        self.app.production || self.example
    }

    /// The heading of the row's section.
    pub fn title(&self) -> String {
        say("update-section", &[])
    }

    pub fn set_restart(&mut self, restart: Restart) {
        self.restart = restart;
    }

    /// Dims Update and Restart and says why, such as during a call.
    pub fn hold(&mut self, reason: Option<String>) {
        self.held = reason;
    }

    /// A line under an available update, such as what else it restarts.
    pub fn set_note(&mut self, note: Option<String>) {
        self.note = note;
    }

    pub fn update(&mut self, event: Event) -> Effect {
        if self.example {
            return Effect::Task(Task::none());
        }
        match event {
            Event::Check => {
                if matches!(
                    self.state,
                    State::Checking | State::Downloading { .. } | State::Restarting
                ) {
                    return Effect::Task(Task::none());
                }
                self.state = State::Checking;
                let app = self.app;
                background(move |send| {
                    let install = super::detect(&app);
                    let checked = super::check(&app, &install).map(|release| (install, release));
                    send(Event::Checked(Box::new(checked)));
                })
            }
            Event::Checked(checked) => {
                match *checked {
                    Ok((install, release)) => {
                        self.state = release.map_or(State::UpToDate, State::Available);
                        self.install = Some(install);
                    }
                    Err(error) => self.state = State::CheckFailed(error),
                }
                Effect::Task(Task::none())
            }
            Event::Notes => match &self.state {
                State::Available(release) => {
                    let page = crate::desktop::open_uri(release.notes.clone());
                    Effect::Task(Task::future(page).discard())
                }
                _ => Effect::Task(Task::none()),
            },
            Event::Install => {
                let (State::Available(release), Some(install)) = (&self.state, &self.install)
                else {
                    return Effect::Task(Task::none());
                };
                if release.target.is_none() || self.held.is_some() {
                    return Effect::Task(Task::none());
                }
                let (app, release, install) = (self.app, release.clone(), install.clone());
                let restart = self.restart.clone();
                self.state = State::Downloading {
                    release: release.clone(),
                    percent: 0,
                };
                background(move |send| {
                    let mut shown = 0;
                    let progress = |done: u64, total: u64| {
                        let percent = percent(done, total);
                        if percent != shown {
                            shown = percent;
                            send(Event::Progress(done, total));
                        }
                    };
                    let ready = super::download(&app, &release, progress)
                        .and_then(|_| super::start(&app, &install, &release, &restart));
                    send(Event::Ready(ready));
                })
            }
            Event::Progress(done, total) => {
                if let State::Downloading { percent: shown, .. } = &mut self.state {
                    *shown = percent(done, total);
                }
                Effect::Task(Task::none())
            }
            Event::Ready(Ok(())) => {
                self.state = State::Restarting;
                Effect::Quit
            }
            Event::Ready(Err(error)) => {
                self.state = State::Failed(error);
                Effect::Task(Task::none())
            }
            Event::Copy(command) => Effect::Task(iced::clipboard::write(command)),
        }
    }

    pub fn view<'a, Message: Clone + 'a>(
        &'a self,
        on: impl Fn(Event) -> Message + 'a,
    ) -> Element<'a, Message> {
        let name = self.app.name;
        let named = |key: &str, version: String| {
            say(
                key,
                &[
                    ("app", name.into()),
                    ("version", FluentValue::from(version)),
                ],
            )
        };
        let check = |enabled: bool| -> Element<'a, Message> {
            button(Kind::Tonal, say("update-check", &[]))
                .on_press_maybe(enabled.then(|| on(Event::Check)))
                .into()
        };
        let mut notes = Vec::new();
        let mut buttons = Vec::new();
        let mut below = None;
        let title = match &self.state {
            State::Idle => {
                notes.push(say("update-idle", &[]));
                buttons.push(check(true));
                format!("{name} {}", self.app.version)
            }
            State::Checking => {
                notes.push(say("update-checking", &[]));
                buttons.push(check(false));
                format!("{name} {}", self.app.version)
            }
            State::UpToDate => {
                buttons.push(check(true));
                named("update-up-to-date", self.app.version.to_owned())
            }
            State::Installed(version) => {
                buttons.push(check(true));
                named("update-installed", version.clone())
            }
            State::CheckFailed(error) => {
                notes.push(reason(error));
                buttons.push(check(true));
                say("update-check-failed", &[])
            }
            State::Failed(error) => {
                notes.push(reason(error));
                buttons.push(check(true));
                say("update-failed", &[])
            }
            State::Available(release) => {
                buttons.push(
                    button(Kind::Text, say("update-notes", &[]))
                        .on_press(on(Event::Notes))
                        .into(),
                );
                match (&release.target, &self.install) {
                    (Some(_), Some(install)) => {
                        if let Some(held) = &self.held {
                            notes.push(held.clone());
                        } else if install.needs_password() {
                            notes.push(say("update-password", &[]));
                        }
                        notes.extend(self.note.clone());
                        buttons.push(
                            button(Kind::Filled, say("update-install", &[]))
                                .on_press_maybe(self.held.is_none().then(|| on(Event::Install)))
                                .into(),
                        );
                    }
                    (_, install) => {
                        let notice = install
                            .as_ref()
                            .map_or(Notice::Elsewhere, |install| install.notice(&self.app));
                        let (key, command) = match notice {
                            Notice::Homebrew(command) => ("update-homebrew", Some(command)),
                            Notice::Flatpak(command) => ("update-flatpak", Some(command)),
                            Notice::Arch(command) => ("update-arch", Some(command)),
                            Notice::Elsewhere => ("update-elsewhere", None),
                        };
                        notes.push(say(key, &[("app", name.into())]));
                        below = command.map(|command| {
                            let copy = on(Event::Copy(command.clone()));
                            command_view(command, copy)
                        });
                    }
                }
                named("update-available", release.version.to_string())
            }
            State::Downloading { release, percent } => {
                below = Some(
                    progress_bar(0.0..=100.0, f32::from(*percent))
                        .girth(4.0)
                        .into(),
                );
                say(
                    "update-downloading",
                    &[
                        ("app", name.into()),
                        ("version", release.version.to_string().into()),
                        ("percent", (*percent).into()),
                    ],
                )
            }
            State::Restarting => say("update-restarting", &[]),
        };
        let mut texts = vec![aligned(styled(title, Type::BodyLarge))];
        texts.extend(
            notes.into_iter().map(|note| {
                aligned(styled(note, Type::BodyMedium).style(style::on_surface_variant))
            }),
        );
        let header = dir::row([
            dir::column(texts).spacing(2).width(Fill).into(),
            dir::row(buttons)
                .spacing(8)
                .align_y(Alignment::Center)
                .into(),
        ])
        .spacing(16)
        .align_y(Alignment::Center);
        let mut rows: Vec<Element<'a, Message>> = vec![header.into()];
        rows.extend(below);
        dir::column(rows).spacing(8).into()
    }
}

fn percent(done: u64, total: u64) -> u8 {
    (done.saturating_mul(100) / total.max(1)).min(100) as u8
}

fn reason(error: &Error) -> String {
    match error {
        Error::Network(_) => say("update-reason-network", &[]),
        Error::NoManifest | Error::Malformed | Error::DevBuild => {
            say("update-reason-no-manifest", &[])
        }
        Error::Unsigned => say("update-reason-unsigned", &[]),
        Error::Damaged => say("update-reason-damaged", &[]),
        Error::Canceled => say("update-reason-canceled", &[]),
        Error::Install(detail) | Error::Io(detail) => detail.clone(),
    }
}

/// A command to run by hand, with a button that copies it.
fn command_view<'a, Message: Clone + 'a>(command: String, copy: Message) -> Element<'a, Message> {
    let shown = container(text(command).font(Font::MONOSPACE).size(13))
        .padding([6, 10])
        .width(Fill)
        .style(style::code_block);
    let copy = tip(
        icon_button(Icon::ContentCopy).on_press(copy),
        say("update-copy", &[]),
    );
    dir::row([shown.into(), copy])
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

/// Runs blocking work on its own thread, passing on the events it sends.
fn background(work: impl FnOnce(&dyn Fn(Event)) + Send + 'static) -> Effect {
    let (sender, receiver) = mpsc::unbounded();
    std::thread::spawn(move || {
        work(&|event| {
            let _ = sender.unbounded_send(event);
        });
    });
    Effect::Task(Task::stream(receiver))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{Kind, MacFormat};

    const PREV: App = App {
        name: "prev",
        repo: "scrambletools/prev",
        version: "2.4.2",
        production: false,
        key: "",
        mac: MacFormat::DiskImage,
        installs: &[Kind::Deb],
        arch: None,
    };

    #[test]
    fn an_example_shows_a_release_it_never_installs() {
        let mut deb = Updater::example(PREV, "2.4.3", Install::Deb { flavor: None });
        assert!(deb.shown());
        let State::Available(release) = &deb.state else {
            panic!("the example shows no release");
        };
        assert_eq!(release.version, semver::Version::new(2, 4, 3));
        assert!(release.target.is_some());
        assert!(matches!(deb.update(Event::Install), Effect::Task(_)));
        assert!(matches!(deb.state, State::Available(_)));
        let arch = Install::Pacman {
            package: "prev".to_owned(),
            repo: false,
        };
        let State::Available(release) = Updater::example(PREV, "1.0.0", arch).state else {
            panic!("the example shows no release");
        };
        assert_eq!(release.target, None);
    }
}
