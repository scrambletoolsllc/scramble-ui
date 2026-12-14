//! A source editor; the app keeps the file and saves [`SourceEditor::text`] on [`Event::Changed`].

mod buffer;
pub mod fonts;
pub mod highlight;
mod history;
pub mod vim;

use std::sync::Arc;

use iced::keyboard::{self, key::Named};
use iced::widget::text_editor::{
    self, Action, Binding, Content, Cursor, Edit, KeyPress, Motion, Position, Status,
};
use iced::{Background, Border, Element, Font, Length, Padding, Theme};

use buffer::{Buffer, at};
use history::{History, Kind};

pub use highlight::Syntax;
pub use vim::Mode;

/// What one indent is in a file indented with spaces.
const INDENT: &str = "    ";

/// The editor's messages, which the app hands back to [`SourceEditor::update`].
#[derive(Debug, Clone)]
pub enum Message {
    Action(Action),
    Vim(vim::Key),
    Tab { back: bool },
}

/// What the app does after an update.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Changed,
    /// Vim's `:w`.
    Write,
    /// Vim's `:q`.
    Close,
    /// Vim's `:wq` and `:x`.
    WriteClose,
    /// A `:` command the editor does not have.
    Unknown(String),
    /// A vim search found nothing.
    NotFound(String),
}

/// What vim shows in its status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VimStatus {
    pub mode: Mode,
    /// The keys of a command typed so far.
    pub pending: String,
    /// The `:`, `/` or `?` line being typed.
    pub prompt: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Look {
    /// A fixed width font, from [`fonts::font`].
    pub font: Font,
    pub size: f32,
    pub syntax: Syntax,
    pub padding: Padding,
    pub id: Option<iced::widget::Id>,
}

pub struct SourceEditor {
    content: Content,
    history: History,
    vim: Option<vim::Vim>,
    /// The line ending the file uses, which saving keeps.
    ending: &'static str,
    /// The file indents with tabs.
    tabs: bool,
    revision: u64,
}

impl std::fmt::Debug for SourceEditor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SourceEditor")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl SourceEditor {
    pub fn new(text: &str) -> Self {
        Self {
            content: Content::with_text(text),
            history: History::default(),
            vim: None,
            ending: ending_of(text),
            tabs: indents_with_tabs(text),
            revision: 0,
        }
    }

    /// Puts in text read again from the file, keeping the cursor's line and clearing undo.
    pub fn reload(&mut self, text: &str) {
        let line = self.content.cursor().position.line;
        self.content = Content::with_text(text);
        self.history.clear();
        self.ending = ending_of(text);
        self.tabs = indents_with_tabs(text);
        let line = line.min(self.content.line_count().saturating_sub(1));
        self.adapter().set_cursor(at(line, 0), None);
        if let Some(vim) = &mut self.vim {
            *vim = vim::Vim::new(if self.tabs { "\t" } else { INDENT });
        }
    }

    /// The text, with the file's line endings.
    pub fn text(&self) -> String {
        let lines: Vec<String> = self
            .content
            .lines()
            .map(|line| line.text.into_owned())
            .collect();
        lines.join(self.ending)
    }

    /// Counts the changes made, so an app can tell when to save.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn line_count(&self) -> usize {
        self.content.line_count()
    }

    pub fn line(&self, index: usize) -> String {
        self.adapter_ref(|adapter| adapter.line(index))
    }

    /// The cursor's line and column, counted from 1, the column in characters.
    pub fn cursor(&self) -> (usize, usize) {
        let position = self.content.cursor().position;
        let line = self.line(position.line);
        let column = line
            .get(..position.column.min(line.len()))
            .map_or(0, |head| head.chars().count());
        (position.line + 1, column + 1)
    }

    /// In vim's normal mode the cursor goes to `start`, and the selection shows until the next key.
    pub fn select(&mut self, start: Position, end: Position) {
        self.history.seal();
        let normal = self
            .vim
            .as_ref()
            .is_some_and(|vim| vim.mode() == Mode::Normal);
        if normal {
            self.adapter().set_cursor(start, Some(end));
        } else {
            self.adapter().set_cursor(end, Some(start));
        }
    }

    /// Where the cursor is, its column in bytes.
    pub fn position(&self) -> Position {
        self.content.cursor().position
    }

    /// Replaces the text from `start` to `end`; undo takes a run of typing or deleting back as one.
    pub fn replace(&mut self, start: Position, end: Position, text: &str) {
        let (start, end) = buffer::ordered(start, end);
        let Self {
            content,
            history,
            vim,
            revision,
            ..
        } = self;
        let mut adapter = Adapter { content, edits: 0 };
        let removed = buffer::text_between(&adapter, start, end);
        if removed == text {
            return;
        }
        let (kind, cursor) = match (removed.is_empty(), text.is_empty()) {
            (true, _) => (Kind::Typing, start),
            (_, true) => (Kind::Deleting, end),
            _ => (Kind::Other, start),
        };
        adapter.replace(start, end, text);
        adapter.set_cursor(buffer::end_of(start, text), None);
        history.record(
            history::Splice {
                start,
                removed,
                inserted: text.to_owned(),
            },
            cursor,
            kind,
        );
        *revision += 1;
        if let Some(vim) = vim {
            vim.pointer(&mut adapter);
        }
    }

    pub fn set_vim(&mut self, on: bool) {
        if on == self.vim.is_some() {
            return;
        }
        while self.history.grouping() {
            self.history.end();
        }
        self.vim = on.then(|| vim::Vim::new(if self.tabs { "\t" } else { INDENT }));
        let Self { content, vim, .. } = self;
        if let Some(vim) = vim {
            vim.pointer(&mut Adapter { content, edits: 0 });
        }
    }

    pub fn vim(&self) -> Option<VimStatus> {
        self.vim.as_ref().map(|vim| VimStatus {
            mode: vim.mode(),
            pending: vim.pending(),
            prompt: vim.prompt(),
        })
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self) -> bool {
        let Self {
            content,
            history,
            vim,
            ..
        } = self;
        let mut adapter = Adapter { content, edits: 0 };
        let undone = history.undo(&mut adapter);
        if let Some(vim) = vim {
            vim.pointer(&mut adapter);
        }
        if undone {
            self.revision += 1;
        }
        undone
    }

    pub fn redo(&mut self) -> bool {
        let Self {
            content,
            history,
            vim,
            ..
        } = self;
        let mut adapter = Adapter { content, edits: 0 };
        let redone = history.redo(&mut adapter);
        if let Some(vim) = vim {
            vim.pointer(&mut adapter);
        }
        if redone {
            self.revision += 1;
        }
        redone
    }

    pub fn update(&mut self, message: Message) -> Vec<Event> {
        let before = self.revision;
        let mut events = Vec::new();
        match message {
            Message::Action(Action::Edit(edit)) => self.edit(edit),
            Message::Action(action) => {
                let moves = !matches!(action, Action::Scroll { .. });
                self.content.perform(action);
                if moves {
                    self.history.seal();
                    let Self { content, vim, .. } = self;
                    if let Some(vim) = vim {
                        vim.pointer(&mut Adapter { content, edits: 0 });
                    }
                }
            }
            Message::Vim(key) => events = self.vim_key(key),
            Message::Tab { back } => self.tab(back),
        }
        if self.revision != before {
            events.insert(0, Event::Changed);
        }
        events
    }

    pub fn view(&self, look: Look) -> Element<'_, Message> {
        let vim = self.vim.as_ref().map(|vim| (vim.mode(), vim.prompting()));
        let editor = iced::widget::text_editor(&self.content);
        let editor = match look.id {
            Some(id) => editor.id(id),
            None => editor,
        };
        editor
            .highlight_with::<highlight::Highlighter>(
                highlight::Settings {
                    syntax: look.syntax,
                    font: look.font,
                },
                highlight::format,
            )
            .font(look.font)
            .size(look.size)
            .padding(look.padding)
            .height(Length::Fill)
            .on_action(Message::Action)
            .key_binding(move |press| binding(press, vim))
            .style(style)
            .into()
    }

    fn adapter(&mut self) -> Adapter<'_> {
        Adapter {
            content: &mut self.content,
            edits: 0,
        }
    }

    fn adapter_ref<T>(&self, read: impl FnOnce(&Reader<'_>) -> T) -> T {
        read(&Reader {
            content: &self.content,
        })
    }

    fn vim_key(&mut self, key: vim::Key) -> Vec<Event> {
        let inserting = self
            .vim
            .as_ref()
            .is_some_and(|vim| vim.mode() == Mode::Insert && !vim.prompting());
        if inserting && self.typed(key) {
            return Vec::new();
        }
        let Self {
            content,
            history,
            vim,
            revision,
            ..
        } = self;
        let Some(vim) = vim else {
            return Vec::new();
        };
        let mut adapter = Adapter { content, edits: 0 };
        // Drops a match's selection, which normal mode shows only until the next key.
        if vim.mode() == Mode::Normal
            && !vim.prompting()
            && let (position, Some(_)) = adapter.cursor()
        {
            adapter.set_cursor(position, None);
        }
        let effects = vim.key(key, &mut adapter, history);
        if adapter.edits > 0 {
            *revision += 1;
        }
        let mut events = Vec::new();
        for effect in effects {
            match effect {
                vim::Effect::Write => events.push(Event::Write),
                vim::Effect::Quit => events.push(Event::Close),
                vim::Effect::WriteQuit => events.push(Event::WriteClose),
                vim::Effect::Unknown(command) => events.push(Event::Unknown(command)),
                vim::Effect::NotFound(text) => events.push(Event::NotFound(text)),
                vim::Effect::Repeat(steps) => {
                    for step in steps {
                        match step {
                            vim::Recorded::Key(key) => events.extend(self.vim_key(key)),
                            vim::Recorded::Edit(edit) => self.edit(edit),
                        }
                    }
                }
            }
        }
        events
    }

    /// Types `key` in vim's insert mode; false for keys that leave insert mode, which vim takes.
    fn typed(&mut self, key: vim::Key) -> bool {
        let motion = match key {
            vim::Key::Char(character) => return self.edit_typed(Edit::Insert(character)),
            vim::Key::Enter => return self.edit_typed(Edit::Enter),
            vim::Key::Backspace => return self.edit_typed(Edit::Backspace),
            vim::Key::Delete => return self.edit_typed(Edit::Delete),
            vim::Key::Escape | vim::Key::Control('[' | 'c') => return false,
            vim::Key::Control(_) => return true,
            vim::Key::Left => Motion::Left,
            vim::Key::Right => Motion::Right,
            vim::Key::Up => Motion::Up,
            vim::Key::Down => Motion::Down,
            vim::Key::Home => Motion::Home,
            vim::Key::End => Motion::End,
        };
        self.content.perform(Action::Move(motion));
        self.history.seal();
        true
    }

    fn edit_typed(&mut self, edit: Edit) -> bool {
        self.edit(edit);
        true
    }

    /// Makes an edit from iced's keys; undo gets the difference in the lines around the cursor.
    fn edit(&mut self, edit: Edit) {
        if let Some(vim) = &mut self.vim {
            vim.edited(&edit);
        }
        let kind = match edit {
            Edit::Insert(_) | Edit::Enter => Kind::Typing,
            Edit::Backspace | Edit::Delete => Kind::Deleting,
            _ => Kind::Other,
        };
        let cursor = self.content.cursor();
        let anchor = cursor.selection.unwrap_or(cursor.position);
        let count = self.content.line_count();
        let first = cursor.position.line.min(anchor.line).saturating_sub(1);
        let last = (cursor.position.line.max(anchor.line) + 1).min(count.saturating_sub(1));
        let before = self.lines(first, last);
        self.content.perform(Action::Edit(edit));
        let grown = self.content.line_count() as isize - count as isize;
        let last_after = (last as isize + grown).max(first as isize) as usize;
        let after = self.lines(first, last_after);
        let splice = history::difference(at(first, 0), &before, &after);
        if splice.removed == splice.inserted {
            return;
        }
        let kind = if splice.removed.is_empty() || splice.inserted.is_empty() {
            kind
        } else {
            Kind::Other
        };
        self.history.record(splice, cursor.position, kind);
        self.revision += 1;
        let Self { content, vim, .. } = self;
        if let Some(vim) = vim.as_mut().filter(|vim| vim.mode() != Mode::Insert) {
            vim.pointer(&mut Adapter { content, edits: 0 });
        }
    }

    /// Indents, or with `back` takes an indent away, at the cursor or on every line of a selection.
    fn tab(&mut self, back: bool) {
        let cursor = self.content.cursor();
        let anchor = cursor.selection.unwrap_or(cursor.position);
        let (first, last) = buffer::ordered(anchor, cursor.position);
        let unit = if self.tabs { "\t" } else { INDENT };
        if !back && first.line == last.line {
            if self.tabs {
                self.edit(Edit::Insert('\t'));
                return;
            }
            // Spaces to the next tab stop.
            let line = self.line(first.line);
            let column = line
                .get(..first.column.min(line.len()))
                .map_or(0, |head| head.chars().count());
            for _ in 0..INDENT.len() - column % INDENT.len() {
                self.edit(Edit::Insert(' '));
            }
            return;
        }
        let Self {
            content,
            history,
            revision,
            ..
        } = self;
        let mut adapter = Adapter { content, edits: 0 };
        history.begin(cursor.position);
        for line in first.line..=last.line {
            let text = adapter.line(line);
            if back {
                let width = if text.starts_with('\t') {
                    1
                } else {
                    text.bytes()
                        .take(unit.len())
                        .take_while(|byte| *byte == b' ')
                        .count()
                };
                if width > 0 {
                    history.apply(&mut adapter, at(line, 0), at(line, width), "");
                }
            } else if !text.is_empty() {
                history.apply(&mut adapter, at(line, 0), at(line, 0), unit);
            }
        }
        history.end();
        if first.line != last.line {
            let end = at(last.line, adapter.line(last.line).len());
            adapter.set_cursor(end, Some(at(first.line, 0)));
        }
        if adapter.edits > 0 {
            *revision += 1;
        }
    }

    fn lines(&self, first: usize, last: usize) -> String {
        (first..=last)
            .map(|index| self.line(index))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn ending_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn indents_with_tabs(text: &str) -> bool {
    let mut tabs = 0;
    let mut spaces = 0;
    for line in text.lines().take(2000) {
        if line.starts_with('\t') {
            tabs += 1;
        } else if line.starts_with("  ") {
            spaces += 1;
        }
    }
    tabs > spaces
}

/// The editor's content as vim and undo read and change it.
struct Adapter<'c> {
    content: &'c mut Content,
    /// How many changes went through.
    edits: usize,
}

struct Reader<'c> {
    content: &'c Content,
}

impl Reader<'_> {
    fn line(&self, index: usize) -> String {
        self.content
            .line(index)
            .map(|line| line.text.into_owned())
            .unwrap_or_default()
    }
}

impl Buffer for Adapter<'_> {
    /// Leaves out the empty line the editor shows after a final line break.
    fn line_count(&self) -> usize {
        let count = self.content.line_count();
        let after_break = count > 1
            && self
                .content
                .line(count - 1)
                .is_some_and(|line| line.text.is_empty());
        if after_break { count - 1 } else { count }
    }

    fn line(&self, index: usize) -> String {
        Reader {
            content: self.content,
        }
        .line(index)
    }

    fn cursor(&self) -> (Position, Option<Position>) {
        let cursor = self.content.cursor();
        (
            cursor.position,
            cursor.selection.filter(|anchor| *anchor != cursor.position),
        )
    }

    fn set_cursor(&mut self, position: Position, anchor: Option<Position>) {
        self.content.move_to(Cursor {
            position,
            selection: Some(anchor.unwrap_or(position)),
        });
        if anchor.is_none() {
            // A move with an empty selection drops it, leaving the cursor.
            self.content.perform(Action::Move(Motion::Left));
        }
    }

    fn replace(&mut self, start: Position, end: Position, text: &str) {
        self.edits += 1;
        self.content.move_to(Cursor {
            position: end,
            selection: Some(start),
        });
        if text.is_empty() {
            if start == end {
                self.content.perform(Action::Move(Motion::Left));
            } else {
                self.content.perform(Action::Edit(Edit::Delete));
            }
        } else {
            self.content
                .perform(Action::Edit(Edit::Paste(Arc::new(text.to_owned()))));
        }
    }

    fn page(&mut self, down: bool) {
        self.content.perform(Action::Move(if down {
            Motion::PageDown
        } else {
            Motion::PageUp
        }));
    }
}

/// The editor's binding for a key; `None` leaves it to the app, as for most Ctrl shortcuts.
fn binding(press: KeyPress, vim: Option<(Mode, bool)>) -> Option<Binding<Message>> {
    if !matches!(press.status, Status::Focused { .. }) {
        return None;
    }
    let modifiers = press.modifiers;
    let tab = matches!(press.key.as_ref(), keyboard::Key::Named(Named::Tab))
        && !modifiers.command()
        && !modifiers.alt();
    let control = modifiers
        .control()
        .then(|| press.key.to_latin(press.physical_key))
        .flatten();
    match vim {
        None => {
            if tab {
                return Some(Binding::Custom(Message::Tab {
                    back: modifiers.shift(),
                }));
            }
            iced_binding(press)
        }
        // `mode` is the one the editor was last drawn in, which may have changed since.
        Some((mode, prompting)) => {
            let inserting = mode == Mode::Insert && !prompting;
            if let Some(letter) = control {
                let vim_letters: &[char] = if prompting {
                    &['[', 'c']
                } else if inserting {
                    &['[']
                } else {
                    &['r', 'd', 'u', 'b', '[', 'n', 'p']
                };
                if vim_letters.contains(&letter) {
                    return Some(Binding::Custom(Message::Vim(vim::Key::Control(letter))));
                }
            }
            if modifiers.command() || modifiers.alt() || modifiers.logo() {
                // Copy, paste and select all; other shortcuts go to the app.
                return iced_binding(press);
            }
            if tab && inserting {
                return Some(Binding::Custom(Message::Tab {
                    back: modifiers.shift(),
                }));
            }
            if tab {
                // Does nothing, but keeps the focus in the editor.
                return Some(Binding::Sequence(Vec::new()));
            }
            match vim_key(&press) {
                Some(key) => Some(Binding::Custom(Message::Vim(key))),
                // Such as Page Up, while typing.
                None if inserting => iced_binding(press),
                None => None,
            }
        }
    }
}

/// iced's own keys, except text typed with Ctrl or Command and no Alt, which goes to the app.
fn iced_binding(press: KeyPress) -> Option<Binding<Message>> {
    let modifiers = press.modifiers;
    let shortcut = (modifiers.control() || modifiers.command()) && !modifiers.alt();
    match Binding::from_key_press(press) {
        Some(Binding::Insert(_)) if shortcut => None,
        binding => binding,
    }
}

fn vim_key(press: &KeyPress) -> Option<vim::Key> {
    Some(match press.key.as_ref() {
        keyboard::Key::Named(Named::Escape) => vim::Key::Escape,
        keyboard::Key::Named(Named::Enter) => vim::Key::Enter,
        keyboard::Key::Named(Named::Backspace) => vim::Key::Backspace,
        keyboard::Key::Named(Named::Delete) => vim::Key::Delete,
        keyboard::Key::Named(Named::ArrowLeft) => vim::Key::Left,
        keyboard::Key::Named(Named::ArrowRight) => vim::Key::Right,
        keyboard::Key::Named(Named::ArrowUp) => vim::Key::Up,
        keyboard::Key::Named(Named::ArrowDown) => vim::Key::Down,
        keyboard::Key::Named(Named::Home) => vim::Key::Home,
        keyboard::Key::Named(Named::End) => vim::Key::End,
        keyboard::Key::Named(Named::Tab) => return None,
        _ => {
            let text = press.text.as_ref()?;
            vim::Key::Char(text.chars().find(|character| !character.is_control())?)
        }
    })
}

fn style(theme: &Theme, _status: text_editor::Status) -> text_editor::Style {
    let scheme = crate::Scheme::of(theme);
    text_editor::Style {
        background: Background::Color(scheme.surface),
        border: Border::default(),
        placeholder: scheme.on_surface_variant,
        value: scheme.on_surface,
        selection: crate::faded(scheme.primary, 0.3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(editor: &mut SourceEditor, text: &str) {
        for character in text.chars() {
            let edit = match character {
                '\n' => Edit::Enter,
                '\u{8}' => Edit::Backspace,
                _ => Edit::Insert(character),
            };
            editor.update(Message::Action(Action::Edit(edit)));
        }
    }

    #[test]
    fn replaced_typing_and_deleting_undo_in_runs() {
        let mut editor = SourceEditor::new("one\ntwo");
        for (column, letter) in [(3, "a"), (4, "b")] {
            editor.replace(at(0, column), at(0, column), letter);
        }
        assert_eq!(editor.text(), "oneab\ntwo");
        assert_eq!(editor.position(), at(0, 5));
        for column in [2, 1] {
            editor.replace(at(1, column), at(1, column + 1), "");
        }
        editor.replace(at(1, 0), at(1, 1), "T");
        assert_eq!(editor.text(), "oneab\nT");
        assert_eq!(editor.revision(), 5);
        assert!(editor.undo());
        assert_eq!(editor.text(), "oneab\nt");
        assert!(editor.undo());
        assert_eq!(editor.text(), "oneab\ntwo");
        assert_eq!(editor.position(), at(1, 3));
        assert!(editor.undo());
        assert_eq!(editor.text(), "one\ntwo");
        assert_eq!(editor.position(), at(0, 3));
        // The same text again is no change.
        editor.replace(at(0, 0), at(0, 3), "one");
        assert_eq!(editor.revision(), 8);
    }

    /// Escape is `\u{1b}`, Enter `\n` and Ctrl letters their control characters.
    fn keys(editor: &mut SourceEditor, keys: &str) -> Vec<Event> {
        let mut events = Vec::new();
        for character in keys.chars() {
            let key = match character {
                '\u{1b}' => vim::Key::Escape,
                '\n' => vim::Key::Enter,
                '\u{8}' => vim::Key::Backspace,
                '\u{1}'..='\u{1a}' => vim::Key::Control(char::from(b'a' + character as u8 - 1)),
                _ => vim::Key::Char(character),
            };
            events.extend(editor.update(Message::Vim(key)));
        }
        events
    }

    fn go(editor: &mut SourceEditor, line: usize, column: usize) {
        editor.adapter().set_cursor(at(line, column), None);
    }

    #[test]
    fn keeps_line_endings_and_tabs() {
        let editor = SourceEditor::new("one\r\ntwo\r\n");
        assert_eq!(editor.text(), "one\r\ntwo\r\n");
        assert!(indents_with_tabs("a\n\tb\n\tc\n  d"));
        assert!(!indents_with_tabs("a\n  b\n\tc\n  d"));
    }

    #[test]
    fn typing_undoes_by_runs() {
        let mut editor = SourceEditor::new("one\ntwo");
        go(&mut editor, 1, 3);
        let events = editor.update(Message::Action(Action::Edit(Edit::Insert('!'))));
        assert_eq!(events, vec![Event::Changed]);
        typed(&mut editor, "\nthree");
        assert_eq!(editor.text(), "one\ntwo!\nthree");
        assert_eq!(editor.cursor(), (3, 6));
        assert!(editor.undo());
        assert_eq!(editor.text(), "one\ntwo!");
        assert!(editor.undo());
        assert_eq!(editor.text(), "one\ntwo");
        assert!(!editor.can_undo());
        assert!(editor.redo());
        assert!(editor.redo());
        assert_eq!(editor.text(), "one\ntwo!\nthree");
        assert!(!editor.can_redo());
    }

    #[test]
    fn deleting_across_lines_undoes() {
        let mut editor = SourceEditor::new("ab\ncd\nef");
        go(&mut editor, 2, 0);
        typed(&mut editor, "\u{8}\u{8}");
        assert_eq!(editor.text(), "ab\ncef");
        editor.undo();
        assert_eq!(editor.text(), "ab\ncd\nef");
        assert_eq!(editor.cursor(), (3, 1));
    }

    #[test]
    fn pasting_over_a_selection_undoes() {
        let mut editor = SourceEditor::new("one\ntwo\nthree");
        editor.select(at(0, 1), at(2, 2));
        editor.update(Message::Action(Action::Edit(Edit::Paste(Arc::new(
            "X\nY".to_owned(),
        )))));
        assert_eq!(editor.text(), "oX\nYree");
        editor.undo();
        assert_eq!(editor.text(), "one\ntwo\nthree");
    }

    #[test]
    fn tab_goes_to_the_next_stop_and_shift_tab_takes_back() {
        let mut editor = SourceEditor::new("ab\ncd");
        go(&mut editor, 0, 2);
        editor.update(Message::Tab { back: false });
        assert_eq!(editor.line(0), "ab  ");
        editor.select(at(0, 0), at(1, 1));
        editor.update(Message::Tab { back: false });
        assert_eq!(editor.text(), "    ab  \n    cd");
        editor.update(Message::Tab { back: true });
        editor.update(Message::Tab { back: true });
        assert_eq!(editor.text(), "ab  \ncd");
        let mut tabbed = SourceEditor::new("\tone\n\ttwo");
        go(&mut tabbed, 1, 4);
        tabbed.update(Message::Tab { back: false });
        assert_eq!(tabbed.line(1), "\ttwo\t");
    }

    #[test]
    fn vim_edits_undo_and_repeat() {
        let mut editor = SourceEditor::new("alpha beta\ngamma\ndelta");
        editor.set_vim(true);
        assert_eq!(editor.vim().map(|vim| vim.mode), Some(Mode::Normal));
        keys(&mut editor, "dd");
        assert_eq!(editor.text(), "gamma\ndelta");
        keys(&mut editor, "u");
        assert_eq!(editor.text(), "alpha beta\ngamma\ndelta");
        keys(&mut editor, "cw");
        assert_eq!(editor.vim().map(|vim| vim.mode), Some(Mode::Insert));
        typed(&mut editor, "omega");
        keys(&mut editor, "\u{1b}");
        assert_eq!(editor.line(0), "omega beta");
        assert_eq!(editor.cursor(), (1, 5));
        keys(&mut editor, "w.");
        assert_eq!(editor.line(0), "omega omega");
        keys(&mut editor, "uu");
        assert_eq!(editor.line(0), "alpha beta");
        keys(&mut editor, "\u{12}");
        assert_eq!(editor.line(0), "omega beta");
    }

    #[test]
    fn vim_keys_follow_the_mode_they_arrive_in() {
        // Keys sent faster than the editor is drawn all come as vim keys.
        let mut editor = SourceEditor::new("alpha beta\ngamma");
        editor.set_vim(true);
        keys(&mut editor, "cwomega\u{1b}");
        assert_eq!(editor.line(0), "omega beta");
        assert_eq!(editor.vim().map(|vim| vim.mode), Some(Mode::Normal));
        keys(&mut editor, "jA!\n\u{8}x\u{1b}");
        assert_eq!(editor.text(), "omega beta\ngamma!x");
        keys(&mut editor, "u");
        assert_eq!(editor.text(), "omega beta\ngamma");
        keys(&mut editor, "k.");
        assert_eq!(editor.text(), "omega beta!x\ngamma");
    }

    #[test]
    fn vim_counts_and_prompts() {
        let mut editor = SourceEditor::new("a\nb\nc\nd");
        editor.set_vim(true);
        keys(&mut editor, "2j");
        assert_eq!(editor.cursor(), (3, 1));
        keys(&mut editor, ":1");
        assert_eq!(
            editor.vim().and_then(|vim| vim.prompt),
            Some(":1".to_owned())
        );
        keys(&mut editor, "\n");
        assert_eq!(editor.cursor(), (1, 1));
        assert_eq!(keys(&mut editor, ":w\n"), vec![Event::Write]);
        assert_eq!(keys(&mut editor, ":wq\n"), vec![Event::WriteClose]);
        assert_eq!(
            keys(&mut editor, ":nope\n"),
            vec![Event::Unknown("nope".to_owned())]
        );
        assert_eq!(
            keys(&mut editor, "/zz\n"),
            vec![Event::NotFound("zz".to_owned())]
        );
        keys(&mut editor, "Gdd");
        assert_eq!(editor.text(), "a\nb\nc");
    }

    #[test]
    fn vim_normal_mode_keeps_off_the_line_end() {
        let mut editor = SourceEditor::new("abc\nde");
        editor.set_vim(true);
        editor.update(Message::Action(Action::Move(Motion::End)));
        assert_eq!(editor.cursor(), (1, 3));
        editor.select(at(1, 0), at(1, 2));
        assert_eq!(editor.cursor(), (2, 1));
        keys(&mut editor, "A");
        typed(&mut editor, "f");
        keys(&mut editor, "\u{1b}");
        assert_eq!(editor.text(), "abc\ndef");
        assert_eq!(editor.cursor(), (2, 3));
    }

    #[test]
    fn a_match_in_normal_mode_shows_until_a_key() {
        let mut editor = SourceEditor::new("one two three");
        editor.set_vim(true);
        editor.select(at(0, 4), at(0, 7));
        assert_eq!(editor.content.selection().as_deref(), Some("two"));
        assert_eq!(editor.cursor(), (1, 5));
        assert_eq!(editor.vim().map(|vim| vim.mode), Some(Mode::Normal));
        keys(&mut editor, "x");
        assert_eq!(editor.text(), "one wo three");
        assert_eq!(editor.content.selection(), None);
    }

    #[test]
    fn vim_keeps_the_final_line_break() {
        let vim = |text: &str, typed: &str| {
            let mut editor = SourceEditor::new(text);
            editor.set_vim(true);
            keys(&mut editor, typed);
            (editor.text(), editor.cursor())
        };
        assert_eq!(vim("a\nb\n", "G"), ("a\nb\n".to_owned(), (2, 1)));
        assert_eq!(vim("a\nb\n", "Gjj"), ("a\nb\n".to_owned(), (2, 1)));
        assert_eq!(vim("a\nb\n", "Gox\u{1b}").0, "a\nb\nx\n");
        assert_eq!(vim("a\nb\n", "GJ").0, "a\nb\n");
        assert_eq!(vim("a\nb\n", "Gdd").0, "a\n");
        assert_eq!(vim("a\nb\n", "yyGp").0, "a\nb\na\n");
        // A last line left empty on purpose is still a line.
        assert_eq!(vim("a\n\n", "Gox\u{1b}").0, "a\n\nx\n");
        assert_eq!(vim("a\nb", "Gox\u{1b}").0, "a\nb\nx");
        // The cursor put on the empty line after the break goes back up.
        let mut editor = SourceEditor::new("a\nb\n");
        editor.set_vim(true);
        editor.update(Message::Action(Action::Move(Motion::DocumentEnd)));
        assert_eq!(editor.cursor(), (2, 1));
    }

    fn press(text: &str, modifiers: keyboard::Modifiers) -> KeyPress {
        use keyboard::key::{Code, Physical};
        let key = match text {
            "Escape" => keyboard::Key::Named(Named::Escape),
            "Tab" => keyboard::Key::Named(Named::Tab),
            _ => keyboard::Key::Character(text.to_lowercase().into()),
        };
        // Ctrl turns a letter into its control character and leaves other characters alone.
        let letter = text
            .chars()
            .next()
            .filter(|letter| text.len() == 1 && letter.is_ascii_alphabetic());
        let typed = match letter {
            Some(letter) if modifiers.control() => {
                Some(char::from(letter.to_ascii_lowercase() as u8 - b'a' + 1).to_string())
            }
            _ => (text.chars().count() == 1).then(|| text.to_owned()),
        };
        KeyPress {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Code(Code::KeyA),
            modifiers,
            text: typed.map(Into::into),
            status: Status::Focused { is_hovered: false },
        }
    }

    #[test]
    fn keys_go_to_vim_iced_or_the_app() {
        use keyboard::Modifiers;
        let plain = Modifiers::empty();
        let normal = Some((Mode::Normal, false));
        let custom = |binding: Option<Binding<Message>>| match binding {
            Some(Binding::Custom(message)) => Some(format!("{message:?}")),
            _ => None,
        };
        assert_eq!(
            custom(binding(press("d", plain), normal)),
            Some("Vim(Char('d'))".to_owned())
        );
        assert_eq!(
            custom(binding(press("A", Modifiers::SHIFT), normal)),
            Some("Vim(Char('A'))".to_owned())
        );
        assert_eq!(
            custom(binding(press("r", Modifiers::CTRL), normal)),
            Some("Vim(Control('r'))".to_owned())
        );
        // Undo, save and find stay the app's.
        assert!(binding(press("z", Modifiers::CTRL), normal).is_none());
        assert!(binding(press("s", Modifiers::CTRL), None).is_none());
        // Ctrl with a character that is not a letter is a shortcut too.
        assert!(binding(press(",", Modifiers::CTRL), None).is_none());
        assert!(binding(press("=", Modifiers::CTRL), Some((Mode::Insert, false))).is_none());
        assert!(matches!(
            binding(press("@", Modifiers::CTRL | Modifiers::ALT), None),
            Some(Binding::Insert('@'))
        ));
        assert!(matches!(
            binding(press("c", Modifiers::CTRL), normal),
            Some(Binding::Copy)
        ));
        assert_eq!(
            custom(binding(press("Escape", plain), Some((Mode::Insert, false)))),
            Some("Vim(Escape)".to_owned())
        );
        // Typing goes through vim, which knows the mode at that moment.
        assert_eq!(
            custom(binding(press("x", plain), Some((Mode::Insert, false)))),
            Some("Vim(Char('x'))".to_owned())
        );
        assert!(matches!(
            binding(press("v", Modifiers::CTRL), Some((Mode::Insert, false))),
            Some(Binding::Paste)
        ));
        assert_eq!(
            custom(binding(press("Tab", Modifiers::SHIFT), None)),
            Some("Tab { back: true }".to_owned())
        );
        assert!(matches!(
            binding(press("Tab", plain), normal),
            Some(Binding::Sequence(keys)) if keys.is_empty()
        ));
        let unfocused = KeyPress {
            status: Status::Active,
            ..press("d", plain)
        };
        assert!(binding(unfocused, normal).is_none());
    }

    #[test]
    fn reload_keeps_the_line_and_forgets_undo() {
        let mut editor = SourceEditor::new("one\ntwo\nthree");
        go(&mut editor, 2, 1);
        typed(&mut editor, "x");
        editor.reload("uno\ndos\ntres\n");
        assert!(!editor.can_undo());
        assert_eq!(editor.cursor(), (3, 1));
        assert_eq!(editor.text(), "uno\ndos\ntres\n");
    }
}
