# Vendored dependencies

## iced_graphics 0.14.0 and iced_widget 0.14.2

Copied from crates.io. Cargo applies `[patch.crates-io]` only in the top
level workspace, so this crate's `Cargo.toml` and every app using it carry
the same patch section pointing here. License: MIT (see each crate's `LICENSE`).

**Why:** iced's text input and pick list assume left to right text. In
right to left text the cursor was drawn at the wrong character, a
selection was not drawn at all, the arrow keys moved the cursor against
the way they point, and a click or drag started left of the text began
at its start instead of its end. Pick lists kept their text on the left
in right to left interfaces. Right to left text drawn right aligned or
centred in unbounded width, as a canvas draws it, put its glyphs at
infinity, which overflowed the glyph cache. And a tooltip on a drop-down
covered the drop-down's open menu. A scrollable just scrolled kept the
wheel to itself for up to a second and a half, so Ctrl and the wheel
over a zoomable view scrolled instead of zooming. A text editor drew its
selection only while focused, so a match selected from a search field
did not show. Its caret, selection and clicks also went as if every
line ran left to right: in a right to left line the caret showed away
from the text, and a click beside a word in the other direction landed
on that word's far side. iced's Markdown parser kept no record of where
its text came from in the Markdown, so an app could not edit a document
where it is drawn. It also gave an empty table cell or list item nothing
to type into, took the text before a picture in a paragraph as the
picture's description, so it did not show, and drew tables with no
border or header row tint.

**Changes:**

- `iced_graphics/src/text.rs`: `align` keeps the relayout right to left
  text needs when it clears a single line's alignment, so the line is
  laid out in its own width rather than the unbounded one, where
  cosmic-text starts right to left lines at the right edge. Italic text
  in a family with no italic or oblique face, such as the bundled Roboto
  Flex, has its upright glyphs slanted, where it showed upright before.

- `iced_graphics/src/text/paragraph.rs`: `grapheme_position` finds the
  grapheme's glyph by its byte offset (glyphs are in visual order) and
  measures a right to left glyph from its right edge; past the end of the
  text it uses the logically last glyph.
- `iced_graphics/src/text/editor.rs`: the text editor's caret is placed
  by the glyphs' own positions, on the side of a change in direction it
  leans to, and a selection is drawn over the selected characters where
  they show. A click goes to the nearer side of the character under the
  pointer. A drag selects what it goes over; where the text changes
  direction it also takes in the rest of the stretch it started in, so
  the selection shows as one block. Left and Right, alone or a word at a
  time, move the way they point through text of either direction and go
  on in reading order past a line's edge; with a selection, Left on a
  right to left line goes to its end. A letter typed beside a word in
  the other direction goes where the caret shows. A selection that goes
  on past a line's end reaches the edge that line ends at, and an empty
  line in it is highlighted across, so a selection over several lines
  shows as one block.
- `iced_widget/src/text_input.rs`: a selection is drawn from its leftmost
  to its rightmost edge, since in right to left text its logical start is
  on the right; in text that starts right to left, Left and Right are
  swapped so the cursor moves the way the arrow points; a press left of
  such text puts the cursor at its end, which is on the left; and the
  cursor of an empty field goes by the value, not the placeholder, so in
  a right aligned field it sits at the right edge.
- `iced_widget/src/text_input.rs` also takes a `placeholder_align`, so
  a search box's placeholder can sit on the interface's side while an
  empty field's cursor follows the language typed in.
- `iced_widget/src/pick_list.rs` and `src/overlay/menu.rs`: a
  `right_to_left` option puts a pick list's text and its menu's options
  on the right and the handle on the left. The text is measured and
  drawn from its left edge, since right aligned text laid out wider than
  itself is misplaced.
- `iced_widget/src/tooltip.rs`: a tooltip is not shown while its content
  shows an overlay of its own, so a tooltip on a drop-down no longer
  covers the drop-down's open menu; and operations reach a shown
  tooltip's content, so tests can find its text.

- `iced_widget/src/scrollable.rs`: a change of modifier keys ends the
  scroll transaction, in which a scrollable just scrolled keeps wheel
  events from its content, so Ctrl and the wheel reach a view that zooms
  with them.

- `iced_widget/src/text_editor.rs`: a text editor draws its selection
  whether or not it is focused; the caret still shows only while it is.

- `iced_widget/src/markdown.rs`: each piece of parsed text keeps the
  bytes of the Markdown it came from, and each line of a code block
  keeps its own when the code is written as it shows. `Text::sources`
  lists the pieces with their styles and links, `Text::range` gives the
  bytes a paragraph covers, and `Row::cells` gives a table row's cells,
  so prev can map a caret in the drawn text to the Markdown and back.
  An empty cell or list item gets an empty paragraph where its text
  would go. Text before a picture in a paragraph or heading shows above
  it, and text after it starts a new paragraph. Link text is underlined
  as well as colored.
- `iced_widget/src/table.rs`: a table's `Style` can give its header row
  a background and the whole table a border, which `Table::style` sets.
  `shrink_columns` keeps every column as wide as its widest cell, the
  first one too, and a cell that fills takes its column's width. The
  Markdown tables use them, as a first column that fills would be
  endless in a horizontal scrollable.

The full diffs are `iced_graphics-rtl.patch`, `iced_widget-rtl.patch`,
`iced_widget-tooltip.patch`, `iced_widget-scrollable.patch`,
`iced_widget-selection.patch`, `iced_widget-markdown.patch` and
`iced_widget-table.patch`
(`diff -ruN` of `src/` against the crates.io releases). Tests in
`src/font.rs` check the cursor positions and that right to left text
stays within its width however it is aligned.

**Updating:** when iced updates, re-apply the patches to the new versions,
or drop the vendored copies once iced does all of this itself.


## iced_wgpu 0.14.0

Copied from crates.io. License: MIT (see the crate's `Cargo.toml`).

**Why:** iced draws on the CPU instead when the GPU compositor cannot be
made, but a GPU whose device is made and whose window surface then
cannot be set up made wgpu panic on the first frame instead ("Invalid
surface"). It did so on Windows on ARM with no usable GPU, and the same
could happen with any driver that offers a device it cannot present
with.

Also, a window wider or taller than 2048 pixels made wgpu panic on a
Raspberry Pi 5 ("`Surface` width and height must be within the maximum
supported texture size"). iced asks for wgpu's default limits, whose
textures go to 8192 pixels; the Pi 5's GPU goes to 7680, so the device
fell back to wgpu's lowest limits, whose textures stop at 2048.

Also, on Wayland the surface presented in FIFO mode, so a frame drawn at
a size the compositor had just given waited for its next refresh, and a
window being resized on Hyprland showed its last frame against the moved
edge in the meantime (see winit below).

**Changes:**

- `src/window/compositor.rs`: once the device is made, the compositor
  sets up the window's surface once, with the format, present mode and
  alpha mode it chose, and on an error returns `IncompatibleSurface`, so
  iced falls back to drawing on the CPU.
- `src/window/compositor.rs`: the device asks for the largest textures
  the GPU has, with either set of limits. A window larger than even
  those gets a surface of that size, and is drawn as far as its frame
  reaches, instead of panicking.
- `src/window/compositor.rs`: on Wayland, unless `ICED_PRESENT_MODE`
  says otherwise, the surface presents in mailbox mode when it can. The
  compositor's frame callbacks still pace drawing, so this only lets a
  frame drawn out of turn, such as one at a new size, show at once.

Not changed: `Renderer::screenshot` still makes a texture as large as
the whole window, so iced's `window::screenshot` of a window larger than
the GPU's largest texture would still panic. prev, plaa and triib do not
call it.

The full diff is `iced_wgpu.patch`.

**Updating:** re-apply it to the new version, or drop the copy once iced
falls back on a surface it cannot set up and asks for the GPU's texture
size.


## winit 0.30.13

The same copy prev carries in its own `vendor/winit`, from crates.io with
prev's changes. License: Apache-2.0 (see `winit/LICENSE`).

**Why:** X11 and Wayland tell every client which of the keymap's layouts
is active, but winit keeps it to itself. `src/input.rs` reads it to set
the side an empty text field starts on.

**Changes used here:**

- `src/platform_impl/linux/common/xkb/state.rs`: the XKB state keeps the
  keymap it was made from, and whenever the active layout changes (and
  when the state is made) it looks up what that layout types on the
  three letter rows.
- `src/platform/keyboard_layout.rs` (new): `letters()` returns those
  letters; `src/input.rs` tells the layout's direction from their script,
  so it needs no list of layout names.
- `src/platform_impl/linux/wayland/window/mod.rs` and
  `event_loop/mod.rs`: when `request_inner_size` changes a floating
  window's size at once, the event loop sends `Resized` with the new size
  before the window's next redraw, as it does after the compositor
  configures the window. iced throws away the size `request_inner_size`
  returns and draws at the size `Resized` gave it, so a window an app
  resized itself showed its old frame stretched to the new size (seen
  under labwc on Raspberry Pi OS).
- `src/platform_impl/linux/wayland/event_loop/mod.rs`: a window the
  compositor has just resized redraws at once, without waiting for the
  callback of its last frame. Hyprland moves an edge being dragged at
  once and shows the window's last frame against it until a frame at the
  new size comes, so whatever sits at the far side jumped back and forth;
  the wait held that frame back by up to a refresh. iced_wgpu's mailbox
  mode above keeps the driver from holding it back instead.

The copy also has prev's macOS changes, described in prev's
`vendor/PATCHES.md`. Files to open and drags act only when an app sets
their hooks; the menu bar, cursor and appearance fixes apply to every
iced app on macOS. The full diff is `winit.patch`.
