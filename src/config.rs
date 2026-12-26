use crate::checked::{RadiusKm, RoadbookFontPercent, TextPercent, TextScale};
use serde::Deserialize;
use std::{
    env, fmt,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use toml_edit::DocumentMut;

pub const BASE_REM_SIZE: f32 = 16.;
pub const TEMP_PREFIX: &str = ".~";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Omarchy,
    Light,
    Dark,
}

impl ThemeMode {
    fn key(self) -> &'static str {
        match self {
            ThemeMode::Omarchy => "omarchy",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Csv,
    Gpx,
    Markdown,
    Json,
}

impl ExportFormat {
    pub const ALL: [Self; 4] = [Self::Csv, Self::Gpx, Self::Markdown, Self::Json];

    fn key(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Gpx => "gpx",
            Self::Markdown => "markdown",
            Self::Json => "json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV (.csv)",
            Self::Gpx => "GPX Waypoints (.gpx)",
            Self::Markdown => "Markdown (.md)",
            Self::Json => "JSON (.json)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Gpx => "gpx",
            Self::Markdown => "md",
            Self::Json => "json",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    path: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub theme: ThemeMode,
    pub text_percent: TextPercent,
    pub roadbook_font_percent: RoadbookFontPercent,
    pub radius: RadiusKm,
    pub show_map_tiles: bool,
    pub exclude_campervan_only: bool,
    pub export_format: ExportFormat,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FileConfig {
    theme: Option<ThemeMode>,
    text_percent: Option<u32>,
    roadbook_font_percent: Option<u32>,
    radius_km: Option<f64>,
    show_map_tiles: Option<bool>,
    exclude_campervan_only: Option<bool>,
    export_format: Option<ExportFormat>,
}

impl Config {
    pub fn load() -> (Self, Option<String>) {
        let home = home_dir();
        let path = xdg_dir("XDG_CONFIG_HOME", ".config", &home).join("camping/config.toml");
        let data_dir = xdg_dir("XDG_DATA_HOME", ".local/share", &home).join("camping");
        let cache_dir = xdg_dir("XDG_CACHE_HOME", ".cache", &home).join("camping");
        Self::load_from(path, data_dir, cache_dir)
    }

    fn load_from(path: PathBuf, data_dir: PathBuf, cache_dir: PathBuf) -> (Self, Option<String>) {
        let (file, problem) = read_file_config(&path);
        (Self::resolve(file, path, data_dir, cache_dir), problem)
    }

    fn resolve(file: FileConfig, path: PathBuf, data_dir: PathBuf, cache_dir: PathBuf) -> Self {
        Self {
            path,
            data_dir,
            cache_dir,
            theme: file.theme.unwrap_or_default(),
            text_percent: file
                .text_percent
                .map(TextPercent::nearest)
                .unwrap_or_default(),
            roadbook_font_percent: file
                .roadbook_font_percent
                .map(RoadbookFontPercent::nearest)
                .unwrap_or_default(),
            radius: file.radius_km.map(RadiusKm::clamped).unwrap_or_default(),
            show_map_tiles: file.show_map_tiles.unwrap_or(true),
            exclude_campervan_only: file.exclude_campervan_only.unwrap_or(true),
            export_format: file.export_format.unwrap_or_default(),
        }
    }

    #[cfg(test)]
    pub fn for_test(root: &Path) -> Self {
        Self {
            path: root.join("config/config.toml"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            theme: ThemeMode::default(),
            text_percent: TextPercent::default(),
            roadbook_font_percent: RoadbookFontPercent::default(),
            radius: RadiusKm::default(),
            show_map_tiles: false,
            exclude_campervan_only: true,
            export_format: ExportFormat::default(),
        }
    }

    pub fn rem_px(&self, desktop_text_scale: TextScale) -> f32 {
        BASE_REM_SIZE * desktop_text_scale.get() * self.text_percent.get() as f32 / 100.
    }

    pub fn datatourisme_cache_path(&self) -> PathBuf {
        self.data_dir.join("datatourisme.json")
    }

    pub fn overpass_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("overpass")
    }

    pub fn places_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("places")
    }

    pub fn roadbook_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("roadbook")
    }

    pub fn tiles_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("tiles")
    }

    pub fn set_theme(&mut self, theme: ThemeMode) -> io::Result<()> {
        self.theme = theme;
        self.save("theme", Some(theme.key().into()))
    }

    pub fn set_text_percent(&mut self, percent: TextPercent) -> io::Result<()> {
        self.text_percent = percent;
        self.save("text_percent", Some(i64::from(percent.get()).into()))
    }

    pub fn set_roadbook_font_percent(&mut self, percent: RoadbookFontPercent) -> io::Result<()> {
        self.roadbook_font_percent = percent;
        self.save(
            "roadbook_font_percent",
            Some(i64::from(percent.get()).into()),
        )
    }

    pub fn set_radius(&mut self, radius: RadiusKm) -> io::Result<()> {
        self.radius = radius;
        self.save("radius_km", Some(radius.get().into()))
    }

    pub fn set_show_map_tiles(&mut self, show: bool) -> io::Result<()> {
        self.show_map_tiles = show;
        self.save("show_map_tiles", Some(show.into()))
    }

    pub fn set_exclude_campervan_only(&mut self, exclude: bool) -> io::Result<()> {
        self.exclude_campervan_only = exclude;
        self.save("exclude_campervan_only", Some(exclude.into()))
    }

    pub fn set_export_format(&mut self, format: ExportFormat) -> io::Result<()> {
        self.export_format = format;
        self.save("export_format", Some(format.key().into()))
    }

    fn save(&self, key: &str, value: Option<toml_edit::Value>) -> io::Result<()> {
        let path = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let mut document: DocumentMut = contents
            .parse()
            .map_err(|error| invalid(&self.path, error))?;
        match value {
            Some(mut value) => {
                if let Some(previous) = document.get(key).and_then(|item| item.as_value()) {
                    *value.decor_mut() = previous.decor().clone();
                }
                document[key] = toml_edit::Item::Value(value);
            }
            None => {
                document.remove(key);
            }
        }
        let updated = document.to_string();
        toml::from_str::<FileConfig>(&updated).map_err(|error| invalid(&self.path, error))?;

        let dir = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let name = path.file_name().and_then(|name| name.to_str());
        write_atomically(dir, name.unwrap_or("config.toml"), updated.as_bytes())
    }
}

pub fn write_atomically(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(
        "{TEMP_PREFIX}{name}.{}.{seq}.tmp",
        std::process::id()
    ));
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    if let Err(err) = fs::rename(&temp, dir.join(name)) {
        let _ = fs::remove_file(&temp);
        return Err(err);
    }
    Ok(())
}

fn read_file_config(path: &Path) -> (FileConfig, Option<String>) {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return (FileConfig::default(), Some(unreadable(path, error))),
    };
    match toml::from_str(&contents) {
        Ok(file) => (file, None),
        Err(error) => (
            FileConfig::default(),
            Some(unreadable(path, error.message())),
        ),
    }
}

fn unreadable(path: &Path, error: impl fmt::Display) -> String {
    format!(
        "Can't read {}: {error}. Using the default settings.",
        path.display()
    )
}

fn invalid(path: &Path, error: impl fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {error}", path.display()),
    )
}

pub(crate) fn home_dir() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub(crate) fn xdg_dir(variable: &str, fallback: &str, home: &Path) -> PathBuf {
    env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(fallback))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_roundtrip_preserve_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("camping/config.toml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "# user comment\ntheme = \"light\" # daytime\n").unwrap();

        let (mut cfg, problem) = Config::load_from(
            path.clone(),
            dir.path().join("data"),
            dir.path().join("cache"),
        );
        assert_eq!(problem, None);
        assert_eq!(cfg.theme, ThemeMode::Light);
        assert_eq!(cfg.radius.get(), 5.0);
        assert!(cfg.exclude_campervan_only);
        assert!(cfg.show_map_tiles);

        cfg.set_theme(ThemeMode::Dark).unwrap();
        cfg.set_roadbook_font_percent(RoadbookFontPercent::nearest(160))
            .unwrap();
        cfg.set_radius(RadiusKm::clamped(10.0)).unwrap();
        cfg.set_export_format(ExportFormat::Gpx).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# user comment"));
        assert!(text.contains("theme = \"dark\" # daytime"));

        let (reloaded, problem) =
            Config::load_from(path, dir.path().join("data"), dir.path().join("cache"));
        assert_eq!(problem, None);
        assert_eq!(reloaded.theme, ThemeMode::Dark);
        assert_eq!(reloaded.roadbook_font_percent.get(), 160);
        assert_eq!(reloaded.radius.get(), 10.0);
        assert_eq!(reloaded.export_format, ExportFormat::Gpx);
    }

    #[test]
    fn invalid_config_returns_defaults_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "unknown_key = 123\n").unwrap();

        let (mut cfg, problem) = Config::load_from(
            path.clone(),
            dir.path().join("data"),
            dir.path().join("cache"),
        );
        assert!(problem.is_some());
        assert_eq!(cfg.theme, ThemeMode::Omarchy);
        assert!(cfg.set_theme(ThemeMode::Dark).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "unknown_key = 123\n");
    }
}
