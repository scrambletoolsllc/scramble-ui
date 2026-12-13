//! Undo and redo, where a run of typing or one vim command is a single step.

use iced::widget::text_editor::Position;

use super::buffer::{self, Buffer};

#[derive(Debug, Clone, PartialEq)]
pub struct Splice {
    pub start: Position,
    pub removed: String,
    pub inserted: String,
}

impl Splice {
    fn removed_end(&self) -> Position {
        buffer::end_of(self.start, &self.removed)
    }

    fn inserted_end(&self) -> Position {
        buffer::end_of(self.start, &self.inserted)
    }
}

/// What a change did, so that a run of typing or deleting undoes at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Typing,
    Deleting,
    Other,
}

#[derive(Debug, Clone)]
struct Step {
    splices: Vec<Splice>,
    /// Where the cursor was before the step, where undo puts it back.
    cursor: Position,
    kind: Kind,
}

#[derive(Debug, Default)]
pub struct History {
    done: Vec<Step>,
    undone: Vec<Step>,
    /// How many groups are open; changes inside one make a single step.
    groups: usize,
    /// The last step takes no more typing.
    sealed: bool,
}

impl History {
    /// Starts a group of changes that undo together.
    pub fn begin(&mut self, cursor: Position) {
        if self.groups == 0 {
            self.done.push(Step {
                splices: Vec::new(),
                cursor,
                kind: Kind::Other,
            });
        }
        self.groups += 1;
    }

    pub fn end(&mut self) {
        if self.groups == 0 {
            return;
        }
        self.groups -= 1;
        if self.groups == 0 {
            if self.done.last().is_some_and(|step| step.splices.is_empty()) {
                self.done.pop();
            }
            self.sealed = true;
        }
    }

    pub fn grouping(&self) -> bool {
        self.groups > 0
    }

    /// Ends the run of typing, as when the cursor moves elsewhere.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    pub fn can_undo(&self) -> bool {
        self.done.iter().any(|step| !step.splices.is_empty())
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Records a change already made; `cursor` is where the cursor was before it.
    pub fn record(&mut self, splice: Splice, cursor: Position, kind: Kind) {
        if splice.removed == splice.inserted {
            return;
        }
        self.undone.clear();
        if self.groups > 0
            && let Some(step) = self.done.last_mut()
        {
            step.splices.push(splice);
            return;
        }
        let joins = !self.sealed
            && kind != Kind::Other
            && self.done.last().is_some_and(|step| {
                step.kind == kind
                    && step
                        .splices
                        .last()
                        .is_some_and(|last| continues(last, &splice, kind))
            });
        self.sealed = false;
        if joins && let Some(step) = self.done.last_mut() {
            step.splices.push(splice);
            return;
        }
        self.done.push(Step {
            splices: vec![splice],
            cursor,
            kind,
        });
    }

    /// Replaces the text from `start` to `end` with `text` and records the change.
    pub fn apply(
        &mut self,
        buffer: &mut (impl Buffer + ?Sized),
        start: Position,
        end: Position,
        text: &str,
    ) {
        let (start, end) = buffer::ordered(start, end);
        let removed = buffer::text_between(buffer, start, end);
        if removed == text {
            return;
        }
        let cursor = buffer.cursor().0;
        buffer.replace(start, end, text);
        self.record(
            Splice {
                start,
                removed,
                inserted: text.to_owned(),
            },
            cursor,
            Kind::Other,
        );
    }

    /// Takes back the last step; false when there is none.
    pub fn undo(&mut self, buffer: &mut (impl Buffer + ?Sized)) -> bool {
        while self.groups > 0 {
            self.end();
        }
        let Some(step) = self.done.pop() else {
            return false;
        };
        for splice in step.splices.iter().rev() {
            buffer.replace(splice.start, splice.inserted_end(), &splice.removed);
        }
        buffer.set_cursor(step.cursor, None);
        self.undone.push(step);
        self.sealed = true;
        true
    }

    /// Redoes the last step undone; false when there is none.
    pub fn redo(&mut self, buffer: &mut (impl Buffer + ?Sized)) -> bool {
        let Some(step) = self.undone.pop() else {
            return false;
        };
        for splice in &step.splices {
            buffer.replace(splice.start, splice.removed_end(), &splice.inserted);
        }
        if let Some(first) = step.splices.first() {
            buffer.set_cursor(first.start, None);
        }
        self.done.push(step);
        self.sealed = true;
        true
    }
}

/// Whether `next` carries on the typing or deleting `last` did.
fn continues(last: &Splice, next: &Splice, kind: Kind) -> bool {
    match kind {
        Kind::Typing => {
            next.removed.is_empty()
                && !next.inserted.contains('\n')
                && next.start == last.inserted_end()
        }
        Kind::Deleting => {
            next.inserted.is_empty()
                && !next.removed.contains('\n')
                && (next.removed_end() == last.start || next.start == last.start)
        }
        Kind::Other => false,
    }
}

/// The splice from `before` to `after`, both at `start`, less the text they share at either end.
pub fn difference(start: Position, before: &str, after: &str) -> Splice {
    let mut head = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(first, second)| first == second)
        .count();
    while !before.is_char_boundary(head) || !after.is_char_boundary(head) {
        head -= 1;
    }
    let room = before.len().min(after.len()) - head;
    let mut tail = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(room)
        .take_while(|(first, second)| first == second)
        .count();
    while !before.is_char_boundary(before.len() - tail)
        || !after.is_char_boundary(after.len() - tail)
    {
        tail -= 1;
    }
    Splice {
        start: buffer::end_of(start, &before[..head]),
        removed: before[head..before.len() - tail].to_owned(),
        inserted: after[head..after.len() - tail].to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_editor::buffer::{Lines, at};

    fn typed(history: &mut History, lines: &mut Lines, text: &str) {
        for character in text.chars() {
            let start = lines.position;
            lines.replace(start, start, &character.to_string());
            history.record(
                Splice {
                    start,
                    removed: String::new(),
                    inserted: character.to_string(),
                },
                start,
                Kind::Typing,
            );
        }
    }

    #[test]
    fn typing_undoes_in_one_step_and_redoes() {
        let mut lines = Lines::new("ab");
        let mut history = History::default();
        lines.position = at(0, 1);
        typed(&mut history, &mut lines, "xyz");
        assert_eq!(lines.text(), "axyzb");
        assert!(history.undo(&mut lines));
        assert_eq!(lines.text(), "ab");
        assert_eq!(lines.position, at(0, 1));
        assert!(history.redo(&mut lines));
        assert_eq!(lines.text(), "axyzb");
        assert!(!history.redo(&mut lines));
    }

    #[test]
    fn a_moved_cursor_starts_a_new_step() {
        let mut lines = Lines::new("");
        let mut history = History::default();
        typed(&mut history, &mut lines, "ab");
        history.seal();
        typed(&mut history, &mut lines, "cd");
        history.undo(&mut lines);
        assert_eq!(lines.text(), "ab");
    }

    #[test]
    fn groups_undo_together() {
        let mut lines = Lines::new("one\ntwo\nthree");
        let mut history = History::default();
        history.begin(at(0, 0));
        history.apply(&mut lines, at(0, 0), at(1, 0), "");
        history.apply(&mut lines, at(0, 0), at(0, 0), "new\n");
        history.end();
        assert_eq!(lines.text(), "new\ntwo\nthree");
        history.undo(&mut lines);
        assert_eq!(lines.text(), "one\ntwo\nthree");
        history.redo(&mut lines);
        assert_eq!(lines.text(), "new\ntwo\nthree");
    }

    #[test]
    fn differences_keep_to_what_changed() {
        let splice = difference(at(3, 0), "abc\ndef", "abXc\ndef");
        assert_eq!(splice.start, at(3, 2));
        assert_eq!(
            (splice.removed.as_str(), splice.inserted.as_str()),
            ("", "X")
        );
        let splice = difference(at(0, 0), "aé\nb", "a\nb");
        assert_eq!(splice.start, at(0, 1));
        assert_eq!(splice.removed, "é");
        let splice = difference(at(0, 0), "aa", "aaa");
        assert_eq!(splice.removed, "");
        assert_eq!(splice.inserted, "a");
        let splice = difference(at(1, 0), "x\ny", "x\n\ny");
        assert_eq!(
            (splice.removed.as_str(), splice.inserted.as_str()),
            ("", "\n")
        );
    }
}
