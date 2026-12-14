//! Slim scrollbars over the app's scroll areas (spec UI): shown only while the area
//! overflows, and draggable.

use gpui::{
    Bounds, Context, DispatchPhase, Div, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, SharedString, canvas, div, fill, point, prelude::*,
    px, size,
};

use crate::app::KubeHuman;
use crate::theme::Theme;

/// The scroll handle under a virtual list.
pub fn base(h: &gpui::UniformListScrollHandle) -> ScrollHandle {
    h.0.borrow().base_handle.clone()
}

const WIDTH: f32 = 5.;
const INSET: f32 = 2.;
const MIN_THUMB: f32 = 24.;

/// A thumb being dragged: where it started and how far the content moves per pixel.
pub struct ThumbDrag {
    id: SharedString,
    handle: ScrollHandle,
    vertical: bool,
    from: f32,
    offset: f32,
    per_px: f32,
    max: f32,
}

/// Thumb length and position along one axis, or `None` when it doesn't overflow.
fn thumb(view: f32, max: f32, offset: f32) -> Option<(f32, f32, f32)> {
    if max < 0.5 || view <= 0. {
        return None;
    }
    let len = (view * view / (view + max)).clamp(MIN_THUMB.min(view), view);
    let travel = view - len;
    let pos = (-offset / max).clamp(0., 1.) * travel;
    Some((len, pos, if travel > 0. { max / travel } else { 0. }))
}

impl KubeHuman {
    /// Wraps a scroll area that tracks `handle` and lays its scrollbars over it. The
    /// thumbs are measured while painting, after the area itself, so they match this frame.
    pub(crate) fn scrollbars(
        &self,
        t: &Theme,
        id: impl Into<SharedString>,
        handle: &ScrollHandle,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        self.scrollbars_in(t, id, handle, content, None, cx)
    }

    /// [`Self::scrollbars`] for an area inside a scrolled pane (`viewport`): while the
    /// area runs past the pane's bottom, its horizontal bar sits on that edge instead.
    pub(crate) fn scrollbars_in(
        &self,
        t: &Theme,
        id: impl Into<SharedString>,
        handle: &ScrollHandle,
        content: impl IntoElement,
        viewport: Option<&ScrollHandle>,
        cx: &mut Context<Self>,
    ) -> Div {
        let viewport = viewport.cloned();
        let id: SharedString = id.into();
        let held = |vertical: bool| {
            self.thumb_drag
                .as_ref()
                .is_some_and(|d| d.vertical == vertical && d.id == id)
        };
        let colours = [false, true].map(|v| {
            let c = if held(v) { t.muted } else { t.faint };
            gpui::Rgba { a: 0.6, ..c }
        });
        let dragging = held(true) || held(false);
        let view = cx.entity().downgrade();
        let handle = handle.clone();
        let overlay = canvas(
            {
                let handle = handle.clone();
                move |bounds, _, _| {
                    let b = handle.bounds();
                    let max = handle.max_offset();
                    let off = handle.offset();
                    [true, false].map(|vertical| {
                        let (view, m, o) = if vertical {
                            (b.size.height, max.y, off.y)
                        } else {
                            (b.size.width, max.x, off.x)
                        };
                        let (len, pos, per_px) =
                            thumb(f32::from(view), f32::from(m), f32::from(o))?;
                        let o = bounds.origin;
                        let mut bottom = o.y + bounds.size.height;
                        if !vertical && let Some(vp) = &viewport {
                            let vb = vp.bounds();
                            let edge = vb.origin.y + vb.size.height;
                            if o.y >= edge {
                                return None;
                            }
                            bottom = bottom.min(edge);
                        }
                        let rect = if vertical {
                            Bounds::new(
                                point(o.x + bounds.size.width - px(WIDTH + INSET), o.y + px(pos)),
                                size(px(WIDTH), px(len)),
                            )
                        } else {
                            Bounds::new(
                                point(o.x + px(pos), bottom - px(WIDTH + INSET)),
                                size(px(len), px(WIDTH)),
                            )
                        };
                        Some((vertical, rect, per_px, f32::from(m)))
                    })
                }
            },
            move |_, thumbs, window, _| {
                // While this area's thumb is held, follow the mouse anywhere in the
                // window, even over a sheet that occludes the root view.
                if dragging {
                    let v = view.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let _ = v.update(cx, |this, cx| {
                            if ev.pressed_button == Some(MouseButton::Left) {
                                this.drag_thumb(ev.position, cx);
                            } else if this.end_thumb() {
                                cx.notify();
                            }
                        });
                    });
                    let v = view.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = v.update(cx, |this, cx| {
                                if this.end_thumb() {
                                    cx.notify();
                                }
                            });
                        }
                    });
                }
                for (vertical, rect, per_px, max) in thumbs.into_iter().flatten() {
                    window.paint_quad(
                        fill(rect, colours[vertical as usize]).corner_radii(px(WIDTH / 2.)),
                    );
                    // A slightly wider target than the thumb, so it's easy to grab.
                    let target = rect.dilate(px(3.));
                    let view = view.clone();
                    let handle = handle.clone();
                    let id = id.clone();
                    window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                        if phase != DispatchPhase::Bubble
                            || ev.button != MouseButton::Left
                            || !target.contains(&ev.position)
                        {
                            return;
                        }
                        cx.stop_propagation();
                        let at = |p: Point<Pixels>| f32::from(if vertical { p.y } else { p.x });
                        let drag = ThumbDrag {
                            id: id.clone(),
                            handle: handle.clone(),
                            vertical,
                            from: at(ev.position),
                            offset: at(handle.offset()),
                            per_px,
                            max,
                        };
                        let _ = view.update(cx, |this, cx| {
                            this.thumb_drag = Some(drag);
                            cx.notify();
                        });
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .child(content)
            .child(overlay)
    }

    /// Mouse moved with a thumb held: scroll its area to match.
    pub(crate) fn drag_thumb(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(d) = &self.thumb_drag else { return };
        let now = f32::from(if d.vertical { at.y } else { at.x });
        let next = (d.offset - (now - d.from) * d.per_px).clamp(-d.max, 0.);
        let cur = d.handle.offset();
        d.handle.set_offset(if d.vertical {
            point(cur.x, px(next))
        } else {
            point(px(next), cur.y)
        });
        cx.notify();
    }

    pub(crate) fn end_thumb(&mut self) -> bool {
        self.thumb_drag.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::thumb;

    #[test]
    fn thumb_tracks_offset() {
        assert_eq!(thumb(100., 0., 0.), None);
        let (len, top, _) = thumb(100., 100., 0.).unwrap();
        assert_eq!((len, top), (50., 0.));
        let (_, bottom, per_px) = thumb(100., 100., -100.).unwrap();
        assert_eq!((bottom, per_px), (50., 2.));
        // Very long content keeps a grabbable thumb.
        assert_eq!(thumb(100., 100_000., 0.).unwrap().0, 24.);
    }
}
