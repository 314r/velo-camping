use crate::{
    app::{CampingApp, Quit},
    assets::{IconName, icon},
    checked::{RadiusKm, TextPercent},
    config::{Config, ThemeMode},
    desktop::{self, Desktop},
    look::MAC,
    shortcuts::{self, primary},
    theme::{ActiveTheme, Theme},
    title_bar::{self, BAR_HEIGHT, TitleBar},
    ui::{ButtonVariant, Cancel, MenuItem, button, focus_scope, menu, scrollbar},
};
use gpui::{
    Anchor, App, AppContext, Bounds, Context, Div, Entity, FocusHandle, FontWeight, IntoElement,
    KeyBinding, Render, ScrollHandle, Styled, Subscription, Task, Window, WindowBounds,
    WindowDecorations, WindowHandle, WindowKind, WindowOptions, div, prelude::*, px, rems, size,
};

const CONTEXT: &str = "CampingSettings";

gpui::actions!(camping_settings, [CloseSettings]);

pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new(primary!("w"), CloseSettings, context),
        KeyBinding::new(primary!("q"), Quit, context),
    ]);
}

fn desktop_theme_label() -> &'static str {
    if MAC || !Theme::has_omarchy_theme() {
        "System"
    } else {
        "Omarchy"
    }
}

fn desktop_theme_help() -> &'static str {
    if MAC || !Theme::has_omarchy_theme() {
        "Follows your desktop Light / Dark appearance live, or pins Light / Dark."
    } else {
        "Follows the desktop Omarchy palette live, or pins Light / Dark."
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Appearance,
    Data,
    About,
}

impl Section {
    const ALL: [Self; 3] = [Self::Appearance, Self::Data, Self::About];

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Data => "Search & Data",
            Self::About => "About",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Palette,
            Self::Data => IconName::Database,
            Self::About => IconName::Info,
        }
    }
}

fn window_options(config: &Config, cx: &App) -> WindowOptions {
    let desktop = cx.global::<Desktop>();
    WindowOptions {
        app_id: Some("camping-settings".into()),
        kind: if title_bar::DRAWN {
            WindowKind::Normal
        } else {
            WindowKind::Floating
        },
        titlebar: title_bar::options(),
        app_owns_titlebar_drag: title_bar::DRAWN,
        window_decorations: Some(WindowDecorations::Server),
        window_background: desktop::surface(cx),
        window_min_size: Some(size(px(580.), px(380.))),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(
                px((30. * config.rem_px(desktop.text_scale)).max(720.)),
                px(540.),
            ),
            cx,
        ))),
        ..Default::default()
    }
}

pub struct SettingsWindow {
    app: Entity<CampingApp>,
    app_window: WindowHandle<CampingApp>,
    section: Section,
    radius_menu_open: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    title_bar: TitleBar,
    _subscription: Subscription,
}

impl SettingsWindow {
    pub fn open(
        app: Entity<CampingApp>,
        app_window: WindowHandle<CampingApp>,
        cx: &mut App,
    ) -> Task<gpui::Result<WindowHandle<Self>>> {
        let options = window_options(app.read(cx).config(), cx);
        cx.open_window(options, move |window, cx| {
            window.set_window_title("Settings");
            cx.new(|cx| Self::new(app, app_window, window, cx))
        })
    }

    fn new(
        app: Entity<CampingApp>,
        app_window: WindowHandle<CampingApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        window
            .observe_button_layout_changed(|window, _| window.refresh())
            .detach();
        Self {
            _subscription: cx.observe(&app, |_, _, cx| cx.notify()),
            app,
            app_window,
            section: Section::Appearance,
            radius_menu_open: false,
            focus,
            scroll: ScrollHandle::new(),
            title_bar: TitleBar::default(),
        }
    }

    fn update_app(
        app_window: WindowHandle<CampingApp>,
        f: impl Fn(&mut CampingApp, &mut Window, &mut Context<CampingApp>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        move |_, _, cx| {
            app_window
                .update(cx, |app, window, cx| f(app, window, cx))
                .ok();
        }
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (divider, fill) = (t.divider(), t.normal_fill());
        let rows = Section::ALL.map(|section| {
            button(
                ("settings-section", section as u64),
                "",
                ButtonVariant::Secondary,
                cx,
            )
            .accessibility_label(section.title())
            .w_full()
            .justify_start()
            .px(rems(0.75))
            .py(rems(0.5))
            .selected(self.section == section)
            .child(icon(section.icon()).size(rems(0.95)))
            .child(section.title())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.section = section;
                this.radius_menu_open = false;
                cx.notify();
            }))
        });

        let left_win_controls = title_bar::client_controls_left("settings-win", window, cx);
        let header = div()
            .flex()
            .items_center()
            .gap(rems(0.5))
            .h(rems(BAR_HEIGHT))
            .px(rems(0.75))
            .border_b_1()
            .border_color(divider)
            .when_some(self.title_bar.buttons_width(window), |el, w| el.pl(w))
            .children(left_win_controls)
            .child(
                div()
                    .text_size(rems(0.75))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.bright)
                    .child("SETTINGS"),
            );

        div()
            .flex()
            .flex_col()
            .w(rems(13.))
            .flex_shrink_0()
            .h_full()
            .bg(fill)
            .border_r_1()
            .border_color(divider)
            .child(self.title_bar.drags(header))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .p(rems(0.5))
                    .gap(rems(0.25))
                    .children(rows),
            )
    }

    fn section_body(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let app_ref = self.app.read(cx);
        let config = app_ref.config().clone();
        let dt_status = app_ref.datatourisme_status_summary();
        let dt_syncing = app_ref.is_datatourisme_syncing();
        let app_window = self.app_window;

        let mut body = div()
            .flex()
            .flex_col()
            .gap(rems(1.25))
            .p(rems(1.25))
            .text_size(rems(0.75))
            .text_color(t.foreground);

        match self.section {
            Section::Appearance => {
                let themes = [
                    ("theme-omarchy", desktop_theme_label(), ThemeMode::Omarchy),
                    ("theme-light", "Light", ThemeMode::Light),
                    ("theme-dark", "Dark", ThemeMode::Dark),
                ]
                .map(|(id, label, mode)| {
                    button(id, label, ButtonVariant::toggle(config.theme == mode), cx).on_click(
                        Self::update_app(app_window, move |app, _, cx| app.set_theme(mode, cx)),
                    )
                });

                let tiles = [
                    ("tiles-on", "OSM Tiles", true),
                    ("tiles-off", "Vector Only", false),
                ]
                .map(|(id, label, show)| {
                    button(
                        id,
                        label,
                        ButtonVariant::toggle(config.show_map_tiles == show),
                        cx,
                    )
                    .on_click(Self::update_app(app_window, move |app, _, cx| {
                        app.set_show_map_tiles(show, cx)
                    }))
                });

                let text_size_help =
                    format!("Scales UI text across Camping ({}).", shortcuts::TEXT_SIZE);
                body = body
                    .child(setting_group(
                        "Theme",
                        desktop_theme_help(),
                        div().flex().gap(rems(0.5)).children(themes),
                        &t,
                    ))
                    .child(setting_group(
                        "Text size",
                        &text_size_help,
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(
                                button("text-smaller", "−", ButtonVariant::Outline, cx)
                                    .disabled(config.text_percent == TextPercent::MIN)
                                    .on_click(Self::update_app(app_window, |app, _, cx| {
                                        let next = app.config().text_percent.smaller();
                                        app.set_text_percent(next, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .w(rems(3.5))
                                    .text_center()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{}%", config.text_percent.get())),
                            )
                            .child(
                                button("text-larger", "+", ButtonVariant::Outline, cx)
                                    .disabled(config.text_percent == TextPercent::MAX)
                                    .on_click(Self::update_app(app_window, |app, _, cx| {
                                        let next = app.config().text_percent.larger();
                                        app.set_text_percent(next, cx);
                                    })),
                            )
                            .child(
                                button("text-reset", "Reset", ButtonVariant::Secondary, cx)
                                    .disabled(config.text_percent == TextPercent::default())
                                    .on_click(Self::update_app(app_window, |app, _, cx| {
                                        app.set_text_percent(TextPercent::default(), cx);
                                    })),
                            ),
                        &t,
                    ))
                    .child(setting_group(
                        "Map tiles",
                        "Draw cached OpenStreetMap raster tiles behind the GPX track, or use a clean vector-only map.",
                        div().flex().gap(rems(0.5)).children(tiles),
                        &t,
                    ));
            }
            Section::Data => {
                let radius_items: Vec<MenuItem> = RadiusKm::PRESETS
                    .iter()
                    .map(|&km| {
                        let active = (config.radius.get() - km).abs() < 0.05;
                        MenuItem::new(RadiusKm::clamped(km).label()).checked(active)
                    })
                    .collect();
                let radius_menu = menu(
                    "settings-radius",
                    button(
                        "settings-radius-trigger",
                        config.radius.label(),
                        ButtonVariant::Outline,
                        cx,
                    )
                    .w(rems(12.))
                    .justify_between()
                    .child(icon(IconName::ChevronDown).size(rems(0.85))),
                    radius_items,
                    move |&idx, _, cx| {
                        if let Some(&km) = RadiusKm::PRESETS.get(idx) {
                            app_window
                                .update(cx, |app, window, cx| {
                                    app.set_radius(RadiusKm::clamped(km), window, cx)
                                })
                                .ok();
                        }
                    },
                )
                .anchor(Anchor::TopLeft)
                .open(self.radius_menu_open)
                .on_open_change(cx.listener(|this, open, _, cx| {
                    this.radius_menu_open = *open;
                    cx.notify();
                }));

                let campervan_btns = [
                    ("exclude-cc-yes", "Excluded", true),
                    ("exclude-cc-no", "Included", false),
                ]
                .map(|(id, label, exclude)| {
                    button(
                        id,
                        label,
                        ButtonVariant::toggle(config.exclude_campervan_only == exclude),
                        cx,
                    )
                    .on_click(Self::update_app(app_window, move |app, _, cx| {
                        app.set_exclude_campervan_only(exclude, cx)
                    }))
                });

                body = body
                    .child(setting_group(
                        "Search corridor radius",
                        "Maximum distance on either side of the GPX track (default ±5 km).",
                        radius_menu,
                        &t,
                    ))
                    .child(setting_group(
                        "Exclude campervan-only areas",
                        "Filters out aires de camping-car and tent-free pitches. Gîtes, naturist camps, and youth hostels are always excluded.",
                        div().flex().gap(rems(0.5)).children(campervan_btns),
                        &t,
                    ))
                    .child(setting_group(
                        "DATAtourisme France (Auto-Synced)",
                        "Always synced automatically on launch when missing or older than 7 days. Merged with OpenStreetMap to maximize French phone-number coverage and enable offline French queries.",
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.5))
                            .child(div().text_color(t.bright).child(dt_status))
                            .child(
                                div()
                                    .flex()
                                    .gap(rems(0.5))
                                    .child(
                                        button(
                                            "sync-dt-now",
                                            if dt_syncing {
                                                "Syncing…"
                                            } else {
                                                "Sync now"
                                            },
                                            ButtonVariant::Outline,
                                            cx,
                                        )
                                        .disabled(dt_syncing)
                                        .child(icon(IconName::Refresh).size(rems(0.875)))
                                        .on_click(Self::update_app(app_window, |app, _, cx| {
                                            app.start_datatourisme_sync(true, cx);
                                        })),
                                    )
                                    .child(
                                        button(
                                            "clear-caches",
                                            "Clear query & tile caches",
                                            ButtonVariant::Secondary,
                                            cx,
                                        )
                                        .on_click(Self::update_app(app_window, |app, _, cx| {
                                            app.clear_caches(cx);
                                        })),
                                    ),
                            ),
                        &t,
                    ));
            }
            Section::About => {
                let attributions = [
                    (
                        "attr-osm",
                        "© OpenStreetMap contributors (ODbL)",
                        "https://www.openstreetmap.org/copyright",
                    ),
                    (
                        "attr-dt",
                        "© DATAtourisme (Licence Ouverte 2.0)",
                        "https://www.datatourisme.fr/",
                    ),
                ]
                .map(|(id, label, url)| {
                    button(id, label, ButtonVariant::Secondary, cx)
                        .justify_start()
                        .child(icon(IconName::ExternalLink).size(rems(0.8)))
                        .on_click(move |_, _, cx| cx.open_url(url))
                });

                body = body
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(icon(IconName::Tent).size(rems(1.25)).text_color(t.accent))
                            .child(
                                div()
                                    .text_size(rems(1.05))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.bright)
                                    .child(format!("Camping {}", env!("CARGO_PKG_VERSION"))),
                            ),
                    )
                    .child(
                        div()
                            .text_color(t.secondary)
                            .child("Find campsites along any GPX itinerary (±5 km), ordered from start to finish, with phone numbers ready to export."),
                    )
                    .child(setting_group(
                        "Included & Excluded",
                        "Includes traditional campsites, municipal campsites, farm campsites, and aires naturelles. Strictly excludes gîtes, refuges, naturist camps, youth hostels, and campervan-only parking areas.",
                        div(),
                        &t,
                    ))
                    .child(setting_group(
                        "Open Data Attributions",
                        "Campsite locations, metadata, and map tiles come from open public datasets:",
                        div().flex().flex_col().gap(rems(0.375)).children(attributions),
                        &t,
                    ));
            }
        }

        body
    }
}

fn setting_group(
    title: &str,
    help: &str,
    control: impl IntoElement,
    t: &crate::theme::Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(rems(0.375))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(t.bright)
                .child(title.to_owned()),
        )
        .child(
            div()
                .text_size(rems(0.6875))
                .text_color(t.secondary)
                .child(help.to_owned()),
        )
        .child(div().mt(rems(0.25)).child(control))
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let rem = self
            .app
            .read(cx)
            .config()
            .rem_px(cx.global::<Desktop>().text_scale);
        window.set_rem_size(px(rem));
        if title_bar::DRAWN {
            self.title_bar
                .place_buttons(rems(BAR_HEIGHT).to_pixels(px(rem)), window);
        }

        let body = self.section_body(cx);
        let right_win_controls = title_bar::client_controls_right("settings-win", window, cx);
        let right = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(desktop::content_background(cx))
            .child(
                self.title_bar.drags(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.5))
                        .h(rems(BAR_HEIGHT))
                        .pl(rems(1.25))
                        .pr(rems(0.75))
                        .border_b_1()
                        .border_color(t.divider())
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.bright)
                                .child(self.section.title()),
                        )
                        .children(right_win_controls),
                ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("settings-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(body),
                    )
                    .child(scrollbar("settings-scrollbar", &self.scroll, window, cx)),
            );

        let root = focus_scope("settings-scope")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .bg(desktop::root_background(window, cx))
            .font_family(t.mono_font)
            .on_action(|_: &Cancel, window, _| window.remove_window())
            .on_action(|_: &CloseSettings, window, _| window.remove_window())
            .child(self.sidebar(window, cx))
            .child(right);

        title_bar::frame_client_window(root, window, cx)
    }
}
