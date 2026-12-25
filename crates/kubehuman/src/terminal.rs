//! A terminal for a shell in a container ([exec spec](../../../intent/exec/spec.md) X5–X7,
//! X11–X12). `alacritty_terminal` keeps the screen state; this draws it with GPUI and turns
//! keys into bytes. Its local PTY and event loop aren't used: bytes come from the cluster.

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, Rgb, StdSyncHandler};
use futures::channel::mpsc::UnboundedSender;
use gpui::{
    App, Bounds, ClipboardItem, Context, FocusHandle, Focusable, Hsla, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoAction, Pixels, Render,
    ScrollEvent, SharedString, TextRun, UnderlineStyle, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use kh_core::term_keys::{self, Mods};
use kh_kube::exec::ExecInput;

use crate::theme::{MONO, Theme};

const CONTEXT: &str = "Terminal";
const FONT_SIZE: f32 = 12.;
const LINE_HEIGHT: f32 = 16.;
/// Space inside the terminal's edges.
pub const PAD: f32 = 10.;
/// X5: lines of scrollback.
const SCROLLBACK: usize = 10_000;

/// X6: the app's pane keys (keyboard spec) don't take these while a terminal has focus;
/// they reach its key handler instead.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some(CONTEXT);
    cx.bind_keys(
        [
            "escape",
            "tab",
            "shift-tab",
            "enter",
            "up",
            "down",
            "left",
            "right",
            "cmd-c",
            "cmd-v",
            "backspace",
            "delete",
        ]
        .map(|k| KeyBinding::new(k, NoAction, ctx)),
    );
}

/// The screen size in cells.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Requests from the terminal that need an answer or a write back. Clipboard requests
/// aren't kept (X12). No `Debug`: replies can echo what the shell printed (X11).
enum Reply {
    Write(String),
    Color(usize, Arc<dyn Fn(Rgb) -> String + Sync + Send>),
    Size(Arc<dyn Fn(WindowSize) -> String + Sync + Send>),
}

#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Vec<Reply>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(s) => Reply::Write(s),
            Event::ColorRequest(i, f) => Reply::Color(i, f),
            Event::TextAreaSizeRequest(f) => Reply::Size(f),
            // X12: ClipboardStore and ClipboardLoad are dropped, like titles and bells.
            _ => return,
        };
        if let Ok(mut q) = self.0.lock() {
            q.push(reply);
        }
    }
}

pub struct Terminal {
    term: Term<Listener>,
    parser: Processor<StdSyncHandler>,
    replies: Listener,
    input: UnboundedSender<ExecInput>,
    focus: FocusHandle,
    size: Size,
    /// Cell width and height, measured on first paint.
    cell: (Pixels, Pixels),
    /// The text area, from the last paint.
    bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    /// Wheel movement not yet a whole line.
    scroll_rest: f32,
    /// X7: set when the shell has ended.
    pub ended: Option<String>,
}

impl Terminal {
    pub fn new(
        input: UnboundedSender<ExecInput>,
        cols: u16,
        rows: u16,
        cx: &mut Context<Self>,
    ) -> Self {
        let size = Size {
            cols: usize::from(cols.max(2)),
            rows: usize::from(rows.max(2)),
        };
        let replies = Listener::default();
        let config = Config {
            scrolling_history: SCROLLBACK,
            // X12: a container can't read or set the clipboard.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, replies.clone()),
            parser: Processor::new(),
            replies,
            input,
            focus: cx.focus_handle(),
            size,
            cell: (px(7.2), px(LINE_HEIGHT)),
            bounds: None,
            selecting: false,
            scroll_rest: 0.,
            ended: None,
        }
    }

    /// The cell size for Menlo at the terminal's font size, so a caller can size the
    /// shell before the first paint.
    pub fn measure(window: &Window) -> (Pixels, Pixels) {
        let font = gpui::font(MONO);
        let shaped = window.text_system().shape_line(
            SharedString::from("MMMMMMMMMM"),
            px(FONT_SIZE),
            &[run(10, font, gpui::black(), None)],
            None,
        );
        (shaped.width() / 10., px(LINE_HEIGHT))
    }

    /// Bytes from the shell.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.parser.advance(&mut self.term, bytes);
        self.answer();
        cx.notify();
    }

    /// X7: the shell ended.
    pub fn end(&mut self, why: String, cx: &mut Context<Self>) {
        self.ended = Some(why);
        cx.notify();
    }

    fn send(&self, bytes: Vec<u8>) {
        if self.ended.is_none() && !bytes.is_empty() {
            let _ = self.input.unbounded_send(ExecInput::Bytes(bytes));
        }
    }

    /// Answers the terminal's queries (cursor position, colours, size).
    fn answer(&mut self) {
        let replies: Vec<Reply> = match self.replies.0.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        for r in replies {
            let text = match r {
                Reply::Write(s) => s,
                Reply::Color(i, f) => f(rgb_for_index(i, &Palette::current())),
                Reply::Size(f) => f(WindowSize {
                    num_lines: self.size.rows as u16,
                    num_cols: self.size.cols as u16,
                    cell_width: f32::from(self.cell.0) as u16,
                    cell_height: f32::from(self.cell.1) as u16,
                }),
            };
            self.send(text.into_bytes());
        }
    }

    /// X5: fits the screen to the space it has, and tells the shell.
    fn fit(&mut self, bounds: Bounds<Pixels>, cell: (Pixels, Pixels)) {
        self.cell = cell;
        self.bounds = Some(bounds);
        let cols = ((bounds.size.width / cell.0).floor() as usize).max(2);
        let rows = ((bounds.size.height / cell.1).floor() as usize).max(2);
        let size = Size { cols, rows };
        if size != self.size {
            self.size = size;
            self.term.resize(size);
            let _ = self.input.unbounded_send(ExecInput::Resize {
                cols: cols as u16,
                rows: rows as u16,
            });
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        if m.platform {
            match k.key.as_str() {
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
                        self.send(term_keys::paste(&text, bracketed));
                        self.term.scroll_display(Scroll::Bottom);
                    }
                    cx.stop_propagation();
                }
                "c" => {
                    if let Some(text) = self.term.selection_to_string().filter(|s| !s.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    cx.stop_propagation();
                }
                // Other ⌘ keys stay with the app (X6).
                _ => {}
            }
            return;
        }
        let mods = Mods {
            ctrl: m.control,
            alt: m.alt,
            shift: m.shift,
            cmd: false,
        };
        let app_cursor = self.term.mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = term_keys::encode(&k.key, k.key_char.as_deref(), mods, app_cursor) {
            self.term.selection = None;
            self.term.scroll_display(Scroll::Bottom);
            self.send(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// The cell under a window position, and which half of it.
    fn cell_at(&self, pos: gpui::Point<Pixels>) -> Option<(Point, Side)> {
        let b = self.bounds?;
        let x = f32::from(pos.x - b.left()).max(0.);
        let y = f32::from(pos.y - b.top()).max(0.);
        let (cw, ch) = (f32::from(self.cell.0), f32::from(self.cell.1));
        let col = ((x / cw) as usize).min(self.size.cols - 1);
        let row = ((y / ch) as usize).min(self.size.rows - 1);
        let side = if x % cw > cw / 2. {
            Side::Right
        } else {
            Side::Left
        };
        let offset = self.term.grid().display_offset() as i32;
        Some((Point::new(Line(row as i32 - offset), Column(col)), side))
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if let Some((p, side)) = self.cell_at(ev.position) {
            self.term.selection = Some(Selection::new(SelectionType::Simple, p, side));
            self.selecting = true;
            cx.notify();
        }
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || ev.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let (Some((p, side)), Some(sel)) = (self.cell_at(ev.position), &mut self.term.selection)
        {
            sel.update(p, side);
            cx.notify();
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        // A click without a drag selects nothing.
        if self.term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            self.term.selection = None;
        }
        cx.notify();
    }

    /// X5: the wheel scrolls back, or on the alternate screen sends arrow keys.
    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = f32::from(ev.delta.pixel_delta(self.cell.1).y) / f32::from(self.cell.1);
        self.scroll_rest += dy;
        let lines = self.scroll_rest.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_rest -= lines as f32;
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let key = if lines > 0 { "up" } else { "down" };
            let app_cursor = mode.contains(TermMode::APP_CURSOR);
            for _ in 0..lines.unsigned_abs().min(10) {
                if let Some(b) = term_keys::encode(key, None, Mods::default(), app_cursor) {
                    self.send(b);
                }
            }
        } else {
            self.term.scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    /// What to draw: one shaped line per row, background runs and the cursor.
    fn layout(&self, window: &mut Window, palette: &Palette, focused: bool) -> Frame {
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        let font = gpui::font(MONO);
        let mut bold_font = font.clone();
        bold_font.weight = gpui::FontWeight::BOLD;
        let mut rows: Vec<Vec<Cell>> = vec![Vec::new(); self.size.rows];
        for item in content.display_iter {
            let row = item.point.line.0 + offset;
            if row < 0 || row as usize >= rows.len() {
                continue;
            }
            let cell = item.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let mut fg = palette.resolve(cell.fg, content.colors, true, cell.flags);
            let mut bg = palette.resolve(cell.bg, content.colors, false, cell.flags);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = fg.opacity(0.66);
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            let selected = content
                .selection
                .as_ref()
                .is_some_and(|s| s.contains(item.point));
            if selected {
                bg = palette.selection;
            }
            rows[row as usize].push(Cell {
                col: item.point.column.0,
                c: cell.c,
                fg,
                bg,
                bold: cell.flags.contains(Flags::BOLD),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                wide: cell.flags.contains(Flags::WIDE_CHAR),
            });
        }
        let mut lines = Vec::new();
        let mut backgrounds = Vec::new();
        for (r, cells) in rows.iter().enumerate() {
            // Runs break where the style changes, and after a wide character so the
            // next run starts at its own column.
            let mut start = 0;
            while start < cells.len() {
                let first = &cells[start];
                let mut end = start + 1;
                while end < cells.len()
                    && !cells[end - 1].wide
                    && cells[end].col == cells[end - 1].col + 1
                    && cells[end].same_style(first)
                {
                    end += 1;
                }
                let group = &cells[start..end];
                if first.bg != palette.background {
                    let width = group
                        .iter()
                        .map(|c| if c.wide { 2 } else { 1 })
                        .sum::<usize>();
                    backgrounds.push((r, first.col, width, first.bg));
                }
                let text: String = group
                    .iter()
                    .map(|c| if c.c == '\0' { ' ' } else { c.c })
                    .collect();
                if !text.trim().is_empty() {
                    let f = if first.bold {
                        bold_font.clone()
                    } else {
                        font.clone()
                    };
                    let underline = first.underline.then(|| UnderlineStyle {
                        color: Some(first.fg),
                        thickness: px(1.),
                        wavy: false,
                    });
                    let shaped = window.text_system().shape_line(
                        SharedString::from(text.clone()),
                        px(FONT_SIZE),
                        &[run(text.len(), f, first.fg, underline)],
                        None,
                    );
                    lines.push((r, first.col, shaped));
                }
                start = end;
            }
        }
        let cursor = content.mode.contains(TermMode::SHOW_CURSOR).then(|| {
            let p = content.cursor.point;
            (p.line.0 + offset, p.column.0)
        });
        let cursor = cursor
            .filter(|(r, _)| *r >= 0 && (*r as usize) < self.size.rows && self.ended.is_none())
            .map(|(r, c)| (r as usize, c, focused));
        Frame {
            lines,
            backgrounds,
            cursor,
        }
    }
}

fn run(len: usize, font: gpui::Font, color: Hsla, underline: Option<UnderlineStyle>) -> TextRun {
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline,
        strikethrough: None,
    }
}

#[derive(Clone)]
struct Cell {
    col: usize,
    c: char,
    fg: Hsla,
    bg: Hsla,
    bold: bool,
    underline: bool,
    wide: bool,
}

impl Cell {
    fn same_style(&self, o: &Cell) -> bool {
        self.fg == o.fg && self.bg == o.bg && self.bold == o.bold && self.underline == o.underline
    }
}

struct Frame {
    /// (row, column, text)
    lines: Vec<(usize, usize, gpui::ShapedLine)>,
    /// (row, column, width in cells, colour)
    backgrounds: Vec<(usize, usize, usize, Hsla)>,
    /// (row, column, focused)
    cursor: Option<(usize, usize, bool)>,
}

/// The ANSI palette and default colours, per light or dark theme.
pub struct Palette {
    ansi: [Rgb; 16],
    pub foreground: Hsla,
    pub background: Hsla,
    selection: Hsla,
    cursor: Hsla,
}

const fn rgb(v: u32) -> Rgb {
    Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    }
}

const DARK: [Rgb; 16] = [
    rgb(0x1d1f21),
    rgb(0xe06c75),
    rgb(0x98c379),
    rgb(0xe5c07b),
    rgb(0x61afef),
    rgb(0xc678dd),
    rgb(0x56b6c2),
    rgb(0xc8ccd4),
    rgb(0x5c6370),
    rgb(0xff7b86),
    rgb(0xb5e890),
    rgb(0xffd68a),
    rgb(0x7cc4ff),
    rgb(0xde9bf0),
    rgb(0x6fd3df),
    rgb(0xffffff),
];

const LIGHT: [Rgb; 16] = [
    rgb(0x383a42),
    rgb(0xc8323b),
    rgb(0x3f8a2a),
    rgb(0x9a6a00),
    rgb(0x2f6fed),
    rgb(0x9b3fbf),
    rgb(0x0f8a96),
    rgb(0xa0a1a7),
    rgb(0x696c77),
    rgb(0xe4414b),
    rgb(0x50a83a),
    rgb(0xb8860b),
    rgb(0x4a86f7),
    rgb(0xb256d6),
    rgb(0x16a3b0),
    rgb(0x202227),
];

fn hsla(c: Rgb) -> Hsla {
    gpui::rgb((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)).into()
}

fn to_rgb(h: Hsla) -> Rgb {
    let c = h.to_rgb();
    Rgb {
        r: (c.r * 255.) as u8,
        g: (c.g * 255.) as u8,
        b: (c.b * 255.) as u8,
    }
}

impl Palette {
    pub fn for_theme(t: &Theme) -> Self {
        Palette {
            ansi: if t.dark { DARK } else { LIGHT },
            foreground: t.text.into(),
            background: t.bg.into(),
            selection: gpui::rgba(0x2f6fed55).into(),
            cursor: t.accent.into(),
        }
    }

    /// For answering colour queries outside a paint.
    fn current() -> Self {
        // Queries are rare; the dark palette's indices answer them well enough.
        Palette {
            ansi: DARK,
            foreground: hsla(rgb(0xd7dae0)),
            background: hsla(rgb(0x16181d)),
            selection: gpui::rgba(0x2f6fed55).into(),
            cursor: hsla(rgb(0x2f6fed)),
        }
    }

    fn resolve(
        &self,
        c: Color,
        overrides: &alacritty_terminal::term::color::Colors,
        fg: bool,
        flags: Flags,
    ) -> Hsla {
        match c {
            Color::Spec(rgb) => hsla(rgb),
            Color::Indexed(i) => {
                let mut i = usize::from(i);
                // Bold text in one of the 8 base colours shows bright.
                if fg && i < 8 && flags.contains(Flags::BOLD) {
                    i += 8;
                }
                hsla(overrides[i].unwrap_or_else(|| rgb_for_index(i, self)))
            }
            Color::Named(n) => {
                if let Some(o) = overrides[n] {
                    return hsla(o);
                }
                let idx = n as usize;
                if idx < 16 {
                    let idx = if fg && idx < 8 && flags.contains(Flags::BOLD) {
                        idx + 8
                    } else {
                        idx
                    };
                    return hsla(self.ansi[idx]);
                }
                match n {
                    NamedColor::Background => self.background,
                    NamedColor::Cursor => self.cursor,
                    NamedColor::DimForeground => self.foreground.opacity(0.66),
                    NamedColor::DimBlack
                    | NamedColor::DimRed
                    | NamedColor::DimGreen
                    | NamedColor::DimYellow
                    | NamedColor::DimBlue
                    | NamedColor::DimMagenta
                    | NamedColor::DimCyan
                    | NamedColor::DimWhite => {
                        let base = n as usize - NamedColor::DimBlack as usize;
                        hsla(self.ansi[base]).opacity(0.66)
                    }
                    _ => self.foreground,
                }
            }
        }
    }
}

/// The 256-colour table: 16 ANSI, a 6×6×6 cube, then 24 greys. Past 255, the defaults.
fn rgb_for_index(i: usize, p: &Palette) -> Rgb {
    match i {
        0..=15 => p.ansi[i],
        16..=231 => {
            let i = i - 16;
            let step = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
            Rgb {
                r: step(i / 36),
                g: step((i / 6) % 6),
                b: step(i % 6),
            }
        }
        232..=255 => {
            let v = (8 + (i - 232) * 10) as u8;
            Rgb { r: v, g: v, b: v }
        }
        256 => to_rgb(p.foreground),
        257 => to_rgb(p.background),
        _ => to_rgb(p.cursor),
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        let palette = Palette::for_theme(&t);
        let this = cx.entity();
        div()
            .id("terminal")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .p(px(PAD))
            .bg(palette.background)
            .cursor(gpui::CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let cell = Terminal::measure(window);
                        let focused = this.read(cx).focus.is_focused(window);
                        this.update(cx, |term, _| {
                            term.fit(bounds, cell);
                            term.layout(window, &palette, focused)
                        })
                    },
                    move |bounds, frame: Frame, window, cx| {
                        let (cw, ch) = Terminal::measure(window);
                        let at = |r: usize, c: usize| {
                            point(bounds.left() + cw * c as f32, bounds.top() + ch * r as f32)
                        };
                        for (r, c, w, colour) in &frame.backgrounds {
                            window.paint_quad(fill(
                                Bounds::new(at(*r, *c), size(cw * *w as f32, ch)),
                                *colour,
                            ));
                        }
                        if let Some((r, c, focused)) = frame.cursor {
                            let b = Bounds::new(at(r, c), size(cw, ch));
                            let colour: Hsla = t.accent.into();
                            if focused {
                                window.paint_quad(fill(b, colour.opacity(0.55)));
                            } else {
                                window.paint_quad(gpui::outline(
                                    b,
                                    colour,
                                    gpui::BorderStyle::Solid,
                                ));
                            }
                        }
                        for (r, c, line) in &frame.lines {
                            let _ =
                                line.paint(at(*r, *c), ch, gpui::TextAlign::Left, None, window, cx);
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_cube_and_greys() {
        let p = Palette::current();
        assert_eq!(rgb_for_index(1, &p), DARK[1]);
        let c = rgb_for_index(16, &p);
        assert_eq!((c.r, c.g, c.b), (0, 0, 0));
        let c = rgb_for_index(231, &p);
        assert_eq!((c.r, c.g, c.b), (255, 255, 255));
        let c = rgb_for_index(232, &p);
        assert_eq!((c.r, c.g, c.b), (8, 8, 8));
    }
}
