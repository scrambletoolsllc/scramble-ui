//! Columns are byte offsets in the line, as iced's editor counts them.

use iced::widget::text_editor::Position;

pub trait Buffer {
    fn line_count(&self) -> usize;
    /// The text of a line without its ending; empty past the last line.
    fn line(&self, index: usize) -> String;
    /// The cursor and, while text is selected, the selection's other end.
    fn cursor(&self) -> (Position, Option<Position>);
    fn set_cursor(&mut self, position: Position, anchor: Option<Position>);
    /// `text` may hold line breaks; the cursor ends up after it.
    fn replace(&mut self, start: Position, end: Position, text: &str);
    /// Moves the cursor a screen down or up.
    fn page(&mut self, down: bool);
}

pub fn at(line: usize, column: usize) -> Position {
    Position { line, column }
}

pub fn before(first: Position, second: Position) -> bool {
    (first.line, first.column) < (second.line, second.column)
}

pub fn ordered(first: Position, second: Position) -> (Position, Position) {
    if before(second, first) {
        (second, first)
    } else {
        (first, second)
    }
}

/// Where `text` ends when it starts at `start`.
pub fn end_of(start: Position, text: &str) -> Position {
    match text.rfind('\n') {
        Some(last) => at(
            start.line + text.matches('\n').count(),
            text.len() - last - 1,
        ),
        None => at(start.line, start.column + text.len()),
    }
}

/// The text between two positions, its lines joined by `\n`.
pub fn text_between(buffer: &(impl Buffer + ?Sized), first: Position, second: Position) -> String {
    let (start, end) = ordered(first, second);
    let piece = |line: &str, from: usize, to: usize| -> String {
        let to = to.min(line.len());
        line.get(from.min(to)..to).unwrap_or_default().to_owned()
    };
    if start.line == end.line {
        return piece(&buffer.line(start.line), start.column, end.column);
    }
    let mut text = String::new();
    for index in start.line..=end.line {
        let line = buffer.line(index);
        if index == start.line {
            text.push_str(&piece(&line, start.column, line.len()));
            text.push('\n');
        } else if index == end.line {
            text.push_str(&piece(&line, 0, end.column));
        } else {
            text.push_str(&line);
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub struct Lines {
    pub lines: Vec<String>,
    pub position: Position,
    pub anchor: Option<Position>,
}

#[cfg(test)]
impl Lines {
    pub fn new(text: &str) -> Self {
        Self {
            lines: text.split('\n').map(str::to_owned).collect(),
            position: at(0, 0),
            anchor: None,
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

#[cfg(test)]
impl Buffer for Lines {
    fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn line(&self, index: usize) -> String {
        self.lines.get(index).cloned().unwrap_or_default()
    }

    fn cursor(&self) -> (Position, Option<Position>) {
        (self.position, self.anchor)
    }

    fn set_cursor(&mut self, position: Position, anchor: Option<Position>) {
        self.position = position;
        self.anchor = anchor;
    }

    fn replace(&mut self, first: Position, second: Position, text: &str) {
        let (start, end) = ordered(first, second);
        let head = &self.lines[start.line][..start.column];
        let tail = &self.lines[end.line][end.column..];
        let joined = format!("{head}{text}{tail}");
        let replaced: Vec<String> = joined.split('\n').map(str::to_owned).collect();
        self.lines.splice(start.line..=end.line, replaced);
        self.position = end_of(start, text);
        self.anchor = None;
    }

    fn page(&mut self, down: bool) {
        let line = if down {
            (self.position.line + 10).min(self.lines.len() - 1)
        } else {
            self.position.line.saturating_sub(10)
        };
        self.position = at(line, 0);
        self.anchor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_and_pieces() {
        assert_eq!(end_of(at(2, 3), "ab"), at(2, 5));
        assert_eq!(end_of(at(2, 3), "ab\ncde"), at(3, 3));
        assert_eq!(end_of(at(2, 3), "ab\n"), at(3, 0));
        let lines = Lines::new("one\ntwo\nthree");
        assert_eq!(text_between(&lines, at(0, 1), at(2, 2)), "ne\ntwo\nth");
        assert_eq!(text_between(&lines, at(1, 3), at(1, 0)), "two");
    }

    #[test]
    fn replaces_across_lines() {
        let mut lines = Lines::new("one\ntwo\nthree");
        lines.replace(at(0, 1), at(2, 2), "X\nY");
        assert_eq!(lines.text(), "oX\nYree");
        assert_eq!(lines.position, at(1, 1));
    }
}
