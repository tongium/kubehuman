//! A multi-line text editor for manage M4 and M8, adapted from the single-line input.
//! Its text lives in a zeroized buffer that is never reallocated in place, so no
//! un-zeroized copy of an edited secret is left behind by growth.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ScrollHandle, ShapedLine, SharedString, Style, Task, TextRun, UTF16Selection, UnderlineStyle,
    Window, actions, div, fill, point, prelude::*, px, relative, size,
};
use kh_core::syntax::{self, IndentGuide, Syntax};
use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

use crate::input::{
    Backspace, Cancel, Copy, Cut, Delete, End, Home, Left, MoveDown, MoveUp, Paste, Right,
    SelectAll, SelectLeft, SelectRight,
};
use crate::pages::edge_scroll;

actions!(
    editor,
    [
        Newline,
        Indent,
        SelectUp,
        SelectDown,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        DocStart,
        DocEnd,
        Save
    ]
);

const CONTEXT: &str = "Editor";
const PAD_X: f32 = 8.;
const PAD_Y: f32 = 6.;
/// How often a drag held past an edge scrolls.
const DRAG_TICK: Duration = Duration::from_millis(40);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("shift-pageup", SelectPageUp, ctx),
        KeyBinding::new("shift-pagedown", SelectPageDown, ctx),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("cmd-left", Home, ctx),
        KeyBinding::new("cmd-right", End, ctx),
        KeyBinding::new("cmd-up", DocStart, ctx),
        KeyBinding::new("cmd-down", DocEnd, ctx),
        KeyBinding::new("enter", Newline, ctx),
        KeyBinding::new("tab", Indent, ctx),
        KeyBinding::new("escape", Cancel, ctx),
        KeyBinding::new("cmd-s", Save, ctx),
        KeyBinding::new("cmd-enter", Save, ctx),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    Save,
    Cancel,
}

pub struct Editor {
    focus_handle: FocusHandle,
    content: Zeroizing<String>,
    /// Copies go to the concealed clipboard (R7).
    secret: bool,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// The x a run of up/down moves keeps to.
    goal_x: Option<Pixels>,
    /// Scroll the cursor into view at the next paint.
    autoscroll: bool,
    scroll: ScrollHandle,
    /// Start offset and shape of each line, from the last paint.
    lines: Vec<(usize, ShapedLine)>,
    last_bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
    is_selecting: bool,
    /// Where a drag-select's mouse is, and the task that scrolls while it's past an edge.
    drag_at: Point<Pixels>,
    drag_task: Option<Task<()>>,
    /// Manage M4, M8: colour the text as this.
    syntax: Option<Syntax>,
    /// Manage M8: look for a syntax in the text while there is none.
    detect: bool,
    /// Manage M4, M8: in the full-size modal.
    line_numbers: bool,
    /// Width of the line-number gutter; zero without one.
    gutter: Pixels,
    /// Bumped on every text change; shaping is cached per revision.
    revision: u64,
    shaped: Option<(ShapeKey, Lines, Pixels)>,
    /// Manage M4, M8: indent guides, and the revision they're for.
    guides: (u64, Vec<IndentGuide>),
}

/// Start offset and shape of each line.
type Lines = Vec<(usize, ShapedLine)>;

/// What the shaped lines depend on.
#[derive(Clone, PartialEq)]
struct ShapeKey {
    revision: u64,
    marked: Option<Range<usize>>,
    font_size: Pixels,
    color: gpui::Hsla,
    dark: bool,
    syntax: Option<Syntax>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn new(text: Zeroizing<String>, secret: bool, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            content: Zeroizing::new(String::new()),
            secret,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            goal_x: None,
            autoscroll: false,
            scroll: ScrollHandle::new(),
            lines: Vec::new(),
            last_bounds: None,
            line_height: px(18.),
            is_selecting: false,
            drag_at: Point::default(),
            drag_task: None,
            syntax: None,
            detect: false,
            line_numbers: false,
            gutter: px(0.),
            revision: 0,
            shaped: None,
            guides: (0, Vec::new()),
        };
        this.splice(0..0, &text);
        this
    }

    /// Manage M4: YAML syntax colours and line numbers.
    pub fn with_yaml(mut self) -> Self {
        self.syntax = Some(Syntax::Yaml);
        self.line_numbers = true;
        self
    }

    /// Manage M8: colours by the key's extension, or else by the text, which is checked
    /// again on each change until a syntax is found.
    pub fn detect_syntax(&mut self, key: &str, cx: &mut Context<Self>) {
        let by_key = Syntax::from_key(key);
        self.detect = by_key.is_none();
        self.syntax = by_key.or_else(|| Syntax::from_content(&self.content));
        cx.notify();
    }

    pub fn show_line_numbers(&mut self, cx: &mut Context<Self>) {
        self.line_numbers = true;
        self.autoscroll = true;
        cx.notify();
    }

    /// For scrollbars over the editor.
    pub fn scroll_handle(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// Where text starts, right of the gutter.
    fn text_x(&self) -> Pixels {
        self.gutter + px(PAD_X)
    }

    /// The text, in a zeroized copy.
    pub fn text_zeroizing(&self) -> Zeroizing<String> {
        Zeroizing::new(self.content.as_str().to_owned())
    }

    pub fn line_count(&self) -> usize {
        self.content.split('\n').count()
    }

    /// Replaces `range` with `text`. Growth moves to a fresh zeroized buffer, so the old
    /// one is wiped rather than freed by a reallocation.
    fn splice(&mut self, range: Range<usize>, text: &str) {
        let needed = self.content.len() - range.len() + text.len();
        if needed > self.content.capacity() {
            let mut grown = Zeroizing::new(String::with_capacity((needed * 2).max(1024)));
            grown.push_str(&self.content);
            self.content = grown;
        }
        self.content.replace_range(range, text);
        self.revision += 1;
        if self.detect && self.syntax.is_none() {
            self.syntax = Syntax::from_content(&self.content);
        }
    }

    /// Only text with a syntax has indent guides.
    fn update_guides(&mut self) {
        if self.syntax.is_some() && self.guides.0 != self.revision {
            self.guides = (self.revision, syntax::indent_guides(&self.content));
        }
    }

    // ---------- geometry ----------

    /// The line holding `offset`, and that line's start.
    fn line_of(&self, offset: usize) -> (usize, usize) {
        let before = &self.content[..offset];
        let line = before.matches('\n').count();
        let start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        (line, start)
    }

    fn line_end(&self, start: usize) -> usize {
        self.content[start..]
            .find('\n')
            .map(|i| start + i)
            .unwrap_or(self.content.len())
    }

    fn line_start_of(&self, line: usize) -> Option<usize> {
        if line == 0 {
            return Some(0);
        }
        self.content
            .match_indices('\n')
            .nth(line - 1)
            .map(|(i, _)| i + 1)
    }

    fn x_for(&self, offset: usize) -> Pixels {
        let (line, start) = self.line_of(offset);
        self.lines
            .get(line)
            .filter(|(s, _)| *s == start)
            .map(|(_, l)| l.x_for_index(offset - start))
            .unwrap_or(px(0.))
    }

    fn offset_at_x(&self, line: usize, x: Pixels) -> usize {
        let Some(start) = self.line_start_of(line) else {
            return self.content.len();
        };
        let end = self.line_end(start);
        let idx = self
            .lines
            .get(line)
            .filter(|(s, _)| *s == start)
            .map(|(_, l)| l.closest_index_for_x(x))
            .unwrap_or(0);
        (start + idx).min(end)
    }

    fn index_for_point(&self, p: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        if p.y < bounds.top() {
            return 0;
        }
        let line = ((p.y - bounds.top()) / self.line_height).floor() as usize;
        if line >= self.line_count() {
            return self.content.len();
        }
        self.offset_at_x(line, p.x - bounds.left() - self.text_x())
    }

    // ---------- movement ----------

    fn cursor(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.goal_x = None;
        self.autoscroll = true;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.autoscroll = true;
        cx.notify();
    }

    /// The offset `dir` lines down (up if negative), keeping the goal x.
    fn vertical(&mut self, dir: isize) -> usize {
        let cur = self.cursor();
        let (line, _) = self.line_of(cur);
        let goal = match self.goal_x {
            Some(x) => x,
            None => {
                let x = self.x_for(cur);
                self.goal_x = Some(x);
                x
            }
        };
        let target = line as isize + dir;
        if target < 0 {
            return 0;
        }
        if target as usize >= self.line_count() {
            return self.content.len();
        }
        self.offset_at_x(target as usize, goal)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(i, _)| (i < offset).then_some(i))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(i, _)| (i > offset).then_some(i))
            .unwrap_or(self.content.len())
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() {
            self.previous_boundary(self.cursor())
        } else {
            self.selected_range.start
        };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected_range.is_empty() {
            self.next_boundary(self.cursor())
        } else {
            self.selected_range.end
        };
        self.move_to(to, cx);
    }

    fn move_lines(&mut self, dir: isize, cx: &mut Context<Self>) {
        let goal = self.goal_x;
        let to = self.vertical(dir);
        self.move_to(to, cx);
        self.goal_x = goal.or(Some(self.x_for(to)));
    }

    /// Lines a page key moves: the view's height, less one kept for context.
    fn page_lines(&self) -> isize {
        let rows = (self.scroll.bounds().size.height / self.line_height).floor() as isize;
        (rows - 1).max(1)
    }

    fn up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lines(-1, cx);
    }

    fn down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lines(1, cx);
    }

    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lines(-self.page_lines(), cx);
    }

    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_lines(self.page_lines(), cx);
    }

    fn select_page_up(&mut self, _: &SelectPageUp, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-self.page_lines());
        self.select_to(to, cx);
    }

    fn select_page_down(&mut self, _: &SelectPageDown, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(self.page_lines());
        self.select_to(to, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.previous_boundary(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.next_boundary(self.cursor()), cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-1);
        self.select_to(to, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(1);
        self.select_to(to, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let (_, start) = self.line_of(self.cursor());
        self.move_to(start, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let (_, start) = self.line_of(self.cursor());
        let end = self.line_end(start);
        self.move_to(end, cx);
    }

    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    // ---------- editing ----------

    fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        // Keep the current line's indent, as YAML needs.
        let (_, start) = self.line_of(self.cursor());
        let indent: String = self.content[start..]
            .chars()
            .take_while(|c| *c == ' ')
            .collect();
        self.insert(&format!("\n{indent}"), window, cx);
    }

    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        self.insert("  ", window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let to = self.previous_boundary(self.cursor());
            self.select_to(to, cx);
        }
        self.insert("", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let to = self.next_boundary(self.cursor());
            self.select_to(to, cx);
        }
        self.insert("", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = Zeroizing::new(text.replace("\r\n", "\n"));
            self.insert(&text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            return;
        }
        let text = Zeroizing::new(self.content[self.selected_range.clone()].to_string());
        if self.secret {
            crate::clipboard::copy_secret(text, cx);
        } else {
            crate::clipboard::copy_plain(text.to_string(), cx);
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        self.insert("", window, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Cancel);
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Save);
    }

    // ---------- mouse ----------

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let at = self.index_for_point(ev.position);
        if ev.click_count >= 2 {
            let (_, start) = self.line_of(at);
            let end = self.line_end(start);
            self.selected_range = start..end;
            self.selection_reversed = false;
            cx.notify();
            return;
        }
        self.is_selecting = true;
        if ev.modifiers.shift {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx);
        }
        self.autoscroll = false;
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.end_drag();
    }

    fn end_drag(&mut self) {
        self.is_selecting = false;
        self.drag_task = None;
    }

    /// The mouse moved, anywhere in the window, during a drag-select.
    fn on_drag(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if ev.pressed_button != Some(MouseButton::Left) {
            self.end_drag();
            return;
        }
        self.drag_at = ev.position;
        self.select_to_drag(cx);
        // Keeps scrolling while the mouse is held still past an edge.
        if self.drag_task.is_none() {
            self.drag_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(DRAG_TICK).await;
                    let alive = this.update(cx, |e, cx| {
                        let down = edge_scroll(&e.scroll, e.drag_at, true, 0.);
                        let across = edge_scroll(&e.scroll, e.drag_at, false, 0.);
                        if down || across {
                            e.select_to_drag(cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// Selects to the drag, or to the nearest text in view if it's past an edge.
    fn select_to_drag(&mut self, cx: &mut Context<Self>) {
        let view = self.scroll.bounds();
        // The text's position now: `last_bounds` is from before this tick's scroll.
        let bottom = (view.bottom() - px(1.)).max(view.top());
        let p = point(self.drag_at.x, self.drag_at.y.clamp(view.top(), bottom));
        if let Some(b) = self.last_bounds.as_mut() {
            b.origin.y = view.top() + px(PAD_Y) + self.scroll.offset().y;
        }
        let at = self.index_for_point(p);
        self.select_to(at, cx);
        // The drag scrolls by itself.
        self.autoscroll = false;
    }

    // ---------- UTF-16 ----------

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    fn point_for(&self, offset: usize, bounds: Bounds<Pixels>) -> Point<Pixels> {
        let (line, _) = self.line_of(offset);
        point(
            bounds.left() + self.text_x() + self.x_for(offset),
            bounds.top() + self.line_height * line as f32,
        )
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.splice(range.clone(), new_text);
        let at = range.start + new_text.len();
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.marked_range = None;
        self.goal_x = None;
        self.autoscroll = true;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.splice(range.clone(), new_text);
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let start16 = self.offset_to_utf16(range.start);
        let len16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|s| {
                self.range_from_utf16(&(start16 + s.start.min(len16)..start16 + s.end.min(len16)))
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.autoscroll = true;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let start = self.point_for(range.start, bounds);
        let end = self.point_for(range.end, bounds);
        Some(Bounds::from_corners(
            start,
            point(end.x.max(start.x), start.y + self.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_for_point(p)))
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct Prepaint {
    lines: Vec<(usize, ShapedLine)>,
    quads: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

impl EditorElement {
    /// Shapes every line, or reuses the last shapes if nothing they depend on changed.
    fn shape(&self, window: &mut Window, cx: &mut App) -> (Vec<(usize, ShapedLine)>, Pixels) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let editor = self.editor.read(cx);
        let key = ShapeKey {
            revision: editor.revision,
            marked: editor.marked_range.clone(),
            font_size,
            color: style.color,
            dark,
            syntax: editor.syntax,
        };
        if let Some((k, lines, widest)) = &editor.shaped
            && *k == key
        {
            return (lines.clone(), *widest);
        }
        let theme = crate::theme::Theme::for_appearance(window.appearance());
        let tokens = editor
            .syntax
            .map(|s| syntax::tokens(s, &editor.content))
            .unwrap_or_default();
        let mut out = Vec::new();
        let mut start = 0;
        let mut widest = px(0.);
        let mut tok = 0;
        for line in editor.content.split('\n') {
            let end = start + line.len();
            // Colour segments of this line, in absolute offsets.
            let mut cuts = vec![start, end];
            let mut colours: Vec<(Range<usize>, gpui::Hsla)> = Vec::new();
            while tok < tokens.len() && tokens[tok].0.end <= start {
                tok += 1;
            }
            let mut i = tok;
            while i < tokens.len() && tokens[i].0.start < end {
                let (r, k) = &tokens[i];
                let r = r.start.max(start)..r.end.min(end);
                if !r.is_empty() {
                    cuts.extend([r.start, r.end]);
                    colours.push((r, syntax_colour(&theme, *k).into()));
                }
                i += 1;
            }
            if let Some(m) = &key.marked {
                cuts.extend([m.start.clamp(start, end), m.end.clamp(start, end)]);
            }
            cuts.sort_unstable();
            cuts.dedup();
            let runs: Vec<TextRun> = cuts
                .windows(2)
                .map(|w| {
                    let at = w[0];
                    // Sorted, so a minified JSON line with many tokens stays fast.
                    let color = colours
                        .get(colours.partition_point(|(r, _)| r.end <= at))
                        .filter(|(r, _)| r.contains(&at))
                        .map(|(_, c)| *c)
                        .unwrap_or(style.color);
                    let underline = key
                        .marked
                        .as_ref()
                        .filter(|m| m.start <= at && at < m.end)
                        .map(|_| UnderlineStyle {
                            color: Some(style.color),
                            thickness: px(1.),
                            wavy: false,
                        });
                    TextRun {
                        len: w[1] - w[0],
                        font: style.font(),
                        color,
                        background_color: None,
                        underline,
                        strikethrough: None,
                    }
                })
                .collect();
            let shaped = window.text_system().shape_line(
                SharedString::from(line.to_string()),
                font_size,
                &runs,
                None,
            );
            widest = widest.max(shaped.width());
            out.push((start, shaped));
            start = end + 1;
        }
        self.editor
            .update(cx, |e, _| e.shaped = Some((key, out.clone(), widest)));
        (out, widest)
    }
}

fn syntax_colour(t: &crate::theme::Theme, k: kh_core::yaml_syntax::YamlToken) -> gpui::Rgba {
    use kh_core::yaml_syntax::YamlToken as Y;
    match k {
        Y::Key => t.syn_key,
        Y::String => t.syn_string,
        Y::Number => t.syn_number,
        Y::Literal => t.syn_literal,
        Y::Punct | Y::Comment => t.faint,
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let (lines, widest) = self.shape(window, cx);
        let lh = window.line_height();
        // Line numbers: room for the widest number, plus a gap.
        let gutter = if self.editor.read(cx).line_numbers {
            let digits = lines.len().to_string().len().max(2);
            let style = window.text_style();
            let w = window
                .text_system()
                .shape_line(
                    SharedString::from("8".repeat(digits)),
                    style.font_size.to_pixels(window.rem_size()),
                    &[TextRun {
                        len: digits,
                        font: style.font(),
                        color: style.color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
                .width();
            w + px(PAD_X * 2.)
        } else {
            px(0.)
        };
        self.editor.update(cx, |e, _| e.gutter = gutter);
        let mut style = Style::default();
        style.size.width = (widest + gutter + px(PAD_X * 2. + 2.)).into();
        style.min_size.width = relative(1.).into();
        style.size.height = (lh * lines.len() as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let (lines, _) = self.shape(window, cx);
        let lh = window.line_height();
        let color = window.text_style().color;
        self.editor.update(cx, |e, _| {
            e.lines = lines.clone();
            e.line_height = lh;
            e.last_bounds = Some(bounds);
            e.update_guides();
        });
        let e = self.editor.read(cx);
        let sel = e.selected_range.clone();
        let mut quads = Vec::new();
        if e.syntax.is_some() {
            let theme = crate::theme::Theme::for_appearance(window.appearance());
            let (at, _) = e.line_of(e.cursor());
            // The innermost one around the cursor stands out.
            let around = e
                .guides
                .1
                .iter()
                .filter(|g| g.parent < at && at <= g.last)
                .max_by_key(|g| g.parent);
            for g in &e.guides.1 {
                let Some((_, line)) = lines.get(g.parent) else {
                    continue;
                };
                quads.push(fill(
                    Bounds::new(
                        point(
                            bounds.left() + e.text_x() + line.x_for_index(g.indent),
                            bounds.top() + lh * (g.parent + 1) as f32,
                        ),
                        size(px(1.), lh * (g.last - g.parent) as f32),
                    ),
                    if Some(g) == around {
                        theme.faint
                    } else {
                        theme.border_strong
                    },
                ));
            }
        }
        if !sel.is_empty() {
            for (i, (start, line)) in lines.iter().enumerate() {
                let end = start + line.len();
                if sel.end < *start || sel.start > end {
                    continue;
                }
                let a = sel.start.max(*start) - start;
                let b = sel.end.min(end) - start;
                let mut right = line.x_for_index(b);
                // A selected newline shows as a little extra width.
                if sel.end > end {
                    right += px(6.);
                }
                let top = bounds.top() + lh * i as f32;
                quads.push(fill(
                    Bounds::from_corners(
                        point(bounds.left() + e.text_x() + line.x_for_index(a), top),
                        point(bounds.left() + e.text_x() + right, top + lh),
                    ),
                    gpui::rgba(0x2f6fed40),
                ));
            }
        }
        let cur = e.point_for(e.cursor(), bounds);
        let cursor = sel.is_empty().then(|| {
            fill(
                Bounds::new(point(cur.x, cur.y + px(1.)), size(px(1.5), lh - px(2.))),
                color.opacity(0.9),
            )
        });
        // Keyboard moves and typing keep the cursor in view.
        if e.autoscroll {
            let view = e.scroll.bounds();
            let mut off = e.scroll.offset();
            let before = off;
            // With the padding, so the first and last lines scroll all the way.
            if cur.y - px(PAD_Y) < view.top() {
                off.y += view.top() + px(PAD_Y) - cur.y;
            } else if cur.y + lh + px(PAD_Y) > view.bottom() {
                off.y -= cur.y + lh + px(PAD_Y) - view.bottom();
            }
            if cur.x < view.left() + e.text_x() {
                off.x += view.left() + e.text_x() - cur.x;
            } else if cur.x + px(PAD_X) > view.right() {
                off.x -= cur.x + px(PAD_X) - view.right();
            }
            off.x = off.x.min(px(0.));
            off.y = off.y.min(px(0.));
            let scroll = e.scroll.clone();
            self.editor.update(cx, |e, _| e.autoscroll = false);
            if off != before && view.size.height > px(0.) {
                scroll.set_offset(off);
                window.refresh();
            }
        }
        Prepaint {
            lines,
            quads,
            cursor,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        // A drag-select goes on past the editor's edges.
        if self.editor.read(cx).is_selecting {
            let editor = self.editor.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    editor.update(cx, |e, cx| {
                        if e.is_selecting {
                            e.on_drag(ev, cx);
                        }
                    });
                }
            });
        }
        for q in prepaint.quads.drain(..) {
            window.paint_quad(q);
        }
        let lh = window.line_height();
        let (text_x, gutter, view) = {
            let e = self.editor.read(cx);
            (e.text_x(), e.gutter, e.scroll.bounds())
        };
        for (i, (_, line)) in prepaint.lines.iter().enumerate() {
            let origin = point(bounds.left() + text_x, bounds.top() + lh * i as f32);
            let _ = line.paint(origin, lh, gpui::TextAlign::Left, None, window, cx);
        }
        // Line numbers stay at the left edge when the text scrolls sideways.
        if gutter > px(0.) {
            let theme = crate::theme::Theme::for_appearance(window.appearance());
            let left = bounds.left().max(view.left());
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(left, bounds.top()),
                    point(left + gutter, bounds.bottom()),
                ),
                theme.surface,
            ));
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            // Only the rows in view.
            let first = ((view.top() - bounds.top()) / lh).floor().max(0.) as usize;
            let last = (((view.bottom() - bounds.top()) / lh).ceil().max(0.) as usize)
                .min(prepaint.lines.len());
            for i in first..last.max(first) {
                let n = (i + 1).to_string();
                let shaped = window.text_system().shape_line(
                    SharedString::from(n.clone()),
                    font_size,
                    &[TextRun {
                        len: n.len(),
                        font: style.font(),
                        color: theme.faint.into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                let x = left + gutter - px(PAD_X) - shaped.width();
                let _ = shaped.paint(
                    point(x, bounds.top() + lh * i as f32),
                    lh,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
        if focus.is_focused(window)
            && let Some(c) = prepaint.cursor.take()
        {
            window.paint_quad(c);
        }
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("editor")
            .size_full()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::save))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .py(px(PAD_Y))
            .child(EditorElement {
                editor: cx.entity(),
            })
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
