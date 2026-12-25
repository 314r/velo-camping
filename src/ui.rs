use crate::{
    assets::{IconName, icon},
    theme::ActiveTheme,
};
use gpui::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement, Interactivity, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Point, Render, RenderOnce, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, StyleRefinement, Styled, UTF16Selection, Window, accesskit,
    anchored, canvas, deferred, div, fill, point, prelude::*, px, relative, rems, rgb, size,
};
use std::{ops::Range, rc::Rc, time::Duration};
use unicode_segmentation::UnicodeSegmentation;

const POPUP_PRIORITY: usize = 10;

gpui::actions!(camping_ui, [Cancel, Confirm, FocusNext, FocusPrev]);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("Dialog")),
        KeyBinding::new("enter", Confirm, Some("Dialog")),
        KeyBinding::new("escape", Cancel, Some("PopoverMenu")),
        KeyBinding::new("enter", Confirm, Some("PopoverMenu")),
        KeyBinding::new("tab", FocusNext, Some("FocusScope")),
        KeyBinding::new("shift-tab", FocusPrev, Some("FocusScope")),
    ]);
}

pub fn focus_scope(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .tab_group()
        .key_context("FocusScope")
        .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
        .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    Outline,
    #[default]
    Secondary,
    Accent,
    Danger,
}

impl ButtonVariant {
    pub const fn toggle(active: bool) -> Self {
        if active { Self::Accent } else { Self::Outline }
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type HoverHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    base: Stateful<Div>,
    disabled: bool,
    selected: bool,
    focusable: bool,
    selected_fill: Option<Hsla>,
    hover_fill: Option<Hsla>,
    hover_border: Option<Hsla>,
    pressed_fill: Option<Hsla>,
    on_click: Option<ClickHandler>,
    on_hover: Option<HoverHandler>,
}

impl Button {
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.aria_label(label);
        self
    }

    pub fn role(mut self, role: accesskit::Role) -> Self {
        self.base = self.base.role(role);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl InteractiveElement for Button {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for Button {
    fn on_hover(mut self, listener: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(listener));
        self
    }
}

impl RenderOnce for Button {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.selected
            && let Some(fill) = self.selected_fill
        {
            self.base = self.base.bg(fill);
        }
        if let Some(on_hover) = self.on_hover {
            self.base = self
                .base
                .on_hover(move |hovered, window, cx| on_hover(hovered, window, cx));
        }
        if self.disabled {
            return self.base.opacity(0.45);
        }

        let focus = if self.focusable {
            Some(
                window
                    .use_keyed_state((self.id.clone(), "btn-focus"), cx, |_, cx| {
                        cx.focus_handle()
                    })
                    .read(cx)
                    .clone(),
            )
        } else {
            None
        };

        let hover_fill = self.hover_fill;
        let hover_border = self.hover_border;
        let pressed_fill = self.pressed_fill;
        let apply_highlight = move |mut style: StyleRefinement| {
            if let Some(bg) = hover_fill {
                style = style.bg(bg);
            }
            if let Some(border) = hover_border {
                style = style.border_color(border);
            }
            style
        };

        let mut base = self
            .base
            .cursor_pointer()
            .when_some(focus, |base, focus| base.track_focus(&focus.tab_stop(true)))
            .hover(apply_highlight)
            .focus_visible(apply_highlight)
            .active(move |mut style| {
                if let Some(bg) = pressed_fill {
                    style = style.bg(bg);
                }
                style
            });

        if let Some(handler) = self.on_click {
            let key_handler = handler.clone();
            base = base
                .on_click(move |event, window, cx| handler(event, window, cx))
                .on_key_down(move |event, window, cx| {
                    if !event.keystroke.modifiers.modified()
                        && matches!(event.keystroke.key.as_str(), "enter" | "space")
                    {
                        cx.stop_propagation();
                        key_handler(&ClickEvent::default(), window, cx);
                    }
                });
        }
        base
    }
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    cx: &App,
) -> Button {
    let t = cx.theme();
    let corners = cx.corners();
    let id = id.into();
    let label = label.into();
    let (fg, bg, border, hover_fill, pressed_fill) = match variant {
        ButtonVariant::Outline => (
            t.foreground,
            t.foreground.opacity(0.),
            t.control_border(),
            t.hover_fill(),
            t.pressed_fill(),
        ),
        ButtonVariant::Secondary => (
            t.foreground,
            t.foreground.opacity(0.),
            t.foreground.opacity(0.),
            t.hover_fill(),
            t.pressed_fill(),
        ),
        ButtonVariant::Accent => (
            t.on_accent,
            t.accent,
            t.accent,
            t.accent.opacity(0.88),
            t.accent.opacity(0.75),
        ),
        ButtonVariant::Danger => (
            t.danger,
            t.foreground.opacity(0.),
            t.foreground.opacity(0.),
            t.hover_fill(),
            t.pressed_fill(),
        ),
    };
    let base = div()
        .id(id.clone())
        .role(accesskit::Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .py(rems(0.375))
        .px(rems(0.625))
        .gap(rems(0.375))
        .border_1()
        .rounded(corners.md)
        .border_color(border)
        .bg(bg)
        .font_family(t.mono_font.clone())
        .text_size(rems(0.75))
        .font_weight(if variant == ButtonVariant::Accent {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(fg)
        .when(!label.is_empty(), |button| button.child(label));
    Button {
        id,
        base,
        disabled: false,
        selected: false,
        focusable: true,
        selected_fill: Some(t.selected_fill()),
        hover_fill: Some(hover_fill),
        hover_border: Some(if variant == ButtonVariant::Accent {
            t.accent
        } else {
            t.focus_border()
        }),
        pressed_fill: Some(pressed_fill),
        on_click: None,
        on_hover: None,
    }
}

pub fn with_tooltip<T: StatefulInteractiveElement>(control: T, text: impl Into<SharedString>) -> T {
    let text = text.into();
    control
        .tooltip_show_delay(Duration::from_millis(400))
        .tooltip(move |_, cx| cx.new(|_| TooltipView(text.clone())).into())
}

struct TooltipView(SharedString);

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let corners = cx.corners();
        div()
            .max_w(rems(22.))
            .px(rems(0.625))
            .py(rems(0.375))
            .border_1()
            .rounded(corners.md)
            .border_color(t.control_border())
            .bg(t.background)
            .text_color(t.foreground)
            .font_family(t.mono_font.clone())
            .text_size(rems(0.6875))
            .child(self.0.clone())
    }
}

type DialogCloseHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ModalDialog {
    focus: FocusHandle,
    popup: Option<AnyElement>,
    request_close: Option<DialogCloseHandler>,
}

impl ModalDialog {
    pub fn popup(mut self, popup: impl IntoElement) -> Self {
        self.popup = Some(popup.into_any_element());
        self
    }

    pub fn request_close(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.request_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ModalDialog {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_cancel = self.request_close.clone();
        let on_backdrop = self.request_close;

        let backdrop = div()
            .id("dialog-backdrop")
            .absolute()
            .inset_0()
            .size_full()
            .bg(Hsla::from(rgb(0)).opacity(0.6))
            .occlude()
            .when_some(on_backdrop, |backdrop, close| {
                backdrop.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    close(&false, window, cx);
                })
            });

        div()
            .id("dialog-root")
            .role(accesskit::Role::Dialog)
            .key_context("Dialog")
            .track_focus(&self.focus)
            .tab_group()
            .absolute()
            .inset_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .on_action(move |_: &Cancel, window, cx| {
                cx.stop_propagation();
                if let Some(close) = &on_cancel {
                    close(&false, window, cx);
                }
            })
            .child(backdrop)
            .children(self.popup)
    }
}

pub fn dialog(focus: &FocusHandle) -> ModalDialog {
    ModalDialog {
        focus: focus.clone(),
        popup: None,
        request_close: None,
    }
}

pub fn dialog_popup(cx: &App) -> Div {
    let t = cx.theme();
    let corners = cx.corners();
    div()
        .relative()
        .flex()
        .flex_col()
        .gap(rems(0.875))
        .w(rems(28.))
        .max_w(relative(1.))
        .p(rems(1.125))
        .border_1()
        .border_color(t.border)
        .rounded(corners.md)
        .bg(t.background)
        .text_color(t.foreground)
        .font_family(t.mono_font.clone())
        .text_size(rems(0.75))
}

pub fn dialog_title(title: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(rems(1.))
        .font_weight(FontWeight::BOLD)
        .text_color(cx.theme().foreground)
        .child(title.into())
}

#[derive(Clone)]
pub struct MenuItem {
    pub label: SharedString,
    pub checked: Option<bool>,
    pub disabled: bool,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            checked: None,
            disabled: false,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

type MenuSelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;
type OpenChangeHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct PopoverMenu {
    id: ElementId,
    trigger: Button,
    items: Vec<MenuItem>,
    on_select: MenuSelectHandler,
    anchor: Anchor,
    open: bool,
    on_open_change: Option<OpenChangeHandler>,
}

impl PopoverMenu {
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Rc::new(handler));
        self
    }
}

pub fn menu(
    id: impl Into<ElementId>,
    trigger: Button,
    items: Vec<MenuItem>,
    on_select: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> PopoverMenu {
    PopoverMenu {
        id: id.into(),
        trigger,
        items,
        on_select: Rc::new(on_select),
        anchor: Anchor::TopRight,
        open: false,
        on_open_change: None,
    }
}

impl RenderOnce for PopoverMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = cx.theme().clone();
        let corners = cx.corners();
        let was_open = window.use_keyed_state((self.id.clone(), "menu-was-open"), cx, |_, _| false);
        let menu_focus = window
            .use_keyed_state((self.id.clone(), "menu-focus"), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let cursor = window.use_keyed_state((self.id.clone(), "menu-cursor"), cx, |_, _| {
            self.items.iter().position(|item| !item.disabled)
        });
        let trigger_bounds =
            window.use_keyed_state((self.id.clone(), "menu-trigger-bounds"), cx, |_, _| {
                Bounds::<Pixels>::default()
            });

        let opened_now = self.open && !*was_open.read(cx);
        if *was_open.read(cx) != self.open {
            was_open.update(cx, |slot, _| *slot = self.open);
        }
        if opened_now {
            cursor.update(cx, |slot, _| {
                *slot = self.items.iter().position(|item| !item.disabled);
            });
            menu_focus.focus(window, cx);
        }

        let open = self.open;
        let toggle_change = self.on_open_change.clone();
        let trigger = self.trigger.selected(open).on_click(move |_, window, cx| {
            if let Some(handler) = &toggle_change {
                handler(&!open, window, cx);
            }
        });

        let probe_bounds = trigger_bounds.clone();
        let probe = canvas(
            move |bounds, _, cx| {
                probe_bounds.update(cx, |slot, _| *slot = bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        let popup = open.then(|| {
            let bounds = *trigger_bounds.read(cx);
            let gap = rems(0.25).to_pixels(window.rem_size());
            let position = match self.anchor {
                Anchor::BottomLeft => point(bounds.left(), bounds.top() - gap),
                Anchor::BottomCenter => point(bounds.center().x, bounds.top() - gap),
                Anchor::BottomRight => point(bounds.right(), bounds.top() - gap),
                Anchor::TopLeft => point(bounds.left(), bounds.bottom() + gap),
                Anchor::TopCenter => point(bounds.center().x, bounds.bottom() + gap),
                Anchor::TopRight => point(bounds.right(), bounds.bottom() + gap),
                Anchor::LeftCenter => point(bounds.right() + gap, bounds.center().y),
                Anchor::RightCenter => point(bounds.left() - gap, bounds.center().y),
            };

            let items = self.items;
            let on_select = self.on_select;
            let on_close_out = self.on_open_change.clone();
            let on_close_cancel = self.on_open_change.clone();
            let on_close_select = self.on_open_change.clone();
            let outside_trigger_bounds = trigger_bounds.clone();

            let select_item: MenuSelectHandler = Rc::new({
                let on_select = on_select.clone();
                let on_close = on_close_select.clone();
                move |index, window, cx| {
                    if let Some(close) = &on_close {
                        close(&false, window, cx);
                    }
                    on_select(index, window, cx);
                }
            });

            let confirm_cursor = cursor.clone();
            let confirm_select = select_item.clone();
            let key_cursor = cursor.clone();
            let key_items = items.clone();
            let key_select = select_item.clone();
            let panel_id = (self.id.clone(), "panel");

            let panel = div()
                .id(panel_id)
                .role(accesskit::Role::Menu)
                .key_context("PopoverMenu")
                .track_focus(&menu_focus)
                .occlude()
                .min_w(rems(14.))
                .max_w(rems(26.))
                .p(rems(0.375))
                .flex()
                .flex_col()
                .gap(rems(0.125))
                .border_1()
                .rounded(corners.md)
                .border_color(t.border)
                .bg(t.background)
                .text_color(t.foreground)
                .font_family(t.mono_font.clone())
                .text_size(rems(0.75))
                .on_mouse_down_out(move |event, window, cx| {
                    if outside_trigger_bounds.read(cx).contains(&event.position) {
                        return;
                    }
                    if let Some(close) = &on_close_out {
                        close(&false, window, cx);
                    }
                })
                .on_action(move |_: &Cancel, window, cx| {
                    cx.stop_propagation();
                    if let Some(close) = &on_close_cancel {
                        close(&false, window, cx);
                    }
                })
                .on_action(move |_: &Confirm, window, cx| {
                    cx.stop_propagation();
                    if let Some(index) = *confirm_cursor.read(cx) {
                        confirm_select(&index, window, cx);
                    }
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let key = event.keystroke.key.as_str();
                    let current = *key_cursor.read(cx);
                    match key {
                        "space" => {
                            if let Some(index) = current.filter(|&i| !key_items[i].disabled) {
                                cx.stop_propagation();
                                key_select(&index, window, cx);
                            }
                        }
                        "down" | "j" | "up" | "k" | "home" | "end" => {
                            let enabled: Vec<_> = key_items
                                .iter()
                                .enumerate()
                                .filter_map(|(i, item)| (!item.disabled).then_some(i))
                                .collect();
                            let next = next_enabled(&enabled, current, key);
                            key_cursor.update(cx, |slot, cx| {
                                *slot = next;
                                cx.notify();
                            });
                            window.refresh();
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                })
                .children(items.into_iter().enumerate().map(|(index, item)| {
                    let current = *cursor.read(cx) == Some(index);
                    let hover_cursor = cursor.clone();
                    let select = select_item.clone();
                    let disabled = item.disabled;
                    button(("popover-item", index), "", ButtonVariant::Secondary, cx)
                        .accessibility_label(item.label.clone())
                        .role(if item.checked.is_some() {
                            accesskit::Role::MenuItemRadio
                        } else {
                            accesskit::Role::MenuItem
                        })
                        .focusable(false)
                        .disabled(disabled)
                        .w_full()
                        .min_h(rems(1.75))
                        .py(rems(0.25))
                        .px(rems(0.5))
                        .justify_start()
                        .bg(if current {
                            t.hover_fill()
                        } else {
                            t.foreground.opacity(0.)
                        })
                        .text_color(t.foreground)
                        .child(div().flex_1().whitespace_nowrap().child(item.label))
                        .when_some(item.checked, |row, checked| {
                            row.child(div().w(rems(0.875)).flex_shrink_0().when(checked, |slot| {
                                slot.child(icon(IconName::Check).size(rems(0.875)))
                            }))
                        })
                        .on_hover(move |hovered, window, cx| {
                            if *hovered && !disabled {
                                hover_cursor.update(cx, |slot, cx| {
                                    *slot = Some(index);
                                    cx.notify();
                                });
                                window.refresh();
                            }
                        })
                        .on_click(move |_, window, cx| {
                            select(&index, window, cx);
                        })
                }));

            deferred(
                anchored()
                    .anchor(self.anchor)
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(panel),
            )
            .with_priority(POPUP_PRIORITY)
        });

        div().relative().child(probe).child(trigger).children(popup)
    }
}

fn next_enabled(enabled: &[usize], current: Option<usize>, key: &str) -> Option<usize> {
    if enabled.is_empty() {
        return None;
    }
    let position = current.and_then(|i| enabled.iter().position(|&item| item == i));
    let index = match key {
        "home" => 0,
        "end" => enabled.len() - 1,
        "up" | "k" => position.map_or(enabled.len() - 1, |i| {
            (i + enabled.len() - 1) % enabled.len()
        }),
        _ => position.map_or(0, |i| (i + 1) % enabled.len()),
    };
    Some(enabled[index])
}

#[derive(Clone, Copy, Debug)]
pub enum SearchInputEvent {
    Submit,
    Escape,
}

pub struct SearchInputState {
    text: String,
    cursor: usize,
    placeholder: SharedString,
    focus_handle: FocusHandle,
}

impl EventEmitter<SearchInputEvent> for SearchInputState {}

impl SearchInputState {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            placeholder: placeholder.into(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.text.is_empty() {
            self.text.clear();
            self.cursor = 0;
            cx.notify();
        }
    }

    fn clamp_boundary(&self, offset: usize) -> usize {
        let mut idx = offset.min(self.text.len());
        while idx > 0 && !self.text.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn prev_grapheme(&self, offset: usize) -> usize {
        self.text[..offset]
            .grapheme_indices(true)
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_grapheme(&self, offset: usize) -> usize {
        self.text[offset..]
            .grapheme_indices(true)
            .nth(1)
            .map(|(i, _)| offset + i)
            .unwrap_or(self.text.len())
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..self.clamp_boundary(offset)]
            .encode_utf16()
            .count()
    }

    fn offset_from_utf16(&self, utf16: usize) -> usize {
        let mut units = 0;
        for (idx, ch) in self.text.char_indices() {
            if units >= utf16 {
                return idx;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    fn insert(&mut self, s: &str, cx: &mut Context<Self>) {
        let clean = s.replace(['\r', '\n'], " ");
        let pos = self.clamp_boundary(self.cursor);
        self.text.insert_str(pos, &clean);
        self.cursor = pos + clean.len();
        cx.notify();
    }

    fn backspace(&mut self, cx: &mut Context<Self>) {
        if self.cursor > 0 {
            let prev = self.prev_grapheme(self.cursor);
            self.text.replace_range(prev..self.cursor, "");
            self.cursor = prev;
            cx.notify();
        }
    }

    fn delete_forward(&mut self, cx: &mut Context<Self>) {
        if self.cursor < self.text.len() {
            let next = self.next_grapheme(self.cursor);
            self.text.replace_range(self.cursor..next, "");
            cx.notify();
        }
    }

    fn handle_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let primary = if crate::look::MAC {
            mods.platform
        } else {
            mods.control
        };
        match key {
            "backspace" => self.backspace(cx),
            "delete" => self.delete_forward(cx),
            "left" => {
                self.cursor = self.prev_grapheme(self.cursor);
                cx.notify();
            }
            "right" => {
                self.cursor = self.next_grapheme(self.cursor);
                cx.notify();
            }
            "home" => {
                self.cursor = 0;
                cx.notify();
            }
            "end" => {
                self.cursor = self.text.len();
                cx.notify();
            }
            "enter" => cx.emit(SearchInputEvent::Submit),
            "escape" => cx.emit(SearchInputEvent::Escape),
            "v" if primary => {
                if let Some(clip) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&clip, cx);
                }
            }
            "u" if primary => self.clear(cx),
            _ => return false,
        }
        true
    }
}

impl Focusable for SearchInputState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for SearchInputState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let start = self.offset_from_utf16(range_utf16.start);
        let end = self.offset_from_utf16(range_utf16.end).max(start);
        actual_range.replace(self.offset_to_utf16(start)..self.offset_to_utf16(end));
        Some(self.text[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let pos = self.offset_to_utf16(self.cursor);
        Some(UTF16Selection {
            range: pos..pos,
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = self.offset_from_utf16(range_utf16.end);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean = new_text.replace(['\r', '\n'], " ");
        let (start, end) = match range_utf16 {
            Some(r) => {
                let s = self.offset_from_utf16(r.start);
                let e = self.offset_from_utf16(r.end).max(s);
                (s, e)
            }
            None => (self.cursor, self.cursor),
        };
        self.text.replace_range(start..end, &clean);
        self.cursor = start + clean.len();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.cursor))
    }
}

pub fn search_input(
    id: impl Into<ElementId>,
    state: &Entity<SearchInputState>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    text_input_with_icon(id, state, IconName::Search, rems(1.875), window, cx)
}

pub fn date_input(
    id: impl Into<ElementId>,
    state: &Entity<SearchInputState>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    text_input_with_icon(id, state, IconName::Calendar, rems(1.65), window, cx)
}

fn text_input_with_icon(
    id: impl Into<ElementId>,
    state: &Entity<SearchInputState>,
    prefix_icon: IconName,
    height: gpui::Rems,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let t = cx.theme().clone();
    let corners = cx.corners();
    let id = id.into();
    let s = state.read(cx);
    let focus = s.focus_handle.clone();
    let focused = focus.is_focused(window);
    let cursor = s.cursor.min(s.text.len());
    let has_text = !s.text.is_empty();
    let before = s.text[..cursor].to_owned();
    let after = s.text[cursor..].to_owned();
    let placeholder = s.placeholder.clone();
    let key_entity = state.clone();
    let clear_entity = state.clone();
    let click_focus = focus.clone();

    let input_hook = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let st = key_entity.clone();
            let fh = st.read(cx).focus_handle.clone();
            window.handle_input(&fh, ElementInputHandler::new(bounds, st), cx);
        },
    )
    .absolute()
    .inset_0();

    let key_target = state.clone();
    let clear_id = (id.clone(), "clear");
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .gap(rems(0.375))
        .h(height)
        .px(rems(0.45))
        .border_1()
        .rounded(corners.md)
        .border_color(if focused {
            t.accent
        } else {
            t.control_border()
        })
        .bg(t.normal_fill())
        .font_family(t.mono_font.clone())
        .text_size(rems(0.75))
        .text_color(t.foreground)
        .track_focus(&focus)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            click_focus.focus(window, cx);
        })
        .on_key_down(move |event: &KeyDownEvent, _, cx| {
            if key_target.update(cx, |s, cx| s.handle_key(event, cx)) {
                cx.stop_propagation();
            }
        })
        .child(input_hook)
        .child(icon(prefix_icon).size(rems(0.85)).text_color(t.secondary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when(!has_text && !focused, |el| {
                    el.text_color(t.placeholder()).child(placeholder.clone())
                })
                .when(has_text || focused, |el| {
                    el.child(before)
                        .when(focused, |el| {
                            el.child(div().w(px(1.5)).h(rems(0.9)).bg(t.accent))
                        })
                        .child(after)
                        .when(!has_text && focused, |el| {
                            el.child(
                                div()
                                    .ml(px(2.))
                                    .text_color(t.placeholder())
                                    .child(placeholder),
                            )
                        })
                }),
        )
        .when(has_text, |el| {
            el.child(
                button(clear_id, "", ButtonVariant::Secondary, cx)
                    .focusable(false)
                    .p(px(2.))
                    .accessibility_label("Clear field")
                    .child(icon(IconName::Close).size(rems(0.75)))
                    .on_click(move |_, _, cx| {
                        clear_entity.update(cx, |s, cx| s.clear(cx));
                    }),
            )
        })
}

struct ScrollbarMetrics {
    max_y: Pixels,
    thumb_h: Pixels,
    travel: Pixels,
    current_y: Pixels,
    thumb_top: Pixels,
}

impl ScrollbarMetrics {
    fn compute(handle: &ScrollHandle, bounds: Bounds<Pixels>) -> Option<Self> {
        let max_y = handle.max_offset().y;
        let viewport_h = bounds.size.height;
        if max_y <= Pixels::ZERO || viewport_h <= Pixels::ZERO {
            return None;
        }
        let thumb_h = (viewport_h * (viewport_h / (viewport_h + max_y)))
            .max(px(24.))
            .min(viewport_h);
        let travel = (viewport_h - thumb_h).max(px(1.));
        let current_y = (-handle.offset().y).clamp(Pixels::ZERO, max_y);
        let thumb_top = bounds.top() + travel * (current_y / max_y);
        Some(Self {
            max_y,
            thumb_h,
            travel,
            current_y,
            thumb_top,
        })
    }
}

pub fn scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let t = cx.theme().clone();
    let pill = cx.corners().full;
    let rem = window.rem_size();
    let track_w = rems(0.5).to_pixels(rem);
    let thumb_w = rems(0.375).to_pixels(rem);
    let inset = rems(0.0625).to_pixels(rem);
    let drag = window.use_keyed_state((id.clone(), "sb-drag"), cx, |_, _| None::<(Pixels, Pixels)>);
    let handle_paint = handle.clone();
    let handle_down = handle.clone();
    let handle_move = handle.clone();
    let drag_down = drag.clone();
    let drag_move = drag.clone();
    let drag_up = drag.clone();
    let drag_out = drag;

    div()
        .id(id)
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .w(track_w)
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            let bounds = handle_down.bounds();
            let Some(m) = ScrollbarMetrics::compute(&handle_down, bounds) else {
                return;
            };
            let next_y =
                if event.position.y >= m.thumb_top && event.position.y <= m.thumb_top + m.thumb_h {
                    m.current_y
                } else {
                    let target_top = (event.position.y - bounds.top() - m.thumb_h / 2.)
                        .clamp(Pixels::ZERO, m.travel);
                    let y = m.max_y * (target_top / m.travel);
                    handle_down.set_offset(point(handle_down.offset().x, -y));
                    y
                };
            drag_down.update(cx, |slot, _| *slot = Some((event.position.y, next_y)));
        })
        .on_mouse_move(move |event, _, cx| {
            let Some((start_y, start_scroll)) = *drag_move.read(cx) else {
                return;
            };
            let Some(m) = ScrollbarMetrics::compute(&handle_move, handle_move.bounds()) else {
                return;
            };
            let next_y = (start_scroll + m.max_y * ((event.position.y - start_y) / m.travel))
                .clamp(Pixels::ZERO, m.max_y);
            handle_move.set_offset(point(handle_move.offset().x, -next_y));
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            drag_up.update(cx, |slot, _| *slot = None);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            drag_out.update(cx, |slot, _| *slot = None);
        })
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let Some(m) = ScrollbarMetrics::compute(&handle_paint, bounds) else {
                        return;
                    };
                    window.paint_quad(fill(bounds, t.normal_fill()));
                    let mut thumb = fill(
                        Bounds::new(
                            point(bounds.left() + inset, m.thumb_top),
                            size(thumb_w, m.thumb_h),
                        ),
                        t.foreground.opacity(0.35),
                    );
                    thumb.corner_radii = pill.min(thumb_w / 2.).min(m.thumb_h / 2.).into();
                    window.paint_quad(thumb);
                },
            )
            .size_full(),
        )
}
