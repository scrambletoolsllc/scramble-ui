//! Vim's modal editing; the editor types in insert mode and tells [`Vim::edited`] for `.`.

use std::collections::HashMap;

use iced::widget::text_editor::{Edit, Position};

use super::buffer::{self, Buffer, at};
use super::history::History;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Control(char),
    Escape,
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// What the editor or the app does for a command.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// `:w`
    Write,
    /// `:q`
    Quit,
    /// `:wq` and `:x`
    WriteQuit,
    /// A `:` command vim does not know here.
    Unknown(String),
    /// A search found nothing.
    NotFound(String),
    /// `.`: the keys and typing of the last change, to replay.
    Repeat(Vec<Recorded>),
}

/// A step of a change, kept for `.`.
#[derive(Debug, Clone, PartialEq)]
pub enum Recorded {
    Key(Key),
    Edit(Edit),
}

#[derive(Debug, Clone, Default)]
struct Register {
    text: String,
    /// Whole lines, which go in as lines of their own.
    linewise: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindKind {
    To,
    Till,
    BackTo,
    BackTill,
}

impl FindKind {
    fn reversed(self) -> Self {
        match self {
            Self::To => Self::BackTo,
            Self::Till => Self::BackTill,
            Self::BackTo => Self::To,
            Self::BackTill => Self::Till,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    NextLine,
    PreviousLine,
    WordStart { big: bool },
    WordBack { big: bool },
    WordEnd { big: bool },
    LineStart,
    FirstNonBlank,
    LineEnd,
    FirstLine,
    LastLine,
    Find { kind: FindKind, target: char },
    RepeatFind { reverse: bool },
    ParagraphForward,
    ParagraphBack,
    Matching,
    SearchNext { reverse: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lower,
    Upper,
    Toggle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Object {
    inner: bool,
    kind: char,
}

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Motion(Motion),
    Object(Object),
    Lines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertAt {
    Before,
    After,
    LineStart,
    LineEnd,
    Below,
    Above,
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Move(Motion),
    Operate(Operator, Target),
    Selection(Operator),
    SelectionLines(Operator),
    SelectObject(Object),
    Insert(InsertAt),
    Put { before: bool },
    Join,
    Replace(char),
    ToggleCase,
    Undo,
    Redo,
    Repeat,
    Visual(Mode),
    SwapEnds,
    Prompt(char),
    SearchWord { forward: bool },
    Page { down: bool },
    Escape,
}

#[derive(Debug, Clone, PartialEq)]
struct Command {
    count: Option<usize>,
    action: Action,
}

#[derive(Debug, Clone, PartialEq)]
enum Parse {
    Incomplete,
    Invalid,
    Done(Command),
}

/// Text from `start` up to, not including, `end`; or whole lines.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Range {
    Chars(Position, Position),
    Lines(usize, usize),
}

struct Jump {
    to: Position,
    linewise: bool,
    inclusive: bool,
}

#[derive(Debug)]
pub struct Vim {
    mode: Mode,
    /// The keys of the command being typed.
    keys: Vec<Key>,
    /// In visual modes, where the selection began and where the cursor is.
    anchor: Position,
    cursor: Position,
    register: Register,
    /// The column, in characters, that `j` and `k` keep to.
    column: Option<usize>,
    find: Option<(FindKind, char)>,
    search: Option<(String, bool)>,
    /// The `:`, `/` or `?` line being typed.
    prompt: Option<(char, String)>,
    /// The change being recorded for `.`, while its insert lasts.
    change: Vec<Recorded>,
    recording: bool,
    last_change: Vec<Recorded>,
    /// What `>` adds to a line: a tab or spaces.
    indent: String,
}

impl Vim {
    pub fn new(indent: &str) -> Self {
        Self {
            mode: Mode::default(),
            keys: Vec::new(),
            anchor: at(0, 0),
            cursor: at(0, 0),
            register: Register::default(),
            column: None,
            find: None,
            search: None,
            prompt: None,
            change: Vec::new(),
            recording: false,
            last_change: Vec::new(),
            indent: indent.to_owned(),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The keys of a command typed so far, as vim shows them.
    pub fn pending(&self) -> String {
        self.keys
            .iter()
            .filter_map(|key| match key {
                Key::Char(character) => Some(character.to_string()),
                Key::Control(character) => Some(format!("^{}", character.to_ascii_uppercase())),
                _ => None,
            })
            .collect()
    }

    /// The `:`, `/` or `?` line being typed, with its prompt.
    pub fn prompt(&self) -> Option<String> {
        self.prompt
            .as_ref()
            .map(|(prompt, text)| format!("{prompt}{text}"))
    }

    /// Whether keys go to the `:`, `/` or `?` line.
    pub fn prompting(&self) -> bool {
        self.prompt.is_some()
    }

    /// Notes typing in insert mode, for `.`.
    pub fn edited(&mut self, edit: &Edit) {
        if self.recording {
            self.change.push(Recorded::Edit(edit.clone()));
        }
    }

    /// Follows a click or drag in the editor; a selection made with the pointer is a visual one.
    pub fn pointer<B: Buffer + ?Sized>(&mut self, buffer: &mut B) {
        self.keys.clear();
        if self.mode == Mode::Insert {
            return;
        }
        let (position, anchor) = buffer.cursor();
        match anchor.filter(|anchor| *anchor != position) {
            Some(anchor) => {
                let mut cells = Cells::new(buffer);
                self.anchor = anchor;
                let cursor = if buffer::before(anchor, position) {
                    cells.prev_in_line(position).unwrap_or(position)
                } else {
                    position
                };
                self.cursor = cells.clamp(cursor);
                drop(cells);
                if self.mode != Mode::VisualLine {
                    self.mode = Mode::Visual;
                }
                self.show(buffer);
            }
            None => {
                self.mode = Mode::Normal;
                self.settle(buffer);
            }
        }
    }

    pub fn key<B: Buffer + ?Sized>(
        &mut self,
        key: Key,
        buffer: &mut B,
        history: &mut History,
    ) -> Vec<Effect> {
        if self.prompt.is_some() {
            return self.prompt_key(key, buffer);
        }
        if self.mode == Mode::Insert {
            if matches!(key, Key::Escape | Key::Control('[') | Key::Control('c')) {
                self.leave_insert(buffer, history);
            }
            return Vec::new();
        }
        self.keys.push(key);
        let visual = matches!(self.mode, Mode::Visual | Mode::VisualLine);
        match parse(&self.keys, visual) {
            Parse::Incomplete => Vec::new(),
            Parse::Invalid => {
                self.keys.clear();
                Vec::new()
            }
            Parse::Done(command) => {
                let keys = std::mem::take(&mut self.keys);
                let is_change = !visual && changes(&command.action);
                let effects = self.execute(command, buffer, history);
                if is_change {
                    self.change = keys.into_iter().map(Recorded::Key).collect();
                    if self.mode == Mode::Insert {
                        self.recording = true;
                    } else {
                        self.last_change = std::mem::take(&mut self.change);
                    }
                }
                effects
            }
        }
    }

    fn execute<B: Buffer + ?Sized>(
        &mut self,
        command: Command,
        buffer: &mut B,
        history: &mut History,
    ) -> Vec<Effect> {
        let keeps_column = matches!(
            command.action,
            Action::Move(Motion::Up | Motion::Down | Motion::LineEnd)
        );
        let effects = if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
            self.visual(command, buffer, history)
        } else {
            self.normal(command, buffer, history)
        };
        if !keeps_column {
            self.column = None;
        }
        effects
    }

    fn normal<B: Buffer + ?Sized>(
        &mut self,
        command: Command,
        buffer: &mut B,
        history: &mut History,
    ) -> Vec<Effect> {
        let count = command.count;
        let times = count.unwrap_or(1);
        let position = Cells::new(buffer).clamp(buffer.cursor().0);
        let mut effects = Vec::new();
        match command.action {
            Action::Move(motion) => {
                let searching = matches!(motion, Motion::SearchNext { .. });
                let found = {
                    let mut cells = Cells::new(buffer);
                    self.travel(&mut cells, &motion, position, count, false)
                        .map(|jump| cells.clamp(jump.to))
                };
                match found {
                    Some(to) => {
                        buffer.set_cursor(to, None);
                        if motion == Motion::LineEnd {
                            self.column = Some(usize::MAX);
                        }
                    }
                    None if searching => {
                        if let Some((text, _)) = &self.search {
                            effects.push(Effect::NotFound(text.clone()));
                        }
                    }
                    None => {}
                }
            }
            Action::Operate(operator, target) => {
                let range = {
                    let mut cells = Cells::new(buffer);
                    self.target_range(&mut cells, operator, target, position, count)
                };
                if let Some(range) = range {
                    self.apply(operator, range, position, buffer, history);
                }
            }
            Action::Insert(place) => self.insert(place, position, buffer, history),
            Action::Put { before } => self.put(before, times, position, buffer, history),
            Action::Join => self.join(position.line, times.max(2) - 1, position, buffer, history),
            Action::Replace(character) => {
                let line = buffer.line(position.line);
                let rest = &line[position.column..];
                let ends: Vec<usize> = rest
                    .char_indices()
                    .map(|(index, character)| position.column + index + character.len_utf8())
                    .take(times)
                    .collect();
                if ends.len() == times {
                    let end = at(position.line, ends[times - 1]);
                    history.begin(position);
                    history.apply(buffer, position, end, &character.to_string().repeat(times));
                    history.end();
                    let last =
                        Cells::new(buffer).clamp(at(position.line, end.column.saturating_sub(1)));
                    let last = Cells::new(buffer).char_start(last);
                    buffer.set_cursor(last, None);
                }
            }
            Action::ToggleCase => {
                let line = buffer.line(position.line);
                let end = line[position.column..]
                    .char_indices()
                    .nth(times)
                    .map_or(line.len(), |(index, _)| position.column + index);
                let text = toggled(&line[position.column..end]);
                history.begin(position);
                history.apply(buffer, position, at(position.line, end), &text);
                history.end();
                let next = Cells::new(buffer).clamp(at(position.line, end));
                buffer.set_cursor(next, None);
            }
            Action::Undo => {
                for _ in 0..times {
                    if !history.undo(buffer) {
                        break;
                    }
                }
            }
            Action::Redo => {
                for _ in 0..times {
                    if !history.redo(buffer) {
                        break;
                    }
                }
            }
            Action::Repeat if !self.last_change.is_empty() => {
                let mut replay = Vec::new();
                for _ in 0..times {
                    replay.extend(self.last_change.iter().cloned());
                }
                effects.push(Effect::Repeat(replay));
            }
            Action::Visual(mode) => {
                self.mode = mode;
                self.anchor = position;
                self.cursor = position;
                self.show(buffer);
                return effects;
            }
            Action::Prompt(prompt) => self.prompt = Some((prompt, String::new())),
            Action::SearchWord { forward } => {
                effects.extend(self.search_word(forward, position, buffer));
            }
            Action::Page { down } => buffer.page(down),
            _ => {}
        }
        self.settle(buffer);
        effects
    }

    fn visual<B: Buffer + ?Sized>(
        &mut self,
        command: Command,
        buffer: &mut B,
        history: &mut History,
    ) -> Vec<Effect> {
        let count = command.count;
        let mut effects = Vec::new();
        let (first, last) = buffer::ordered(self.anchor, self.cursor);
        let selection = match self.mode {
            Mode::VisualLine => Range::Lines(first.line, last.line),
            _ => Range::Chars(first, Cells::new(buffer).after(last)),
        };
        match command.action {
            Action::Move(motion) => {
                let mut cells = Cells::new(buffer);
                if let Some(jump) = self.travel(&mut cells, &motion, self.cursor, count, false) {
                    self.cursor = cells.clamp(jump.to);
                    if motion == Motion::LineEnd {
                        self.column = Some(usize::MAX);
                    }
                }
            }
            Action::Selection(operator) => {
                self.mode = Mode::Normal;
                self.apply(operator, selection, first, buffer, history);
                if self.mode != Mode::Insert {
                    self.settle(buffer);
                }
                return effects;
            }
            Action::SelectionLines(operator) => {
                self.mode = Mode::Normal;
                self.apply(
                    operator,
                    Range::Lines(first.line, last.line),
                    first,
                    buffer,
                    history,
                );
                if self.mode != Mode::Insert {
                    self.settle(buffer);
                }
                return effects;
            }
            Action::SelectObject(object) => {
                let mut cells = Cells::new(buffer);
                if let Some(Range::Chars(start, end)) = cells.object(object, self.cursor) {
                    self.anchor = start;
                    self.cursor = cells.prev(end).map_or(start, |last| cells.clamp(last));
                }
            }
            Action::Put { .. } => {
                self.mode = Mode::Normal;
                let register = self.register.clone();
                history.begin(first);
                let (start, end) = self.bounds(selection, buffer);
                self.yank(selection, buffer);
                let text = match (selection, register.linewise) {
                    (Range::Lines(..), true) => register.text.trim_end_matches('\n').to_owned(),
                    (Range::Chars(..), true) => format!("\n{}", register.text),
                    _ => register.text,
                };
                history.apply(buffer, start, end, &text);
                history.end();
                self.settle(buffer);
                return effects;
            }
            Action::Join => {
                self.mode = Mode::Normal;
                let joins = (last.line - first.line).max(1);
                self.join(first.line, joins, first, buffer, history);
                self.settle(buffer);
                return effects;
            }
            Action::SwapEnds => std::mem::swap(&mut self.anchor, &mut self.cursor),
            Action::Visual(mode) => {
                if mode == self.mode {
                    return self.leave_visual(buffer);
                }
                self.mode = mode;
            }
            Action::Escape => return self.leave_visual(buffer),
            Action::Prompt(prompt) => self.prompt = Some((prompt, String::new())),
            Action::Undo => {
                self.leave_visual(buffer);
                history.undo(buffer);
                self.settle(buffer);
                return effects;
            }
            Action::SearchWord { forward } => {
                effects.extend(self.search_word(forward, self.cursor, buffer));
                let found = buffer.cursor().0;
                self.cursor = found;
            }
            _ => {}
        }
        self.show(buffer);
        effects
    }

    fn leave_visual<B: Buffer + ?Sized>(&mut self, buffer: &mut B) -> Vec<Effect> {
        self.mode = Mode::Normal;
        buffer.set_cursor(self.cursor, None);
        self.settle(buffer);
        Vec::new()
    }

    fn leave_insert<B: Buffer + ?Sized>(&mut self, buffer: &mut B, history: &mut History) {
        while history.grouping() {
            history.end();
        }
        history.seal();
        self.mode = Mode::Normal;
        let position = buffer.cursor().0;
        let left = Cells::new(buffer)
            .prev_in_line(position)
            .unwrap_or(position);
        buffer.set_cursor(left, None);
        self.settle(buffer);
        if self.recording {
            self.change.push(Recorded::Key(Key::Escape));
            self.last_change = std::mem::take(&mut self.change);
            self.recording = false;
        }
    }

    /// Shows the visual selection in the editor, the character under the cursor included.
    fn show<B: Buffer + ?Sized>(&self, buffer: &mut B) {
        let mut cells = Cells::new(buffer);
        let shown = match self.mode {
            Mode::VisualLine => {
                let (first, last) = if self.cursor.line < self.anchor.line {
                    (self.cursor.line, self.anchor.line)
                } else {
                    (self.anchor.line, self.cursor.line)
                };
                let start = at(first, 0);
                let end = at(last, cells.len(last));
                if self.cursor.line < self.anchor.line {
                    (start, end)
                } else {
                    (end, start)
                }
            }
            Mode::Visual => {
                if buffer::before(self.cursor, self.anchor) {
                    (self.cursor, cells.after(self.anchor))
                } else {
                    (cells.after(self.cursor), self.anchor)
                }
            }
            _ => return,
        };
        drop(cells);
        buffer.set_cursor(shown.0, Some(shown.1));
    }

    /// Keeps the cursor on a character in normal mode, as vim does.
    fn settle<B: Buffer + ?Sized>(&mut self, buffer: &mut B) {
        if self.mode != Mode::Normal {
            return;
        }
        let (position, anchor) = buffer.cursor();
        let clamped = Cells::new(buffer).clamp(position);
        if clamped != position || anchor.is_some_and(|anchor| anchor != position) {
            buffer.set_cursor(clamped, None);
        }
    }

    fn prompt_key<B: Buffer + ?Sized>(&mut self, key: Key, buffer: &mut B) -> Vec<Effect> {
        let Some((_, text)) = self.prompt.as_mut() else {
            return Vec::new();
        };
        match key {
            Key::Escape | Key::Control('[') | Key::Control('c') => self.prompt = None,
            Key::Backspace => {
                if text.pop().is_none() {
                    self.prompt = None;
                }
            }
            Key::Char(character) => text.push(character),
            Key::Enter => {
                if let Some((prompt, text)) = self.prompt.take() {
                    return self.run_prompt(prompt, text, buffer);
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn run_prompt<B: Buffer + ?Sized>(
        &mut self,
        prompt: char,
        text: String,
        buffer: &mut B,
    ) -> Vec<Effect> {
        if prompt == ':' {
            let command = text.trim();
            return match command {
                "" => Vec::new(),
                "w" | "w!" | "write" => vec![Effect::Write],
                "q" | "q!" | "quit" | "quit!" | "close" => vec![Effect::Quit],
                "wq" | "wq!" | "x" | "x!" | "xit" | "exit" => vec![Effect::WriteQuit],
                number if number.bytes().all(|byte| byte.is_ascii_digit()) => {
                    let line = number.parse::<usize>().unwrap_or(1).max(1) - 1;
                    let to = {
                        let mut cells = Cells::new(buffer);
                        let line = line.min(cells.last_line());
                        at(line, cells.first_non_blank(line))
                    };
                    self.cursor = to;
                    buffer.set_cursor(to, None);
                    self.settle(buffer);
                    if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                        self.show(buffer);
                    }
                    Vec::new()
                }
                other => vec![Effect::Unknown(other.to_owned())],
            };
        }
        let forward = prompt == '/';
        let text = if text.is_empty() {
            match &self.search {
                Some((last, _)) => last.clone(),
                None => return Vec::new(),
            }
        } else {
            text
        };
        self.search = Some((text.clone(), forward));
        let from = match self.mode {
            Mode::Visual | Mode::VisualLine => self.cursor,
            _ => buffer.cursor().0,
        };
        let found = search(&mut Cells::new(buffer), from, &text, forward);
        match found {
            Some(to) => {
                if matches!(self.mode, Mode::Visual | Mode::VisualLine) {
                    self.cursor = to;
                    self.show(buffer);
                } else {
                    buffer.set_cursor(to, None);
                    self.settle(buffer);
                }
                Vec::new()
            }
            None => vec![Effect::NotFound(text)],
        }
    }

    fn search_word<B: Buffer + ?Sized>(
        &mut self,
        forward: bool,
        from: Position,
        buffer: &mut B,
    ) -> Vec<Effect> {
        let word = {
            let mut cells = Cells::new(buffer);
            match cells.object(
                Object {
                    inner: true,
                    kind: 'w',
                },
                from,
            ) {
                Some(Range::Chars(start, end)) if start.line == end.line => {
                    let text = cells.text(start.line)[start.column..end.column].to_owned();
                    (!text.trim().is_empty()).then_some((text, start))
                }
                _ => None,
            }
        };
        let Some((word, start)) = word else {
            return Vec::new();
        };
        self.search = Some((word.clone(), forward));
        let found = search(&mut Cells::new(buffer), start, &word, forward);
        match found {
            Some(to) => {
                buffer.set_cursor(to, None);
                Vec::new()
            }
            None => vec![Effect::NotFound(word)],
        }
    }

    /// Where a motion from `from` goes, or `None` when it cannot move.
    fn travel<B: Buffer + ?Sized>(
        &mut self,
        cells: &mut Cells<'_, B>,
        motion: &Motion,
        from: Position,
        count: Option<usize>,
        operating: bool,
    ) -> Option<Jump> {
        let times = count.unwrap_or(1);
        let last_line = cells.last_line();
        let exclusive = |to| {
            Some(Jump {
                to,
                linewise: false,
                inclusive: false,
            })
        };
        let inclusive = |to| {
            Some(Jump {
                to,
                linewise: false,
                inclusive: true,
            })
        };
        let linewise = |to| {
            Some(Jump {
                to,
                linewise: true,
                inclusive: false,
            })
        };
        match motion {
            Motion::Left => {
                let mut to = from;
                for _ in 0..times {
                    match cells.prev_in_line(to) {
                        Some(previous) => to = previous,
                        None => break,
                    }
                }
                (to != from).then_some(()).and(exclusive(to))
            }
            Motion::Right => {
                let limit = if operating {
                    cells.len(from.line)
                } else {
                    cells.last_char(from.line)
                };
                let mut to = from;
                for _ in 0..times {
                    let next = cells.after(to);
                    if next.column > limit {
                        break;
                    }
                    to = next;
                }
                (to != from).then_some(()).and(exclusive(to))
            }
            Motion::Up | Motion::Down | Motion::NextLine | Motion::PreviousLine => {
                let down = matches!(motion, Motion::Down | Motion::NextLine);
                if (down && from.line == last_line) || (!down && from.line == 0) {
                    return None;
                }
                let line = if down {
                    (from.line + times).min(last_line)
                } else {
                    from.line.saturating_sub(times)
                };
                let column = if matches!(motion, Motion::NextLine | Motion::PreviousLine) {
                    cells.first_non_blank(line)
                } else {
                    let wanted = *self.column.get_or_insert_with(|| cells.chars_before(from));
                    cells.column_at(line, wanted)
                };
                linewise(at(line, column))
            }
            Motion::WordStart { big } => {
                let mut to = from;
                for _ in 0..times {
                    to = cells.word_start(to, *big, operating);
                }
                exclusive(to)
            }
            Motion::WordBack { big } => {
                let mut to = from;
                for _ in 0..times {
                    to = cells.word_back(to, *big);
                }
                (to != from).then_some(()).and(exclusive(to))
            }
            Motion::WordEnd { big } => {
                let mut to = from;
                for _ in 0..times {
                    to = cells.word_end(to, *big);
                }
                inclusive(to)
            }
            Motion::LineStart => exclusive(at(from.line, 0)),
            Motion::FirstNonBlank => exclusive(at(from.line, cells.first_non_blank(from.line))),
            Motion::LineEnd => {
                let line = (from.line + times - 1).min(last_line);
                inclusive(at(line, cells.last_char(line)))
            }
            Motion::FirstLine | Motion::LastLine => {
                let line = match count {
                    Some(count) => count.max(1) - 1,
                    None if *motion == Motion::FirstLine => 0,
                    None => last_line,
                }
                .min(last_line);
                linewise(at(line, cells.first_non_blank(line)))
            }
            Motion::Find { kind, target } => {
                self.find = Some((*kind, *target));
                find_in_line(cells, from, *kind, *target, times, false).and_then(|to| {
                    if matches!(kind, FindKind::To | FindKind::Till) {
                        inclusive(to)
                    } else {
                        exclusive(to)
                    }
                })
            }
            Motion::RepeatFind { reverse } => {
                let (kind, target) = self.find?;
                let kind = if *reverse { kind.reversed() } else { kind };
                find_in_line(cells, from, kind, target, times, true).and_then(|to| {
                    if matches!(kind, FindKind::To | FindKind::Till) {
                        inclusive(to)
                    } else {
                        exclusive(to)
                    }
                })
            }
            Motion::ParagraphForward => {
                let mut line = from.line;
                for _ in 0..times {
                    while line < last_line && cells.len(line) == 0 {
                        line += 1;
                    }
                    while line < last_line && cells.len(line) != 0 {
                        line += 1;
                    }
                }
                if line == last_line && cells.len(line) != 0 {
                    exclusive(at(line, cells.len(line)))
                } else {
                    exclusive(at(line, 0))
                }
            }
            Motion::ParagraphBack => {
                let mut line = from.line;
                for _ in 0..times {
                    while line > 0 && cells.len(line) == 0 {
                        line -= 1;
                    }
                    while line > 0 && cells.len(line) != 0 {
                        line -= 1;
                    }
                }
                exclusive(at(line, 0))
            }
            Motion::Matching => cells.matching(from).and_then(inclusive),
            Motion::SearchNext { reverse } => {
                let (text, forward) = self.search.clone()?;
                let forward = forward != *reverse;
                let mut to = from;
                for _ in 0..times {
                    to = search(cells, to, &text, forward)?;
                }
                exclusive(to)
            }
        }
    }

    fn target_range<B: Buffer + ?Sized>(
        &mut self,
        cells: &mut Cells<'_, B>,
        operator: Operator,
        target: Target,
        from: Position,
        count: Option<usize>,
    ) -> Option<Range> {
        match target {
            Target::Lines => {
                let last = (from.line + count.unwrap_or(1) - 1).min(cells.last_line());
                Some(Range::Lines(from.line, last))
            }
            Target::Object(object) => cells.object(object, from),
            Target::Motion(motion) => {
                // `cw` on a word changes to its end, as `ce` does.
                let motion = match motion {
                    Motion::WordStart { big }
                        if operator == Operator::Change
                            && cells
                                .char_at(from)
                                .is_some_and(|character| !character.is_whitespace()) =>
                    {
                        Motion::WordEnd { big }
                    }
                    other => other,
                };
                let word = matches!(motion, Motion::WordStart { .. });
                let jump = self.travel(cells, &motion, from, count, true)?;
                if jump.linewise {
                    let (first, last) = buffer::ordered(from, jump.to);
                    return Some(Range::Lines(first.line, last.line));
                }
                let (start, mut end) = buffer::ordered(from, jump.to);
                if jump.inclusive {
                    end = cells.after(end);
                }
                // A word motion that ends on a later line stops at the end of the line before.
                if word && end.line > start.line && end.column <= cells.first_non_blank(end.line) {
                    let line = end.line - 1;
                    let end_of_line = at(line, cells.len(line));
                    if buffer::before(start, end_of_line) {
                        end = end_of_line;
                    }
                }
                (start != end).then_some(Range::Chars(start, end))
            }
        }
    }

    /// The start and end of a range, whole lines running to the end of the last.
    fn bounds<B: Buffer + ?Sized>(&self, range: Range, buffer: &B) -> (Position, Position) {
        match range {
            Range::Chars(start, end) => (start, end),
            Range::Lines(first, last) => (at(first, 0), at(last, buffer.line(last).len())),
        }
    }

    fn yank<B: Buffer + ?Sized>(&mut self, range: Range, buffer: &B) {
        let (start, end) = self.bounds(range, buffer);
        let mut text = buffer::text_between(buffer, start, end);
        let linewise = matches!(range, Range::Lines(..));
        if linewise {
            text.push('\n');
        }
        self.register = Register { text, linewise };
    }

    fn apply<B: Buffer + ?Sized>(
        &mut self,
        operator: Operator,
        range: Range,
        cursor: Position,
        buffer: &mut B,
        history: &mut History,
    ) {
        history.begin(cursor);
        let (start, end) = self.bounds(range, buffer);
        match operator {
            Operator::Yank => {
                self.yank(range, buffer);
                let to = match range {
                    Range::Lines(first, _) if first != cursor.line => at(
                        first,
                        Cells::new(buffer)
                            .column_at(first, Cells::new(buffer).chars_before(cursor)),
                    ),
                    Range::Lines(..) => cursor,
                    Range::Chars(start, _) => start,
                };
                buffer.set_cursor(to, None);
            }
            Operator::Delete => {
                self.yank(range, buffer);
                match range {
                    Range::Chars(start, end) => {
                        history.apply(buffer, start, end, "");
                        buffer.set_cursor(start, None);
                    }
                    Range::Lines(first, last) => {
                        delete_lines(buffer, history, first, last);
                        let line = first.min(buffer.line_count().saturating_sub(1));
                        let column = Cells::new(buffer).first_non_blank(line);
                        buffer.set_cursor(at(line, column), None);
                    }
                }
            }
            Operator::Change => {
                self.yank(range, buffer);
                let at_start = match range {
                    Range::Chars(start, end) => {
                        history.apply(buffer, start, end, "");
                        start
                    }
                    Range::Lines(first, _) => {
                        let line = buffer.line(first);
                        let indent = &line[..line.len() - line.trim_start().len()];
                        history.apply(buffer, start, end, indent);
                        at(first, indent.len())
                    }
                };
                buffer.set_cursor(at_start, None);
                // The typing that follows undoes with the change.
                self.mode = Mode::Insert;
                return;
            }
            Operator::Indent | Operator::Outdent => {
                for line in start.line..=end.line {
                    let text = buffer.line(line);
                    if operator == Operator::Indent {
                        if !text.is_empty() {
                            history.apply(buffer, at(line, 0), at(line, 0), &self.indent);
                        }
                    } else {
                        let width = outdent_width(&text, &self.indent);
                        if width > 0 {
                            history.apply(buffer, at(line, 0), at(line, width), "");
                        }
                    }
                }
                let column = Cells::new(buffer).first_non_blank(start.line);
                buffer.set_cursor(at(start.line, column), None);
            }
            Operator::Lower | Operator::Upper | Operator::Toggle => {
                let text = buffer::text_between(buffer, start, end);
                let changed = match operator {
                    Operator::Lower => text.to_lowercase(),
                    Operator::Upper => text.to_uppercase(),
                    _ => toggled(&text),
                };
                history.apply(buffer, start, end, &changed);
                buffer.set_cursor(start, None);
            }
        }
        history.end();
    }

    fn insert<B: Buffer + ?Sized>(
        &mut self,
        place: InsertAt,
        position: Position,
        buffer: &mut B,
        history: &mut History,
    ) {
        history.begin(position);
        let line = buffer.line(position.line);
        let indent = line[..line.len() - line.trim_start().len()].to_owned();
        let to = match place {
            InsertAt::Before => position,
            InsertAt::After => Cells::new(buffer).after(position),
            InsertAt::LineStart => at(
                position.line,
                Cells::new(buffer).first_non_blank(position.line),
            ),
            InsertAt::LineEnd => at(position.line, line.len()),
            InsertAt::Below => {
                let end = at(position.line, line.len());
                history.apply(buffer, end, end, &format!("\n{indent}"));
                at(position.line + 1, indent.len())
            }
            InsertAt::Above => {
                let start = at(position.line, 0);
                history.apply(buffer, start, start, &format!("{indent}\n"));
                at(position.line, indent.len())
            }
        };
        buffer.set_cursor(to, None);
        self.mode = Mode::Insert;
    }

    fn put<B: Buffer + ?Sized>(
        &mut self,
        before: bool,
        times: usize,
        position: Position,
        buffer: &mut B,
        history: &mut History,
    ) {
        if self.register.text.is_empty() {
            return;
        }
        let text = self.register.text.repeat(times);
        history.begin(position);
        if self.register.linewise {
            let line = if before {
                let start = at(position.line, 0);
                history.apply(buffer, start, start, &text);
                position.line
            } else {
                let end = at(position.line, buffer.line(position.line).len());
                history.apply(
                    buffer,
                    end,
                    end,
                    &format!("\n{}", text.trim_end_matches('\n')),
                );
                position.line + 1
            };
            let column = Cells::new(buffer).first_non_blank(line);
            buffer.set_cursor(at(line, column), None);
        } else {
            let place = if before {
                position
            } else {
                Cells::new(buffer).after(position)
            };
            history.apply(buffer, place, place, &text);
            let end = buffer::end_of(place, &text);
            let last = Cells::new(buffer).prev_in_line(end).unwrap_or(end);
            buffer.set_cursor(last, None);
        }
        history.end();
    }

    fn join<B: Buffer + ?Sized>(
        &mut self,
        line: usize,
        joins: usize,
        position: Position,
        buffer: &mut B,
        history: &mut History,
    ) {
        history.begin(position);
        let mut place = None;
        for _ in 0..joins {
            if line + 1 >= buffer.line_count() {
                break;
            }
            let current = buffer.line(line);
            let next = buffer.line(line + 1);
            let rest = next.trim_start();
            let separator = if rest.is_empty()
                || current.is_empty()
                || current.ends_with(char::is_whitespace)
                || rest.starts_with(')')
            {
                ""
            } else {
                " "
            };
            history.apply(
                buffer,
                at(line, current.len()),
                at(line + 1, next.len() - rest.len()),
                separator,
            );
            place = Some(at(line, current.len()));
        }
        history.end();
        if let Some(place) = place {
            buffer.set_cursor(place, None);
        }
    }
}

/// Whether a command changes the text, and so is what `.` repeats.
fn changes(action: &Action) -> bool {
    match action {
        Action::Operate(operator, _) => *operator != Operator::Yank,
        Action::Insert(_)
        | Action::Put { .. }
        | Action::Join
        | Action::Replace(_)
        | Action::ToggleCase => true,
        _ => false,
    }
}

fn delete_lines<B: Buffer + ?Sized>(
    buffer: &mut B,
    history: &mut History,
    first: usize,
    last: usize,
) {
    let final_line = buffer.line_count().saturating_sub(1);
    if last < final_line {
        history.apply(buffer, at(first, 0), at(last + 1, 0), "");
    } else if first > 0 {
        let previous = buffer.line(first - 1).len();
        let end = buffer.line(last).len();
        history.apply(buffer, at(first - 1, previous), at(last, end), "");
    } else {
        let end = buffer.line(last).len();
        history.apply(buffer, at(0, 0), at(last, end), "");
    }
}

/// How much leading space `<` takes from a line: one indent's worth.
fn outdent_width(text: &str, indent: &str) -> usize {
    if text.starts_with('\t') {
        return 1;
    }
    let width = indent
        .chars()
        .filter(|character| *character == ' ')
        .count()
        .max(1);
    text.bytes()
        .take(width)
        .take_while(|byte| *byte == b' ')
        .count()
}

fn toggled(text: &str) -> String {
    text.chars()
        .flat_map(|character| {
            if character.is_lowercase() {
                character.to_uppercase().collect::<Vec<_>>()
            } else if character.is_uppercase() {
                character.to_lowercase().collect()
            } else {
                vec![character]
            }
        })
        .collect()
}

/// Where a find lands on the line, counting `times` matches.
fn find_in_line<B: Buffer + ?Sized>(
    cells: &mut Cells<'_, B>,
    from: Position,
    kind: FindKind,
    target: char,
    times: usize,
    repeating: bool,
) -> Option<Position> {
    let text = cells.text(from.line).to_owned();
    let mut column = from.column;
    match kind {
        FindKind::To | FindKind::Till => {
            // Repeating a till from just before its target looks past it.
            if repeating && kind == FindKind::Till {
                column = next_start(&text, column)?;
            }
            let mut found = column;
            for _ in 0..times {
                let after = next_start(&text, found)?;
                let offset = text.get(after..)?.find(target)?;
                found = after + offset;
            }
            if kind == FindKind::Till {
                found = prev_start(&text, found)?;
                if found < from.column {
                    return None;
                }
            }
            Some(at(from.line, found))
        }
        FindKind::BackTo | FindKind::BackTill => {
            if repeating && kind == FindKind::BackTill {
                column = prev_start(&text, column)?;
            }
            let mut found = column;
            for _ in 0..times {
                found = text.get(..found)?.rfind(target)?;
            }
            if kind == FindKind::BackTill {
                found = next_start(&text, found)?;
            }
            Some(at(from.line, found))
        }
    }
}

/// The next place `text` is found after `from`, or before it, going round the document's ends.
fn search<B: Buffer + ?Sized>(
    cells: &mut Cells<'_, B>,
    from: Position,
    text: &str,
    forward: bool,
) -> Option<Position> {
    if text.is_empty() {
        return None;
    }
    let lines = cells.last_line() + 1;
    if forward {
        let line = cells.text(from.line).to_owned();
        let start = next_start(&line, from.column).unwrap_or(line.len());
        if let Some(offset) = line.get(start..).and_then(|rest| rest.find(text)) {
            return Some(at(from.line, start + offset));
        }
        for step in 1..=lines {
            let index = (from.line + step) % lines;
            let line = cells.text(index);
            if let Some(found) = line.find(text) {
                if index == from.line && found > from.column {
                    return None;
                }
                return Some(at(index, found));
            }
        }
    } else {
        let line = cells.text(from.line).to_owned();
        if let Some(found) = line.get(..from.column).and_then(|head| head.rfind(text)) {
            return Some(at(from.line, found));
        }
        for step in 1..=lines {
            let index = (from.line + lines - step) % lines;
            let line = cells.text(index);
            if let Some(found) = line.rfind(text) {
                return Some(at(index, found));
            }
        }
    }
    None
}

fn next_start(text: &str, column: usize) -> Option<usize> {
    let character = text.get(column..)?.chars().next()?;
    Some(column + character.len_utf8())
}

fn prev_start(text: &str, column: usize) -> Option<usize> {
    let character = text.get(..column)?.chars().next_back()?;
    Some(column - character.len_utf8())
}

/// The class of a character for word motions; for WORDs, all but blanks are one class.
fn class(character: Option<char>, big: bool) -> u8 {
    match character {
        None => 0,
        Some(character) if character.is_whitespace() => 0,
        Some(_) if big => 1,
        Some(character) if character.is_alphanumeric() || character == '_' => 2,
        Some(_) => 1,
    }
}

/// The document's lines as cells: one for each character, and one for each line's end.
struct Cells<'b, B: Buffer + ?Sized> {
    buffer: &'b B,
    lines: HashMap<usize, String>,
}

impl<'b, B: Buffer + ?Sized> Cells<'b, B> {
    fn new(buffer: &'b B) -> Self {
        Self {
            buffer,
            lines: HashMap::new(),
        }
    }

    fn text(&mut self, line: usize) -> &str {
        let buffer = self.buffer;
        self.lines.entry(line).or_insert_with(|| buffer.line(line))
    }

    fn last_line(&self) -> usize {
        self.buffer.line_count().saturating_sub(1)
    }

    fn len(&mut self, line: usize) -> usize {
        self.text(line).len()
    }

    fn char_at(&mut self, position: Position) -> Option<char> {
        self.text(position.line)
            .get(position.column..)?
            .chars()
            .next()
    }

    /// The start of the character holding `position`.
    fn char_start(&mut self, position: Position) -> Position {
        let text = self.text(position.line);
        let mut column = position.column.min(text.len());
        while !text.is_char_boundary(column) {
            column -= 1;
        }
        at(position.line, column)
    }

    fn last_char(&mut self, line: usize) -> usize {
        self.text(line)
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn first_non_blank(&mut self, line: usize) -> usize {
        let text = self.text(line);
        text.char_indices()
            .find(|(_, character)| !character.is_whitespace())
            .map_or_else(
                || {
                    text.char_indices()
                        .next_back()
                        .map_or(0, |(index, _)| index)
                },
                |(index, _)| index,
            )
    }

    /// The position on a character nearest `position`, as normal mode keeps it.
    fn clamp(&mut self, position: Position) -> Position {
        let line = position.line.min(self.last_line());
        let last = self.last_char(line);
        self.char_start(at(line, position.column.min(last)))
    }

    /// The next character's start on the line, or the line's end.
    fn after(&mut self, position: Position) -> Position {
        let text = self.text(position.line);
        at(
            position.line,
            next_start(text, position.column).unwrap_or(text.len()),
        )
    }

    fn prev_in_line(&mut self, position: Position) -> Option<Position> {
        let text = self.text(position.line);
        prev_start(text, position.column.min(text.len())).map(|column| at(position.line, column))
    }

    fn chars_before(&mut self, position: Position) -> usize {
        let text = self.text(position.line);
        text.get(..position.column.min(text.len()))
            .map_or(0, |head| head.chars().count())
    }

    /// The column of the `chars`th character of a line, or its last.
    fn column_at(&mut self, line: usize, chars: usize) -> usize {
        let last = self.last_char(line);
        self.text(line)
            .char_indices()
            .nth(chars)
            .map_or(last, |(index, _)| index)
    }

    /// The next cell, the line's end counting as one.
    fn next(&mut self, position: Position) -> Option<Position> {
        let len = self.len(position.line);
        if position.column < len {
            return Some(self.after(position));
        }
        (position.line < self.last_line()).then(|| at(position.line + 1, 0))
    }

    fn prev(&mut self, position: Position) -> Option<Position> {
        if position.column > 0 {
            return self.prev_in_line(position);
        }
        (position.line > 0).then(|| at(position.line - 1, self.len(position.line - 1)))
    }

    fn document_end(&mut self, operating: bool) -> Position {
        let line = self.last_line();
        if operating {
            at(line, self.len(line))
        } else {
            at(line, self.last_char(line))
        }
    }

    fn is_empty_line(&mut self, position: Position) -> bool {
        position.column == 0 && self.len(position.line) == 0
    }

    fn word_start(&mut self, from: Position, big: bool, operating: bool) -> Position {
        let mut position = from;
        let start = class(self.char_at(position), big);
        if start != 0 {
            loop {
                match self.next(position) {
                    Some(next) => {
                        position = next;
                        if class(self.char_at(position), big) != start {
                            break;
                        }
                    }
                    None => return self.document_end(operating),
                }
            }
        }
        loop {
            if class(self.char_at(position), big) != 0 {
                return position;
            }
            if position.line != from.line && self.is_empty_line(position) {
                return position;
            }
            match self.next(position) {
                Some(next) => position = next,
                None => return self.document_end(operating),
            }
        }
    }

    fn word_end(&mut self, from: Position, big: bool) -> Position {
        let Some(mut position) = self.next(from) else {
            return from;
        };
        while class(self.char_at(position), big) == 0 {
            match self.next(position) {
                Some(next) => position = next,
                None => return self.document_end(false),
            }
        }
        let kind = class(self.char_at(position), big);
        while let Some(next) = self.next(position) {
            if class(self.char_at(next), big) != kind {
                break;
            }
            position = next;
        }
        position
    }

    fn word_back(&mut self, from: Position, big: bool) -> Position {
        let Some(mut position) = self.prev(from) else {
            return from;
        };
        loop {
            if class(self.char_at(position), big) != 0 {
                break;
            }
            if self.is_empty_line(position) {
                return position;
            }
            match self.prev(position) {
                Some(previous) => position = previous,
                None => return position,
            }
        }
        let kind = class(self.char_at(position), big);
        while let Some(previous) = self.prev(position) {
            if class(self.char_at(previous), big) != kind {
                break;
            }
            position = previous;
        }
        position
    }

    /// The bracket matching the one at or after `from` on its line.
    fn matching(&mut self, from: Position) -> Option<Position> {
        const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
        let text = self.text(from.line).to_owned();
        let (offset, bracket) =
            text.get(from.column..)?
                .char_indices()
                .find(|(_, character)| {
                    PAIRS
                        .iter()
                        .any(|(open, close)| character == open || character == close)
                })?;
        let start = at(from.line, from.column + offset);
        let (open, close, forward) = PAIRS.iter().find_map(|(open, close)| {
            if bracket == *open {
                Some((*open, *close, true))
            } else if bracket == *close {
                Some((*open, *close, false))
            } else {
                None
            }
        })?;
        let mut depth = 0usize;
        let mut position = start;
        loop {
            match self.char_at(position) {
                Some(character) if character == open => {
                    if forward {
                        depth += 1;
                    } else {
                        depth -= 1;
                    }
                }
                Some(character) if character == close => {
                    if forward {
                        depth -= 1;
                    } else {
                        depth += 1;
                    }
                }
                _ => {}
            }
            if depth == 0 {
                return Some(position);
            }
            position = if forward {
                self.next(position)?
            } else {
                self.prev(position)?
            };
        }
    }

    /// The text an object such as `iw` or `a(` covers at `from`.
    fn object(&mut self, object: Object, from: Position) -> Option<Range> {
        match object.kind {
            'w' | 'W' => self.word_object(from, object.inner, object.kind == 'W'),
            '"' | '\'' | '`' => self.quote_object(from, object.inner, object.kind),
            _ => {
                let (open, close) = match object.kind {
                    '(' | ')' | 'b' => ('(', ')'),
                    '[' | ']' => ('[', ']'),
                    '{' | '}' | 'B' => ('{', '}'),
                    '<' | '>' => ('<', '>'),
                    _ => return None,
                };
                self.bracket_object(from, object.inner, open, close)
            }
        }
    }

    fn word_object(&mut self, from: Position, inner: bool, big: bool) -> Option<Range> {
        let text = self.text(from.line).to_owned();
        if text.is_empty() {
            return None;
        }
        let cells: Vec<(usize, char)> = text.char_indices().collect();
        let index = cells
            .iter()
            .position(|(column, _)| *column >= from.column)
            .unwrap_or(cells.len() - 1);
        let kind = class(Some(cells[index].1), big);
        let mut first = index;
        while first > 0 && class(Some(cells[first - 1].1), big) == kind {
            first -= 1;
        }
        let mut last = index;
        while last + 1 < cells.len() && class(Some(cells[last + 1].1), big) == kind {
            last += 1;
        }
        if !inner {
            if kind == 0 {
                // From blanks, `aw` takes the word after them too.
                if last + 1 < cells.len() {
                    let next = class(Some(cells[last + 1].1), big);
                    while last + 1 < cells.len() && class(Some(cells[last + 1].1), big) == next {
                        last += 1;
                    }
                }
            } else if last + 1 < cells.len() && class(Some(cells[last + 1].1), big) == 0 {
                while last + 1 < cells.len() && class(Some(cells[last + 1].1), big) == 0 {
                    last += 1;
                }
            } else {
                while first > 0 && class(Some(cells[first - 1].1), big) == 0 {
                    first -= 1;
                }
            }
        }
        let end = cells
            .get(last + 1)
            .map_or(text.len(), |(column, _)| *column);
        Some(Range::Chars(
            at(from.line, cells[first].0),
            at(from.line, end),
        ))
    }

    fn quote_object(&mut self, from: Position, inner: bool, quote: char) -> Option<Range> {
        let text = self.text(from.line).to_owned();
        let quotes: Vec<usize> = text
            .char_indices()
            .filter(|(column, character)| *character == quote && !text[..*column].ends_with('\\'))
            .map(|(column, _)| column)
            .collect();
        let (open, close) = quotes
            .chunks(2)
            .filter(|pair| pair.len() == 2)
            .map(|pair| (pair[0], pair[1]))
            .find(|(open, close)| *open <= from.column && from.column <= *close)
            .or_else(|| {
                quotes
                    .chunks(2)
                    .filter(|pair| pair.len() == 2)
                    .map(|pair| (pair[0], pair[1]))
                    .find(|(open, _)| *open > from.column)
            })?;
        let width = quote.len_utf8();
        Some(if inner {
            Range::Chars(at(from.line, open + width), at(from.line, close))
        } else {
            Range::Chars(at(from.line, open), at(from.line, close + width))
        })
    }

    fn bracket_object(
        &mut self,
        from: Position,
        inner: bool,
        open: char,
        close: char,
    ) -> Option<Range> {
        let mut depth = 0usize;
        let mut position = from;
        let start = loop {
            match self.char_at(position) {
                Some(character) if character == open => {
                    if depth == 0 {
                        break position;
                    }
                    depth -= 1;
                }
                Some(character) if character == close && position != from => depth += 1,
                _ => {}
            }
            position = self.prev(position)?;
        };
        let mut depth = 0usize;
        let mut position = start;
        let end = loop {
            position = self.next(position)?;
            match self.char_at(position) {
                Some(character) if character == open => depth += 1,
                Some(character) if character == close => {
                    if depth == 0 {
                        break position;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        };
        Some(if inner {
            Range::Chars(self.after(start), end)
        } else {
            Range::Chars(start, self.after(end))
        })
    }
}

/// A count: digits not starting with 0.
fn read_count(keys: &[Key]) -> (Option<usize>, usize) {
    let mut count: Option<usize> = None;
    let mut index = 0;
    while let Some(Key::Char(digit @ '0'..='9')) = keys.get(index) {
        if *digit == '0' && count.is_none() {
            break;
        }
        let value = digit.to_digit(10).unwrap_or(0) as usize;
        count = Some(count.unwrap_or(0).saturating_mul(10).saturating_add(value));
        index += 1;
    }
    (count, index)
}

fn parse(keys: &[Key], visual: bool) -> Parse {
    let (count, index) = read_count(keys);
    let Some(key) = keys.get(index) else {
        return Parse::Incomplete;
    };
    let rest = &keys[index + 1..];
    let done = |action| Parse::Done(Command { count, action });
    let operator = match key {
        Key::Char('d') => Some((Operator::Delete, 'd', rest)),
        Key::Char('c') => Some((Operator::Change, 'c', rest)),
        Key::Char('y') => Some((Operator::Yank, 'y', rest)),
        Key::Char('>') => Some((Operator::Indent, '>', rest)),
        Key::Char('<') => Some((Operator::Outdent, '<', rest)),
        Key::Char('g') => match rest.first() {
            None => return Parse::Incomplete,
            Some(Key::Char('u')) => Some((Operator::Lower, 'u', &rest[1..])),
            Some(Key::Char('U')) => Some((Operator::Upper, 'U', &rest[1..])),
            Some(Key::Char('~')) => Some((Operator::Toggle, '~', &rest[1..])),
            Some(Key::Char('g')) => return done(Action::Move(Motion::FirstLine)),
            _ => return Parse::Invalid,
        },
        _ => None,
    };
    if let Some((operator, same, rest)) = operator {
        if visual {
            return done(Action::Selection(operator));
        }
        let (inner_count, index) = read_count(rest);
        let count = match (count, inner_count) {
            (None, None) => None,
            (outer, inner) => Some(outer.unwrap_or(1) * inner.unwrap_or(1)),
        };
        let Some(next) = rest.get(index) else {
            return Parse::Incomplete;
        };
        let target = match next {
            Key::Char(character) if *character == same => Target::Lines,
            Key::Char(inner @ ('i' | 'a')) => match rest.get(index + 1) {
                None => return Parse::Incomplete,
                Some(Key::Char(kind)) => Target::Object(Object {
                    inner: *inner == 'i',
                    kind: *kind,
                }),
                Some(_) => return Parse::Invalid,
            },
            _ => match parse_motion(&rest[index..]) {
                Ok(motion) => Target::Motion(motion),
                Err(parse) => return parse,
            },
        };
        return Parse::Done(Command {
            count,
            action: Action::Operate(operator, target),
        });
    }
    let action = match key {
        Key::Char(inner @ ('i' | 'a')) if visual => match rest.first() {
            None => return Parse::Incomplete,
            Some(Key::Char(kind)) => Action::SelectObject(Object {
                inner: *inner == 'i',
                kind: *kind,
            }),
            Some(_) => return Parse::Invalid,
        },
        Key::Char('i') => Action::Insert(InsertAt::Before),
        Key::Char('a') => Action::Insert(InsertAt::After),
        Key::Char('I') => Action::Insert(InsertAt::LineStart),
        Key::Char('A') => Action::Insert(InsertAt::LineEnd),
        Key::Char('o') if visual => Action::SwapEnds,
        Key::Char('o') => Action::Insert(InsertAt::Below),
        Key::Char('O') => Action::Insert(InsertAt::Above),
        Key::Char('x') | Key::Delete if visual => Action::Selection(Operator::Delete),
        Key::Char('x') | Key::Delete => {
            Action::Operate(Operator::Delete, Target::Motion(Motion::Right))
        }
        Key::Char('X') | Key::Char('D') if visual => Action::SelectionLines(Operator::Delete),
        Key::Char('X') => Action::Operate(Operator::Delete, Target::Motion(Motion::Left)),
        Key::Char('D') => Action::Operate(Operator::Delete, Target::Motion(Motion::LineEnd)),
        Key::Char('C') | Key::Char('S') if visual => Action::SelectionLines(Operator::Change),
        Key::Char('C') => Action::Operate(Operator::Change, Target::Motion(Motion::LineEnd)),
        Key::Char('s') if visual => Action::Selection(Operator::Change),
        Key::Char('s') => Action::Operate(Operator::Change, Target::Motion(Motion::Right)),
        Key::Char('S') => Action::Operate(Operator::Change, Target::Lines),
        Key::Char('Y') if visual => Action::SelectionLines(Operator::Yank),
        Key::Char('Y') => Action::Operate(Operator::Yank, Target::Lines),
        Key::Char('p') => Action::Put { before: false },
        Key::Char('P') => Action::Put { before: true },
        Key::Char('J') => Action::Join,
        Key::Char('r') if !visual => match rest.first() {
            None => return Parse::Incomplete,
            Some(Key::Char(character)) => Action::Replace(*character),
            Some(_) => return Parse::Invalid,
        },
        Key::Char('~') if visual => Action::Selection(Operator::Toggle),
        Key::Char('~') => Action::ToggleCase,
        Key::Char('u') if visual => Action::Selection(Operator::Lower),
        Key::Char('U') if visual => Action::Selection(Operator::Upper),
        Key::Char('u') => Action::Undo,
        Key::Control('r') => Action::Redo,
        Key::Char('.') if !visual => Action::Repeat,
        Key::Char('v') => Action::Visual(Mode::Visual),
        Key::Char('V') => Action::Visual(Mode::VisualLine),
        Key::Char(prompt @ (':' | '/' | '?')) => Action::Prompt(*prompt),
        Key::Char('*') => Action::SearchWord { forward: true },
        Key::Char('#') => Action::SearchWord { forward: false },
        Key::Control('d') | Key::Control('f') => Action::Page { down: true },
        Key::Control('u') | Key::Control('b') => Action::Page { down: false },
        Key::Escape | Key::Control('[') | Key::Control('c') => Action::Escape,
        _ => match parse_motion(&keys[index..]) {
            Ok(motion) => Action::Move(motion),
            Err(parse) => return parse,
        },
    };
    done(action)
}

fn parse_motion(keys: &[Key]) -> Result<Motion, Parse> {
    let Some(key) = keys.first() else {
        return Err(Parse::Incomplete);
    };
    let find = |kind| match keys.get(1) {
        None => Err(Parse::Incomplete),
        Some(Key::Char(target)) => Ok(Motion::Find {
            kind,
            target: *target,
        }),
        Some(_) => Err(Parse::Invalid),
    };
    Ok(match key {
        Key::Char('h') | Key::Left | Key::Backspace => Motion::Left,
        Key::Char('l') | Key::Right | Key::Char(' ') => Motion::Right,
        Key::Char('j') | Key::Down | Key::Control('n') => Motion::Down,
        Key::Char('k') | Key::Up | Key::Control('p') => Motion::Up,
        Key::Char('+') | Key::Enter => Motion::NextLine,
        Key::Char('-') => Motion::PreviousLine,
        Key::Char('w') => Motion::WordStart { big: false },
        Key::Char('W') => Motion::WordStart { big: true },
        Key::Char('b') => Motion::WordBack { big: false },
        Key::Char('B') => Motion::WordBack { big: true },
        Key::Char('e') => Motion::WordEnd { big: false },
        Key::Char('E') => Motion::WordEnd { big: true },
        Key::Char('0') | Key::Home => Motion::LineStart,
        Key::Char('^') => Motion::FirstNonBlank,
        Key::Char('$') | Key::End => Motion::LineEnd,
        Key::Char('G') => Motion::LastLine,
        Key::Char('g') => match keys.get(1) {
            None => return Err(Parse::Incomplete),
            Some(Key::Char('g')) => Motion::FirstLine,
            Some(_) => return Err(Parse::Invalid),
        },
        Key::Char('f') => return find(FindKind::To),
        Key::Char('t') => return find(FindKind::Till),
        Key::Char('F') => return find(FindKind::BackTo),
        Key::Char('T') => return find(FindKind::BackTill),
        Key::Char(';') => Motion::RepeatFind { reverse: false },
        Key::Char(',') => Motion::RepeatFind { reverse: true },
        Key::Char('}') => Motion::ParagraphForward,
        Key::Char('{') => Motion::ParagraphBack,
        Key::Char('%') => Motion::Matching,
        Key::Char('n') => Motion::SearchNext { reverse: false },
        Key::Char('N') => Motion::SearchNext { reverse: true },
        _ => return Err(Parse::Invalid),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_editor::buffer::Lines;

    /// Runs `keys` on `text` from `cursor`, typing in insert mode as the editor would.
    fn run(text: &str, cursor: (usize, usize), keys: &str) -> (Lines, Vim, History) {
        let mut lines = Lines::new(text);
        lines.position = at(cursor.0, cursor.1);
        let mut vim = Vim::new("    ");
        let mut history = History::default();
        type_keys(&mut lines, &mut vim, &mut history, keys);
        (lines, vim, history)
    }

    fn type_keys(lines: &mut Lines, vim: &mut Vim, history: &mut History, keys: &str) {
        let mut characters = keys.chars().peekable();
        while let Some(character) = characters.next() {
            let key = match character {
                '⎋' => Key::Escape,
                '⏎' => Key::Enter,
                '⌫' => Key::Backspace,
                '^' if characters.peek() == Some(&'R') => {
                    characters.next();
                    Key::Control('r')
                }
                other => Key::Char(other),
            };
            feed(lines, vim, history, key);
        }
    }

    fn feed(lines: &mut Lines, vim: &mut Vim, history: &mut History, key: Key) {
        if vim.mode() == Mode::Insert && !vim.prompting() && key != Key::Escape {
            let edit = match key {
                Key::Char(character) => Edit::Insert(character),
                Key::Enter => Edit::Enter,
                Key::Backspace => Edit::Backspace,
                _ => return,
            };
            apply_edit(lines, vim, history, edit);
            return;
        }
        for effect in vim.key(key, lines, history) {
            if let Effect::Repeat(steps) = effect {
                for step in steps {
                    match step {
                        Recorded::Key(key) => feed(lines, vim, history, key),
                        Recorded::Edit(edit) => apply_edit(lines, vim, history, edit),
                    }
                }
            }
        }
    }

    fn apply_edit(lines: &mut Lines, vim: &mut Vim, history: &mut History, edit: Edit) {
        vim.edited(&edit);
        let position = lines.position;
        let (start, end, text) = match edit {
            Edit::Insert(character) => (position, position, character.to_string()),
            Edit::Enter => (position, position, "\n".to_owned()),
            Edit::Backspace => match Cells::new(lines).prev(position) {
                Some(previous) => (previous, position, String::new()),
                None => return,
            },
            _ => return,
        };
        let removed = buffer::text_between(lines, start, end);
        lines.replace(start, end, &text);
        history.record(
            crate::source_editor::history::Splice {
                start,
                removed,
                inserted: text,
            },
            position,
            crate::source_editor::history::Kind::Typing,
        );
    }

    fn cursor(lines: &Lines) -> (usize, usize) {
        (lines.position.line, lines.position.column)
    }

    #[test]
    fn word_motions() {
        let text = "one two.three  four\n\n  five";
        assert_eq!(cursor(&run(text, (0, 0), "w").0), (0, 4));
        assert_eq!(cursor(&run(text, (0, 0), "ww").0), (0, 7));
        assert_eq!(cursor(&run(text, (0, 0), "3w").0), (0, 8));
        assert_eq!(cursor(&run(text, (0, 0), "W").0), (0, 4));
        assert_eq!(cursor(&run(text, (0, 0), "WW").0), (0, 15));
        assert_eq!(cursor(&run(text, (0, 15), "w").0), (1, 0));
        assert_eq!(cursor(&run(text, (0, 15), "ww").0), (2, 2));
        assert_eq!(cursor(&run(text, (2, 2), "b").0), (1, 0));
        assert_eq!(cursor(&run(text, (0, 8), "b").0), (0, 7));
        assert_eq!(cursor(&run(text, (0, 8), "B").0), (0, 4));
        assert_eq!(cursor(&run(text, (0, 0), "e").0), (0, 2));
        assert_eq!(cursor(&run(text, (0, 2), "e").0), (0, 6));
        assert_eq!(cursor(&run(text, (0, 4), "E").0), (0, 12));
    }

    #[test]
    fn line_motions_and_columns() {
        let text = "  indented line\nshort\na much longer line here";
        assert_eq!(cursor(&run(text, (0, 9), "0").0), (0, 0));
        assert_eq!(cursor(&run(text, (0, 9), "^").0), (0, 2));
        assert_eq!(cursor(&run(text, (0, 0), "$").0), (0, 14));
        // `j` keeps to the column it started in.
        assert_eq!(cursor(&run(text, (0, 12), "j").0), (1, 4));
        assert_eq!(cursor(&run(text, (0, 12), "jj").0), (2, 12));
        assert_eq!(cursor(&run(text, (0, 0), "$jj").0), (2, 22));
        assert_eq!(cursor(&run(text, (0, 5), "G").0), (2, 0));
        assert_eq!(cursor(&run(text, (2, 5), "gg").0), (0, 2));
        assert_eq!(cursor(&run(text, (0, 5), "2G").0), (1, 0));
        assert_eq!(cursor(&run(text, (0, 0), "fe").0), (0, 5));
        assert_eq!(cursor(&run(text, (0, 0), "fe;").0), (0, 8));
        assert_eq!(cursor(&run(text, (0, 0), "te").0), (0, 4));
        assert_eq!(cursor(&run(text, (0, 0), "te;").0), (0, 7));
        assert_eq!(cursor(&run(text, (0, 14), "Fi").0), (0, 12));
        assert_eq!(cursor(&run(text, (0, 14), "Fi;").0), (0, 2));
        assert_eq!(cursor(&run(text, (0, 14), "Fi;,").0), (0, 12));
        assert_eq!(cursor(&run(text, (0, 0), "j$").0), (1, 4));
    }

    #[test]
    fn deletes_and_changes() {
        assert_eq!(run("one two three", (0, 0), "dw").0.text(), "two three");
        assert_eq!(run("one two three", (0, 4), "d2w").0.text(), "one ");
        assert_eq!(run("one two three", (0, 4), "2dw").0.text(), "one ");
        assert_eq!(run("one two three", (0, 4), "D").0.text(), "one ");
        assert_eq!(run("one two three", (0, 4), "x").0.text(), "one wo three");
        assert_eq!(run("one two three", (0, 4), "3x").0.text(), "one  three");
        assert_eq!(run("one two three", (0, 4), "X").0.text(), "onetwo three");
        assert_eq!(run("one two\nthree", (0, 4), "dw").0.text(), "one \nthree");
        assert_eq!(run("one two three", (0, 5), "diw").0.text(), "one  three");
        assert_eq!(run("one two three", (0, 5), "daw").0.text(), "one three");
        assert_eq!(run("one two three", (0, 4), "dfe").0.text(), "one e");
        assert_eq!(run("one two three", (0, 4), "dte").0.text(), "one ee");
        assert_eq!(run("a\nb\nc\nd", (1, 0), "dd").0.text(), "a\nc\nd");
        assert_eq!(run("a\nb\nc\nd", (1, 0), "2dd").0.text(), "a\nd");
        assert_eq!(run("a\nb\nc\nd", (3, 0), "dd").0.text(), "a\nb\nc");
        assert_eq!(run("a\nb\nc\nd", (1, 0), "dj").0.text(), "a\nd");
        assert_eq!(run("a\nb\nc\nd", (2, 0), "dgg").0.text(), "d");
        assert_eq!(run("a\nb\nc\nd", (1, 0), "dG").0.text(), "a");
        assert_eq!(run("only", (0, 0), "dd").0.text(), "");
        let (lines, vim, _) = run("one two three", (0, 4), "cwsix⎋");
        assert_eq!(lines.text(), "one six three");
        assert_eq!(vim.mode(), Mode::Normal);
        assert_eq!(cursor(&lines), (0, 6));
        assert_eq!(run("f(a, b)", (0, 3), "ci(x⎋").0.text(), "f(x)");
        assert_eq!(run("f(a, b)", (0, 3), "da(").0.text(), "f");
        assert_eq!(
            run("say \"hi there\" now", (0, 6), "ci\"yo⎋").0.text(),
            "say \"yo\" now"
        );
        assert_eq!(
            run("say \"hi there\" now", (0, 0), "di\"").0.text(),
            "say \"\" now"
        );
        assert_eq!(
            run("  keep\nnext", (0, 4), "ccnew⎋").0.text(),
            "  new\nnext"
        );
        assert_eq!(run("one two", (0, 4), "C3⎋").0.text(), "one 3");
        assert_eq!(run("{\n  a\n}", (1, 2), "di{").0.text(), "{}");
    }

    #[test]
    fn yanks_and_puts() {
        assert_eq!(run("one\ntwo", (0, 0), "yyp").0.text(), "one\none\ntwo");
        assert_eq!(run("one\ntwo", (1, 0), "yyP").0.text(), "one\ntwo\ntwo");
        assert_eq!(run("one\ntwo", (0, 0), "ddp").0.text(), "two\none");
        assert_eq!(run("one two", (0, 0), "yiwP").0.text(), "oneone two");
        assert_eq!(run("one two", (0, 0), "dwP").0.text(), "one two");
        assert_eq!(run("ab", (0, 0), "xp").0.text(), "ba");
        assert_eq!(
            run("one\ntwo", (0, 0), "yy2p").0.text(),
            "one\none\none\ntwo"
        );
        assert_eq!(run("a b", (0, 0), "yl$p").0.text(), "a ba");
    }

    #[test]
    fn inserts_and_repeat() {
        assert_eq!(run("one", (0, 0), "ix⎋").0.text(), "xone");
        assert_eq!(run("one", (0, 0), "ax⎋").0.text(), "oxne");
        assert_eq!(run("one", (0, 1), "Ax⎋").0.text(), "onex");
        assert_eq!(run("  one", (0, 4), "Ix⎋").0.text(), "  xone");
        assert_eq!(
            run("  one\ntwo", (0, 0), "onew⎋").0.text(),
            "  one\n  new\ntwo"
        );
        assert_eq!(run("one\ntwo", (1, 0), "Onew⎋").0.text(), "one\nnew\ntwo");
        let (lines, vim, _) = run("one", (0, 2), "a!⎋");
        assert_eq!(cursor(&lines), (0, 3));
        assert_eq!(vim.mode(), Mode::Normal);
        assert_eq!(run("a b c d", (0, 0), "x.").0.text(), "b c d");
        assert_eq!(run("one two three", (0, 0), "cwX⎋w.").0.text(), "X X three");
        assert_eq!(run("a\nb\nc", (0, 0), "dd.").0.text(), "c");
        assert_eq!(run("one", (0, 0), "A!⎋.").0.text(), "one!!");
    }

    #[test]
    fn undo_and_redo_take_whole_commands() {
        let (lines, _, _) = run("one two three", (0, 4), "cwsix⎋u");
        assert_eq!(lines.text(), "one two three");
        let (lines, _, _) = run("one two three", (0, 4), "cwsix⎋u^R");
        assert_eq!(lines.text(), "one six three");
        let (lines, _, _) = run("a\nb\nc", (0, 0), "dddd2u");
        assert_eq!(lines.text(), "a\nb\nc");
    }

    #[test]
    fn join_case_replace_and_indent() {
        assert_eq!(
            run("one\n   two\nthree", (0, 0), "J").0.text(),
            "one two\nthree"
        );
        assert_eq!(
            run("one\n   two\nthree", (0, 0), "3J").0.text(),
            "one two three"
        );
        assert_eq!(run("one\n\nthree", (0, 0), "J").0.text(), "one\nthree");
        assert_eq!(run("abc", (0, 0), "~~").0.text(), "ABc");
        assert_eq!(run("abc", (0, 0), "2rx").0.text(), "xxc");
        assert_eq!(run("Abc def", (0, 0), "gUiw").0.text(), "ABC def");
        assert_eq!(run("ABC def", (0, 0), "guu").0.text(), "abc def");
        assert_eq!(run("a\nb", (0, 0), ">>").0.text(), "    a\nb");
        assert_eq!(run("a\nb", (0, 0), ">j").0.text(), "    a\n    b");
        assert_eq!(run("      a", (0, 0), "<<").0.text(), "  a");
    }

    #[test]
    fn visual_modes() {
        let (lines, vim, _) = run("one two three", (0, 4), "vel");
        assert_eq!(vim.mode(), Mode::Visual);
        assert_eq!(lines.anchor, Some(at(0, 4)));
        assert_eq!(lines.position, at(0, 8));
        assert_eq!(run("one two three", (0, 4), "ved").0.text(), "one  three");
        assert_eq!(
            run("one two three", (0, 4), "viwy$p").0.text(),
            "one two threetwo"
        );
        assert_eq!(run("a\nb\nc", (0, 0), "Vjd").0.text(), "c");
        assert_eq!(run("a\nb\nc", (0, 0), "Vj>").0.text(), "    a\n    b\nc");
        assert_eq!(run("abc def", (0, 0), "veU").0.text(), "ABC def");
        assert_eq!(run("one two", (0, 4), "vecsix⎋").0.text(), "one six");
        let (lines, vim, _) = run("one two", (0, 4), "ve⎋");
        assert_eq!(vim.mode(), Mode::Normal);
        assert_eq!(lines.anchor, None);
        assert_eq!(cursor(&lines), (0, 6));
    }

    #[test]
    fn searches_and_prompts() {
        let text = "alpha beta\ngamma beta\nalpha";
        assert_eq!(cursor(&run(text, (0, 0), "/beta⏎").0), (0, 6));
        assert_eq!(cursor(&run(text, (0, 0), "/beta⏎n").0), (1, 6));
        assert_eq!(cursor(&run(text, (0, 0), "/beta⏎nn").0), (0, 6));
        assert_eq!(cursor(&run(text, (0, 0), "/beta⏎N").0), (1, 6));
        assert_eq!(cursor(&run(text, (2, 0), "?gamma⏎").0), (1, 0));
        assert_eq!(cursor(&run(text, (0, 0), "*").0), (2, 0));
        let (_, mut vim, mut history) = run(text, (0, 0), "");
        let mut lines = Lines::new(text);
        type_keys(&mut lines, &mut vim, &mut history, ":wq");
        assert_eq!(vim.prompt(), Some(":wq".to_owned()));
        assert_eq!(
            vim.key(Key::Enter, &mut lines, &mut history),
            vec![Effect::WriteQuit]
        );
        type_keys(&mut lines, &mut vim, &mut history, ":3");
        vim.key(Key::Enter, &mut lines, &mut history);
        assert_eq!(cursor(&lines), (2, 0));
        type_keys(&mut lines, &mut vim, &mut history, ":nope");
        assert_eq!(
            vim.key(Key::Enter, &mut lines, &mut history),
            vec![Effect::Unknown("nope".to_owned())]
        );
        type_keys(&mut lines, &mut vim, &mut history, "/zzz");
        assert_eq!(
            vim.key(Key::Enter, &mut lines, &mut history),
            vec![Effect::NotFound("zzz".to_owned())]
        );
    }

    #[test]
    fn paragraphs_and_brackets() {
        let text = "a\nb\n\nc\nd";
        assert_eq!(cursor(&run(text, (0, 0), "}").0), (2, 0));
        assert_eq!(cursor(&run(text, (0, 0), "}}").0), (4, 0));
        assert_eq!(cursor(&run(text, (4, 0), "{").0), (2, 0));
        assert_eq!(cursor(&run("f(a[b]) x", (0, 0), "%").0), (0, 6));
        assert_eq!(cursor(&run("f(a[b]) x", (0, 6), "%").0), (0, 1));
        assert_eq!(cursor(&run("{\n  x\n}", (0, 0), "%").0), (2, 0));
    }

    #[test]
    fn unicode_moves_by_characters() {
        assert_eq!(cursor(&run("héllo wörld", (0, 0), "l").0), (0, 1));
        assert_eq!(cursor(&run("héllo wörld", (0, 0), "ll").0), (0, 3));
        assert_eq!(cursor(&run("héllo wörld", (0, 0), "w").0), (0, 7));
        assert_eq!(run("héllo", (0, 1), "x").0.text(), "hllo");
        assert_eq!(cursor(&run("héllo", (0, 0), "$").0), (0, 5));
    }
}
