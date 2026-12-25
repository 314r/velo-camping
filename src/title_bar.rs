use crate::{config::BASE_REM_SIZE, look::MAC, macos};
use gpui::{Div, MouseButton, Pixels, Point, TitlebarOptions, Window, point, prelude::*, px};
use std::{cell::Cell, rc::Rc};

pub const DRAWN: bool = MAC;
pub const BAR_HEIGHT: f32 = 2.75;

use crate::{
    assets::{IconName, icon},
    theme::ActiveTheme,
    ui::{ButtonVariant, button},
};
use gpui::{
    App, CursorStyle, Decorations, ElementId, MAX_BUTTONS_PER_SIDE, ResizeEdge, Stateful,
    WindowButton, WindowButtonLayout, WindowControls, div, rems,
};

const BUTTONS_WIDTH: f32 = 3. * 14. + 2. * 6.;
const BUTTONS_HEIGHT: f32 = 14.;
const BUTTONS_LEFT: f32 = 16.;
const AFTER_BUTTONS: f32 = 24.;
const RESIZE_EDGE_PX: f32 = 5.;
const RESIZE_CORNER_PX: f32 = 10.;

pub fn options() -> Option<TitlebarOptions> {
    DRAWN.then(|| TitlebarOptions {
        title: None,
        appears_transparent: true,
        traffic_light_position: Some(buttons_at(px(BAR_HEIGHT * BASE_REM_SIZE))),
    })
}

pub fn has_client_decorations(window: &Window) -> bool {
    !MAC && matches!(window.window_decorations(), Decorations::Client { .. })
}

fn buttons_at(bar_height: Pixels) -> Point<Pixels> {
    point(
        px(BUTTONS_LEFT),
        ((bar_height - px(BUTTONS_HEIGHT)) / 2.).round(),
    )
}

fn resolve_client_buttons(
    layout: Option<WindowButtonLayout>,
    controls: WindowControls,
) -> (Vec<WindowButton>, Vec<WindowButton>) {
    let layout = layout.unwrap_or(WindowButtonLayout {
        left: [None; MAX_BUTTONS_PER_SIDE],
        right: [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ],
    });
    let allowed = |btn: WindowButton| match btn {
        WindowButton::Minimize => controls.minimize,
        WindowButton::Maximize => controls.maximize,
        WindowButton::Close => true,
    };
    let left: Vec<WindowButton> = layout
        .left
        .into_iter()
        .flatten()
        .filter(|&btn| allowed(btn))
        .collect();
    let mut right: Vec<WindowButton> = layout
        .right
        .into_iter()
        .flatten()
        .filter(|&btn| allowed(btn))
        .collect();
    if left.is_empty() && right.is_empty() {
        right.push(WindowButton::Close);
    }
    (left, right)
}

fn render_window_buttons(
    id_prefix: &'static str,
    buttons: Vec<WindowButton>,
    maximized: bool,
    cx: &App,
) -> Option<Div> {
    if buttons.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(rems(0.125))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(buttons.into_iter().map(|kind| {
                let (variant, label, glyph) = match kind {
                    WindowButton::Minimize => (
                        ButtonVariant::Secondary,
                        "Minimize",
                        icon(IconName::Minus).size(rems(0.875)),
                    ),
                    WindowButton::Maximize if maximized => (
                        ButtonVariant::Secondary,
                        "Restore",
                        icon(IconName::Copy).size(rems(0.75)),
                    ),
                    WindowButton::Maximize => (
                        ButtonVariant::Secondary,
                        "Maximize",
                        icon(IconName::Square).size(rems(0.72)),
                    ),
                    WindowButton::Close => (
                        ButtonVariant::Danger,
                        "Close",
                        icon(IconName::Close).size(rems(0.875)),
                    ),
                };
                button((ElementId::from(id_prefix), kind.id()), "", variant, cx)
                    .focusable(false)
                    .w(rems(1.75))
                    .h(rems(1.75))
                    .p_0()
                    .accessibility_label(label)
                    .child(glyph)
                    .on_click(move |_, window, _| match kind {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => window.remove_window(),
                    })
            })),
    )
}

pub fn client_controls_left(id_prefix: &'static str, window: &Window, cx: &App) -> Option<Div> {
    if !has_client_decorations(window) {
        return None;
    }
    let (left, _) = resolve_client_buttons(cx.button_layout(), window.window_controls());
    render_window_buttons(id_prefix, left, window.is_maximized(), cx)
}

pub fn client_controls_right(id_prefix: &'static str, window: &Window, cx: &App) -> Option<Div> {
    if !has_client_decorations(window) {
        return None;
    }
    let (_, right) = resolve_client_buttons(cx.button_layout(), window.window_controls());
    render_window_buttons(id_prefix, right, window.is_maximized(), cx)
}

fn resize_handle(edge: ResizeEdge, cursor: CursorStyle) -> Div {
    div()
        .absolute()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
}

pub fn frame_client_window(root: Stateful<Div>, window: &Window, cx: &App) -> Stateful<Div> {
    if MAC {
        return root;
    }
    let Decorations::Client { tiling } = window.window_decorations() else {
        return root;
    };
    let edge = px(RESIZE_EDGE_PX);
    let corner = px(RESIZE_CORNER_PX);
    root.relative()
        .border_color(cx.theme().border)
        .when(!tiling.top, |el| el.border_t_1())
        .when(!tiling.bottom, |el| el.border_b_1())
        .when(!tiling.left, |el| el.border_l_1())
        .when(!tiling.right, |el| el.border_r_1())
        .when(!tiling.top, |el| {
            el.child(
                resize_handle(ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(corner)
                    .right(corner)
                    .h(edge),
            )
        })
        .when(!tiling.bottom, |el| {
            el.child(
                resize_handle(ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                    .bottom_0()
                    .left(corner)
                    .right(corner)
                    .h(edge),
            )
        })
        .when(!tiling.left, |el| {
            el.child(
                resize_handle(ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                    .left_0()
                    .top(corner)
                    .bottom(corner)
                    .w(edge),
            )
        })
        .when(!tiling.right, |el| {
            el.child(
                resize_handle(ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                    .right_0()
                    .top(corner)
                    .bottom(corner)
                    .w(edge),
            )
        })
        .when(!tiling.top && !tiling.left, |el| {
            el.child(
                resize_handle(ResizeEdge::TopLeft, CursorStyle::ResizeUpLeftDownRight)
                    .top_0()
                    .left_0()
                    .w(corner)
                    .h(corner),
            )
        })
        .when(!tiling.top && !tiling.right, |el| {
            el.child(
                resize_handle(ResizeEdge::TopRight, CursorStyle::ResizeUpRightDownLeft)
                    .top_0()
                    .right_0()
                    .w(corner)
                    .h(corner),
            )
        })
        .when(!tiling.bottom && !tiling.left, |el| {
            el.child(
                resize_handle(ResizeEdge::BottomLeft, CursorStyle::ResizeUpRightDownLeft)
                    .bottom_0()
                    .left_0()
                    .w(corner)
                    .h(corner),
            )
        })
        .when(!tiling.bottom && !tiling.right, |el| {
            el.child(
                resize_handle(ResizeEdge::BottomRight, CursorStyle::ResizeUpLeftDownRight)
                    .bottom_0()
                    .right_0()
                    .w(corner)
                    .h(corner),
            )
        })
}

#[derive(Default)]
pub struct TitleBar {
    placed: Option<Point<Pixels>>,
    pressed: Rc<Cell<bool>>,
}

impl TitleBar {
    pub fn place_buttons(&mut self, bar_height: Pixels, window: &Window) {
        let wanted = buttons_at(bar_height);
        if self.placed != Some(wanted) {
            self.placed = Some(wanted);
            macos::place_buttons(wanted, window);
        }
    }

    pub fn buttons_width(&self, window: &Window) -> Option<Pixels> {
        (DRAWN && !window.is_fullscreen()).then(|| px(BUTTONS_LEFT + BUTTONS_WIDTH + AFTER_BUTTONS))
    }

    pub fn drags(&self, area: Div) -> Div {
        let (pressed, moved, released, elsewhere) = (
            self.pressed.clone(),
            self.pressed.clone(),
            self.pressed.clone(),
            self.pressed.clone(),
        );
        area.on_mouse_down(MouseButton::Left, move |event, window, _| {
            if event.click_count == 2 {
                pressed.set(false);
                if DRAWN {
                    window.titlebar_double_click();
                } else if has_client_decorations(window) && window.window_controls().maximize {
                    window.zoom_window();
                }
            } else {
                pressed.set(true);
            }
        })
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            if has_client_decorations(window) && window.window_controls().window_menu {
                window.show_window_menu(event.position);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, _| released.set(false))
        .on_mouse_down_out(move |_, _, _| elsewhere.set(false))
        .on_mouse_move(move |_, window, _| {
            if moved.replace(false) {
                window.start_window_move();
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, VisualTestContext};

    #[test]
    fn resolve_client_buttons_defaults_to_right_side_controls() {
        let (left, right) = resolve_client_buttons(None, WindowControls::default());
        assert!(left.is_empty());
        assert_eq!(
            right,
            vec![
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close,
            ]
        );
    }

    #[test]
    fn resolve_client_buttons_respects_left_layout_and_capabilities() {
        let layout = WindowButtonLayout {
            left: [
                Some(WindowButton::Close),
                Some(WindowButton::Minimize),
                Some(WindowButton::Maximize),
            ],
            right: [None; MAX_BUTTONS_PER_SIDE],
        };
        let controls = WindowControls {
            minimize: false,
            maximize: true,
            fullscreen: false,
            window_menu: true,
        };
        let (left, right) = resolve_client_buttons(Some(layout), controls);
        assert_eq!(left, vec![WindowButton::Close, WindowButton::Maximize]);
        assert!(right.is_empty());
    }

    #[test]
    fn resolve_client_buttons_keeps_close_when_layout_is_empty() {
        let empty = WindowButtonLayout {
            left: [None; MAX_BUTTONS_PER_SIDE],
            right: [None; MAX_BUTTONS_PER_SIDE],
        };
        let (left, right) = resolve_client_buttons(Some(empty), WindowControls::default());
        assert!(left.is_empty());
        assert_eq!(right, vec![WindowButton::Close]);
    }

    #[gpui::test]
    fn client_control_wrapper_stops_drag_without_swallowing_click(cx: &mut TestAppContext) {
        struct Probe {
            title_bar: TitleBar,
            clicked: Rc<Cell<bool>>,
        }

        impl Render for Probe {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let clicked = self.clicked.clone();
                let controls = div()
                    .flex()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        button("probe-close", "X", ButtonVariant::Danger, cx)
                            .w(px(32.))
                            .h(px(32.))
                            .on_click(move |_, _, _| clicked.set(true)),
                    );
                self.title_bar
                    .drags(div().size_full().flex().child(controls))
            }
        }

        cx.update(|cx| {
            crate::theme::init(cx);
            crate::ui::init(cx);
        });
        let clicked = Rc::new(Cell::new(false));
        let clicked_ref = clicked.clone();
        let (view, cx) = cx.add_window_view(|_, _| Probe {
            title_bar: TitleBar::default(),
            clicked: clicked_ref,
        });
        let cx: &mut VisualTestContext = cx;
        cx.simulate_click(point(px(16.), px(16.)), gpui::Modifiers::default());
        assert!(clicked.get(), "button click inside wrapper must still fire");
        assert!(
            !view.read_with(cx, |v, _| v.title_bar.pressed.get()),
            "clicking a window button must not arm titlebar drag"
        );
    }
}
