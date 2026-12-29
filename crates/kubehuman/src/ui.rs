//! Small building blocks so every screen shares one look.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, Context, Div, ElementId, FontWeight,
    HighlightStyle, SharedString, Stateful, StyledText, Transformation, Window, div, percentage,
    prelude::*, px, svg,
};

use crate::theme::{MONO, Theme};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
}

pub fn button(
    t: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
) -> Stateful<Div> {
    button_base(t, id, kind).child(label.into())
}

fn button_base(t: &Theme, id: impl Into<ElementId>, kind: ButtonKind) -> Stateful<Div> {
    let (bg, fg, border, hover) = match kind {
        ButtonKind::Primary => (t.accent, t.accent_text, t.accent, t.accent),
        ButtonKind::Secondary => (t.raised, t.text, t.border_strong, t.hover),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap_1()
        .h(px(26.))
        .px(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| {
            if kind == ButtonKind::Primary {
                s.opacity(0.9)
            } else {
                s.bg(hover)
            }
        })
}

/// A secondary [`button`] with an icon before its label.
pub fn icon_label_button(
    t: &Theme,
    id: impl Into<ElementId>,
    icon: Icon,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    button_base(t, id, ButtonKind::Secondary)
        .gap(px(6.))
        .child(svg().path(icon.path()).size(px(13.)).text_color(t.text))
        .child(label.into())
}

/// A small rounded tag, e.g. a resource kind.
pub fn badge(text: impl Into<SharedString>, fg: gpui::Rgba, bg: gpui::Rgba) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

pub fn kind_badge(t: &Theme, kind: kh_core::Kind) -> Div {
    let (fg, bg) = match kind {
        kh_core::Kind::Secret => (t.warn, t.warn_soft),
        kh_core::Kind::ConfigMap => (t.accent, t.accent_soft),
        _ => (t.success, t.hover),
    };
    badge(kind.label(), fg, bg)
}

pub fn label(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.faint)
        .child(text.into())
}

pub fn mono(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(MONO)
        .text_size(px(12.))
        .child(text.into())
}

/// A dot row used to mask secret values (R6).
pub fn mask(t: &Theme) -> Div {
    mono("••••••••••••").text_color(t.faint)
}

/// Text with highlighted ranges (search matches).
pub fn highlighted(t: &Theme, text: String, ranges: Vec<Range<usize>>) -> AnyElement {
    let style = HighlightStyle {
        background_color: Some(t.highlight.into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(text)
        .with_highlights(ranges.into_iter().map(|r| (r, style)))
        .into_any_element()
}

/// Colours for YAML tokens (browse B6).
pub fn yaml_highlights(
    t: &Theme,
    tokens: &[(Range<usize>, kh_core::yaml_syntax::YamlToken)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    use kh_core::yaml_syntax::YamlToken as Y;
    tokens
        .iter()
        .map(|(r, k)| {
            let c = match k {
                Y::Key => t.syn_key,
                Y::String => t.syn_string,
                Y::Number => t.syn_number,
                Y::Literal => t.syn_literal,
                Y::Punct | Y::Comment => t.faint,
            };
            (
                r.clone(),
                HighlightStyle {
                    color: Some(c.into()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// Colours for a shell command (browse B6b), same palette as YAML.
pub fn shell_highlights(
    t: &Theme,
    tokens: &[(Range<usize>, kh_core::commands::ShellToken)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    use kh_core::commands::ShellToken as S;
    tokens
        .iter()
        .map(|(r, k)| {
            let (c, weight) = match k {
                S::Command => (t.syn_literal, Some(FontWeight::SEMIBOLD)),
                S::Flag => (t.syn_key, None),
                S::Value => (t.syn_string, None),
                S::Port => (t.syn_number, Some(FontWeight::SEMIBOLD)),
                S::Punct => (t.faint, None),
            };
            (
                r.clone(),
                HighlightStyle {
                    color: Some(c.into()),
                    font_weight: weight,
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// Lays a selection over sorted, non-overlapping base highlights, splitting
/// ranges so the result stays sorted and non-overlapping.
pub fn merge_highlights(
    base: &[(Range<usize>, HighlightStyle)],
    sel: Option<(Range<usize>, HighlightStyle)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some((sr, ss)) = sel.filter(|(r, _)| !r.is_empty()) else {
        return base.to_vec();
    };
    let mut cuts: Vec<usize> = base
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .chain([sr.start, sr.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    let mut bi = 0;
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        while bi < base.len() && base[bi].0.end <= a {
            bi += 1;
        }
        let under = base.get(bi).filter(|(r, _)| r.start <= a).map(|(_, s)| *s);
        let in_sel = sr.start <= a && b <= sr.end;
        let style = match (under, in_sel) {
            (Some(mut s), true) => {
                s.background_color = ss.background_color;
                s
            }
            (Some(s), false) => s,
            (None, true) => ss,
            (None, false) => continue,
        };
        out.push((a..b, style));
    }
    out
}

pub fn divider(t: &Theme) -> Div {
    div().h(px(1.)).w_full().bg(t.border)
}

pub fn checkbox(t: &Theme, checked: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { t.accent } else { t.border_strong })
        .bg(if checked { t.accent } else { t.surface })
        .text_color(t.accent_text)
        .text_size(px(10.))
        .when(checked, |d| d.child("✓"))
}

/// A plain text tooltip.
pub struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::for_appearance(window.appearance());
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(5.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .text_color(t.text)
            .text_size(px(11.))
            .shadow_md()
            .child(self.0.clone())
    }
}

pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}

/// A tooltip with text built at render time.
pub fn tip_text(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

#[derive(Clone, Copy)]
pub enum Icon {
    Eye,
    EyeOff,
    Copy,
    Refresh,
    Search,
    Server,
    Layers,
    Database,
    Clock,
    File,
    Key,
    Network,
    Puzzle,
    Close,
    Settings,
    Gauge,
    HardDrive,
    Chart,
    Download,
    Back,
    Forward,
    Expand,
    Collapse,
    Warn,
    Follow,
    Order,
    SortDesc,
    Star,
    StarFilled,
    Loader,
    Job,
    Box,
    /// Manage M8.
    Pencil,
    /// Manage M8b.
    Trash,
    /// Manage M13.
    Play,
    /// Workload-actions WA1.
    Pause,
    Resume,
    /// Workload-actions WA4.
    Scale,
    /// Diagnose DG4.
    Undo,
    /// Helm HE1.
    Helm,
    /// Manage M12.
    Restart,
    /// Logs L14.
    Logs,
    /// Port forward P1.
    Stop,
    /// Exec X1.
    Terminal,
    /// Exec X4: hide a shell.
    Minimize,
}

impl Icon {
    pub fn path(self) -> &'static str {
        match self {
            Icon::Eye => "icons/eye.svg",
            Icon::EyeOff => "icons/eye-off.svg",
            Icon::Copy => "icons/copy.svg",
            Icon::Refresh => "icons/refresh.svg",
            Icon::Search => "icons/search.svg",
            Icon::Server => "icons/server.svg",
            Icon::Layers => "icons/layers.svg",
            Icon::Database => "icons/database.svg",
            Icon::Clock => "icons/clock.svg",
            Icon::File => "icons/file.svg",
            Icon::Key => "icons/key.svg",
            Icon::Network => "icons/network.svg",
            Icon::Puzzle => "icons/puzzle.svg",
            Icon::Close => "icons/x.svg",
            Icon::Settings => "icons/sliders.svg",
            Icon::Gauge => "icons/gauge.svg",
            Icon::HardDrive => "icons/hard-drive.svg",
            Icon::Chart => "icons/chart.svg",
            Icon::Download => "icons/download.svg",
            Icon::Back => "icons/chevron-left.svg",
            Icon::Forward => "icons/chevron-right.svg",
            Icon::Expand => "icons/chevron-down.svg",
            Icon::Collapse => "icons/chevron-up.svg",
            Icon::Warn => "icons/triangle-alert.svg",
            Icon::Follow => "icons/arrow-down-to-line.svg",
            Icon::Order => "icons/arrow-up-down.svg",
            Icon::SortDesc => "icons/arrow-down.svg",
            Icon::Star => "icons/star.svg",
            Icon::StarFilled => "icons/star-filled.svg",
            Icon::Loader => "icons/loader.svg",
            Icon::Job => "icons/circle-play.svg",
            Icon::Box => "icons/box.svg",
            Icon::Pencil => "icons/pencil.svg",
            Icon::Trash => "icons/trash.svg",
            Icon::Play => "icons/play.svg",
            Icon::Pause => "icons/pause.svg",
            Icon::Resume => "icons/resume.svg",
            Icon::Scale => "icons/scale.svg",
            Icon::Undo => "icons/undo.svg",
            Icon::Helm => "icons/helm.svg",
            Icon::Stop => "icons/square.svg",
            Icon::Terminal => "icons/terminal.svg",
            Icon::Minimize => "icons/minus.svg",
            Icon::Restart => "icons/rotate-ccw.svg",
            Icon::Logs => "icons/logs.svg",
        }
    }
}

/// A spinning arc: something is loading.
pub fn spinner(id: impl Into<ElementId>, size: f32, color: gpui::Rgba) -> AnyElement {
    svg()
        .flex_none()
        .path(Icon::Loader.path())
        .size(px(size))
        .text_color(color)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(800)).repeat(),
            |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

/// A warning: the alert icon, then the message, in the warn colour.
pub fn warn_line(t: &Theme, size: f32, message: impl IntoElement) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(size))
        .text_color(t.warn)
        .child(
            svg()
                .path(Icon::Warn.path())
                .flex_none()
                .mt(px(size * 0.2))
                .size(px(size + 1.))
                .text_color(t.warn),
        )
        .child(div().flex_1().min_w(px(0.)).child(message))
}

/// A square icon-only button with a tooltip.
pub fn icon_button(
    t: &Theme,
    id: impl Into<ElementId>,
    icon: Icon,
    tooltip: &'static str,
) -> Stateful<Div> {
    let (muted, text, hover) = (t.muted, t.text, t.hover);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(6.))
        .text_color(muted)
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(text))
        .tooltip(tip(tooltip))
        .child(svg().path(icon.path()).size(px(15.)).text_color(muted))
}

/// A clickable column title that sorts by it: the active one is accented with a
/// down arrow, the others show a faint up-down arrow.
pub fn sort_title(
    t: &Theme,
    id: &'static str,
    label: &'static str,
    on: bool,
    tooltip: &'static str,
) -> Stateful<Div> {
    let colour = if on { t.accent } else { t.faint };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .h(px(20.))
        .cursor_pointer()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colour)
        .hover(|s| s.text_color(t.text))
        .tooltip(tip(tooltip))
        .child(label)
        .child(
            svg()
                .path(if on { Icon::SortDesc } else { Icon::Order }.path())
                .size(px(10.))
                .text_color(colour),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_splits_base_ranges() {
        let red = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let sel = HighlightStyle {
            background_color: Some(gpui::black()),
            ..Default::default()
        };
        let base = vec![(0..4, red), (6..10, red)];
        let out = merge_highlights(&base, Some((2..8, sel)));
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, vec![0..2, 2..4, 4..6, 6..8, 8..10]);
        assert_eq!(out[1].1.font_weight, Some(FontWeight::BOLD));
        assert!(out[1].1.background_color.is_some());
        assert!(out[2].1.font_weight.is_none() && out[2].1.background_color.is_some());
        assert!(out[4].1.background_color.is_none());
        assert_eq!(merge_highlights(&base, None).len(), 2);
    }
}
