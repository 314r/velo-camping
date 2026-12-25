use crate::{
    app::{CampingApp, Quit},
    assets::{IconName, icon},
    checked::{RadiusKm, TextPercent},
    config::{Config, ThemeMode},
    desktop::{self, Desktop},
    look::MAC,
    shortcuts::primary,
    theme::ActiveTheme,
    title_bar::{self, BAR_HEIGHT, TitleBar},
    ui::{
        Button, ButtonVariant, Cancel, ChoiceItem, ChoiceState, button, focus_scope, scrollbar,
        select,
    },
};
use gpui::{
    App, AppContext, Bounds, Context, Div, Entity, FocusHandle, FontWeight, IntoElement,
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

const DESKTOP_THEME: &str = if MAC { "System" } else { "Omarchy" };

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
    radius_choice: Entity<ChoiceState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    title_bar: TitleBar,
    _subscriptions: Vec<Subscription>,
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
        let current_radius = app.read(cx).config().radius.get();
        let items: Vec<ChoiceItem> = RadiusKm::PRESETS
            .iter()
            .map(|&km| ChoiceItem::new(km.to_string(), RadiusKm::clamped(km).label()))
            .collect();
        let current_idx = RadiusKm::PRESETS
            .iter()
            .position(|&km| (km - current_radius).abs() < 0.05)
            .unwrap_or(2);
        let radius_choice = cx.new(|cx| {
            ChoiceState::new(items, window, cx)
                .label("Corridor radius")
                .default_selected(current_idx)
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            _subscriptions: vec![
                cx.observe(&app, |_, _, cx| cx.notify()),
                cx.observe(&radius_choice, Self::on_radius_choice),
            ],
            app,
            app_window,
            section: Section::Appearance,
            radius_choice,
            focus,
            scroll: ScrollHandle::new(),
            title_bar: TitleBar::default(),
        }
    }

    fn on_radius_choice(&mut self, choice: Entity<ChoiceState>, cx: &mut Context<Self>) {
        if let Some(km) = choice
            .read(cx)
            .selected()
            .and_then(|item| item.value.parse::<f64>().ok())
        {
            let radius = RadiusKm::clamped(km);
            self.app_window
                .update(cx, |app, window, cx| app.set_radius(radius, window, cx))
                .ok();
        }
        cx.notify();
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (divider, fill) = (t.divider(), t.normal_fill());
        let rows = Section::ALL.map(|section| {
            let selected = self.section == section;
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
            .selected(selected)
            .child(icon(section.icon()).size(rems(0.95)))
            .child(section.title())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.section = section;
                cx.notify();
            }))
        });

        let header = div()
            .flex()
            .items_center()
            .h(rems(BAR_HEIGHT))
            .px(rems(0.75))
            .border_b_1()
            .border_color(divider)
            .when_some(self.title_bar.buttons_width(window), |el, w| el.pl(w))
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

    fn section_body(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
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
                let theme_btn =
                    |id: &'static str, label: &'static str, mode: ThemeMode| -> Button {
                        let active = config.theme == mode;
                        let app_win = app_window;
                        button(
                            id,
                            label,
                            if active {
                                ButtonVariant::Accent
                            } else {
                                ButtonVariant::Outline
                            },
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            app_win
                                .update(cx, |app, _, cx| app.set_theme(mode, cx))
                                .ok();
                        })
                    };

                body = body
                    .child(setting_group(
                        "Theme",
                        "Follows the desktop Omarchy palette live, or pins Light / Dark.",
                        div()
                            .flex()
                            .gap(rems(0.5))
                            .child(theme_btn("theme-omarchy", DESKTOP_THEME, ThemeMode::Omarchy))
                            .child(theme_btn("theme-light", "Light", ThemeMode::Light))
                            .child(theme_btn("theme-dark", "Dark", ThemeMode::Dark)),
                        &t,
                    ))
                    .child(setting_group(
                        "Text size",
                        "Scales UI text across Camping (Ctrl+Plus / Ctrl+Minus / Ctrl+0).",
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(
                                button("text-smaller", "−", ButtonVariant::Outline, cx)
                                    .disabled(config.text_percent == TextPercent::MIN)
                                    .on_click(move |_, _, cx| {
                                        app_window
                                            .update(cx, |app, _, cx| {
                                                let next = app.config().text_percent.smaller();
                                                app.set_text_percent(next, cx);
                                            })
                                            .ok();
                                    }),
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
                                    .on_click(move |_, _, cx| {
                                        app_window
                                            .update(cx, |app, _, cx| {
                                                let next = app.config().text_percent.larger();
                                                app.set_text_percent(next, cx);
                                            })
                                            .ok();
                                    }),
                            )
                            .child(
                                button("text-reset", "Reset", ButtonVariant::Secondary, cx)
                                    .disabled(config.text_percent == TextPercent::default())
                                    .on_click(move |_, _, cx| {
                                        app_window
                                            .update(cx, |app, _, cx| {
                                                app.set_text_percent(TextPercent::default(), cx);
                                            })
                                            .ok();
                                    }),
                            ),
                        &t,
                    ))
                    .child(setting_group(
                        "Map tiles",
                        "Draw cached OpenStreetMap raster tiles behind the GPX track, or use a clean vector-only map.",
                        div()
                            .flex()
                            .gap(rems(0.5))
                            .child(
                                button(
                                    "tiles-on",
                                    "OSM Tiles",
                                    if config.show_map_tiles {
                                        ButtonVariant::Accent
                                    } else {
                                        ButtonVariant::Outline
                                    },
                                    cx,
                                )
                                .on_click(move |_, _, cx| {
                                    app_window
                                        .update(cx, |app, _, cx| app.set_show_map_tiles(true, cx))
                                        .ok();
                                }),
                            )
                            .child(
                                button(
                                    "tiles-off",
                                    "Vector Only",
                                    if !config.show_map_tiles {
                                        ButtonVariant::Accent
                                    } else {
                                        ButtonVariant::Outline
                                    },
                                    cx,
                                )
                                .on_click(move |_, _, cx| {
                                    app_window
                                        .update(cx, |app, _, cx| app.set_show_map_tiles(false, cx))
                                        .ok();
                                }),
                            ),
                        &t,
                    ));
            }
            Section::Data => {
                body = body
                    .child(setting_group(
                        "Search corridor radius",
                        "Maximum distance on either side of the GPX track (default ±5 km).",
                        div().w(rems(12.)).child(select(
                            "settings-radius",
                            &self.radius_choice,
                            window,
                            cx,
                        )),
                        &t,
                    ))
                    .child(setting_group(
                        "Exclude campervan-only areas",
                        "Filters out aires de camping-car and tent-free pitches. Gîtes, naturist camps, and youth hostels are always excluded.",
                        div()
                            .flex()
                            .gap(rems(0.5))
                            .child(
                                button(
                                    "exclude-cc-yes",
                                    "Excluded",
                                    if config.exclude_campervan_only {
                                        ButtonVariant::Accent
                                    } else {
                                        ButtonVariant::Outline
                                    },
                                    cx,
                                )
                                .on_click(move |_, _, cx| {
                                    app_window
                                        .update(cx, |app, _, cx| {
                                            app.set_exclude_campervan_only(true, cx)
                                        })
                                        .ok();
                                }),
                            )
                            .child(
                                button(
                                    "exclude-cc-no",
                                    "Included",
                                    if !config.exclude_campervan_only {
                                        ButtonVariant::Accent
                                    } else {
                                        ButtonVariant::Outline
                                    },
                                    cx,
                                )
                                .on_click(move |_, _, cx| {
                                    app_window
                                        .update(cx, |app, _, cx| {
                                            app.set_exclude_campervan_only(false, cx)
                                        })
                                        .ok();
                                }),
                            ),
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
                                        .on_click(move |_, window, cx| {
                                            let _ = window;
                                            app_window
                                                .update(cx, |app, _, cx| {
                                                    app.start_datatourisme_sync(true, cx);
                                                })
                                                .ok();
                                        }),
                                    )
                                    .child(
                                        button(
                                            "clear-caches",
                                            "Clear query & tile caches",
                                            ButtonVariant::Secondary,
                                            cx,
                                        )
                                        .on_click(move |_, _, cx| {
                                            app_window
                                                .update(cx, |app, _, cx| app.clear_caches(cx))
                                                .ok();
                                        }),
                                    ),
                            ),
                        &t,
                    ));
            }
            Section::About => {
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
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.375))
                            .child(
                                button(
                                    "attr-osm",
                                    "© OpenStreetMap contributors (ODbL)",
                                    ButtonVariant::Secondary,
                                    cx,
                                )
                                .justify_start()
                                .child(icon(IconName::ExternalLink).size(rems(0.8)))
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://www.openstreetmap.org/copyright")
                                }),
                            )
                            .child(
                                button(
                                    "attr-dt",
                                    "© DATAtourisme (Licence Ouverte 2.0)",
                                    ButtonVariant::Secondary,
                                    cx,
                                )
                                .justify_start()
                                .child(icon(IconName::ExternalLink).size(rems(0.8)))
                                .on_click(|_, _, cx| cx.open_url("https://www.datatourisme.fr/")),
                            ),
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

        let body = self.section_body(window, cx);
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
                        .h(rems(BAR_HEIGHT))
                        .px(rems(1.25))
                        .border_b_1()
                        .border_color(t.divider())
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.bright)
                                .child(self.section.title()),
                        ),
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

        focus_scope("settings-scope")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .bg(desktop::root_background(window, cx))
            .font_family(t.mono_font)
            .on_action(|_: &Cancel, window, _| window.remove_window())
            .on_action(|_: &CloseSettings, window, _| window.remove_window())
            .child(self.sidebar(window, cx))
            .child(right)
    }
}
