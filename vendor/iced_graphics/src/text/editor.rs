//! Draw and edit text.
use crate::core::text::editor::{
    self, Action, Cursor, Direction, Edit, Motion, Position, Selection,
};
use crate::core::text::highlighter::{self, Highlighter};
use crate::core::text::{LineHeight, Wrapping};
use crate::core::{Font, Pixels, Point, Rectangle, Size};
use crate::text;

use cosmic_text::Edit as _;

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::{self, Arc, RwLock};

use unicode_segmentation::UnicodeSegmentation;

/// A multi-line text editor.
#[derive(Debug, PartialEq)]
pub struct Editor(Option<Arc<Internal>>);

struct Internal {
    editor: cosmic_text::Editor<'static>,
    selection: RwLock<Option<Selection>>,
    font: Font,
    bounds: Size,
    topmost_line_changed: Option<usize>,
    version: text::Version,
    /// prev: where the last click went down, for a drag from it: the cursor there, its visual line and the x.
    pressed: Option<(cosmic_text::Cursor, usize, f32)>,
}

impl Editor {
    /// Creates a new empty [`Editor`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the buffer of the [`Editor`].
    pub fn buffer(&self) -> &cosmic_text::Buffer {
        buffer_from_editor(&self.internal().editor)
    }

    /// Creates a [`Weak`] reference to the [`Editor`].
    ///
    /// This is useful to avoid cloning the [`Editor`] when
    /// referential guarantees are unnecessary. For instance,
    /// when creating a rendering tree.
    pub fn downgrade(&self) -> Weak {
        let editor = self.internal();

        Weak {
            raw: Arc::downgrade(editor),
            bounds: editor.bounds,
        }
    }

    fn internal(&self) -> &Arc<Internal> {
        self.0
            .as_ref()
            .expect("Editor should always be initialized")
    }

    fn with_internal_mut<T>(
        &mut self,
        f: impl FnOnce(&mut Internal) -> T,
    ) -> T {
        let editor =
            self.0.take().expect("Editor should always be initialized");

        // TODO: Handle multiple strong references somehow
        let mut internal = Arc::try_unwrap(editor)
            .expect("Editor cannot have multiple strong references");

        // Clear cursor cache
        let _ = internal
            .selection
            .write()
            .expect("Write to cursor cache")
            .take();

        let result = f(&mut internal);

        self.0 = Some(Arc::new(internal));

        result
    }
}

impl editor::Editor for Editor {
    type Font = Font;

    fn with_text(text: &str) -> Self {
        let mut buffer = cosmic_text::Buffer::new_empty(cosmic_text::Metrics {
            font_size: 1.0,
            line_height: 1.0,
        });

        let mut font_system =
            text::font_system().write().expect("Write font system");

        buffer.set_text(
            font_system.raw(),
            text,
            &cosmic_text::Attrs::new(),
            cosmic_text::Shaping::Advanced,
            None,
        );

        Editor(Some(Arc::new(Internal {
            editor: cosmic_text::Editor::new(buffer),
            version: font_system.version(),
            ..Default::default()
        })))
    }

    fn is_empty(&self) -> bool {
        let buffer = self.buffer();

        buffer.lines.is_empty()
            || (buffer.lines.len() == 1 && buffer.lines[0].text().is_empty())
    }

    fn line(&self, index: usize) -> Option<editor::Line<'_>> {
        self.buffer().lines.get(index).map(|line| editor::Line {
            text: Cow::Borrowed(line.text()),
            ending: match line.ending() {
                cosmic_text::LineEnding::Lf => editor::LineEnding::Lf,
                cosmic_text::LineEnding::CrLf => editor::LineEnding::CrLf,
                cosmic_text::LineEnding::Cr => editor::LineEnding::Cr,
                cosmic_text::LineEnding::LfCr => editor::LineEnding::LfCr,
                cosmic_text::LineEnding::None => editor::LineEnding::None,
            },
        })
    }

    fn line_count(&self) -> usize {
        self.buffer().lines.len()
    }

    fn copy(&self) -> Option<String> {
        self.internal().editor.copy_selection()
    }

    fn selection(&self) -> editor::Selection {
        let internal = self.internal();

        if let Ok(Some(cursor)) = internal.selection.read().as_deref() {
            return cursor.clone();
        }

        let cursor = internal.editor.cursor();
        let buffer = buffer_from_editor(&internal.editor);

        let cursor = match internal.editor.selection_bounds() {
            Some((start, end)) => {
                let line_height = buffer.metrics().line_height;
                let selected_lines = end.line - start.line + 1;

                let visual_lines_offset =
                    visual_lines_offset(start.line, buffer);
                let width = buffer.size().0.filter(|width| width.is_finite());

                let regions = buffer
                    .lines
                    .iter()
                    .skip(start.line)
                    .take(selected_lines)
                    .enumerate()
                    .flat_map(|(i, line)| {
                        let last = i == selected_lines - 1;
                        highlight_line(
                            line,
                            if i == 0 { start.index } else { 0 },
                            if last { end.index } else { line.text().len() },
                            !last,
                            width,
                            line_height,
                        )
                    })
                    .enumerate()
                    .flat_map(|(visual_line, spans)| {
                        let y = (visual_line as i32 + visual_lines_offset)
                            as f32
                            * line_height
                            - buffer.scroll().vertical;

                        spans.into_iter().filter(|(_, width)| *width > 0.0).map(
                            move |(x, width)| Rectangle {
                                x,
                                width,
                                y,
                                height: line_height,
                            },
                        )
                    })
                    .collect();

                Selection::Range(regions)
            }
            _ => {
                let line_height = buffer.metrics().line_height;

                let visual_lines_offset =
                    visual_lines_offset(cursor.line, buffer);

                let line = buffer
                    .lines
                    .get(cursor.line)
                    .expect("Cursor line should be present");

                let layout =
                    line.layout_opt().expect("Line layout should be cached");

                let width = buffer.size().0.unwrap_or(0.0);
                let (visual_line, offset) = caret_in(line, cursor, width)
                    .unwrap_or((
                        layout.len().saturating_sub(1),
                        layout.last().map(|line| line.w).unwrap_or(0.0),
                    ));
                // prev: a caret at a right to left line's start is on the right edge, where it would be cut off.
                let offset = offset.min((width - 1.0).max(0.0));

                Selection::Caret(Point::new(
                    offset,
                    (visual_lines_offset + visual_line as i32) as f32
                        * line_height
                        - buffer.scroll().vertical,
                ))
            }
        };

        *internal.selection.write().expect("Write to cursor cache") =
            Some(cursor.clone());

        cursor
    }

    fn cursor(&self) -> Cursor {
        let editor = &self.internal().editor;

        let position = {
            let cursor = editor.cursor();

            Position {
                line: cursor.line,
                column: cursor.index,
            }
        };

        let selection = match editor.selection() {
            cosmic_text::Selection::None => None,
            cosmic_text::Selection::Normal(cursor)
            | cosmic_text::Selection::Line(cursor)
            | cosmic_text::Selection::Word(cursor) => Some(Position {
                line: cursor.line,
                column: cursor.index,
            }),
        };

        Cursor {
            position,
            selection,
        }
    }

    fn perform(&mut self, action: Action) {
        let mut font_system =
            text::font_system().write().expect("Write font system");

        self.with_internal_mut(|internal| {
            let editor = &mut internal.editor;

            // prev: anything but the mouse ends what a click started.
            if !matches!(
                action,
                Action::Click(_) | Action::Drag(_) | Action::Scroll { .. }
            ) {
                internal.pressed = None;
            }

            match action {
                // Motion events
                Action::Move(motion) => {
                    if let Some((start, end)) = editor.selection_bounds() {
                        editor.set_selection(cosmic_text::Selection::None);

                        match motion {
                            // These motions are performed as-is even when a selection
                            // is present
                            Motion::Home
                            | Motion::End
                            | Motion::DocumentStart
                            | Motion::DocumentEnd => {
                                editor.action(
                                    font_system.raw(),
                                    cosmic_text::Action::Motion(to_motion(
                                        motion,
                                    )),
                                );
                            }
                            // Other motions simply move the cursor to one end of the selection
                            _ => {
                                // prev: on a right to left line, the end of the selection is on the left.
                                let rtl = reads_right_to_left(
                                    buffer_from_editor(editor),
                                    editor.cursor().line,
                                );
                                editor.set_cursor(
                                    match (motion.direction(), rtl) {
                                        (Direction::Left, false)
                                        | (Direction::Right, true) => start,
                                        _ => end,
                                    },
                                );
                            }
                        }
                    } else {
                        move_visually(editor, font_system.raw(), motion);
                    }
                }

                // Selection events
                Action::Select(motion) => {
                    let cursor = editor.cursor();

                    if editor.selection_bounds().is_none() {
                        editor.set_selection(cosmic_text::Selection::Normal(
                            cursor,
                        ));
                    }

                    move_visually(editor, font_system.raw(), motion);

                    // Deselect if selection matches cursor position
                    if let Some((start, end)) = editor.selection_bounds()
                        && start.line == end.line
                        && start.index == end.index
                    {
                        editor.set_selection(cosmic_text::Selection::None);
                    }
                }
                Action::SelectWord => {
                    let cursor = editor.cursor();

                    editor.set_selection(cosmic_text::Selection::Word(cursor));
                }
                Action::SelectLine => {
                    let cursor = editor.cursor();

                    editor.set_selection(cosmic_text::Selection::Line(cursor));
                }
                Action::SelectAll => {
                    let buffer = buffer_from_editor(editor);

                    if buffer.lines.len() > 1
                        || buffer
                            .lines
                            .first()
                            .is_some_and(|line| !line.text().is_empty())
                    {
                        let cursor = editor.cursor();

                        editor.set_selection(cosmic_text::Selection::Normal(
                            cosmic_text::Cursor {
                                line: 0,
                                index: 0,
                                ..cursor
                            },
                        ));

                        editor.action(
                            font_system.raw(),
                            cosmic_text::Action::Motion(
                                cosmic_text::Motion::BufferEnd,
                            ),
                        );
                    }
                }

                // Editing events
                Action::Edit(edit) => {
                    let topmost_line_before_edit = editor
                        .selection_bounds()
                        .map(|(start, _)| start)
                        .unwrap_or_else(|| editor.cursor())
                        .line;

                    match edit {
                        Edit::Insert(c) => {
                            // prev: a letter typed beside a word in the other direction shows at the caret.
                            if editor.selection_bounds().is_none()
                                && let Some(cursor) = typing_at(
                                    buffer_from_editor(editor),
                                    editor.cursor(),
                                    c,
                                )
                            {
                                editor.set_cursor(cursor);
                            }

                            editor.action(
                                font_system.raw(),
                                cosmic_text::Action::Insert(c),
                            );

                            // prev: the caret stays beside the character just typed, where the next one goes.
                            let cursor = editor.cursor();
                            editor.set_cursor(cosmic_text::Cursor {
                                affinity: cosmic_text::Affinity::Before,
                                ..cursor
                            });
                        }
                        Edit::Paste(text) => {
                            editor.insert_string(&text, None);
                        }
                        Edit::Indent => {
                            editor.action(
                                font_system.raw(),
                                cosmic_text::Action::Indent,
                            );
                        }
                        Edit::Unindent => {
                            editor.action(
                                font_system.raw(),
                                cosmic_text::Action::Unindent,
                            );
                        }
                        Edit::Enter => {
                            editor.action(
                                font_system.raw(),
                                cosmic_text::Action::Enter,
                            );
                        }
                        Edit::Backspace => {
                            editor.action(
                                font_system.raw(),
                                cosmic_text::Action::Backspace,
                            );
                        }
                        Edit::Delete => {
                            editor.action(
                                font_system.raw(),
                                cosmic_text::Action::Delete,
                            );
                        }
                    }

                    let cursor = editor.cursor();
                    let selection_start = editor
                        .selection_bounds()
                        .map(|(start, _)| start)
                        .unwrap_or(cursor);

                    internal.topmost_line_changed = Some(
                        selection_start.line.min(topmost_line_before_edit),
                    );
                }

                // Mouse events
                Action::Click(position) => {
                    editor.set_selection(cosmic_text::Selection::None);

                    // prev: cosmic-text places a click by the line's direction, not the character's.
                    let target = hit_at(buffer_from_editor(editor), position);
                    internal.pressed = target
                        .map(|(cursor, visual)| (cursor, visual, position.x));

                    if let Some((cursor, _)) = target {
                        place(editor, font_system.raw(), cursor);
                    }
                }
                Action::Drag(position) => {
                    let buffer = buffer_from_editor(editor);
                    let target = hit_at(buffer, position);
                    let plain = matches!(
                        editor.selection(),
                        cosmic_text::Selection::None
                            | cosmic_text::Selection::Normal(_)
                    );

                    // prev: a drag selects what it goes over, as it shows, where the text changes direction.
                    let selection = match (internal.pressed, target) {
                        (Some(from), Some((to, visual))) if plain => {
                            Some(swept(buffer, from, (to, visual, position.x)))
                        }
                        _ => None,
                    };

                    match selection {
                        Some(Some((anchor, caret))) => {
                            editor.set_selection(
                                cosmic_text::Selection::Normal(anchor),
                            );
                            place(editor, font_system.raw(), caret);
                        }
                        Some(None) => {
                            editor.set_selection(cosmic_text::Selection::None);

                            if let Some((cursor, _)) = target {
                                place(editor, font_system.raw(), cursor);
                            }
                        }
                        None => {
                            if editor.selection()
                                == cosmic_text::Selection::None
                            {
                                let cursor = editor.cursor();
                                editor.set_selection(
                                    cosmic_text::Selection::Normal(cursor),
                                );
                            }

                            if let Some((cursor, _)) = target {
                                place(editor, font_system.raw(), cursor);
                            }
                        }
                    }

                    // Deselect if selection matches cursor position
                    if let Some((start, end)) = editor.selection_bounds()
                        && start.line == end.line
                        && start.index == end.index
                    {
                        editor.set_selection(cosmic_text::Selection::None);
                    }
                }
                Action::Scroll { lines } => {
                    editor.action(
                        font_system.raw(),
                        cosmic_text::Action::Scroll {
                            pixels: lines as f32
                                * buffer_from_editor(editor)
                                    .metrics()
                                    .line_height,
                        },
                    );
                }
            }
        });
    }

    fn move_to(&mut self, cursor: Cursor) {
        self.with_internal_mut(|internal| {
            // TODO: Expose `Affinity`
            internal.editor.set_cursor(cosmic_text::Cursor {
                line: cursor.position.line,
                index: cursor.position.column,
                affinity: cosmic_text::Affinity::Before,
            });

            if let Some(selection) = cursor.selection {
                internal
                    .editor
                    .set_selection(cosmic_text::Selection::Normal(
                        cosmic_text::Cursor {
                            line: selection.line,
                            index: selection.column,
                            affinity: cosmic_text::Affinity::Before,
                        },
                    ));
            }
        });
    }

    fn bounds(&self) -> Size {
        self.internal().bounds
    }

    fn min_bounds(&self) -> Size {
        let internal = self.internal();

        let (bounds, _has_rtl) =
            text::measure(buffer_from_editor(&internal.editor));

        bounds
    }

    fn update(
        &mut self,
        new_bounds: Size,
        new_font: Font,
        new_size: Pixels,
        new_line_height: LineHeight,
        new_wrapping: Wrapping,
        new_highlighter: &mut impl Highlighter,
    ) {
        self.with_internal_mut(|internal| {
            let mut font_system =
                text::font_system().write().expect("Write font system");

            let buffer = buffer_mut_from_editor(&mut internal.editor);

            if font_system.version() != internal.version {
                log::trace!("Updating `FontSystem` of `Editor`...");

                for line in buffer.lines.iter_mut() {
                    line.reset();
                }

                internal.version = font_system.version();
                internal.topmost_line_changed = Some(0);
            }

            if new_font != internal.font {
                log::trace!("Updating font of `Editor`...");

                for line in buffer.lines.iter_mut() {
                    let _ = line.set_attrs_list(cosmic_text::AttrsList::new(
                        &text::to_attributes(new_font),
                    ));
                }

                internal.font = new_font;
                internal.topmost_line_changed = Some(0);
            }

            let metrics = buffer.metrics();
            let new_line_height = new_line_height.to_absolute(new_size);

            if new_size.0 != metrics.font_size
                || new_line_height.0 != metrics.line_height
            {
                log::trace!("Updating `Metrics` of `Editor`...");

                buffer.set_metrics(
                    font_system.raw(),
                    cosmic_text::Metrics::new(new_size.0, new_line_height.0),
                );
            }

            let new_wrap = text::to_wrap(new_wrapping);

            if new_wrap != buffer.wrap() {
                log::trace!("Updating `Wrap` strategy of `Editor`...");

                buffer.set_wrap(font_system.raw(), new_wrap);
            }

            if new_bounds != internal.bounds {
                log::trace!("Updating size of `Editor`...");

                buffer.set_size(
                    font_system.raw(),
                    Some(new_bounds.width),
                    Some(new_bounds.height),
                );

                internal.bounds = new_bounds;
            }

            if let Some(topmost_line_changed) =
                internal.topmost_line_changed.take()
            {
                log::trace!(
                    "Notifying highlighter of line \
                    change: {topmost_line_changed}"
                );

                new_highlighter.change_line(topmost_line_changed);
            }

            internal.editor.shape_as_needed(font_system.raw(), false);
        });
    }

    fn highlight<H: Highlighter>(
        &mut self,
        font: Self::Font,
        highlighter: &mut H,
        format_highlight: impl Fn(&H::Highlight) -> highlighter::Format<Self::Font>,
    ) {
        let internal = self.internal();
        let buffer = buffer_from_editor(&internal.editor);

        let scroll = buffer.scroll();
        let mut window = (internal.bounds.height / buffer.metrics().line_height)
            .ceil() as i32;

        let last_visible_line = buffer.lines[scroll.line..]
            .iter()
            .enumerate()
            .find_map(|(i, line)| {
                let visible_lines = line
                    .layout_opt()
                    .as_ref()
                    .expect("Line layout should be cached")
                    .len() as i32;

                if window > visible_lines {
                    window -= visible_lines;
                    None
                } else {
                    Some(scroll.line + i)
                }
            })
            .unwrap_or(buffer.lines.len().saturating_sub(1));

        let current_line = highlighter.current_line();

        if current_line > last_visible_line {
            return;
        }

        let editor =
            self.0.take().expect("Editor should always be initialized");

        let mut internal = Arc::try_unwrap(editor)
            .expect("Editor cannot have multiple strong references");

        let mut font_system =
            text::font_system().write().expect("Write font system");

        let attributes = text::to_attributes(font);

        for line in &mut buffer_mut_from_editor(&mut internal.editor).lines
            [current_line..=last_visible_line]
        {
            let mut list = cosmic_text::AttrsList::new(&attributes);

            for (range, highlight) in highlighter.highlight_line(line.text()) {
                let format = format_highlight(&highlight);

                if format.color.is_some() || format.font.is_some() {
                    list.add_span(
                        range,
                        &cosmic_text::Attrs {
                            color_opt: format.color.map(text::to_color),
                            ..if let Some(font) = format.font {
                                text::to_attributes(font)
                            } else {
                                attributes.clone()
                            }
                        },
                    );
                }
            }

            let _ = line.set_attrs_list(list);
        }

        internal.editor.shape_as_needed(font_system.raw(), false);

        self.0 = Some(Arc::new(internal));
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self(Some(Arc::new(Internal::default())))
    }
}

impl PartialEq for Internal {
    fn eq(&self, other: &Self) -> bool {
        self.font == other.font
            && self.bounds == other.bounds
            && buffer_from_editor(&self.editor).metrics()
                == buffer_from_editor(&other.editor).metrics()
    }
}

impl Default for Internal {
    fn default() -> Self {
        Self {
            editor: cosmic_text::Editor::new(cosmic_text::Buffer::new_empty(
                cosmic_text::Metrics {
                    font_size: 1.0,
                    line_height: 1.0,
                },
            )),
            selection: RwLock::new(None),
            font: Font::default(),
            bounds: Size::ZERO,
            topmost_line_changed: None,
            pressed: None,
            version: text::Version::default(),
        }
    }
}

impl fmt::Debug for Internal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Internal")
            .field("font", &self.font)
            .field("bounds", &self.bounds)
            .finish()
    }
}

/// A weak reference to an [`Editor`].
#[derive(Debug, Clone)]
pub struct Weak {
    raw: sync::Weak<Internal>,
    /// The bounds of the [`Editor`].
    pub bounds: Size,
}

impl Weak {
    /// Tries to update the reference into an [`Editor`].
    pub fn upgrade(&self) -> Option<Editor> {
        self.raw.upgrade().map(Some).map(Editor)
    }
}

impl PartialEq for Weak {
    fn eq(&self, other: &Self) -> bool {
        match (self.raw.upgrade(), other.raw.upgrade()) {
            (Some(p1), Some(p2)) => p1 == p2,
            _ => false,
        }
    }
}

fn highlight_line(
    line: &cosmic_text::BufferLine,
    from: usize,
    to: usize,
    through: bool,
    width: Option<f32>,
    line_height: f32,
) -> impl Iterator<Item = Vec<(f32, f32)>> + '_ {
    let layout = line.layout_opt().map(Vec::as_slice).unwrap_or_default();
    let rtl = line.shape_opt().is_some_and(|shape| shape.rtl);
    let count = layout.len();

    // prev: glyphs are in visual order, so a selection is drawn over each selected run of characters as shown.
    layout.iter().enumerate().map(move |(index, visual_line)| {
        let mut spans: Vec<(f32, f32)> = Vec::new();
        for cell in cells(line.text(), &visual_line.glyphs) {
            if cell.range.start < from || cell.range.end > to {
                continue;
            }
            match spans.last_mut() {
                Some((_, right)) if (cell.left - *right).abs() < 0.5 => {
                    *right = cell.right;
                }
                _ => spans.push((cell.left, cell.right)),
            }
        }

        // prev: where the selection goes on past the line's end, it reaches the edge the line ends at.
        let end = visual_line.glyphs.iter().map(|glyph| glyph.end).max();
        let goes_on = if index + 1 == count {
            through
        } else {
            end.is_some_and(|end| from < end && to > end)
        };
        if goes_on {
            let left = visual_line
                .glyphs
                .iter()
                .map(|glyph| glyph.x)
                .fold(f32::MAX, f32::min);
            let right = visual_line
                .glyphs
                .iter()
                .map(|glyph| glyph.x + glyph.w)
                .fold(0.0, f32::max);
            let edge = width.unwrap_or(right + line_height / 3.0);
            let reach = match (visual_line.glyphs.is_empty(), rtl) {
                (true, _) => (0.0, edge),
                (false, true) => (0.0, left),
                (false, false) => (right, edge.max(right)),
            };
            if rtl {
                match spans.first_mut() {
                    Some((left, _)) if (*left - reach.1).abs() < 0.5 => {
                        *left = reach.0;
                    }
                    _ => spans.insert(0, reach),
                }
            } else {
                match spans.last_mut() {
                    Some((_, right)) if (reach.0 - *right).abs() < 0.5 => {
                        *right = reach.1;
                    }
                    _ => spans.push(reach),
                }
            }
        }

        spans
            .into_iter()
            .map(|(left, right)| (left, right - left))
            .collect()
    })
}

/// Whether buffer line `line` reads right to left.
fn reads_right_to_left(buffer: &cosmic_text::Buffer, line: usize) -> bool {
    buffer
        .lines
        .get(line)
        .and_then(|line| line.shape_opt())
        .is_some_and(|shape| shape.rtl)
}

/// What a character is, for stepping over words.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Letter,
    Other,
}

impl Class {
    fn of(grapheme: &str) -> Self {
        if grapheme.trim().is_empty() {
            Self::Blank
        } else if grapheme.chars().next().is_some_and(|character| {
            character.is_alphanumeric() || character == '_'
        }) {
            Self::Letter
        } else {
            Self::Other
        }
    }
}

/// One character as shown on a visual line: where it is drawn and where it is in its line.
struct Cell {
    left: f32,
    right: f32,
    range: Range<usize>,
    rtl: bool,
    class: Class,
}

impl Cell {
    /// The caret at the character's left edge, leaning to it.
    fn left_edge(&self) -> (usize, cosmic_text::Affinity) {
        if self.rtl {
            (self.range.end, cosmic_text::Affinity::Before)
        } else {
            (self.range.start, cosmic_text::Affinity::After)
        }
    }

    /// The caret at the character's right edge, leaning to it.
    fn right_edge(&self) -> (usize, cosmic_text::Affinity) {
        if self.rtl {
            (self.range.start, cosmic_text::Affinity::After)
        } else {
            (self.range.end, cosmic_text::Affinity::Before)
        }
    }
}

/// The characters of a visual line with `glyphs` from `text`, from left to right.
fn cells(text: &str, glyphs: &[cosmic_text::LayoutGlyph]) -> Vec<Cell> {
    // A character drawn as several glyphs, like a letter and its marks, is one cluster.
    let mut clusters: Vec<(f32, f32, Range<usize>, bool)> = Vec::new();
    for glyph in glyphs {
        match clusters.last_mut() {
            Some((left, right, range, _))
                if *range == (glyph.start..glyph.end) =>
            {
                *left = left.min(glyph.x);
                *right = right.max(glyph.x + glyph.w);
            }
            _ => clusters.push((
                glyph.x,
                glyph.x + glyph.w,
                glyph.start..glyph.end,
                glyph.level.is_rtl(),
            )),
        }
    }
    let mut cells = Vec::new();
    for (left, right, range, rtl) in clusters {
        let Some(cluster) = text.get(range.clone()) else {
            continue;
        };
        let pieces: Vec<_> = cluster.grapheme_indices(true).collect();
        let width = (right - left) / pieces.len().max(1) as f32;
        for (index, (offset, grapheme)) in pieces.into_iter().enumerate() {
            let from = if rtl {
                right - width * (index + 1) as f32
            } else {
                left + width * index as f32
            };
            let start = range.start + offset;
            cells.push(Cell {
                left: from,
                right: from + width,
                range: start..start + grapheme.len(),
                rtl,
                class: Class::of(grapheme),
            });
        }
    }
    cells.sort_by(|first, second| first.left.total_cmp(&second.left));
    cells
}

/// The x of the edge at `at` of the glyphs ending there, or with `ending` false, starting there.
fn edge(
    glyphs: &[cosmic_text::LayoutGlyph],
    at: usize,
    ending: bool,
) -> Option<f32> {
    glyphs
        .iter()
        .filter(|glyph| {
            if ending {
                glyph.end == at
            } else {
                glyph.start == at
            }
        })
        .map(|glyph| {
            let right = glyph.level.is_rtl() != ending;
            (right, if right { glyph.x + glyph.w } else { glyph.x })
        })
        .reduce(|first, second| {
            if first.0 {
                (true, first.1.max(second.1))
            } else {
                (false, first.1.min(second.1))
            }
        })
        .map(|(_, left)| left)
}

/// Where the caret at `at` stands among `glyphs` from `text`, if there, and whether that is their end.
fn caret_x(
    text: &str,
    glyphs: &[cosmic_text::LayoutGlyph],
    at: usize,
    affinity: cosmic_text::Affinity,
) -> Option<(f32, bool)> {
    let end = glyphs.iter().map(|glyph| glyph.end).max()?;
    // Where the text changes direction, the caret shows beside the character it leans to.
    let leans_back = affinity == cosmic_text::Affinity::Before;
    if let Some(left) =
        edge(glyphs, at, leans_back).or_else(|| edge(glyphs, at, !leans_back))
    {
        return Some((left, at == end));
    }
    let glyph = glyphs
        .iter()
        .find(|glyph| glyph.start < at && at < glyph.end)?;
    let cluster = text.get(glyph.start..glyph.end)?;
    let total = cluster.graphemes(true).count().max(1);
    let before = cluster
        .grapheme_indices(true)
        .filter(|(offset, _)| glyph.start + offset < at)
        .count();
    let offset = glyph.w * before as f32 / total as f32;
    Some((
        if glyph.level.is_rtl() {
            glyph.x + glyph.w - offset
        } else {
            glyph.x + offset
        },
        false,
    ))
}

/// The visual line of `line` that the caret at `cursor` shows on, and its x there.
fn caret_in(
    line: &cosmic_text::BufferLine,
    cursor: cosmic_text::Cursor,
    width: f32,
) -> Option<(usize, f32)> {
    let layout = line.layout_opt()?;
    let rtl = line.shape_opt().is_some_and(|shape| shape.rtl);
    let mut end = None;
    for (index, visual_line) in layout.iter().enumerate() {
        if visual_line.glyphs.is_empty() {
            return Some((index, if rtl { width } else { 0.0 }));
        }
        match caret_x(
            line.text(),
            &visual_line.glyphs,
            cursor.index,
            cursor.affinity,
        ) {
            Some((left, false)) => return Some((index, left)),
            // Where a line wraps, its end is also the next line's start, which wins.
            Some((left, true)) if end.is_none() => end = Some((index, left)),
            _ => {}
        }
    }
    end
}

/// The characters of visual line `visual` of buffer line `line`, and whether the line reads right to left.
fn visual_cells(
    buffer: &cosmic_text::Buffer,
    line: usize,
    visual: usize,
) -> Option<(Vec<Cell>, bool)> {
    let buffer_line = buffer.lines.get(line)?;
    let visual_line = buffer_line.layout_opt()?.get(visual)?;
    Some((
        cells(buffer_line.text(), &visual_line.glyphs),
        reads_right_to_left(buffer, line),
    ))
}

/// The cursor nearest to `point`, by the characters as they are shown, and the visual line of its line it is on.
fn hit_at(
    buffer: &cosmic_text::Buffer,
    point: Point,
) -> Option<(cosmic_text::Cursor, usize)> {
    let mut chosen = None;
    for run in buffer.layout_runs() {
        let below = point.y >= run.line_top + run.line_height;
        chosen = Some(run);
        if !below {
            break;
        }
    }
    let run = chosen?;
    let first = run.glyphs.first().map(|glyph| glyph.start);
    let visual = buffer
        .lines
        .get(run.line_i)
        .and_then(|line| line.layout_opt())
        .and_then(|layout| {
            layout.iter().position(|visual_line| {
                visual_line.glyphs.first().map(|glyph| glyph.start) == first
            })
        })
        .unwrap_or(0);
    let cells = cells(run.text, run.glyphs);
    let (index, affinity) = match cells.last() {
        None => (0, cosmic_text::Affinity::After),
        // The caret goes to the nearer side of the character under the point, leaning to it.
        Some(last) => match cells.iter().find(|cell| point.x < cell.right) {
            Some(cell) if point.x < (cell.left + cell.right) / 2.0 => {
                cell.left_edge()
            }
            Some(cell) => cell.right_edge(),
            None => last.right_edge(),
        },
    };
    Some((
        cosmic_text::Cursor {
            line: run.line_i,
            index,
            affinity,
        },
        visual,
    ))
}

/// The selection a drag from `from` to `to` makes, as its anchor and cursor: what the pointer went over, grown where
/// the direction changes until it shows as one block on each visual line.
fn swept(
    buffer: &cosmic_text::Buffer,
    from: (cosmic_text::Cursor, usize, f32),
    to: (cosmic_text::Cursor, usize, f32),
) -> Option<(cosmic_text::Cursor, cosmic_text::Cursor)> {
    let order = |(cursor, visual, _): (cosmic_text::Cursor, usize, f32)| {
        (cursor.line, visual)
    };
    let forward = order(to) > order(from)
        || (order(to) == order(from)
            && (to.2 > from.2) != reads_right_to_left(buffer, from.0.line));
    let (upper, lower) = if forward { (from, to) } else { (to, from) };
    let (mut low, mut high) = ((usize::MAX, usize::MAX), (0, 0));
    let mut lines = vec![upper.0.line];
    if lower.0.line != upper.0.line {
        lines.push(lower.0.line);
    }
    for &line in &lines {
        let buffer_line = buffer.lines.get(line)?;
        let rtl = reads_right_to_left(buffer, line);
        for (visual, visual_line) in
            buffer_line.layout_opt()?.iter().enumerate()
        {
            let spot = (line, visual);
            if spot < order(upper) || spot > order(lower) {
                continue;
            }
            for cell in cells(buffer_line.text(), &visual_line.glyphs) {
                let middle = (cell.left + cell.right) / 2.0;
                // Whether the character comes after `x` in reading order.
                let after = |x: f32| if rtl { middle < x } else { middle > x };
                if (spot != order(upper) || after(upper.2))
                    && (spot != order(lower) || !after(lower.2))
                {
                    low = low.min((line, cell.range.start));
                    high = high.max((line, cell.range.end));
                }
            }
        }
    }
    if upper.0.line != lower.0.line {
        // Lines in between are whole, and so is the line break after the first.
        let first_end = buffer.lines.get(upper.0.line)?.text().len();
        low = low.min((upper.0.line, first_end));
        high = high.max((lower.0.line, 0));
    }
    if low >= high {
        return None;
    }
    // A character shown between two selected ones is selected too, so the selection is one block on each line.
    loop {
        let mut grown = false;
        for &line in &lines {
            let buffer_line = buffer.lines.get(line)?;
            for visual_line in buffer_line.layout_opt()? {
                let cells = cells(buffer_line.text(), &visual_line.glyphs);
                let (from, to) = (low, high);
                let inside = |cell: &Cell| {
                    from <= (line, cell.range.start)
                        && (line, cell.range.end) <= to
                };
                let (Some(first), Some(last)) = (
                    cells.iter().position(inside),
                    cells.iter().rposition(inside),
                ) else {
                    continue;
                };
                for cell in &cells[first..=last] {
                    if !inside(cell) {
                        low = low.min((line, cell.range.start));
                        high = high.max((line, cell.range.end));
                        grown = true;
                    }
                }
            }
        }
        if !grown {
            break;
        }
    }
    let start = cosmic_text::Cursor {
        line: low.0,
        index: low.1,
        affinity: cosmic_text::Affinity::After,
    };
    let end = cosmic_text::Cursor {
        line: high.0,
        index: high.1,
        affinity: cosmic_text::Affinity::Before,
    };
    Some(if forward { (start, end) } else { (end, start) })
}

/// The cursor on visual line `visual` of `line` moved past a character, or a word, the way it points.
fn step_on(
    buffer: &cosmic_text::Buffer,
    (line, visual): (usize, usize),
    cursor: cosmic_text::Cursor,
    shown: f32,
    rightward: bool,
    word: bool,
) -> Option<cosmic_text::Cursor> {
    let (cells, _) = visual_cells(buffer, line, visual)?;
    let here = (cursor.index, cursor.affinity);
    let boundary = |index: usize| {
        if index == 0 {
            cells.first().map_or(0.0, |cell| cell.left)
        } else {
            cells[index - 1].right
        }
    };
    let mut index = (0..=cells.len())
        .find(|&index| {
            (index > 0 && cells[index - 1].right_edge() == here)
                || cells
                    .get(index)
                    .is_some_and(|cell| cell.left_edge() == here)
        })
        .or_else(|| {
            (0..=cells.len()).min_by(|first, second| {
                (boundary(*first) - shown)
                    .abs()
                    .total_cmp(&(boundary(*second) - shown).abs())
            })
        })?;
    let mut crossed = None;
    let mut class = None;
    loop {
        let cell = if rightward {
            cells.get(index)
        } else {
            index
                .checked_sub(1)
                .and_then(|previous| cells.get(previous))
        };
        let Some(cell) = cell else { break };
        // A word step goes over spaces, then over one run of letters or of other marks.
        if class.is_some_and(|class| class != cell.class) {
            break;
        }
        if word && cell.class != Class::Blank {
            class = Some(cell.class);
        }
        index = if rightward { index + 1 } else { index - 1 };
        crossed = Some(cell);
        if !word {
            break;
        }
    }
    let (index, affinity) = crossed.map(|cell| {
        if rightward {
            cell.right_edge()
        } else {
            cell.left_edge()
        }
    })?;
    Some(cosmic_text::Cursor {
        line,
        index,
        affinity,
    })
}

/// The cursor moved past a character, or a word, to the left or right as shown; none at the text's edge.
fn step(
    buffer: &cosmic_text::Buffer,
    cursor: cosmic_text::Cursor,
    rightward: bool,
    word: bool,
) -> Option<cosmic_text::Cursor> {
    let width = buffer.size().0.unwrap_or(0.0);
    let buffer_line = buffer.lines.get(cursor.line)?;
    let (visual, shown) = caret_in(buffer_line, cursor, width)?;
    if let Some(stepped) = step_on(
        buffer,
        (cursor.line, visual),
        cursor,
        shown,
        rightward,
        word,
    ) {
        return Some(stepped);
    }
    // Past a line's edge the caret goes on in reading order, so right is forward on a left to right line.
    let forward = rightward != reads_right_to_left(buffer, cursor.line);
    let visual_lines = buffer_line.layout_opt()?.len();
    let (line, visual) = if forward {
        if visual + 1 < visual_lines {
            (cursor.line, visual + 1)
        } else {
            (cursor.line + 1, 0)
        }
    } else if visual > 0 {
        (cursor.line, visual - 1)
    } else {
        let line = cursor.line.checked_sub(1)?;
        (
            line,
            buffer.lines.get(line)?.layout_opt()?.len().checked_sub(1)?,
        )
    };
    let (cells, rtl) = visual_cells(buffer, line, visual)?;
    let (index, affinity) = match (cells.first(), cells.last()) {
        (Some(first), Some(last)) => {
            if forward != rtl {
                first.left_edge()
            } else {
                last.right_edge()
            }
        }
        _ => (0, cosmic_text::Affinity::After),
    };
    let entry = cosmic_text::Cursor {
        line,
        index,
        affinity,
    };
    // Where a line wraps, its end shows at the next line's start, so the caret steps in one more.
    match caret_in(buffer.lines.get(line)?, entry, width) {
        Some((shown_on, shown)) if shown_on != visual => {
            step_on(buffer, (line, visual), entry, shown, rightward, false)
        }
        _ => Some(entry),
    }
}

/// Whether `character` is written right to left, left to right, or neither, as with spaces and digits.
fn direction(character: char) -> Option<bool> {
    if matches!(
        character as u32,
        0x0590..=0x08FF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFF
            | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF
    ) {
        Some(true)
    } else if character.is_alphabetic() {
        Some(false)
    } else {
        None
    }
}

/// Where `typed` goes at `cursor` so it shows at the caret, beside a character that reads its way.
fn typing_at(
    buffer: &cosmic_text::Buffer,
    cursor: cosmic_text::Cursor,
    typed: char,
) -> Option<cosmic_text::Cursor> {
    let rtl = direction(typed)?;
    let width = buffer.size().0.unwrap_or(0.0);
    let line = buffer.lines.get(cursor.line)?;
    let (visual, left) = caret_in(line, cursor, width)?;
    let index = line
        .layout_opt()?
        .get(visual)?
        .glyphs
        .iter()
        .filter(|glyph| glyph.level.is_rtl() == rtl)
        .find_map(|glyph| {
            let on_right = (glyph.x - left).abs() < 0.5;
            let on_left = (glyph.x + glyph.w - left).abs() < 0.5;
            // A right to left character starts on its right side and ends on its left.
            match (on_right, on_left) {
                (true, _) => Some(if rtl { glyph.end } else { glyph.start }),
                (_, true) => Some(if rtl { glyph.start } else { glyph.end }),
                _ => None,
            }
        })?;
    Some(cosmic_text::Cursor { index, ..cursor })
}

/// Puts the cursor at `cursor`, forgetting the column kept for moving up and down.
fn place<'buffer>(
    editor: &mut impl cosmic_text::Edit<'buffer>,
    font_system: &mut cosmic_text::FontSystem,
    cursor: cosmic_text::Cursor,
) {
    editor.action(
        font_system,
        cosmic_text::Action::Motion(cosmic_text::Motion::Home),
    );
    editor.set_cursor(cursor);
}

/// Performs `motion`, with left and right going the way they point through text of either direction.
fn move_visually<'buffer>(
    editor: &mut impl cosmic_text::Edit<'buffer>,
    font_system: &mut cosmic_text::FontSystem,
    motion: Motion,
) {
    let visual = match motion {
        Motion::Left => Some((false, false)),
        Motion::Right => Some((true, false)),
        Motion::WordLeft => Some((false, true)),
        Motion::WordRight => Some((true, true)),
        _ => None,
    };
    let stepped = visual.and_then(|(rightward, word)| {
        step(buffer_from_editor(editor), editor.cursor(), rightward, word)
    });
    match stepped {
        Some(cursor) => place(editor, font_system, cursor),
        None => editor.action(
            font_system,
            cosmic_text::Action::Motion(to_motion(motion)),
        ),
    }
}

fn visual_lines_offset(line: usize, buffer: &cosmic_text::Buffer) -> i32 {
    let scroll = buffer.scroll();

    let start = scroll.line.min(line);
    let end = scroll.line.max(line);

    let visual_lines_offset: usize = buffer.lines[start..]
        .iter()
        .take(end - start)
        .map(|line| line.layout_opt().map(Vec::len).unwrap_or_default())
        .sum();

    visual_lines_offset as i32 * if scroll.line < line { 1 } else { -1 }
}

fn to_motion(motion: Motion) -> cosmic_text::Motion {
    match motion {
        Motion::Left => cosmic_text::Motion::Left,
        Motion::Right => cosmic_text::Motion::Right,
        Motion::Up => cosmic_text::Motion::Up,
        Motion::Down => cosmic_text::Motion::Down,
        Motion::WordLeft => cosmic_text::Motion::LeftWord,
        Motion::WordRight => cosmic_text::Motion::RightWord,
        Motion::Home => cosmic_text::Motion::Home,
        Motion::End => cosmic_text::Motion::End,
        Motion::PageUp => cosmic_text::Motion::PageUp,
        Motion::PageDown => cosmic_text::Motion::PageDown,
        Motion::DocumentStart => cosmic_text::Motion::BufferStart,
        Motion::DocumentEnd => cosmic_text::Motion::BufferEnd,
    }
}

fn buffer_from_editor<'a, 'b>(
    editor: &'a impl cosmic_text::Edit<'b>,
) -> &'a cosmic_text::Buffer
where
    'b: 'a,
{
    match editor.buffer_ref() {
        cosmic_text::BufferRef::Owned(buffer) => buffer,
        cosmic_text::BufferRef::Borrowed(buffer) => buffer,
        cosmic_text::BufferRef::Arc(buffer) => buffer,
    }
}

fn buffer_mut_from_editor<'a, 'b>(
    editor: &'a mut impl cosmic_text::Edit<'b>,
) -> &'a mut cosmic_text::Buffer
where
    'b: 'a,
{
    match editor.buffer_ref_mut() {
        cosmic_text::BufferRef::Owned(buffer) => buffer,
        cosmic_text::BufferRef::Borrowed(buffer) => buffer,
        cosmic_text::BufferRef::Arc(_buffer) => unreachable!(),
    }
}
