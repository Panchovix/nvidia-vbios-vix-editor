//! Scroll damage coalescing wrapper for `iced`'s `tiny-skia` software renderer.
//!
//! When a tall `scrollable` scrolls, `iced_graphics::damage::group` can split per-row quad and
//! text diffs into 40-80 overlapping damage rectangles (summed area >2x the viewport). Each
//! damage rectangle re-runs `tiny-skia`'s clip mask and rasterizer over intersecting primitives.
//!
//! `CoalesceScrollDamage` wraps a `scrollable` and toggles its draw-time clip viewport height by
//! a sub-pixel epsilon (`1e-3` logical px) **only** when scroll input occurred since the previous
//! draw. That hits `iced_tiny_skia::Layer::damage`'s `previous.bounds != current.bounds` fast path,
//! collapsing dozens of fragmented damage rectangles into a single viewport-wide redraw while
//! staying below `tiny-skia`'s 1/64 px (`FDot6`) rasterization granularity (zero visual change).
//! When idle (hover, typing, static frames), the viewport is untouched so static damage stays `0`.

use std::sync::atomic::{AtomicBool, Ordering};

use iced::advanced::layout::{self, Layout, Limits};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::{mouse, touch, window, Element, Event, Length, Rectangle, Size, Vector};

/// Sub-pixel height perturbation (`1e-3` logical px):
/// - Strictly larger than `f32` ULP for display heights up to 8192 logical px, so
///   `previous.bounds != current.bounds` always holds when toggled.
/// - Strictly smaller than half of `tiny-skia`'s `FDot6` sub-pixel step (`1/128 = 0.0078125` px)
///   even at 4x HiDPI, producing pixel-identical output.
const COALESCE_HEIGHT_EPSILON: f32 = 1e-3;

/// Width from the right edge of the scrollable treated as the vertical scrollbar grab zone.
const SCROLLBAR_EDGE_WIDTH: f32 = 24.0;

#[derive(Default)]
struct CoalesceState {
    parity: bool,
    /// Ensures multiple scroll events batched before a single `draw()` flip `parity` exactly once.
    toggled_before_draw: AtomicBool,
    scrollbar_dragging: bool,
    touch_scrolling: bool,
    auto_scrolling: bool,
}

impl CoalesceState {
    fn mark_scrolled(&mut self) {
        if !self.toggled_before_draw.swap(true, Ordering::Relaxed) {
            self.parity = !self.parity;
        }
    }
}

fn is_over_scrollbar_edge(cursor: mouse::Cursor, bounds: Rectangle) -> bool {
    cursor
        .position_over(bounds)
        .is_some_and(|pos| pos.x >= bounds.x + bounds.width - SCROLLBAR_EDGE_WIDTH)
}

/// Transparent wrapper widget that coalesces `tiny-skia` damage rectangles during scrolling.
pub struct CoalesceScrollDamage<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
}

impl<'a, Message, Theme, Renderer> CoalesceScrollDamage<'a, Message, Theme, Renderer> {
    /// Wraps `content` (typically the main `scrollable`) in a damage-coalescing pass-through widget.
    pub fn new(content: impl Into<Element<'a, Message, Theme, Renderer>>) -> Self {
        Self {
            content: content.into(),
        }
    }
}

/// Convenience constructor wrapping an element in [`CoalesceScrollDamage`].
pub fn coalesce_scroll_damage<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> CoalesceScrollDamage<'a, Message, Theme, Renderer> {
    CoalesceScrollDamage::new(content)
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for CoalesceScrollDamage<'_, Message, Theme, Renderer>
where
    Renderer: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<CoalesceState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(CoalesceState::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let was_captured = shell.is_event_captured();
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let captured_here = !was_captured && shell.is_event_captured();
        let state = tree.state.downcast_mut::<CoalesceState>();
        let bounds = layout.bounds();

        match event {
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                state.auto_scrolling = false;
                if captured_here {
                    state.mark_scrolled();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.auto_scrolling = false;
                if captured_here && is_over_scrollbar_edge(cursor, bounds) {
                    state.scrollbar_dragging = true;
                    state.mark_scrolled();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.scrollbar_dragging = false;
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.scrollbar_dragging && captured_here => {
                state.mark_scrolled();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if state.auto_scrolling {
                    state.auto_scrolling = false;
                } else if captured_here && cursor.is_over(bounds) {
                    state.auto_scrolling = true;
                    state.mark_scrolled();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(_)) => {
                state.auto_scrolling = false;
            }
            Event::Touch(touch::Event::FingerPressed { .. }) => {
                state.auto_scrolling = false;
                if captured_here && cursor.is_over(bounds) {
                    state.touch_scrolling = true;
                    state.mark_scrolled();
                }
            }
            Event::Touch(touch::Event::FingerMoved { .. }) => {
                if captured_here && (state.touch_scrolling || cursor.is_over(bounds)) {
                    state.mark_scrolled();
                }
            }
            Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => {
                state.touch_scrolling = false;
            }
            Event::Keyboard(_) => {
                state.auto_scrolling = false;
            }
            Event::Window(window::Event::RedrawRequested(_)) if state.auto_scrolling => {
                state.mark_scrolled();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<CoalesceState>();
        state.toggled_before_draw.store(false, Ordering::Relaxed);

        let effective_vp = if state.parity {
            if let Some(vis) = layout.bounds().intersection(viewport) {
                Rectangle {
                    height: (vis.height - COALESCE_HEIGHT_EPSILON).max(1.0),
                    ..vis
                }
            } else {
                *viewport
            }
        } else {
            *viewport
        };

        self.content
            .as_widget()
            .draw(&tree.children[0], renderer, theme, style, layout, cursor, &effective_vp);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

impl<'a, Message, Theme, Renderer> From<CoalesceScrollDamage<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(widget: CoalesceScrollDamage<'a, Message, Theme, Renderer>) -> Self {
        Self::new(widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_state_toggles_once_per_draw_frame() {
        let mut state = CoalesceState::default();
        assert!(!state.parity);

        // Multiple scroll events before draw toggle parity exactly once.
        state.mark_scrolled();
        state.mark_scrolled();
        state.mark_scrolled();
        assert!(state.parity);

        // Draw resets the per-frame latch without changing parity.
        state.toggled_before_draw.store(false, Ordering::Relaxed);
        assert!(state.parity);

        // Next scroll frame toggles parity back to false.
        state.mark_scrolled();
        state.mark_scrolled();
        assert!(!state.parity);
    }

    #[test]
    fn epsilon_is_distinct_in_f32_for_high_res_heights() {
        for height in [400.0_f32, 920.0, 1440.0, 2160.0, 4096.0] {
            assert_ne!(height - COALESCE_HEIGHT_EPSILON, height);
        }
    }
}
