use crate::{
    checked::TextScale,
    config::{home_dir, xdg_dir},
    look::MAC,
    macos,
    theme::ActiveTheme,
    watch::FolderWatcher,
};
use gpui::{
    App, Global, Hsla, SharedString, Window, WindowBackgroundAppearance, transparent_black,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

const OMARCHY_BASELINE_FONT_SIZE: f32 = 12.;
const WINDOW_OPACITY: (f32, f32) = (0.985, 0.96);
const GLASS_OPACITY: f32 = 0.65;
const SETTLE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Transparency {
    #[default]
    Opaque,
    Transparent,
    Glassy,
}

impl Transparency {
    pub fn surface(self) -> WindowBackgroundAppearance {
        match self {
            Self::Opaque => WindowBackgroundAppearance::Opaque,
            Self::Transparent | Self::Glassy => WindowBackgroundAppearance::Transparent,
        }
    }

    pub fn alpha(self, active: bool) -> f32 {
        let window = if active {
            WINDOW_OPACITY.0
        } else {
            WINDOW_OPACITY.1
        };
        match self {
            Self::Opaque => 1.,
            Self::Transparent => window,
            Self::Glassy => GLASS_OPACITY * window,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Desktop {
    pub transparency: Transparency,
    pub text_scale: TextScale,
    pub font: Option<SharedString>,
}

impl Global for Desktop {}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            transparency: Transparency::Opaque,
            text_scale: TextScale::default(),
            font: None,
        }
    }
}

impl Desktop {
    fn read(paths: &Paths) -> Self {
        Self {
            transparency: paths.transparency(),
            text_scale: paths.text_scale(),
            font: None,
        }
    }
}

pub fn surface(cx: &App) -> WindowBackgroundAppearance {
    if MAC {
        WindowBackgroundAppearance::Blurred
    } else {
        cx.global::<Desktop>().transparency.surface()
    }
}

pub fn root_background(window: &Window, cx: &App) -> Hsla {
    let alpha = if MAC {
        macos::sidebar_opacity(cx.theme())
    } else {
        let transparency = cx.global::<Desktop>().transparency;
        transparency.alpha(window.is_window_active())
    };
    cx.theme().background.opacity(alpha)
}

pub fn content_background(cx: &App) -> Hsla {
    if MAC {
        cx.theme().background
    } else {
        transparent_black()
    }
}

pub fn init(cx: &mut App) {
    cx.default_global::<Desktop>();
    cx.observe_global::<Desktop>(|cx| {
        let surface = surface(cx);
        for window in cx.windows() {
            window
                .update(cx, |_, window, _| {
                    window.set_background_appearance(surface);
                })
                .ok();
        }
        cx.refresh_windows();
    })
    .detach();
}

pub fn follow(cx: &mut App) {
    let paths = Paths::from_env();
    let watcher = FolderWatcher::new(paths.folders().to_vec(), true);
    let mut fonts = fonts_stamp(&paths);
    let mut desktop = Desktop::read(&paths);
    cx.set_global(desktop.clone());
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(error) => {
            eprintln!("camping: can't watch the desktop's settings: {error}");
            return;
        }
    };
    cx.spawn(async move |cx| {
        loop {
            watcher
                .changed(|| cx.background_executor().timer(SETTLE))
                .await;
            let paths = paths.clone();
            let previous = desktop.clone();
            let (next, next_fonts) = cx
                .background_executor()
                .spawn(async move { reread(&paths, &previous, fonts, monospace_family) })
                .await;
            fonts = next_fonts;
            if next != desktop {
                desktop = next.clone();
                cx.update(|cx| cx.set_global(next));
            }
        }
    })
    .detach();
}

fn reread(
    paths: &Paths,
    previous: &Desktop,
    fonts: Option<FontsStamp>,
    monospace: impl FnOnce() -> Option<SharedString>,
) -> (Desktop, Option<FontsStamp>) {
    let mut next = Desktop {
        font: previous.font.clone(),
        ..Desktop::read(paths)
    };
    let stamp = fonts_stamp(paths);
    if stamp != fonts
        && let Some(font) = monospace()
    {
        next.font = Some(font);
    }
    (next, stamp)
}

type FontsStamp = (SystemTime, u64);

fn fonts_stamp(paths: &Paths) -> Option<FontsStamp> {
    let metadata = fs::metadata(paths.fontconfig.join("fonts.conf")).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

pub(crate) fn monospace_family() -> Option<SharedString> {
    let output = Command::new("fc-match")
        .args(["monospace", "-f", "%{family}"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    first_family(&String::from_utf8(output.stdout).ok()?)
}

fn first_family(families: &str) -> Option<SharedString> {
    let family = families.lines().next()?.split(',').next()?.trim();
    (!family.is_empty()).then(|| family.to_owned().into())
}

#[derive(Clone, Debug)]
struct Paths {
    toggles: PathBuf,
    current: PathBuf,
    config: PathBuf,
    fontconfig: PathBuf,
}

impl Paths {
    fn from_env() -> Self {
        let home = home_dir();
        let state_home = xdg_dir("XDG_STATE_HOME", ".local/state", &home);
        Self::new(&home, &state_home)
    }

    fn new(home: &Path, state_home: &Path) -> Self {
        Self {
            toggles: state_home.join("omarchy/toggles/hypr"),
            current: home.join(".local/state/omarchy/current"),
            config: home.join(".config/omarchy"),
            fontconfig: home.join(".config/fontconfig"),
        }
    }

    fn theme(&self) -> PathBuf {
        self.current.join("theme")
    }

    fn transparency(&self) -> Transparency {
        if !self.current.exists() || self.toggles.join("window-opaque.lua").exists() {
            Transparency::Opaque
        } else if self.toggles.join("window-glassy.lua").exists() {
            Transparency::Glassy
        } else {
            Transparency::Transparent
        }
    }

    fn text_scale(&self) -> TextScale {
        [
            self.config.join("shell.toml"),
            self.theme().join("shell.toml"),
        ]
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .find_map(|contents| text_scale_from(&contents))
        .unwrap_or_default()
    }

    fn folders(&self) -> [PathBuf; 5] {
        [
            self.toggles.clone(),
            self.current.clone(),
            self.theme(),
            self.config.clone(),
            self.fontconfig.clone(),
        ]
    }
}

fn text_scale_from(shell_toml: &str) -> Option<TextScale> {
    let table: toml::Table = shell_toml.parse().ok()?;
    let font = table.get("font")?.as_table()?;
    let value = font.get("base-size")?;
    let size = value
        .as_float()
        .or_else(|| value.as_integer().map(|n| n as f64))? as f32;
    TextScale::new(size / OMARCHY_BASELINE_FONT_SIZE)
}
