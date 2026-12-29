//! A text field for a single paragraph, on one line or wrapped over several.
//!
//! Adapted from GPUI's `input` example (Apache-2.0). Copy, cut and paste are left out
//! on purpose: Demonstral never reads the clipboard.

use std::ops::Range;

use gpui::{
    App, AvailableSpace, Bounds, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, Role, SharedString, Style, TextAlign, TextRun, TextStyle, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    theme::{self, TOKENS},
    ui,
};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        ShowCharacterPalette,
    ]
);

const KEY_CONTEXT: &str = "TextInput";

pub fn key_bindings() -> impl IntoIterator<Item = KeyBinding> {
    let context = Some(KEY_CONTEXT);
    [
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("cmd-shift-left", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("cmd-shift-right", SelectEnd, context),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
    ]
}

/// The user changed the text.
pub struct Edited;

impl EventEmitter<Edited> for TextInput {}

pub struct TextInput {
    label: SharedString,
    /// Wraps, so that all of the text is always visible.
    is_wrapped: bool,
    focus_handle: FocusHandle,
    content: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    /// Text an input method is still composing.
    marked_range: Option<Range<usize>>,
    /// How far the text is scrolled to the left, to keep the cursor in view.
    scroll: Pixels,
    last_layout: Option<Laid>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl TextInput {
    pub fn new(label: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            label: label.into(),
            is_wrapped: false,
            focus_handle: cx.focus_handle().tab_stop(true),
            content: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            scroll: px(0.),
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
        }
    }

    /// Starts with `text`, and grows to show all of it.
    pub fn wrapped(label: impl Into<SharedString>, text: &str, cx: &mut Context<Self>) -> Self {
        let content = single_paragraph(text);
        let end = content.len();
        Self {
            is_wrapped: true,
            content: content.into(),
            selected_range: end..end,
            ..Self::new(label, cx)
        }
    }

    /// Starts with `text`, and always has the height of one line.
    pub fn with_text(label: impl Into<SharedString>, text: &str, cx: &mut Context<Self>) -> Self {
        Self {
            is_wrapped: false,
            ..Self::wrapped(label, text, cx)
        }
    }

    /// Changes what assistive technology calls the field.
    pub fn set_label(&mut self, label: impl Into<SharedString>) {
        self.label = label.into();
    }

    pub fn text(&self) -> &SharedString {
        &self.content
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.content = SharedString::default();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll = px(0.);
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() {
            self.previous_boundary(self.cursor_offset())
        } else {
            self.selected_range.start
        };
        self.move_to(to, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() {
            self.next_boundary(self.cursor_offset())
        } else {
            self.selected_range.end
        };
        self.move_to(to, window, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.offset_in_row(-1), window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.offset_in_row(1), window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.offset_in_row(-1), window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.offset_in_row(1), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
        }
        self.delete_selection(window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
        }
        self.delete_selection(window, cx);
    }

    fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            window.play_system_bell();
        } else {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        let offset = self.offset_at(event.position);
        if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.offset_at(event.position), window, cx);
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        match (&self.last_bounds, &self.last_layout) {
            (Some(bounds), Some(laid)) if laid.line.text == self.content => {
                let y = (position.y - bounds.top()).max(px(0.));
                let row = (y / laid.line_height) as usize;
                self.offset_in(laid, row, position.x - bounds.left() + self.scroll)
            }
            _ => 0,
        }
    }

    /// The offset closest to `x` in a row of the text.
    fn offset_in(&self, laid: &Laid, row: usize, x: Pixels) -> usize {
        let rows = laid.rows();
        let row = row.min(rows.len() - 1);
        let Range { start, end } = rows[row].clone();
        let line = &laid.line.unwrapped_layout;
        let offset = line.closest_index_for_x(x + line.x_for_index(start));
        // The end of a wrapped row is also the start of the next, where the cursor is drawn.
        let last = if row + 1 < rows.len() {
            self.previous_boundary(end)
        } else {
            end
        };
        offset.clamp(start, last.max(start))
    }

    /// The offset above or below the cursor. Above the first row is the start of the text, and
    /// below the last is its end.
    fn offset_in_row(&self, by: isize) -> usize {
        let Some(laid) = self
            .last_layout
            .as_ref()
            .filter(|laid| laid.line.text == self.content)
        else {
            return self.cursor_offset();
        };
        let (row, x) = laid.place(self.cursor_offset());
        match row.checked_add_signed(by) {
            None => 0,
            Some(row) if row >= laid.rows().len() => self.content.len(),
            Some(row) => self.offset_in(laid, row, x),
        }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    /// Replaces a range, or else the composed text, or else the selection. Returns the
    /// range the new text occupies.
    fn splice(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) -> Range<usize> {
        let range = range_utf16
            .map(|range| range_from_utf16(&self.content, &range))
            .or_else(|| self.marked_range.take())
            .unwrap_or_else(|| self.selected_range.clone());
        let new_text = single_paragraph(new_text);
        let mut content = self.content.to_string();
        content.replace_range(range.clone(), &new_text);
        self.content = content.into();
        self.selection_reversed = false;
        self.marked_range = None;
        range.start..range.start + new_text.len()
    }
}

/// Dictation, input methods and captured labels can contain line breaks.
fn single_paragraph(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// Text as it was last laid out.
struct Laid {
    line: WrappedLine,
    line_height: Pixels,
}

impl Laid {
    /// The text in each row. There is always at least one.
    fn rows(&self) -> Vec<Range<usize>> {
        let runs = self.line.runs();
        let mut start = 0;
        let ends = self
            .line
            .wrap_boundaries()
            .iter()
            .map(|wrap| runs[wrap.run_ix].glyphs[wrap.glyph_ix].index)
            .chain([self.line.len()]);
        ends.map(|end| std::mem::replace(&mut start, end)..end)
            .collect()
    }

    /// The row that an offset is in, and how far it is from the left.
    fn place(&self, offset: usize) -> (usize, Pixels) {
        let rows = self.rows();
        let row = rows
            .iter()
            .rposition(|row| row.start <= offset)
            .unwrap_or(0);
        let line = &self.line.unwrapped_layout;
        let x = line.x_for_index(offset) - line.x_for_index(rows[row].start);
        (row, x)
    }

    /// The area each row takes up of a range, relative to the top left of the text.
    fn areas(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        let line = &self.line.unwrapped_layout;
        self.rows()
            .into_iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let (start, end) = (range.start.max(row.start), range.end.min(row.end));
                (start < end).then(|| {
                    let left = line.x_for_index(start) - line.x_for_index(row.start);
                    let width = line.x_for_index(end) - line.x_for_index(start);
                    Bounds::new(
                        point(left, self.line_height * index as f32),
                        size(width, self.line_height),
                    )
                })
            })
            .collect()
    }
}

/// Converts an offset in UTF-16 units, which macOS uses, to one in bytes.
fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    text.char_indices()
        .find_map(|(index, character)| {
            let found = utf16 >= offset;
            utf16 += character.len_utf16();
            found.then_some(index)
        })
        .unwrap_or(text.len())
}

fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let start = offset_from_utf16(text, range.start);
    start..offset_from_utf16(text, range.end).max(start)
}

fn range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let to_utf16 = |offset: usize| text[..offset].encode_utf16().count();
    to_utf16(range.start)..to_utf16(range.end)
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = range_from_utf16(&self.content, &range_utf16);
        actual_range.replace(range_to_utf16(&self.content, &range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: range_to_utf16(&self.content, &self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = range_from_utf16(&self.content, &range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let range = self.marked_range.as_ref()?;
        Some(range_to_utf16(&self.content, range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.splice(range_utf16, new_text);
        self.selected_range = inserted.end..inserted.end;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Edited);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.splice(range_utf16, new_text);
        // The new selection is relative to the inserted text.
        self.selected_range = match new_selected_range_utf16 {
            Some(selected) => {
                let selected = range_from_utf16(&self.content[inserted.clone()], &selected);
                inserted.start + selected.start..inserted.start + selected.end
            }
            None => inserted.end..inserted.end,
        };
        self.marked_range = Some(inserted).filter(|range| !range.is_empty());
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Edited);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let laid = self.last_layout.as_ref()?;
        if laid.line.text != self.content {
            return None;
        }
        let range = range_from_utf16(&self.content, &range_utf16);
        let origin = point(bounds.left() - self.scroll, bounds.top());
        // The part in the row where the range starts.
        let mut first = laid.areas(&range).into_iter().next().unwrap_or_else(|| {
            let (row, x) = laid.place(range.start);
            Bounds::new(
                point(x, laid.line_height * row as f32),
                size(px(0.), laid.line_height),
            )
        });
        first.origin += origin;
        Some(first)
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let range = range_from_utf16(&self.content, &range_utf16);
        let origin = point(bounds.left() - self.scroll, bounds.top());
        match &self.last_layout {
            Some(laid) if laid.line.text == self.content && !range.is_empty() => laid
                .areas(&range)
                .into_iter()
                .map(|area| Bounds::new(area.origin + origin, area.size))
                .collect(),
            _ => self
                .bounds_for_range(range_utf16, bounds, window, cx)
                .into_iter()
                .collect(),
        }
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_at(point);
        Some(range_to_utf16(&self.content, &(0..offset)).end)
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme::colors(cx);
        let ring = ui::focus_ring(cx);
        div()
            .id("text-input")
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .aria_value(self.content.clone())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.muted)
            .rounded(px(TOKENS.radius.control))
            .focus(move |style| style.shadow(ring))
            .child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .child(TextElement { input: cx.entity() }),
            )
    }
}

/// Draws the text, selection and cursor, and connects the field to the input method.
struct TextElement {
    input: Entity<TextInput>,
}

struct Prepainted {
    laid: Laid,
    origin: Point<Pixels>,
    selection: Vec<PaintQuad>,
    cursor: PaintQuad,
}

impl TextElement {
    /// Lays out the text. `width` is where it wraps, if it does.
    fn shape(
        input: &TextInput,
        width: Option<Pixels>,
        style: &TextStyle,
        line_height: Pixels,
        window: &Window,
    ) -> Option<Laid> {
        let content = input.content.clone();
        let marked = input.marked_range.clone().unwrap_or(0..0);
        let runs: Vec<_> = [
            (marked.start, None),
            (
                marked.len(),
                Some(UnderlineStyle {
                    color: Some(style.color),
                    thickness: px(1.),
                    wavy: false,
                }),
            ),
            (content.len() - marked.end, None),
        ]
        .into_iter()
        .filter(|(len, _)| *len > 0)
        .map(|(len, underline)| TextRun {
            len,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline,
            strikethrough: None,
        })
        .collect();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let width = width.filter(|_| input.is_wrapped);
        let lines = window
            .text_system()
            .shape_text(content, font_size, &runs, width, None);
        // There are no line breaks in it, so there is exactly one.
        Some(Laid {
            line: lines.ok()?.into_iter().next()?,
            line_height,
        })
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepainted>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if !self.input.read(cx).is_wrapped {
            style.size.height = window.line_height().into();
            return (window.request_layout(style, [], cx), ());
        }
        // The style of the surroundings is no longer in effect when this is measured.
        let (text_style, line_height) = (window.text_style(), window.line_height());
        let input = self.input.clone();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let laid = Self::shape(input.read(cx), width, &text_style, line_height, window);
            let rows = laid.map_or(1, |laid| laid.rows().len());
            size(width.unwrap_or_default(), line_height * rows as f32)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepainted> {
        const CURSOR_WIDTH: Pixels = px(2.);
        let colors = theme::colors(cx);
        let input = self.input.read(cx);
        let line_height = window.line_height();
        let laid = Self::shape(
            input,
            Some(bounds.size.width),
            &window.text_style(),
            line_height,
            window,
        )?;
        let (row, cursor_x) = laid.place(input.cursor_offset());

        // Only text on a single line can be wider than the field.
        let scroll = if input.is_wrapped {
            px(0.)
        } else {
            let most =
                (laid.line.unwrapped_layout.width + CURSOR_WIDTH - bounds.size.width).max(px(0.));
            input
                .scroll
                .max(cursor_x + CURSOR_WIDTH - bounds.size.width)
                .min(cursor_x)
                .clamp(px(0.), most)
        };

        let origin = point(bounds.left() - scroll, bounds.top());
        let mut highlight = colors.link;
        highlight.a = 0.3;
        let selection = laid
            .areas(&input.selected_range)
            .into_iter()
            .map(|area| fill(Bounds::new(area.origin + origin, area.size), highlight))
            .collect();
        // At the end of a full row there is no space left for it.
        let cursor_x = if input.is_wrapped {
            cursor_x.min(bounds.size.width - CURSOR_WIDTH)
        } else {
            cursor_x
        };
        self.input.update(cx, |input, _| input.scroll = scroll);
        Some(Prepainted {
            selection,
            cursor: fill(
                Bounds::new(
                    point(origin.x + cursor_x, origin.y + line_height * row as f32),
                    size(CURSOR_WIDTH, line_height),
                ),
                colors.link,
            ),
            laid,
            origin,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        prepainted: &mut Option<Prepainted>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(prepainted) = prepainted.take() else {
            return;
        };
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if focus_handle.is_focused(window) {
            for area in prepainted.selection {
                window.paint_quad(area);
            }
        }
        let laid = prepainted.laid;
        // Only a missing glyph can fail here, and the text itself is unaffected.
        let _ = laid.line.paint(
            prepainted.origin,
            laid.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        if focus_handle.is_focused(window) {
            window.paint_quad(prepainted.cursor);
        }
        self.input.update(cx, |input, _| {
            input.last_layout = Some(laid);
            input.last_bounds = Some(bounds);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_map_to_whole_characters() {
        // "é" is 2 bytes and 1 unit; "🎉" is 4 bytes and 2 units.
        let text = "aé🎉b";
        assert_eq!(range_from_utf16(text, &(1..4)), 1..7);
        assert_eq!(range_to_utf16(text, &(1..7)), 1..4);
        assert_eq!(range_from_utf16(text, &(4..99)), 7..8);
    }
}
