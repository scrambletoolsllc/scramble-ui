//! A drag handle for resizing a panel: upright on a side panel's edge, or
//! lying along a bottom panel's, shown as an M3 drag handle while hovered
//! or dragged. Also two panes split by a line that a drag moves.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, overlay};
use iced::mouse::{self, Cursor};
use iced::{Background, Element, Event, Length, Point, Rectangle, Size, Theme, Vector, border};

use super::{Scheme, shape};

/// Width of the grab area, or its height when it lies along an edge.
pub const HANDLE_WIDTH: f32 = 8.0;
const PILL: Size = Size::new(4.0, 48.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    Started,
    /// Distance from where the drag started, positive rightwards, or
    /// downwards for a handle that resizes a height.
    Moved(f32),
    Ended,
}

/// What a handle resizes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Axis {
    /// A side panel's width: the handle stands along its edge.
    #[default]
    Width,
    /// A bottom or top panel's height: the handle lies along its edge.
    Height,
}

pub struct Handle<'a, Message> {
    on_drag: Box<dyn Fn(Drag) -> Message + 'a>,
    axis: Axis,
}

pub fn handle<'a, Message>(on_drag: impl Fn(Drag) -> Message + 'a) -> Handle<'a, Message> {
    Handle {
        on_drag: Box::new(on_drag),
        axis: Axis::Width,
    }
}

impl<Message> Handle<'_, Message> {
    /// Resizes a panel's height instead, lying along its top or bottom.
    pub fn height(mut self) -> Self {
        self.axis = Axis::Height;
        self
    }

    /// The handle's width and height.
    fn length(&self) -> Size<Length> {
        match self.axis {
            Axis::Width => Size::new(Length::Fixed(HANDLE_WIDTH), Length::Fill),
            Axis::Height => Size::new(Length::Fill, Length::Fixed(HANDLE_WIDTH)),
        }
    }

    /// Where along the axis the cursor is.
    fn along(&self, position: iced::Point) -> f32 {
        match self.axis {
            Axis::Width => position.x,
            Axis::Height => position.y,
        }
    }
}

#[derive(Default)]
struct State {
    /// Cursor x where the drag started, or y for a height.
    origin: Option<f32>,
    hovered: bool,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Handle<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        self.length()
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let length = self.length();
        layout::Node::new(limits.resolve(length.width, length.height, Size::ZERO))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let hovered = cursor.is_over(layout.bounds());
        if hovered != state.hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if hovered => {
                if let Some(position) = cursor.position() {
                    state.origin = Some(self.along(position));
                    shell.publish((self.on_drag)(Drag::Started));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(origin) = state.origin {
                    let moved = self.along(*position) - origin;
                    shell.publish((self.on_drag)(Drag::Moved(moved)));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.origin.take().is_some() =>
            {
                shell.publish((self.on_drag)(Drag::Ended));
                shell.capture_event();
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state = tree.state.downcast_ref::<State>();
        let dragging = state.origin.is_some();
        if !state.hovered && !dragging {
            return;
        }
        let scheme = Scheme::of(theme);
        let bounds = layout.bounds();
        let color = if dragging {
            scheme.on_surface
        } else {
            scheme.outline
        };
        let pill = match self.axis {
            Axis::Width => PILL,
            Axis::Height => Size::new(PILL.height, PILL.width),
        };
        renderer.fill_quad(
            Quad {
                bounds: Rectangle::new(
                    iced::Point::new(
                        bounds.center_x() - pill.width / 2.0,
                        bounds.center_y() - pill.height / 2.0,
                    ),
                    pill,
                ),
                border: border::rounded(shape::FULL),
                ..Quad::default()
            },
            Background::Color(color),
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if state.origin.is_some() || cursor.is_over(layout.bounds()) {
            match self.axis {
                Axis::Width => mouse::Interaction::ResizingHorizontally,
                Axis::Height => mouse::Interaction::ResizingVertically,
            }
        } else {
            mouse::Interaction::default()
        }
    }
}

impl<'a, Message: 'a> From<Handle<'a, Message>> for Element<'a, Message> {
    fn from(handle: Handle<'a, Message>) -> Self {
        Element::new(handle)
    }
}

/// `panel` with a handle over its left edge, for a panel on the window's
/// right: the handle lies on the panel's own margin, so no gap opens
/// between the panel and what is beside it.
pub fn on_left_edge<'a, Message: 'a>(
    panel: impl Into<Element<'a, Message>>,
    on_drag: impl Fn(Drag) -> Message + 'a,
) -> Element<'a, Message> {
    iced::widget::stack![panel.into(), handle(on_drag)].into()
}

/// The narrowest a pane of a split `width` wide may be: a quarter of it, at least 200 pixels, and at most half.
pub fn narrowest(width: f32) -> f32 {
    (width * 0.25).max(200.0).min(width / 2.0)
}

/// Width of the line between the panes of a split.
const LINE: f32 = 1.0;

/// The first pane's width out of a split `width`, for `share` of the room, within both panes' limits.
fn first_width(width: f32, share: f32) -> f32 {
    let room = (width - LINE).max(0.0);
    let least = narrowest(room);
    (room * share).clamp(least, room - least)
}

/// Two panes side by side, the first taking `share` of the room, with a line between them that a drag moves.
pub struct Split<'a, Message> {
    panes: [Element<'a, Message>; 2],
    share: f32,
    on_move: Box<dyn Fn(f32) -> Message + 'a>,
    on_release: Option<Box<dyn Fn() -> Message + 'a>>,
}

/// `first` and `second` side by side; a drag of the line between them asks `on_move` for the first's new share.
pub fn split<'a, Message>(
    first: impl Into<Element<'a, Message>>,
    second: impl Into<Element<'a, Message>>,
    share: f32,
    on_move: impl Fn(f32) -> Message + 'a,
) -> Split<'a, Message> {
    Split {
        panes: [first.into(), second.into()],
        share,
        on_move: Box::new(on_move),
        on_release: None,
    }
}

#[derive(Default)]
struct SplitState {
    /// How far right of the line the press that is dragging it was.
    grip: Option<f32>,
    hovered: bool,
}

impl<'a, Message> Split<'a, Message> {
    /// Asks `on_release` for a message as a drag of the line ends, such as to keep where it was left.
    pub fn on_release(mut self, on_release: impl Fn() -> Message + 'a) -> Self {
        self.on_release = Some(Box::new(on_release));
        self
    }

    /// Where the line is, and the wider area that grabs it.
    fn line(layout: Layout<'_>) -> (Rectangle, Rectangle) {
        let bounds = layout.bounds();
        let first = layout
            .children()
            .next()
            .map_or(0.0, |pane| pane.bounds().width);
        let line = Rectangle {
            x: bounds.x + first,
            width: LINE,
            ..bounds
        };
        let grab = Rectangle {
            x: line.center_x() - HANDLE_WIDTH / 2.0,
            width: HANDLE_WIDTH,
            ..bounds
        };
        (line, grab)
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Split<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SplitState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SplitState::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.panes.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.panes);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let first = first_width(size.width, self.share);
        let widths = [first, (size.width - first - LINE).max(0.0)];
        let [left, right] = &mut self.panes;
        let mut nodes = [left, right]
            .into_iter()
            .zip(&mut tree.children)
            .zip(widths)
            .map(|((pane, tree), width)| {
                let limits = layout::Limits::new(Size::ZERO, Size::new(width, size.height));
                pane.as_widget_mut().layout(tree, renderer, &limits)
            })
            .collect::<Vec<_>>();
        if let Some(second) = nodes.get_mut(1) {
            second.move_to_mut(Point::new(first + LINE, 0.0));
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((pane, state), layout) in self
                .panes
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                pane.as_widget_mut()
                    .operate(state, layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let (line, grab) = Self::line(layout);
        let state = tree.state.downcast_mut::<SplitState>();
        let hovered = cursor.is_over(grab);
        if hovered != state.hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if hovered => {
                if let Some(position) = cursor.position() {
                    state.grip = Some(position.x - line.x);
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(grip) = state.grip {
                    let bounds = layout.bounds();
                    let room = (bounds.width - LINE).max(1.0);
                    let least = narrowest(room);
                    let first = (position.x - grip - bounds.x).clamp(least, room - least);
                    shell.publish((self.on_move)(first / room));
                    shell.capture_event();
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.grip.take().is_some() =>
            {
                if let Some(on_release) = &self.on_release {
                    shell.publish(on_release());
                }
                shell.capture_event();
                shell.request_redraw();
                return;
            }
            _ => {}
        }
        for ((pane, state), layout) in self
            .panes
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            pane.as_widget_mut().update(
                state, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<SplitState>();
        if state.grip.is_some() || cursor.is_over(Self::line(layout).1) {
            return mouse::Interaction::ResizingHorizontally;
        }
        self.panes
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((pane, state), layout)| {
                pane.as_widget()
                    .mouse_interaction(state, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        for ((pane, state), layout) in self.panes.iter().zip(&tree.children).zip(layout.children())
        {
            pane.as_widget()
                .draw(state, renderer, theme, style, layout, cursor, viewport);
        }
        let state = tree.state.downcast_ref::<SplitState>();
        let scheme = Scheme::of(theme);
        let (line, _) = Self::line(layout);
        renderer.fill_quad(
            Quad {
                bounds: line,
                snap: true,
                ..Quad::default()
            },
            Background::Color(scheme.outline_variant),
        );
        if state.hovered || state.grip.is_some() {
            let color = if state.grip.is_some() {
                scheme.on_surface
            } else {
                scheme.outline
            };
            renderer.fill_quad(
                Quad {
                    bounds: Rectangle::new(
                        Point::new(
                            line.center_x() - PILL.width / 2.0,
                            line.center_y() - PILL.height / 2.0,
                        ),
                        PILL,
                    ),
                    border: border::rounded(shape::FULL),
                    ..Quad::default()
                },
                Background::Color(color),
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.panes,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Split<'a, Message>> for Element<'a, Message> {
    fn from(split: Split<'a, Message>) -> Self {
        Element::new(split)
    }
}

/// A panel width, or height, being resized between `min` and `max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Width {
    pub value: f32,
    min: f32,
    max: f32,
    /// Width when the current drag started.
    start: Option<f32>,
}

impl Width {
    pub const fn new(value: f32, min: f32, max: f32) -> Self {
        Self {
            value,
            min,
            max,
            start: None,
        }
    }

    /// Applies a drag of the handle on the panel's right edge, as for a
    /// panel on the window's left.
    pub fn drag(&mut self, drag: Drag) {
        match drag {
            Drag::Started => self.start = Some(self.value),
            Drag::Moved(offset) => {
                if let Some(start) = self.start {
                    self.value = (start + offset).clamp(self.min, self.max);
                }
            }
            Drag::Ended => self.start = None,
        }
    }

    /// Applies a drag of the handle on the panel's left edge, as for a
    /// panel on the window's right, which widens as it moves left.
    pub fn drag_left_edge(&mut self, drag: Drag) {
        self.drag(match drag {
            Drag::Moved(offset) => Drag::Moved(-offset),
            drag => drag,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drags_within_limits() {
        let mut width = Width::new(264.0, 200.0, 480.0);
        width.drag(Drag::Started);
        width.drag(Drag::Moved(40.0));
        assert_eq!(width.value, 304.0);
        width.drag(Drag::Moved(-500.0));
        assert_eq!(width.value, 200.0);
        // Coming back from past the limit follows the cursor again.
        width.drag(Drag::Moved(10.0));
        assert_eq!(width.value, 274.0);
        width.drag(Drag::Moved(900.0));
        assert_eq!(width.value, 480.0);
        width.drag(Drag::Ended);
        width.drag(Drag::Moved(-100.0));
        assert_eq!(width.value, 480.0, "moves outside a drag are ignored");
    }

    #[test]
    fn a_left_edge_widens_leftwards() {
        let mut width = Width::new(320.0, 280.0, 560.0);
        width.drag_left_edge(Drag::Started);
        width.drag_left_edge(Drag::Moved(-60.0));
        assert_eq!(width.value, 380.0);
        width.drag_left_edge(Drag::Moved(100.0));
        assert_eq!(width.value, 280.0);
        width.drag_left_edge(Drag::Moved(-900.0));
        assert_eq!(width.value, 560.0);
        width.drag_left_edge(Drag::Ended);
    }

    #[test]
    fn split_panes_keep_their_least() {
        assert_eq!(narrowest(1200.0), 300.0);
        assert_eq!(narrowest(600.0), 200.0);
        assert_eq!(narrowest(300.0), 150.0);
        assert_eq!(first_width(1201.0, 0.5), 600.0);
        assert_eq!(first_width(1201.0, 0.1), 300.0);
        assert_eq!(first_width(1201.0, 0.95), 900.0);
        assert_eq!(first_width(301.0, 0.9), 150.0);
    }

    #[test]
    fn a_split_moves_with_its_line() {
        use iced::widget::container;
        let split: Element<'_, f32> = split(
            container("").width(Length::Fill),
            container("").width(Length::Fill),
            0.5,
            |share| share,
        )
        .on_release(|| -1.0)
        .into();
        let mut simulator = iced_test::Simulator::with_size(
            iced::Settings::default(),
            Size::new(801.0, 300.0),
            split,
        );
        // The line stands at x 400; a press 2 pixels right of it holds it there.
        simulator.point_at(Point::new(402.0, 150.0));
        let _ = simulator.simulate([
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(502.0, 40.0),
            }),
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(10.0, 40.0),
            }),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(600.0, 40.0),
            }),
        ]);
        let shares: Vec<f32> = simulator.into_messages().collect();
        // Letting go says so once; moves after it are the pointer's own.
        assert_eq!(shares, [500.0 / 800.0, 200.0 / 800.0, -1.0]);
    }

    /// The drags a handle sends as the cursor presses at `from`, moves to
    /// each of `path` and lets go, in a window with the handle lying
    /// across its middle or standing at its left.
    fn drags(axis: Axis, from: iced::Point, path: &[iced::Point]) -> Vec<Drag> {
        use iced::widget::{column, container};
        let handle = match axis {
            Axis::Width => handle(|drag| drag),
            Axis::Height => handle(|drag| drag).height(),
        };
        let content: Element<'_, Drag> = match axis {
            Axis::Width => iced::widget::row![handle, container("").width(Length::Fill)].into(),
            Axis::Height => column![
                container("").height(96.0),
                handle,
                container("").height(Length::Fill),
            ]
            .into(),
        };
        let mut simulator = iced_test::Simulator::with_size(
            iced::Settings::default(),
            Size::new(400.0, 300.0),
            content,
        );
        simulator.point_at(from);
        let mut events = vec![Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))];
        events.extend(
            path.iter()
                .map(|&position| Event::Mouse(mouse::Event::CursorMoved { position })),
        );
        events.push(Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        )));
        let _ = simulator.simulate(events);
        simulator.into_messages().collect()
    }

    #[test]
    fn a_handle_measures_along_what_it_resizes() {
        use iced::Point;
        // Lying across at y 96 to 104: only the cursor's height counts.
        let height = drags(
            Axis::Height,
            Point::new(200.0, 100.0),
            &[Point::new(260.0, 70.0), Point::new(20.0, 130.0)],
        );
        assert_eq!(
            height,
            [
                Drag::Started,
                Drag::Moved(-30.0),
                Drag::Moved(30.0),
                Drag::Ended
            ]
        );
        // Standing at x 0 to 8: only its width counts.
        let width = drags(
            Axis::Width,
            Point::new(4.0, 150.0),
            &[Point::new(44.0, 10.0)],
        );
        assert_eq!(width, [Drag::Started, Drag::Moved(40.0), Drag::Ended]);
        // A press beside the handle starts nothing.
        let beside = drags(
            Axis::Height,
            Point::new(200.0, 140.0),
            &[Point::new(200.0, 40.0)],
        );
        assert!(beside.is_empty(), "{beside:?}");
    }
}
