//! M3 components built from iced widgets and this crate's buttons.

use std::time::Duration;

use crate::dir::{column, row};
use crate::{column, row};
use iced::widget::{Space, container, opaque, rule, space, stack, text, text_input, tooltip};
use iced::{Center, Element, Fill, Length, Padding, Theme};

use super::button::{self, Button, Kind, Position, Shape};
use super::font::{self, Type};
use super::icon::{self, Icon};
use super::{Scheme, enter, shape, style};

/// Height of the docked toolbar at desktop density.
pub const TOOLBAR_HEIGHT: f32 = 56.0;
pub const SIDE_SHEET_WIDTH: f32 = 320.0;
/// A resizable side sheet's width: the default, and the narrowest and
/// widest its edge can be dragged to.
pub const SIDE_SHEET_RESIZE: super::resize::Width =
    super::resize::Width::new(SIDE_SHEET_WIDTH, 280.0, 560.0);
const TOOLTIP_DELAY: Duration = Duration::from_millis(500);

/// The docked toolbar along the top of a window, or the floating one
/// when bars float.
pub fn toolbar<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    bar(content, TOOLBAR_HEIGHT, style::chrome)
}

/// A second toolbar under the first, such as the markup bar.
pub fn secondary_toolbar<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    height: f32,
) -> Element<'a, Message> {
    bar(content, height, style::chrome)
}

/// M3 floating toolbar: a pill in the container color at elevation 3.
pub const FLOATING_TOOLBAR_HEIGHT: f32 = 64.0;
/// Floating bars' inset from the window edges, and the gap between them.
pub const FLOATING_MARGIN: f32 = 16.0;
pub const FLOATING_GAP: f32 = 8.0;

fn bar<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    height: f32,
    docked: fn(&Theme) -> container::Style,
) -> Element<'a, Message> {
    if !floating_bars_enabled() {
        return container(content)
            .padding([0, 8])
            .height(height)
            .width(Fill)
            .align_y(Center)
            .style(docked)
            .into();
    }
    container(content)
        .padding([0, 12])
        .height(FLOATING_TOOLBAR_HEIGHT)
        .width(Fill)
        .align_y(Center)
        .style(|theme: &Theme| {
            let scheme = Scheme::of(theme);
            // Only the bar shows the page through it; its buttons stay
            // solid.
            let opacity = 1.0 - floating_transparency();
            let mut shadow = super::elevation::shadow(&scheme, 3);
            shadow.color.a *= opacity;
            container::Style {
                background: Some(
                    iced::Color {
                        a: opacity,
                        ..scheme.chrome
                    }
                    .into(),
                ),
                text_color: Some(scheme.on_surface),
                // A pill at the most, since the radius is at most half the
                // bar's height.
                border: iced::border::rounded(shape::surface()),
                shadow,
                ..container::Style::default()
            }
        })
        .into()
}

static FLOATING_BARS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Makes document windows float their toolbars over the content and hide
/// them while the pointer is outside the window.
pub fn set_floating_bars(floating: bool) {
    FLOATING_BARS.store(floating, std::sync::atomic::Ordering::Relaxed);
}

pub fn floating_bars_enabled() -> bool {
    FLOATING_BARS.load(std::sync::atomic::Ordering::Relaxed)
}

/// How see-through floating bars are, 0 (opaque) to 0.9, from the
/// settings' percent.
static FLOATING_TRANSPARENCY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_floating_transparency(percent: f32) {
    let fraction = (percent / 100.0).clamp(0.0, 0.9);
    FLOATING_TRANSPARENCY.store(fraction.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

fn floating_transparency() -> f32 {
    f32::from_bits(FLOATING_TRANSPARENCY.load(std::sync::atomic::Ordering::Relaxed))
}

/// A window's bars around its content. Docked, the top bar and then the
/// bottom one sit above `content` and push it down. Floating, they are M3
/// floating toolbars over the content, inset from the window edges: the
/// top bar at the top and the bottom bar at the bottom, shown only while
/// `shown` and sliding in from their edge as they appear.
pub fn window_bars<'a, Message: 'a>(
    top: Element<'a, Message>,
    bottom: Option<Element<'a, Message>>,
    content: Element<'a, Message>,
    shown: bool,
) -> Element<'a, Message> {
    // One tree in both modes, the content always the third child of the
    // first layer, so turning floating on or off, or hiding the bars,
    // keeps the content's state, such as the scroll position.
    let space = || -> Element<'a, Message> { iced::widget::space().into() };
    if !floating_bars_enabled() {
        return stack![
            column![top, bottom.unwrap_or_else(space), content],
            column![space(), space(), space()]
        ]
        .into();
    }
    let slide = |bar: Element<'a, Message>, from: f32| -> Element<'a, Message> {
        super::enter::enter(
            // Presses on a bar never reach the content under it.
            container(iced::widget::opaque(bar))
                .padding(FLOATING_MARGIN)
                .width(Fill),
            super::enter::From::Offset(0.0, from),
        )
        .into()
    };
    let (top, bottom) = if shown {
        (
            slide(top, -1.0),
            bottom.map_or_else(space, |bottom| slide(bottom, 1.0)),
        )
    } else {
        (space(), space())
    };
    stack![
        column![space(), space(), content],
        column![top, iced::widget::space::vertical(), bottom]
            .width(Fill)
            .height(Fill)
    ]
    .into()
}

/// Room floating bars take at an edge: the bar and its margins.
pub fn floating_room(bar: bool) -> f32 {
    if bar && floating_bars_enabled() {
        FLOATING_MARGIN + FLOATING_TOOLBAR_HEIGHT + FLOATING_GAP
    } else {
        0.0
    }
}

/// The toolbar button that turns floating, auto-hiding bars on and off.
pub fn floating_bars_toggle<'a, Message: Clone + 'a>(message: Message) -> Element<'a, Message> {
    let floating = floating_bars_enabled();
    toggle_tool(
        if floating {
            Icon::TopPanelOpen
        } else {
            Icon::TopPanelClose
        },
        if floating {
            crate::labels::get().keep_toolbar_shown
        } else {
            crate::labels::get().auto_hide_toolbar
        },
        floating,
        message,
    )
}

/// Leaves room above and below `element` for floating bars, for
/// sidebars and panels the bars must not cover. The room takes the
/// sidebar color, so it reads as part of the sidebar while the bars hide.
pub fn between_bars<'a, Message: 'a>(
    element: Element<'a, Message>,
    top: f32,
    bottom: f32,
) -> Element<'a, Message> {
    if floating_bars_enabled() {
        container(column![
            iced::widget::space().height(top),
            element,
            iced::widget::space().height(bottom)
        ])
        .style(style::chrome)
        .into()
    } else {
        element
    }
}

/// Width of an icon button in a toolbar, the gap between items, and a
/// divider with its padding.
pub const TOOL_WIDTH: f32 = 40.0;
pub const TOOLBAR_GAP: f32 = 8.0;
pub const DIVIDER_WIDTH: f32 = 9.0;

/// Which toolbar slots fit in `available` pixels. Each slot is its width
/// and, for slots that may move into the overflow menu, its place in the
/// order they go, lowest first. Once anything goes, room is kept for the
/// "More" button.
pub fn fitting_slots(available: f32, slots: &[(f32, Option<u8>)]) -> Vec<bool> {
    let mut shown = vec![true; slots.len()];
    let used = |shown: &[bool]| -> f32 {
        slots
            .iter()
            .zip(shown)
            .filter(|(_, shown)| **shown)
            .map(|((width, _), _)| width + TOOLBAR_GAP)
            .sum()
    };
    let mut order: Vec<(u8, usize)> = slots
        .iter()
        .enumerate()
        .filter_map(|(index, (_, order))| order.map(|order| (order, index)))
        .collect();
    order.sort();
    let mut dropped = false;
    for (_, index) in order {
        let more = if dropped {
            TOOL_WIDTH + TOOLBAR_GAP
        } else {
            0.0
        };
        if used(&shown) + more <= available {
            break;
        }
        shown[index] = false;
        dropped = true;
    }
    shown
}

/// The "More" button at the end of a toolbar, with the groups that did not
/// fit in a menu below it.
pub fn overflow<'a, Message: Clone + 'a>(
    hidden: Vec<Element<'a, Message>>,
    open: bool,
    on_toggle: Message,
    on_close: Message,
) -> Element<'a, Message> {
    let anchor = tip(
        button::icon_button(Icon::MoreVert)
            .selected(open)
            .on_press(on_toggle),
        crate::labels::get().more,
    );
    let content = open.then(|| {
        super::popover::surface(
            column(
                hidden
                    .into_iter()
                    .map(|group| container(group).padding([4, 12]).into()),
            )
            .spacing(4),
        )
    });
    super::popover::popover(anchor, content, on_close)
        .close_on_choice()
        .into()
}

/// A standard button group: related buttons with a small gap.
pub fn group<'a, Message: Clone + 'a>(
    buttons: impl IntoIterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    row(buttons).spacing(4).align_y(Center).into()
}

/// A connected button group, where one choice is selected, as M3
/// Expressive uses in place of segmented buttons.
pub fn connected<'a, Message: Clone + 'a>(
    buttons: Vec<Button<'a, Message>>,
) -> Element<'a, Message> {
    connected_with_tips(buttons.into_iter().map(|button| (button, None)).collect())
}

/// A connected button group where each button has its own tooltip.
pub fn connected_with_tips<'a, Message: Clone + 'a>(
    buttons: Vec<(Button<'a, Message>, Option<text::Fragment<'a>>)>,
) -> Element<'a, Message> {
    let count = buttons.len();
    row(buttons
        .into_iter()
        .enumerate()
        .map(|(index, (button, label))| {
            let position = match (index, count) {
                (_, 1) => Position::Alone,
                (0, _) => Position::First,
                (index, count) if index + 1 == count => Position::Last,
                _ => Position::Middle,
            };
            let button = button.position(position);
            match label {
                Some(label) => tip(button, label),
                None => button.into(),
            }
        }))
    .spacing(2)
    .align_y(Center)
    .into()
}

/// A plain tooltip below `content`.
pub fn tip<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    tooltip(
        content,
        container(font::styled(label, Type::BodySmall))
            .padding([4, 8])
            .style(style::tooltip),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .delay(TOOLTIP_DELAY)
    .into()
}

/// A plain tooltip above `content`, for controls over something the
/// tooltip would cover below, such as a bar over a text field.
pub fn tip_above<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    tooltip(
        content,
        container(font::styled(label, Type::BodySmall))
            .padding([4, 8])
            .style(style::tooltip),
        tooltip::Position::Top,
    )
    .gap(4)
    .delay(TOOLTIP_DELAY)
    .into()
}

/// An icon button with a tooltip naming it.
pub fn tool<'a, Message: Clone + 'a>(
    glyph: Icon,
    label: impl text::IntoFragment<'a>,
    message: Option<Message>,
) -> Element<'a, Message> {
    tip(button::icon_button(glyph).on_press_maybe(message), label)
}

/// A toggle icon button with a tooltip.
pub fn toggle_tool<'a, Message: Clone + 'a>(
    glyph: Icon,
    label: impl text::IntoFragment<'a>,
    selected: bool,
    message: Message,
) -> Element<'a, Message> {
    tip(
        button::icon_button(glyph)
            .selected(selected)
            .on_press(message),
        label,
    )
}

/// A vertical divider between toolbar groups.
pub fn toolbar_divider<'a, Message: 'a>() -> Element<'a, Message> {
    container(rule::vertical(1).style(style::divider))
        .height(24)
        .padding([0, 4])
        .into()
}

pub struct Tab<'a, Message> {
    pub label: &'a str,
    /// Shows the icon instead of the label, which becomes a tooltip.
    pub icon: Option<Icon>,
    pub selected: bool,
    pub on_press: Message,
}

/// Primary tabs with an indicator under the selected one.
pub fn tabs<'a, Message: Clone + 'a>(tabs: Vec<Tab<'a, Message>>) -> Element<'a, Message> {
    let tabs = row(tabs.into_iter().map(|tab| {
        let selected = tab.selected;
        let label: Element<'a, Message> = match tab.icon {
            Some(glyph) if selected => icon::filled(glyph, 22).into(),
            Some(glyph) => icon::icon(glyph, 22).into(),
            None => font::styled(tab.label, Type::TitleSmall).into(),
        };
        let indicator = container(space().height(3))
            .width(Fill)
            .padding([0, 12])
            .style(move |theme: &Theme| {
                let scheme = Scheme::of(theme);
                if selected {
                    iced::widget::container::Style {
                        background: Some(scheme.primary.into()),
                        border: iced::border::rounded(iced::border::top(3)),
                        ..Default::default()
                    }
                } else {
                    Default::default()
                }
            });
        let body = button::custom(Kind::Tab, label)
            .shape(Shape::Flat)
            .selected(selected)
            .height(45.0)
            .width(Fill)
            .on_press(tab.on_press);
        let body: Element<'a, Message> = match tab.icon {
            Some(_) => tip(body, tab.label),
            None => body.into(),
        };
        column![body, indicator].width(Fill).into()
    }));
    column![tabs, rule::horizontal(1).style(style::divider)].into()
}

/// A docked side sheet with a title, a close button and content.
pub fn side_sheet<'a, Message: Clone + 'a>(
    title: impl text::IntoFragment<'a>,
    on_close: Message,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    side_sheet_sized(title, on_close, content, SIDE_SHEET_WIDTH)
}

/// A side sheet of the given width, such as the whole window's on a phone.
pub fn side_sheet_sized<'a, Message: Clone + 'a>(
    title: impl text::IntoFragment<'a>,
    on_close: Message,
    content: impl Into<Element<'a, Message>>,
    width: impl Into<Length>,
) -> Element<'a, Message> {
    sheet(title, on_close, None, content.into(), width.into(), None)
}

/// A docked side sheet of `width` whose left edge drags to resize it,
/// for a sheet on the window's right.
pub fn side_sheet_resizable<'a, Message: Clone + 'a>(
    title: impl text::IntoFragment<'a>,
    on_close: Message,
    content: impl Into<Element<'a, Message>>,
    width: f32,
    on_resize: impl Fn(super::resize::Drag) -> Message + 'a,
) -> Element<'a, Message> {
    sheet(
        title,
        on_close,
        None,
        content.into(),
        width.into(),
        Some(Box::new(on_resize)),
    )
}

/// A docked side sheet with `tabs` under its title, which stay in place
/// as the content scrolls.
pub fn side_sheet_tabbed<'a, Message: Clone + 'a>(
    title: impl text::IntoFragment<'a>,
    on_close: Message,
    tabs: impl Into<Element<'a, Message>>,
    content: impl Into<Element<'a, Message>>,
    width: impl Into<Length>,
) -> Element<'a, Message> {
    sheet(
        title,
        on_close,
        Some(tabs.into()),
        content.into(),
        width.into(),
        None,
    )
}

fn sheet<'a, Message: Clone + 'a>(
    title: impl text::IntoFragment<'a>,
    on_close: Message,
    tabs: Option<Element<'a, Message>>,
    content: Element<'a, Message>,
    width: Length,
    on_resize: Option<Box<dyn Fn(super::resize::Drag) -> Message + 'a>>,
) -> Element<'a, Message> {
    let header = row![
        font::styled(title, Type::TitleLarge),
        space::horizontal(),
        tip(
            button::icon_button(Icon::Close).on_press(on_close),
            crate::labels::get().close,
        ),
    ]
    .align_y(Center)
    .padding(super::dir::padding(12.0, 12.0, 8.0, 24.0));
    let sheet = container(
        column![header]
            .push(tabs.map(|tabs| container(tabs).padding([0, 12])))
            .push(
                scroll(container(content).padding(Padding {
                    top: 8.0,
                    right: 24.0,
                    bottom: 24.0,
                    left: 24.0,
                }))
                .height(Fill),
            ),
    )
    .width(width)
    .height(Fill)
    .style(style::chrome);
    match on_resize {
        Some(on_resize) => enter::from_right(super::resize::on_left_edge(sheet, on_resize)),
        None => enter::from_right(sheet),
    }
}

/// A heading for a group of controls in a sheet.
pub fn section<'a, Message: 'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    container(font::styled(label, Type::TitleSmall).style(style::primary_text))
        .padding(Padding {
            top: 12.0,
            bottom: 4.0,
            ..Padding::ZERO
        })
        .into()
}

/// A basic dialog over a scrim, on top of `base`.
pub fn dialog<'a, Message: Clone + 'a>(
    base: impl Into<Element<'a, Message>>,
    glyph: Option<Icon>,
    headline: impl text::IntoFragment<'a>,
    supporting: impl text::IntoFragment<'a>,
    actions: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut body = column![].spacing(16).width(Fill);
    if let Some(glyph) = glyph {
        body = body.push(
            container(icon::icon(glyph, 24).style(|theme: &Theme| text::Style {
                color: Some(Scheme::of(theme).secondary),
            }))
            .center_x(Fill),
        );
    }
    let headline = font::styled(headline, Type::HeadlineSmall);
    body = body.push(if glyph.is_some() {
        Element::from(container(headline.center()).center_x(Fill))
    } else {
        headline.into()
    });
    body = body
        .push(font::aligned(
            font::styled(supporting, Type::BodyMedium).style(style::on_surface_variant),
        ))
        .push(
            container(row(actions).spacing(8))
                .align_right(Fill)
                .padding(Padding {
                    top: 8.0,
                    ..Padding::ZERO
                }),
        );
    // As wide as the dialog frame: its text lines up on the reading
    // side, so it fills the width rather than giving the card one.
    let card = container(body).padding(24).width(Fill).style(style::dialog);
    stack![
        base.into(),
        opaque(
            container(enter::grow(
                container(card).width(Length::Fixed(DIALOG_WIDTH))
            ))
            .center(Fill)
            .style(style::scrim)
        )
    ]
    .into()
}

const DIALOG_WIDTH: f32 = 420.0;

/// A snackbar along the bottom of `base`.
pub fn snackbar<'a, Message: Clone + 'a>(
    base: impl Into<Element<'a, Message>>,
    message: &'a str,
    on_dismiss: Message,
) -> Element<'a, Message> {
    snackbar_above_bar(base, message, on_dismiss, false)
}

/// A snackbar along the bottom of `base`, above the bottom bar when it
/// floats over the content (`bottom_bar`), as the markup bar does.
pub fn snackbar_above_bar<'a, Message: Clone + 'a>(
    base: impl Into<Element<'a, Message>>,
    message: &'a str,
    on_dismiss: Message,
    bottom_bar: bool,
) -> Element<'a, Message> {
    // The bar's room ends a gap above it, the space floating bars keep
    // between them.
    let bottom = match floating_room(bottom_bar) {
        0.0 => 16.0,
        room => room,
    };
    let bar = container(
        row![
            font::aligned(font::styled(message, Type::BodyMedium)),
            button::icon_button(Icon::Close)
                .size(button::Size::ExtraSmall)
                .kind(Kind::Standard)
                .on_press(on_dismiss),
        ]
        .spacing(8)
        .align_y(Center),
    )
    .padding(super::dir::padding(6.0, 8.0, 6.0, 16.0))
    .max_width(600)
    .style(style::snackbar);
    stack![
        base.into(),
        container(enter::from_below(bar))
            .align_bottom(Fill)
            .center_x(Fill)
            .padding(iced::Padding {
                top: 16.0,
                right: 16.0,
                bottom,
                left: 16.0,
            })
    ]
    .into()
}

/// Which surface a field sits on, for the notch behind its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backdrop {
    Surface,
    ContainerLow,
    ContainerHigh,
}

impl Backdrop {
    pub fn color(self, scheme: &Scheme) -> iced::Color {
        match self {
            Backdrop::Surface => scheme.surface,
            // Side panels and dialogs, which are in the chrome color.
            Backdrop::ContainerLow | Backdrop::ContainerHigh => scheme.chrome,
        }
    }
}

/// The room a [`text_field`] keeps above its box for its raised label.
pub const FIELD_LABEL_ROOM: f32 = 8.0;

/// `content` beside a [`text_field`] in a row centred across, such as the
/// field's button: with the room above it the field keeps for its label,
/// it centres on the field's box rather than a little above it.
pub fn beside_field<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    container(content)
        .padding(Padding {
            top: FIELD_LABEL_ROOM,
            ..Padding::ZERO
        })
        .into()
}

/// An outlined text field whose label stands in for the placeholder, and
/// moves into the outline once the field has the keyboard focus or text.
pub fn text_field<'a, Message: Clone + 'a>(
    label: impl text::IntoFragment<'a>,
    value: &'a str,
    backdrop: Backdrop,
    configure: impl FnOnce(text_input::TextInput<'a, Message>) -> text_input::TextInput<'a, Message>,
) -> Element<'a, Message> {
    let label = label.into_fragment();
    let input = configure(text_input("", value))
        .align_x(super::dir::input_align(value))
        .padding([12, 16])
        .size(Type::BodyLarge.size())
        .font(Type::BodyLarge.font(false))
        .style(style::outlined_field);
    // Over the outline at the field's start, on a patch of the backdrop
    // that cuts the outline.
    let raised = |color: fn(&Theme) -> text::Style| {
        container(
            container(font::styled(label.clone(), Type::BodySmall).style(color))
                .padding([0, 4])
                .style(move |theme: &Theme| iced::widget::container::Style {
                    background: Some(backdrop.color(&Scheme::of(theme)).into()),
                    ..Default::default()
                }),
        )
        .padding(super::dir::padding(0.0, 12.0, 0.0, 12.0))
        .width(Fill)
        .align_x(super::dir::horizontal_start())
    };
    // Where the placeholder would be: the field's padding, below the room
    // left for the raised label.
    let resting =
        container(font::styled(label.clone(), Type::BodyLarge).style(style::on_surface_variant))
            .padding(super::dir::padding(
                FIELD_LABEL_ROOM + 12.0,
                16.0,
                0.0,
                16.0,
            ))
            .width(Fill)
            .align_x(super::dir::horizontal_start());
    super::field::labelled(
        container(input).padding(Padding {
            top: FIELD_LABEL_ROOM,
            ..Padding::ZERO
        }),
        raised(style::on_surface_variant),
        raised(style::primary_text),
        resting,
        value.is_empty(),
    )
    .into()
}

/// A compact search bar for toolbars: a pill with a search icon, the
/// field, and trailing content such as a match count.
pub fn search_bar<'a, Message: Clone + 'a>(
    input: text_input::TextInput<'a, Message>,
    trailing: Vec<Element<'a, Message>>,
    width: impl Into<Length>,
) -> Element<'a, Message> {
    let glyph = icon::icon(Icon::Search, 20).style(style::on_surface_variant);
    pill_field(glyph.into(), 12.0, input, trailing, width)
}

/// A prompt in a search bar's pill, with `action`, an extra-small icon
/// button such as Send, where the search icon is; its glyph lines up
/// with that icon.
pub fn prompt_bar<'a, Message: Clone + 'a>(
    action: impl Into<Element<'a, Message>>,
    input: text_input::TextInput<'a, Message>,
    width: impl Into<Length>,
) -> Element<'a, Message> {
    pill_field(action.into(), 6.0, input, Vec::new(), width)
}

/// A field in a pill: `leading`, `start` from the pill's start, then
/// the field and `trailing`.
fn pill_field<'a, Message: Clone + 'a>(
    leading: Element<'a, Message>,
    start: f32,
    input: text_input::TextInput<'a, Message>,
    trailing: Vec<Element<'a, Message>>,
    width: impl Into<Length>,
) -> Element<'a, Message> {
    // A text input reads in the interface's direction even inside a bar:
    // the icon at its start, the placeholder on the interface's side.
    let _reading = super::dir::reading();
    let input = input
        .style(style::bare_field)
        .padding([0, 4])
        .size(Type::BodyLarge.size())
        .font(Type::BodyLarge.font(false))
        .placeholder_align(super::dir::horizontal_start());
    // With nothing after the field, its end has the room its start does,
    // as text typed in the other direction starts at that end.
    let end = if trailing.is_empty() { 12.0 } else { 4.0 };
    let mut content = crate::line![leading, input]
        .spacing(4)
        .align_y(Center)
        .padding(super::dir::padding(0.0, end, 0.0, start));
    for element in trailing {
        content = content.push(element);
    }
    container(content)
        .height(40)
        .width(width)
        .align_y(Center)
        .style(|theme: &Theme| {
            let scheme = Scheme::of(theme);
            iced::widget::container::Style {
                background: Some(scheme.surface_container_highest.into()),
                border: iced::border::rounded(shape::FULL),
                text_color: Some(scheme.on_surface),
                ..Default::default()
            }
        })
        .into()
}

/// The width of a [`swatch`].
pub const SWATCH_WIDTH: f32 = 32.0;

/// A round color button, as in a color menu: `color`, ringed when
/// selected; without a color, a cross for none.
pub fn swatch<'a, Message: Clone + 'a>(
    color: Option<iced::Color>,
    selected: bool,
    message: Message,
) -> Element<'a, Message> {
    let dot = container(Space::new().width(20).height(20)).style(move |theme: &Theme| {
        let scheme = Scheme::of(theme);
        iced::widget::container::Style {
            background: color.map(iced::Background::Color),
            border: iced::Border {
                color: if selected {
                    scheme.primary
                } else {
                    scheme.outline_variant
                },
                width: if selected { 3.0 } else { 1.0 },
                radius: shape::FULL.into(),
            },
            ..Default::default()
        }
    });
    let content: Element<'a, Message> = match color {
        Some(_) => dot.into(),
        None => stack![dot, container(icon::icon(Icon::Close, 16)).center(20)].into(),
    };
    button::custom(Kind::Standard, content)
        .size(button::Size::ExtraSmall)
        .unpadded()
        .width(SWATCH_WIDTH)
        .on_press(message)
        .into()
}

/// A navigation style list row: a pill that fills when selected.
pub fn list_row<'a, Message: Clone + 'a>(
    leading: Option<Icon>,
    label: impl text::IntoFragment<'a>,
    indent: f32,
    selected: bool,
    on_press: Option<Message>,
) -> Button<'a, Message> {
    list_row_badged(leading, label, None, indent, selected, on_press)
}

/// A [`list_row`] with `badge`, a small icon in the accent color right
/// after its label, marking what kind of item it is.
pub(crate) fn list_row_badged<'a, Message: Clone + 'a>(
    leading: Option<Icon>,
    label: impl text::IntoFragment<'a>,
    badge: Option<Icon>,
    indent: f32,
    selected: bool,
    on_press: Option<Message>,
) -> Button<'a, Message> {
    let label = label.into_fragment();
    let children = list_row_children(leading, label, badge, indent);
    list_row_button(super::dir::row(children), selected, on_press)
}

/// A [`list_row`] for text from a document, such as an outline entry or a
/// bookmark: laid out in the text's own direction, whatever the
/// interface's, so a long title keeps its beginning in view.
pub fn content_list_row<'a, Message: Clone + 'a>(
    leading: Option<Icon>,
    label: impl text::IntoFragment<'a>,
    indent: f32,
    selected: bool,
    on_press: Option<Message>,
) -> Button<'a, Message> {
    let label = label.into_fragment();
    let right_to_left = super::dir::text_is_rtl(&label);
    let mut children = list_row_children(leading, label, None, indent);
    if right_to_left {
        children.reverse();
    }
    list_row_button(
        iced::widget::Row::with_children(children),
        selected,
        on_press,
    )
}

/// A list row's parts in reading order: indent, icon, label, badge, then a
/// space that keeps them at the start.
fn list_row_children<'a, Message: 'a>(
    leading: Option<Icon>,
    label: text::Fragment<'a>,
    badge: Option<Icon>,
    indent: f32,
) -> Vec<Element<'a, Message>> {
    let mut children = Vec::new();
    if indent > 0.0 {
        children.push(Space::new().width(indent).into());
    }
    if let Some(glyph) = leading {
        children.push(icon::icon(glyph, 20).into());
    }
    // The row's order places the label; iced's right alignment would move
    // it out of view.
    children.push(
        font::styled(label, Type::LabelLarge)
            .wrapping(text::Wrapping::None)
            .into(),
    );
    if let Some(glyph) = badge {
        children.push(
            icon::icon(glyph, BADGE_SIZE)
                .style(super::style::primary_text)
                .into(),
        );
    }
    children.push(Space::new().width(Fill).into());
    children
}

/// The size of a list row's badge.
pub(crate) const BADGE_SIZE: u32 = 18;

fn list_row_button<'a, Message: Clone + 'a>(
    row: iced::widget::Row<'a, Message>,
    selected: bool,
    on_press: Option<Message>,
) -> Button<'a, Message> {
    button::custom(Kind::Row, row.spacing(12).align_y(Center).width(Fill))
        .selected(selected)
        .height(40.0)
        .width(Fill)
        .on_press_maybe(on_press)
}

/// A vertical scrollable with a thin M3 style scrollbar.
pub fn scroll<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> iced::widget::Scrollable<'a, Message> {
    iced::widget::scrollable(content)
        .direction(iced::widget::scrollable::Direction::Vertical(
            thin_scrollbar(),
        ))
        .style(style::scrollbar)
}

pub fn thin_scrollbar() -> iced::widget::scrollable::Scrollbar {
    iced::widget::scrollable::Scrollbar::default()
        .width(6)
        .scroller_width(6)
        .margin(2)
}

/// A centred message with an icon, for empty and error states.
pub fn empty_state<'a, Message: 'a>(
    glyph: Icon,
    headline: impl text::IntoFragment<'a>,
    supporting: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    container(
        column![
            icon::icon(glyph, 48).style(style::on_surface_variant),
            font::styled(headline, Type::TitleLarge),
            font::styled(supporting, Type::BodyMedium)
                .style(style::on_surface_variant)
                .center(),
        ]
        .spacing(12)
        .align_x(Center)
        .max_width(420),
    )
    .center(Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_go_in_order_and_leave_room_for_more() {
        let slots = [
            (100.0, None),
            (100.0, Some(1)),
            (100.0, Some(0)),
            (100.0, None),
        ];
        assert_eq!(fitting_slots(1000.0, &slots), [true, true, true, true]);
        // 4 x 108 = 432 does not fit in 400; slot 2 goes, and the rest plus
        // "More" (48) take 372.
        assert_eq!(fitting_slots(400.0, &slots), [true, true, false, true]);
        assert_eq!(fitting_slots(300.0, &slots), [true, false, false, true]);
    }

    /// Content that zooms with Ctrl and the wheel, as a document view
    /// does: it takes the wheel only with Ctrl held, and leaves it to the
    /// scrollable otherwise.
    #[derive(Default)]
    struct Zoomable {
        ctrl: std::cell::Cell<bool>,
    }

    impl iced::advanced::Widget<&'static str, Theme, iced::Renderer> for Zoomable {
        fn size(&self) -> iced::Size<Length> {
            iced::Size::new(Length::Fixed(300.0), Length::Fixed(3000.0))
        }

        fn layout(
            &mut self,
            _tree: &mut iced::advanced::widget::Tree,
            _renderer: &iced::Renderer,
            limits: &iced::advanced::layout::Limits,
        ) -> iced::advanced::layout::Node {
            iced::advanced::layout::Node::new(limits.resolve(
                Length::Fixed(300.0),
                Length::Fixed(3000.0),
                iced::Size::new(300.0, 3000.0),
            ))
        }

        fn draw(
            &self,
            _tree: &iced::advanced::widget::Tree,
            _renderer: &mut iced::Renderer,
            _theme: &Theme,
            _style: &iced::advanced::renderer::Style,
            _layout: iced::advanced::Layout<'_>,
            _cursor: iced::mouse::Cursor,
            _viewport: &iced::Rectangle,
        ) {
        }

        fn update(
            &mut self,
            _tree: &mut iced::advanced::widget::Tree,
            event: &iced::Event,
            _layout: iced::advanced::Layout<'_>,
            _cursor: iced::mouse::Cursor,
            _renderer: &iced::Renderer,
            _clipboard: &mut dyn iced::advanced::Clipboard,
            shell: &mut iced::advanced::Shell<'_, &'static str>,
            _viewport: &iced::Rectangle,
        ) {
            match event {
                iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) => {
                    self.ctrl.set(modifiers.command());
                }
                iced::Event::Mouse(iced::mouse::Event::WheelScrolled { .. }) if self.ctrl.get() => {
                    shell.publish("zoom");
                    shell.capture_event();
                }
                _ => {}
            }
        }
    }

    /// A scrollable just scrolled keeps the wheel from its content for a
    /// moment; a modifier pressed in between hands it back, so Ctrl and
    /// the wheel reach a view that zooms with them.
    #[test]
    fn a_modifier_hands_the_wheel_back_to_the_content() {
        use iced::mouse::{self, ScrollDelta};
        use iced::{Event, Size, keyboard};
        let scroll = iced::widget::scrollable(Element::new(Zoomable::default())).height(200);
        let mut simulator = iced_test::Simulator::with_size(
            iced::Settings::default(),
            Size::new(300.0, 200.0),
            scroll,
        );
        simulator.point_at(iced::Point::new(150.0, 100.0));
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Lines { x: 0.0, y: -1.0 },
        });
        // A plain notch scrolls, starting the scrollable's transaction.
        let _ = simulator.simulate([wheel.clone()]);
        // Ctrl pressed, then the wheel: the content zooms.
        let _ = simulator.simulate([
            Event::Keyboard(keyboard::Event::ModifiersChanged(keyboard::Modifiers::CTRL)),
            wheel,
        ]);
        assert_eq!(simulator.into_messages().collect::<Vec<_>>(), ["zoom"]);
    }
}
