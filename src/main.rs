mod app;
mod assets;
mod campsite;
mod checked;
mod config;
mod desktop;
mod export;
mod gpx;
mod look;
mod macos;
mod map;
mod query;
mod roadbook;
mod settings;
mod shortcuts;
mod sources;
mod theme;
mod title_bar;
mod ui;
mod watch;

use app::CampingApp;
use config::Config;
use gpui::{App, AppContext, Bounds, WindowBounds, WindowDecorations, WindowOptions, px, size};
use look::MAC;
use std::path::PathBuf;

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        app_id: Some("camping".into()),
        titlebar: title_bar::options(),
        app_owns_titlebar_drag: title_bar::DRAWN,
        window_decorations: Some(WindowDecorations::Server),
        window_background: desktop::surface(cx),
        window_min_size: Some(size(px(720.), px(460.))),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1180.), px(780.)),
            cx,
        ))),
        ..Default::default()
    }
}

fn main() {
    let (config, config_problem) = Config::load();
    let initial_gpx = std::env::args_os().nth(1).map(PathBuf::from);

    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            theme::init(cx);
            ui::init(cx);
            app::init(cx);
            if MAC {
                macos::init(cx);
            } else {
                desktop::follow(cx);
                theme::follow_hyprland(cx);
            }
            app::apply_theme(config.theme, cx);

            let options = window_options(cx);
            let opening = cx.open_window(options, |window, cx| {
                window.set_window_title("Camping");
                let view =
                    cx.new(|cx| CampingApp::new(config, initial_gpx, config_problem, window, cx));
                app::follow_window_appearance(&view, window);
                if MAC {
                    macos::follow_accent(&view, window, cx);
                }
                view
            });
            cx.spawn(async move |cx| {
                opening.await.expect("open window");
                cx.update(|cx| cx.activate(true));
            })
            .detach();
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop::{Desktop, Transparency};
    use gpui::{TestAppContext, WindowBackgroundAppearance};

    #[gpui::test]
    fn window_opens_with_desktop_surface_mode(cx: &mut TestAppContext) {
        use WindowBackgroundAppearance::{Blurred, Opaque, Transparent};
        cx.update(|cx| {
            desktop::init(cx);
            assert_eq!(
                window_options(cx).window_background,
                if MAC { Blurred } else { Opaque }
            );
            cx.global_mut::<Desktop>().transparency = Transparency::Glassy;
            assert_eq!(
                window_options(cx).window_background,
                if MAC { Blurred } else { Transparent }
            );
        });
    }
}
