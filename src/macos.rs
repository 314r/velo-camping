use crate::{
    app::{
        self, CampingApp, CloseWindow, CopyList, CopyPhone, DecreaseTextSize, ExportDefault,
        FindCampsite, FitMap, IncreaseTextSize, NextCampsite, OpenGpx, OpenSettings,
        PreviousCampsite, Quit, RefreshData, ResetTextSize, ToggleShortcuts,
    },
    config::ThemeMode,
    theme::{self, Appearance, Corners, Theme},
};
use gpui::{
    App, Entity, Hsla, KeyBinding, Menu, MenuItem, Pixels, Point, Rgba, SystemMenuType, Window,
    white,
};

gpui::actions!(camping_macos, [Hide, HideOthers, ShowAll, Minimize, Zoom]);

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| in_active_window(cx, Window::minimize_window));
    cx.on_action(|_: &Zoom, cx| in_active_window(cx, Window::zoom_window));
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-w", CloseWindow, Some(app::KEY_CONTEXT)),
    ]);
    cx.set_menus(menus());

    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

pub fn follow_appearance(app: &Entity<CampingApp>, window: &mut Window, cx: &mut App) {
    let weak = app.downgrade();
    window
        .observe_window_appearance(move |_, cx| {
            let follows = weak
                .upgrade()
                .is_some_and(|app| app.read(cx).config().theme == ThemeMode::Omarchy);
            if follows {
                app::apply_theme(ThemeMode::Omarchy, cx);
            }
        })
        .detach();
    app.update(cx, |_, cx| {
        cx.observe_window_activation(window, |this, window, cx| {
            let stale = window.is_window_active()
                && system_accent().is_some_and(|accent| accent != cx.global::<Theme>().accent);
            if stale {
                app::apply_theme(this.config().theme, cx);
            }
        })
        .detach();
    });
}

pub const CORNERS: (f32, f32) = (4., 8.);

pub fn sidebar_opacity(theme: &Theme) -> f32 {
    match theme.appearance {
        Appearance::Light => 0.85,
        Appearance::Dark => 0.9,
    }
}

#[cfg(target_os = "macos")]
pub fn system_accent() -> Option<Hsla> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    let accent =
        NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some(
        Rgba {
            r: accent.redComponent() as f32,
            g: accent.greenComponent() as f32,
            b: accent.blueComponent() as f32,
            a: 1.,
        }
        .into(),
    )
}

#[cfg(not(target_os = "macos"))]
pub fn system_accent() -> Option<Hsla> {
    let blue = Rgba {
        r: 0.,
        g: 0.478,
        b: 1.,
        a: 1.,
    };
    Some(blue.into())
}

pub fn use_system_accent(cx: &mut App) {
    let Some(accent) = system_accent() else {
        return;
    };
    if cx.global::<Theme>().accent == accent {
        return;
    }
    let theme = cx.global_mut::<Theme>();
    theme.accent = accent;
    theme.on_accent = white();
    cx.refresh_windows();
}

pub fn place_buttons(at: Point<Pixels>, window: &Window) {
    #[cfg(target_os = "macos")]
    window.set_traffic_light_position(at);
    #[cfg(not(target_os = "macos"))]
    let _ = (at, window);
}

pub fn round_corners(cx: &mut App) {
    theme::set_corners(Corners::mac(), cx);
}

fn in_active_window(cx: &mut App, act: fn(&Window)) {
    if let Some(window) = cx.active_window() {
        window.update(cx, |_, window, _| act(window)).ok();
    }
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Camping").items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Camping", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Camping", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open GPX…", OpenGpx),
            MenuItem::action("Export…", ExportDefault),
            MenuItem::action("Refresh Data", RefreshData),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::action("Copy Phone", CopyPhone),
            MenuItem::action("Copy Campsite List", CopyList),
            MenuItem::separator(),
            MenuItem::action("Filter Campsites", FindCampsite),
        ]),
        Menu::new("View").items([
            MenuItem::action("Previous Campsite", PreviousCampsite),
            MenuItem::action("Next Campsite", NextCampsite),
            MenuItem::action("Fit Map to Track", FitMap),
            MenuItem::separator(),
            MenuItem::action("Bigger Text", IncreaseTextSize),
            MenuItem::action("Smaller Text", DecreaseTextSize),
            MenuItem::action("Actual Size", ResetTextSize),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", ToggleShortcuts)]),
    ]
}
