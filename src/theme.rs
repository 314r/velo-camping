#[cfg(not(test))]
use crate::watch::FolderWatcher;
use crate::{config::home_dir, desktop, look::MAC};
use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, Task, WindowAppearance, px, rgb};
#[cfg(not(test))]
use std::time::Duration;
use std::{
    collections::HashMap,
    fmt, fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[cfg(not(test))]
const THEME_SETTLE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners {
    pub none: Pixels,
    pub sm: Pixels,
    pub md: Pixels,
    pub full: Pixels,
}

impl Global for Corners {}

impl Corners {
    pub fn from_rounding(rounding: f32) -> Self {
        if !rounding.is_finite() || rounding <= 0. {
            return Self::default();
        }
        Self {
            none: Pixels::ZERO,
            sm: px((rounding / 2.).min(4.)),
            md: px(rounding),
            full: px(9999.),
        }
    }

    pub fn mac() -> Self {
        let (small, control) = crate::macos::CORNERS;
        Self {
            none: Pixels::ZERO,
            sm: px(small),
            md: px(control),
            full: px(9999.),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: SharedString,
    pub appearance: Appearance,
    pub background: Hsla,
    pub surface: Hsla,
    pub inset: Hsla,
    pub foreground: Hsla,
    pub secondary: Hsla,
    pub bright: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub selection: Hsla,
    pub border: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
    pub mono_font: SharedString,
}

impl Global for Theme {}

#[derive(Debug)]
pub struct ThemeLoadError(String);

impl fmt::Display for ThemeLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ThemeLoadError {}

struct SystemThemeWatcher {
    _task: Task<()>,
}

impl Global for SystemThemeWatcher {}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
    fn corners(&self) -> Corners;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }

    fn corners(&self) -> Corners {
        self.try_global::<Corners>().copied().unwrap_or_default()
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(Corners::default());
    cx.set_global(Theme::tokyo_night());
}

pub fn set_corners(corners: Corners, cx: &mut App) {
    if cx.try_global::<Corners>() == Some(&corners) {
        return;
    }
    cx.set_global(corners);
    cx.refresh_windows();
}

pub fn stop_following(cx: &mut App) {
    if cx.try_global::<SystemThemeWatcher>().is_some() {
        cx.remove_global::<SystemThemeWatcher>();
    }
}

impl Theme {
    pub fn tokyo_night() -> Self {
        Self {
            name: "Tokyo Night".into(),
            appearance: Appearance::Dark,
            background: rgb(0x1a1b26).into(),
            surface: rgb(0x24283b).into(),
            inset: rgb(0x13141c).into(),
            foreground: rgb(0xa9b1d6).into(),
            secondary: rgb(0xa9b1d6).into(),
            bright: rgb(0xc0caf5).into(),
            accent: rgb(0x7aa2f7).into(),
            on_accent: rgb(0x13141c).into(),
            selection: rgb(0x292e42).into(),
            border: rgb(0x414868).into(),
            danger: rgb(0xf7768e).into(),
            warning: rgb(0xe0af68).into(),
            success: rgb(0x9ece6a).into(),
            mono_font: default_mono_font(),
        }
    }

    pub fn flexoki_light() -> Self {
        Self {
            name: "Flexoki Light".into(),
            appearance: Appearance::Light,
            background: rgb(0xfffcf0).into(),
            surface: rgb(0xf2f0e5).into(),
            inset: rgb(0xe6e4d9).into(),
            foreground: rgb(0x100f0f).into(),
            secondary: rgb(0x575653).into(),
            bright: rgb(0x100f0f).into(),
            accent: rgb(0x205ea6).into(),
            on_accent: rgb(0xfffcf0).into(),
            selection: rgb(0xdad8ce).into(),
            border: rgb(0xb7b5ac).into(),
            danger: rgb(0xaf3029).into(),
            warning: rgb(0x855b00).into(),
            success: rgb(0x526600).into(),
            mono_font: default_mono_font(),
        }
    }

    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::flexoki_light(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::tokyo_night(),
        }
    }

    pub fn has_omarchy_theme() -> bool {
        Self::has_omarchy_theme_in(&home_dir())
    }

    pub fn has_omarchy_theme_in(home: &Path) -> bool {
        !home.as_os_str().is_empty()
            && [
                ".local/state/omarchy/current/theme/colors.toml",
                ".config/omarchy/current/theme/colors.toml",
            ]
            .into_iter()
            .any(|rel| home.join(rel).is_file())
    }

    pub fn normal_fill(&self) -> Hsla {
        self.foreground.opacity(0.04)
    }

    pub fn hover_fill(&self) -> Hsla {
        self.foreground.opacity(0.08)
    }

    pub fn selected_fill(&self) -> Hsla {
        self.foreground.opacity(0.18)
    }

    pub fn pressed_fill(&self) -> Hsla {
        self.foreground.opacity(0.22)
    }

    pub fn control_border(&self) -> Hsla {
        self.foreground.opacity(0.40)
    }

    pub fn focus_border(&self) -> Hsla {
        self.foreground.opacity(0.25)
    }

    pub fn divider(&self) -> Hsla {
        self.foreground.opacity(0.12)
    }

    pub fn placeholder(&self) -> Hsla {
        self.foreground.opacity(0.55)
    }

    pub fn apply(self, cx: &mut App) {
        stop_following(cx);
        self.apply_palette(cx);
    }

    fn apply_palette(self, cx: &mut App) {
        cx.set_global(self);
        cx.refresh_windows();
    }

    #[cfg(not(test))]
    pub fn follow_system(cx: &mut App) {
        let home = home_dir();
        let home = (!home.as_os_str().is_empty()).then_some(home);
        Self::follow_system_from_home(home, cx);
    }

    #[cfg(not(test))]
    fn follow_system_from_home(home: Option<PathBuf>, cx: &mut App) {
        stop_following(cx);
        let Some(home) = home.filter(|home| !home.as_os_str().is_empty()) else {
            Self::tokyo_night().apply(cx);
            return;
        };
        let folders = [
            home.join(".local/state/omarchy/current"),
            home.join(".local/state/omarchy/current/theme"),
            home.join(".config/omarchy/current"),
            home.join(".config/omarchy/current/theme"),
        ];
        let watcher = FolderWatcher::new(folders.to_vec(), true);
        let mut previous = Self::system_from_home(Some(&home));
        previous.clone().apply_palette(cx);
        let mut watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => {
                eprintln!("camping: can't watch the desktop theme: {error}");
                return;
            }
        };
        let task = cx.spawn(async move |cx| {
            loop {
                watcher
                    .changed(|| cx.background_executor().timer(THEME_SETTLE))
                    .await;
                let home = home.clone();
                let next = cx
                    .background_executor()
                    .spawn(async move { Self::system_from_home(Some(&home)) })
                    .await;
                if next != previous {
                    previous = next.clone();
                    cx.update(|cx| next.apply_palette(cx));
                }
            }
        });
        cx.set_global(SystemThemeWatcher { _task: task });
    }

    #[cfg(test)]
    pub fn system_or_default() -> Self {
        let home = home_dir();
        let home = (!home.as_os_str().is_empty()).then_some(home);
        Self::system_from_home(home.as_deref())
    }

    pub fn system_from_home(home: Option<&Path>) -> Self {
        home.filter(|home| !home.as_os_str().is_empty())
            .and_then(|home| {
                let current = home.join(".local/state/omarchy/current");
                let path = match fs::symlink_metadata(&current) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        home.join(".config/omarchy/current")
                    }
                    _ => current,
                };
                Self::from_current_dir(path).ok()
            })
            .unwrap_or_else(Self::tokyo_night)
    }

    pub fn from_current_dir(path: impl AsRef<Path>) -> Result<Self, ThemeLoadError> {
        let path = path.as_ref();
        let theme_dir = path.join("theme");
        let file = theme_dir.join("colors.toml");
        let contents = fs::read_to_string(&file)
            .map_err(|error| ThemeLoadError(format!("{}: {error}", file.display())))?;
        let name = fs::read_to_string(path.join("theme.name"))
            .ok()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Omarchy".into());
        let light_mode_file = theme_dir.join("light.mode").exists();
        Self::from_colors_toml(name.trim(), &contents, light_mode_file)
    }

    pub fn from_colors_toml(
        name: &str,
        contents: &str,
        light_mode_file: bool,
    ) -> Result<Self, ThemeLoadError> {
        let mut colors: HashMap<String, Hsla> = HashMap::new();
        let mut modes: HashMap<String, String> = HashMap::new();

        for (index, raw_line) in contents.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((raw_key, raw_value)) = line.split_once('=') else {
                return Err(ThemeLoadError(format!(
                    "line {}: expected key = value",
                    index + 1
                )));
            };
            let key = raw_key.trim();
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(ThemeLoadError(format!(
                    "line {}: invalid key {key:?}",
                    index + 1
                )));
            }
            let value = parse_entry_value(raw_value.trim()).ok_or_else(|| {
                ThemeLoadError(format!("line {}: invalid value for {key}", index + 1))
            })?;

            if matches!(key, "mode" | "theme_type") {
                if !matches!(value, "light" | "dark") {
                    return Err(ThemeLoadError(format!("{key} must be dark or light")));
                }
                modes.insert(key.to_owned(), value.to_owned());
            } else if let Some(hex) = parse_hex_color(value) {
                colors.insert(key.to_owned(), hex);
            } else {
                return Err(ThemeLoadError(format!("{key} must use #RRGGBB")));
            }
        }

        let pick = |keys: &[&str]| -> Option<Hsla> {
            keys.iter().find_map(|key| colors.get(*key).copied())
        };
        let required = |keys: &[&str]| -> Result<Hsla, ThemeLoadError> {
            pick(keys).ok_or_else(|| ThemeLoadError(format!("missing {}", keys[0])))
        };

        let background = required(&["background", "bg", "color0"])?;
        let foreground = required(&["foreground", "fg", "color7"])?;
        let accent = required(&["accent"])?;
        let danger = required(&["red", "color1"])?;
        let warning = required(&["yellow", "color3"])?;
        let success = required(&["green", "color2"])?;

        let appearance = match modes
            .get("mode")
            .or_else(|| modes.get("theme_type"))
            .map(String::as_str)
        {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ if light_mode_file => Appearance::Light,
            _ => {
                if luminance(background) > luminance(foreground) {
                    Appearance::Light
                } else {
                    Appearance::Dark
                }
            }
        };

        let surface =
            pick(&["lighter_background"]).unwrap_or_else(|| mix_srgb(background, foreground, 0.05));
        let inset =
            pick(&["dark_background"]).unwrap_or_else(|| mix_srgb(background, foreground, 0.08));
        let bright =
            pick(&["bright_foreground", "selection_foreground", "cursor"]).unwrap_or(foreground);
        let secondary = mix_srgb(background, foreground, 0.75);
        let selection = pick(&["selection", "selection_background"])
            .unwrap_or_else(|| mix_srgb(background, accent, 0.2));
        let border = pick(&["muted", "color8", "dark_foreground"])
            .unwrap_or_else(|| mix_srgb(background, foreground, 0.25));
        let on_accent = readable_on(accent);

        Ok(Self {
            name: name.to_owned().into(),
            appearance,
            background,
            surface,
            inset,
            foreground,
            secondary,
            bright,
            accent,
            on_accent,
            selection,
            border,
            danger,
            warning,
            success,
            mono_font: default_mono_font(),
        })
    }
}

fn parse_entry_value(raw: &str) -> Option<&str> {
    if let Some(first @ ('"' | '\'')) = raw.chars().next() {
        let rest = &raw[1..];
        let end = rest.find(first)?;
        let trailing = rest[end + 1..].trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        Some(&rest[..end])
    } else {
        let value = match raw.find(|c: char| c.is_whitespace()) {
            Some(ws) => {
                let trailing = raw[ws..].trim();
                if !trailing.is_empty() && !trailing.starts_with('#') {
                    return None;
                }
                &raw[..ws]
            }
            None => raw,
        };
        (!value.is_empty()).then_some(value)
    }
}

fn parse_hex_color(value: &str) -> Option<Hsla> {
    let hex = value
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let rgb_u32 = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(rgb_u32).into())
}

pub fn readable_on(background: Hsla) -> Hsla {
    let black: Hsla = rgb(0x000000).into();
    let white: Hsla = rgb(0xffffff).into();
    if contrast(background, black) > contrast(background, white) {
        black
    } else {
        white
    }
}

pub fn mix_srgb(a: Hsla, b: Hsla, amount: f32) -> Hsla {
    let amount = amount.clamp(0., 1.);
    let a: Rgba = a.into();
    let b: Rgba = b.into();
    Rgba {
        r: a.r + (b.r - a.r) * amount,
        g: a.g + (b.g - a.g) * amount,
        b: a.b + (b.b - a.b) * amount,
        a: 1.,
    }
    .into()
}

pub fn luminance(color: Hsla) -> f32 {
    let color: Rgba = color.into();
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn default_mono_font() -> SharedString {
    if MAC {
        return "Menlo".into();
    }
    static FONT: OnceLock<SharedString> = OnceLock::new();
    FONT.get_or_init(|| desktop::monospace_family().unwrap_or_else(|| "monospace".into()))
        .clone()
}

pub fn follow_hyprland(cx: &mut App) {
    #[cfg(unix)]
    if let Some(sockets) = hyprland::sockets() {
        follow_hyprland_sockets(sockets, cx);
    }
    #[cfg(not(unix))]
    let _ = cx;
}

#[cfg(unix)]
fn follow_hyprland_sockets(sockets: PathBuf, cx: &mut App) {
    let (sender, reloads) = async_channel::bounded(1);
    let listening = hyprland::listen(sockets.clone(), sender);
    if let Some(rounding) = hyprland::rounding(&sockets) {
        set_corners(Corners::from_rounding(rounding as f32), cx);
    }
    if let Err(error) = listening {
        eprintln!("camping: can't follow Hyprland corners: {error}");
        return;
    }
    cx.spawn(async move |cx| {
        while reloads.recv().await.is_ok() {
            let sockets = sockets.clone();
            let rounding = cx
                .background_executor()
                .spawn(async move { hyprland::rounding(&sockets) })
                .await;
            if let Some(rounding) = rounding {
                cx.update(|cx| set_corners(Corners::from_rounding(rounding as f32), cx));
            }
        }
    })
    .detach();
}

#[cfg(unix)]
mod hyprland {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::net::UnixStream,
        path::{Path, PathBuf},
        time::Duration,
    };

    const TIMEOUT: Duration = Duration::from_millis(250);
    const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
    const MAX_BACKOFF: Duration = Duration::from_secs(60);

    pub(super) fn sockets() -> Option<PathBuf> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
        let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        (!runtime.is_empty() && !instance.is_empty())
            .then(|| PathBuf::from(runtime).join("hypr").join(instance))
    }

    pub(super) fn rounding(sockets: &Path) -> Option<u32> {
        let mut socket = UnixStream::connect(sockets.join(".socket.sock")).ok()?;
        socket.set_read_timeout(Some(TIMEOUT)).ok()?;
        socket.set_write_timeout(Some(TIMEOUT)).ok()?;
        socket.write_all(b"j/getoption decoration:rounding").ok()?;
        let mut reply = String::new();
        socket.read_to_string(&mut reply).ok()?;
        let reply: serde_json::Value = serde_json::from_str(&reply).ok()?;
        u32::try_from(reply.get("int")?.as_i64()?).ok()
    }

    pub(super) fn listen(
        sockets: PathBuf,
        reloads: async_channel::Sender<()>,
    ) -> std::io::Result<()> {
        let first = UnixStream::connect(sockets.join(".socket2.sock"))?;
        std::thread::Builder::new()
            .name("hyprland-events".into())
            .spawn(move || {
                let mut current = Some(first);
                let mut backoff = INITIAL_BACKOFF;
                loop {
                    let stream = match current.take() {
                        Some(stream) => stream,
                        None => match UnixStream::connect(sockets.join(".socket2.sock")) {
                            Ok(stream) => {
                                backoff = INITIAL_BACKOFF;
                                let _ = reloads.try_send(());
                                stream
                            }
                            Err(_) => {
                                if reloads.is_closed() {
                                    break;
                                }
                                std::thread::sleep(backoff);
                                backoff = (backoff * 2).min(MAX_BACKOFF);
                                continue;
                            }
                        },
                    };
                    for event in BufReader::new(stream).split(b'\n') {
                        let Ok(event) = event else { break };
                        if event.starts_with(b"configreloaded>>") {
                            let _ = reloads.try_send(());
                        }
                        if reloads.is_closed() {
                            return;
                        }
                    }
                    if reloads.is_closed() {
                        break;
                    }
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_home(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("camping-theme-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn for_appearance_maps_light_and_dark() {
        assert_eq!(
            Theme::for_appearance(WindowAppearance::Light).appearance,
            Appearance::Light
        );
        assert_eq!(
            Theme::for_appearance(WindowAppearance::VibrantLight).appearance,
            Appearance::Light
        );
        assert_eq!(
            Theme::for_appearance(WindowAppearance::Dark).appearance,
            Appearance::Dark
        );
        assert_eq!(
            Theme::for_appearance(WindowAppearance::VibrantDark).appearance,
            Appearance::Dark
        );
    }

    #[test]
    fn has_omarchy_theme_in_distinguishes_omarchy_from_vanilla_linux() {
        let vanilla = temp_home("vanilla");
        assert!(!Theme::has_omarchy_theme_in(&vanilla));

        let theme_dir = vanilla.join(".local/state/omarchy/current/theme");
        fs::create_dir_all(&theme_dir).unwrap();
        assert!(!Theme::has_omarchy_theme_in(&vanilla));

        fs::write(theme_dir.join("colors.toml"), "background = \"#1a1b26\"\n").unwrap();
        assert!(Theme::has_omarchy_theme_in(&vanilla));

        let _ = fs::remove_dir_all(&vanilla);
    }
}
