use crate::{
    assets::{IconName, icon},
    campsite::{
        Campsite, MatchedCampsite, MonthDay, OpenStatus, StarFilter, match_campsites_to_track,
        month_full, month_short, normalize_ascii_lower, parse_user_day_month,
    },
    checked::{RadiusKm, RoadbookFontPercent, TextPercent},
    config::{Config, ExportFormat, ThemeMode},
    desktop::{self, Desktop},
    export,
    gpx::{GpxTrack, load_gpx},
    look::MAC,
    macos,
    map::{MapEvent, MapView},
    query::{QueryParams, QueryTicket, QueryTracker},
    roadbook::{self, NamedPlace, Roadbook},
    settings::{self, SettingsWindow},
    shortcuts::{self, primary},
    sources::{
        self,
        datatourisme::{DataTourismeCache, SyncProgress, sync_datatourisme},
    },
    theme::{ActiveTheme, Theme},
    title_bar::{self, BAR_HEIGHT, TitleBar},
    ui::{
        self, ButtonVariant, MenuItem, SearchInputEvent, SearchInputState, button, date_input,
        dialog, dialog_popup, dialog_title, menu, search_input, with_tooltip,
    },
};
use gpui::{
    Anchor, App, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyBinding, MouseButton, PathPromptOptions, Render, ScrollHandle, ScrollStrategy,
    SharedString, Styled, Subscription, Task, UniformListScrollHandle, Window, WindowHandle, div,
    prelude::*, px, rems, rgb, transparent_black, uniform_list,
};
use std::{
    fs, io,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const NOTICE_DURATION: Duration = Duration::from_secs(4);
pub(crate) const KEY_CONTEXT: &str = "Camping";

gpui::actions!(
    camping,
    [
        OpenGpx,
        ShowCampsitesTab,
        ShowRoadbookTab,
        PrintRoadbook,
        FindCampsite,
        PreviousCampsite,
        NextCampsite,
        RefreshData,
        ExportDefault,
        CopyList,
        CopyPhone,
        FitMap,
        GoBack,
        OpenSettings,
        IncreaseTextSize,
        DecreaseTextSize,
        ResetTextSize,
        ToggleShortcuts,
        CloseWindow,
        Quit
    ]
);

pub fn init(cx: &mut App) {
    desktop::init(cx);
    cx.on_action(|_: &Quit, cx| cx.quit());

    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(primary!("o"), OpenGpx, context),
        KeyBinding::new(primary!("1"), ShowCampsitesTab, context),
        KeyBinding::new(primary!("2"), ShowRoadbookTab, context),
        KeyBinding::new(primary!("p"), PrintRoadbook, context),
        KeyBinding::new(primary!("f"), FindCampsite, context),
        KeyBinding::new("alt-up", PreviousCampsite, context),
        KeyBinding::new("alt-down", NextCampsite, context),
        KeyBinding::new(primary!("r"), RefreshData, context),
        KeyBinding::new(primary!("e"), ExportDefault, context),
        KeyBinding::new(primary!("shift-c"), CopyList, context),
        KeyBinding::new(primary!("c"), CopyPhone, context),
        KeyBinding::new(primary!("l"), FitMap, context),
        KeyBinding::new("escape", GoBack, context),
        KeyBinding::new(primary!(","), OpenSettings, context),
        KeyBinding::new(primary!("="), IncreaseTextSize, context),
        KeyBinding::new(primary!("+"), IncreaseTextSize, context),
        KeyBinding::new(primary!("-"), DecreaseTextSize, context),
        KeyBinding::new(primary!("0"), ResetTextSize, context),
        KeyBinding::new("f1", ToggleShortcuts, context),
        KeyBinding::new(primary!("/"), ToggleShortcuts, context),
        KeyBinding::new(primary!("q"), Quit, context),
    ]);
    settings::bind_keys(cx);

    use_mono_font(cx);
    cx.observe_global::<Theme>(use_mono_font).detach();
    cx.observe_global::<Desktop>(use_mono_font).detach();
}

fn use_mono_font(cx: &mut App) {
    let wanted = cx
        .global::<Desktop>()
        .font
        .clone()
        .unwrap_or_else(|| cx.theme().mono_font.clone());
    if cx.theme().mono_font != wanted {
        cx.global_mut::<Theme>().mono_font = wanted;
        cx.refresh_windows();
    }
}

pub fn apply_theme(mode: ThemeMode, cx: &mut App) {
    match mode {
        ThemeMode::Omarchy => follow_desktop_theme(cx),
        ThemeMode::Light => Theme::flexoki_light().apply(cx),
        ThemeMode::Dark => Theme::tokyo_night().apply(cx),
    }
    if MAC {
        macos::use_system_accent(cx);
        macos::round_corners(cx);
    }
    use_mono_font(cx);
}

#[cfg(not(test))]
fn follow_desktop_theme(cx: &mut App) {
    if !MAC && Theme::has_omarchy_theme() {
        return Theme::follow_system(cx);
    }
    Theme::for_appearance(cx.window_appearance()).apply(cx);
}

#[cfg(test)]
fn follow_desktop_theme(cx: &mut App) {
    Theme::system_or_default().apply(cx);
}

pub fn follow_window_appearance(app: &Entity<CampingApp>, window: &mut Window) {
    let weak = app.downgrade();
    window
        .observe_window_appearance(move |_, cx| {
            let follows = (MAC || !Theme::has_omarchy_theme())
                && weak
                    .upgrade()
                    .is_some_and(|app| app.read(cx).config().theme == ThemeMode::Omarchy);
            if follows {
                apply_theme(ThemeMode::Omarchy, cx);
            }
        })
        .detach();
    window
        .observe_button_layout_changed(|window, _| window.refresh())
        .detach();
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum OpeningFilter {
    #[default]
    Any,
    Today,
    YearRound,
    Month(u8),
    DayMonth(MonthDay),
}

impl OpeningFilter {
    fn is_active(self) -> bool {
        !matches!(self, Self::Any)
    }

    fn label(self) -> String {
        match self {
            Self::Any => "Any date".into(),
            Self::Today => {
                let today = today_month_day();
                format!("Today ({:02} {})", today.day(), month_short(today.month()))
            }
            Self::YearRound => "Year-round".into(),
            Self::Month(m) => month_full(m).into(),
            Self::DayMonth(date) => format!("{:02} {}", date.day(), month_short(date.month())),
        }
    }

    fn status(self, campsite: &Campsite) -> OpenStatus {
        match self {
            Self::Any => OpenStatus::Open,
            Self::Today => campsite.open_status_on(today_month_day()),
            Self::YearRound => campsite.year_round_status(),
            Self::Month(m) => campsite.open_status_in_month(m),
            Self::DayMonth(date) => campsite.open_status_on(date),
        }
    }
}

fn today_month_day() -> MonthDay {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    MonthDay::from_unix_days(secs.div_euclid(86_400))
}

#[derive(Clone, Debug)]
enum DataTourismeState {
    Idle,
    Syncing(SyncProgress),
    Ready { count: usize, age: String },
    Error(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ActiveTab {
    #[default]
    Campsites,
    Roadbook,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    Radius,
    Export,
    Opening,
    RoadbookStep,
    RoadbookFont,
}

pub struct CampingApp {
    config: Config,
    active_tab: ActiveTab,
    track: Option<Arc<GpxTrack>>,
    all_matches: Arc<Vec<MatchedCampsite>>,
    selected_id: Option<String>,
    only_with_phone: bool,
    only_municipal: bool,
    star_filter: StarFilter,
    opening_filter: OpeningFilter,
    include_unknown_dates: bool,
    date_input: Entity<SearchInputState>,
    search_open: bool,
    search_input: Entity<SearchInputState>,
    open_menu: Option<OpenMenu>,
    query: QueryTracker,
    query_task: Option<Task<()>>,
    datatourisme_campsites: Arc<Vec<Campsite>>,
    datatourisme_state: DataTourismeState,
    datatourisme_task: Option<Task<()>>,
    roadbook_step_km: f64,
    roadbook_show_campsites: bool,
    roadbook_use_filters: bool,
    roadbook_scroll: ScrollHandle,
    places: Arc<Vec<NamedPlace>>,
    places_fingerprint: Option<String>,
    places_generation: u64,
    places_loading: bool,
    places_warning: Option<SharedString>,
    places_task: Option<Task<()>>,
    map: Entity<MapView>,
    list_scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    dialog_focus: FocusHandle,
    shortcuts_open: bool,
    problem: Option<SharedString>,
    notice: Option<SharedString>,
    notice_task: Option<Task<()>>,
    settings_window: Option<WindowHandle<SettingsWindow>>,
    settings_opening: bool,
    title_bar: TitleBar,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for CampingApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CampingApp {
    pub fn new(
        config: Config,
        initial_gpx: Option<PathBuf>,
        startup_problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| SearchInputState::new("Filter name, city, phone…", cx));
        let date_input = cx.new(|cx| SearchInputState::new("DD/MM", cx));
        let map = cx.new(|_| MapView::new(config.tiles_cache_dir(), config.show_map_tiles));
        let focus_handle = cx.focus_handle();
        let dialog_focus = cx.focus_handle();

        let cached_dt = DataTourismeCache::load(&config.datatourisme_cache_path());
        let has_initial_dt = cached_dt.is_some();
        let needs_dt_sync = match &cached_dt {
            Some(cache) => cache.is_stale(),
            None => true,
        };
        let (dt_campsites, dt_state) = match cached_dt {
            Some(cache) => {
                let count = cache.campsites.len();
                let age = cache.age_label();
                (
                    Arc::new(cache.campsites),
                    DataTourismeState::Ready { count, age },
                )
            }
            None => (Arc::new(Vec::new()), DataTourismeState::Idle),
        };

        let subscriptions = vec![
            cx.observe(&search_input, |this, _, cx| {
                this.sync_map_matches(cx);
                cx.notify();
            }),
            cx.observe(&date_input, |this, input, cx| {
                let raw = input.read(cx).text().trim().to_owned();
                if raw.is_empty() {
                    if matches!(this.opening_filter, OpeningFilter::DayMonth(_)) {
                        this.opening_filter = OpeningFilter::Any;
                        this.sync_map_matches(cx);
                    }
                } else if let Some(date) = parse_user_day_month(&raw) {
                    this.opening_filter = OpeningFilter::DayMonth(date);
                    this.sync_map_matches(cx);
                }
                cx.notify();
            }),
            cx.subscribe_in(&search_input, window, Self::on_search_event),
            cx.subscribe_in(&date_input, window, Self::on_date_input_event),
            cx.subscribe_in(&map, window, Self::on_map_event),
        ];

        let mut this = Self {
            config,
            active_tab: ActiveTab::Campsites,
            track: None,
            all_matches: Arc::new(Vec::new()),
            selected_id: None,
            only_with_phone: false,
            only_municipal: false,
            star_filter: StarFilter::default(),
            opening_filter: OpeningFilter::Any,
            include_unknown_dates: true,
            date_input,
            search_open: false,
            search_input,
            open_menu: None,
            query: QueryTracker::new(has_initial_dt),
            query_task: None,
            datatourisme_campsites: dt_campsites,
            datatourisme_state: dt_state,
            datatourisme_task: None,
            roadbook_step_km: roadbook::DEFAULT_STEP_KM,
            roadbook_show_campsites: true,
            roadbook_use_filters: true,
            roadbook_scroll: ScrollHandle::new(),
            places: Arc::new(Vec::new()),
            places_fingerprint: None,
            places_generation: 0,
            places_loading: false,
            places_warning: None,
            places_task: None,
            map,
            list_scroll: UniformListScrollHandle::new(),
            focus_handle,
            dialog_focus,
            shortcuts_open: false,
            problem: startup_problem.map(Into::into),
            notice: None,
            notice_task: None,
            settings_window: None,
            settings_opening: false,
            title_bar: TitleBar::default(),
            _subscriptions: subscriptions,
        };

        this.focus_handle.focus(window, cx);

        #[cfg(not(test))]
        if needs_dt_sync {
            this.start_datatourisme_sync(false, cx);
        }
        #[cfg(test)]
        let _ = needs_dt_sync;

        if let Some(path) = initial_gpx {
            this.open_gpx_path(path, cx);
        }

        this
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn is_datatourisme_syncing(&self) -> bool {
        self.query.is_dt_syncing()
    }

    pub fn datatourisme_status_summary(&self) -> String {
        match &self.datatourisme_state {
            DataTourismeState::Idle => "DATAtourisme France: waiting to sync".into(),
            DataTourismeState::Syncing(p) => {
                let mb = p.downloaded_bytes as f64 / (1024.0 * 1024.0);
                match p.total_bytes {
                    Some(total) if total > 0 => {
                        let total_mb = total as f64 / (1024.0 * 1024.0);
                        format!(
                            "Syncing DATAtourisme… {mb:.0}/{total_mb:.0} MB ({} campsites)",
                            p.campsites_found
                        )
                    }
                    _ => format!(
                        "Syncing DATAtourisme… {mb:.0} MB ({} campsites)",
                        p.campsites_found
                    ),
                }
            }
            DataTourismeState::Ready { count, age } => {
                format!("DATAtourisme France: {count} campsites (synced {age})")
            }
            DataTourismeState::Error(err) => format!("DATAtourisme sync failed: {err}"),
        }
    }

    pub fn start_datatourisme_sync(&mut self, manual: bool, cx: &mut Context<Self>) {
        if !self.query.start_dt_sync() {
            return;
        }
        let dest = self.config.datatourisme_cache_path();
        self.datatourisme_state = DataTourismeState::Syncing(SyncProgress {
            downloaded_bytes: 0,
            total_bytes: None,
            campsites_found: 0,
        });
        if manual {
            self.say("Syncing DATAtourisme France database…", cx);
        }
        cx.notify();

        let (tx, rx) = async_channel::bounded::<SyncProgress>(4);
        let progress_task = cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                if this
                    .update(cx, |app, cx| {
                        if matches!(app.datatourisme_state, DataTourismeState::Syncing(_)) {
                            app.datatourisme_state = DataTourismeState::Syncing(progress);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        self.datatourisme_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let res = sync_datatourisme(&dest, |progress| {
                        let _ = tx.try_send(progress);
                    });
                    drop(tx);
                    res
                })
                .await;
            drop(progress_task);

            this.update(cx, |app, cx| {
                app.datatourisme_task = None;
                match result {
                    Ok(cache) => {
                        let count = cache.campsites.len();
                        let age = cache.age_label();
                        app.datatourisme_campsites = Arc::new(cache.campsites);
                        app.datatourisme_state = DataTourismeState::Ready { count, age };
                        app.say(
                            format!("Synced {count} French campsites from DATAtourisme"),
                            cx,
                        );
                        if let Some((ticket, clear_stale)) = app.query.finish_dt_sync() {
                            app.spawn_query_task(ticket, clear_stale, cx);
                        }
                    }
                    Err(err) => {
                        app.query.fail_dt_sync();
                        app.datatourisme_state = DataTourismeState::Error(err.clone());
                        if manual {
                            app.problem = Some(err.into());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn clear_caches(&mut self, cx: &mut Context<Self>) {
        let _ = fs::remove_dir_all(self.config.overpass_cache_dir());
        let _ = fs::remove_dir_all(self.config.places_cache_dir());
        let _ = fs::remove_dir_all(self.config.roadbook_cache_dir());
        let _ = fs::remove_dir_all(self.config.tiles_cache_dir());
        self.map.update(cx, |map, cx| map.clear_tile_memory(cx));
        self.say("Cleared Overpass, roadbook, and map tile caches", cx);
    }

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_DURATION).await;
            this.update(cx, |app, cx| {
                app.notice = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn on_search_event(
        &mut self,
        _: &Entity<SearchInputState>,
        event: &SearchInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SearchInputEvent::Escape => {
                self.search_input.update(cx, |s, cx| s.clear(cx));
                self.search_open = false;
                self.focus_handle.focus(window, cx);
                self.sync_map_matches(cx);
                cx.notify();
            }
            SearchInputEvent::Submit => {
                self.focus_handle.focus(window, cx);
                if let Some(first) = self.visible_matches(cx).first() {
                    let id = first.campsite.id.clone();
                    self.select_by_id(id, true, cx);
                }
            }
        }
    }

    fn on_date_input_event(
        &mut self,
        _: &Entity<SearchInputState>,
        event: &SearchInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SearchInputEvent::Escape => {
                self.date_input.update(cx, |s, cx| s.clear(cx));
                if matches!(self.opening_filter, OpeningFilter::DayMonth(_)) {
                    self.opening_filter = OpeningFilter::Any;
                }
                self.focus_handle.focus(window, cx);
                self.sync_map_matches(cx);
                cx.notify();
            }
            SearchInputEvent::Submit => {
                self.focus_handle.focus(window, cx);
            }
        }
    }

    fn on_map_event(
        &mut self,
        _: &Entity<MapView>,
        event: &MapEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            MapEvent::SelectCampsite(idx) => {
                let visible = self.visible_matches(cx);
                if let Some(m) = visible.get(*idx) {
                    self.selected_id = Some(m.campsite.id.clone());
                    self.list_scroll
                        .scroll_to_item(*idx, ScrollStrategy::Center);
                    cx.notify();
                }
            }
            MapEvent::ToggleTiles => {
                let next = !self.config.show_map_tiles;
                self.set_show_map_tiles(next, cx);
            }
        }
    }

    fn prompt_open_gpx(&mut self, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open GPX itinerary".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |app, cx| app.open_gpx_path(path, cx)).ok();
            }
        })
        .detach();
    }

    pub fn open_gpx_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let is_gpx = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gpx"));
        if !is_gpx {
            self.problem = Some(
                format!(
                    "Only .gpx files are supported (got {}).",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                )
                .into(),
            );
            cx.notify();
            return;
        }

        match load_gpx(&path) {
            Ok(track) => {
                let track = Arc::new(track);
                self.problem = None;
                self.track = Some(track.clone());
                self.reset_places_state();
                self.map
                    .update(cx, |map, cx| map.set_track(Some(track), cx));
                self.run_corridor_query(false, cx);
                if self.active_tab == ActiveTab::Roadbook {
                    self.ensure_places_loaded(false, cx);
                }
            }
            Err(err) => {
                self.problem = Some(err.to_string().into());
                cx.notify();
            }
        }
    }

    fn reset_places_state(&mut self) {
        self.places_generation = self.places_generation.wrapping_add(1);
        self.places = Arc::new(Vec::new());
        self.places_fingerprint = None;
        self.places_loading = false;
        self.places_warning = None;
        self.places_task = None;
    }

    fn set_active_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        self.open_menu = None;
        if tab == ActiveTab::Roadbook {
            self.ensure_places_loaded(false, cx);
        }
        cx.notify();
    }

    fn ensure_places_loaded(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        let Some(track) = self.track.clone() else {
            return;
        };
        let same_track = self.places_fingerprint.as_deref() == Some(track.fingerprint.as_str());
        if !force_refresh
            && same_track
            && (self.places_loading || !self.places.is_empty() || self.places_warning.is_none())
        {
            return;
        }

        self.places_generation = self.places_generation.wrapping_add(1);
        let generation = self.places_generation;
        self.places_fingerprint = Some(track.fingerprint.clone());
        self.places_loading = true;
        self.places_warning = None;
        let cache_dir = self.config.places_cache_dir();
        cx.notify();

        self.places_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    sources::places::fetch_track_places(&track, &cache_dir, force_refresh)
                })
                .await;

            this.update(cx, |app, cx| {
                if app.places_generation != generation {
                    return;
                }
                app.places_loading = false;
                app.places_task = None;
                match outcome {
                    Ok(res) => {
                        app.places = Arc::new(res.places);
                        app.places_warning = res.warning.map(Into::into);
                        if force_refresh {
                            app.say(
                                format!("Updated roadbook ({} places found)", app.places.len()),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        app.places_warning = Some(
                            format!("Could not load place names ({err}); using fallback markers.")
                                .into(),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    #[cfg(test)]
    pub fn set_places_for_test(&mut self, places: Vec<NamedPlace>, cx: &mut Context<Self>) {
        self.places_generation = self.places_generation.wrapping_add(1);
        self.places = Arc::new(places);
        self.places_fingerprint = self.track.as_ref().map(|t| t.fingerprint.clone());
        self.places_loading = false;
        self.places_warning = None;
        self.places_task = None;
        cx.notify();
    }

    fn roadbook_campsites(&self, cx: &App) -> Vec<MatchedCampsite> {
        if !self.roadbook_show_campsites {
            return Vec::new();
        }
        if self.roadbook_use_filters {
            self.visible_matches(cx)
        } else {
            (*self.all_matches).clone()
        }
    }

    fn current_roadbook(&self, cx: &App) -> Option<Roadbook> {
        let track = self.track.as_ref()?;
        let campsites = self.roadbook_campsites(cx);
        Some(
            roadbook::build_roadbook(
                track,
                &self.places,
                &campsites,
                self.roadbook_step_km,
                self.config.radius.get(),
            )
            .with_font_percent(self.config.roadbook_font_percent),
        )
    }

    fn copy_roadbook_to_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(rb) = self.current_roadbook(cx) else {
            return;
        };
        let md = roadbook::to_markdown(&rb);
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        self.say(
            format!(
                "Copied roadbook ({} stages, {} campsites) to clipboard",
                rb.legs.len(),
                rb.total_campsites
            ),
            cx,
        );
    }

    fn print_roadbook(&mut self, cx: &mut Context<Self>) {
        let Some(rb) = self.current_roadbook(cx) else {
            return;
        };
        let html = roadbook::to_printable_html(&rb, true);
        let dir = self.config.roadbook_cache_dir();
        let filename = "roadbook-print.html";
        match crate::config::write_atomically(&dir, filename, html.as_bytes()) {
            Ok(()) => {
                let path = dir.join(filename);
                cx.open_url(&roadbook::file_url(&path));
                self.say("Opened printable roadbook in browser print dialog", cx);
            }
            Err(err) => {
                self.problem = Some(format!("Could not prepare printable roadbook: {err}").into());
                cx.notify();
            }
        }
    }

    fn save_roadbook_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.track.clone() else {
            return;
        };
        let Some(rb) = self.current_roadbook(cx) else {
            return;
        };
        let bytes = roadbook::to_pdf(&rb);
        let suggested = roadbook::suggested_filename(&track, "pdf");
        let dir = track
            .path
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .unwrap_or_else(crate::config::home_dir);
        let stages = rb.legs.len();

        let answer = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = answer.await {
                let write_res = fs::write(&dest, bytes);
                this.update(cx, |app, cx| match write_res {
                    Ok(()) => {
                        let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                        app.say(
                            format!("Saved printable roadbook PDF ({stages} stages) to {name}"),
                            cx,
                        );
                    }
                    Err(err) => {
                        app.problem = Some(format!("PDF export failed: {err}").into());
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn save_roadbook_html(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.track.clone() else {
            return;
        };
        let Some(rb) = self.current_roadbook(cx) else {
            return;
        };
        let html = roadbook::to_printable_html(&rb, false);
        let suggested = roadbook::suggested_filename(&track, "html");
        let dir = track
            .path
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .unwrap_or_else(crate::config::home_dir);
        let stages = rb.legs.len();

        let answer = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = answer.await {
                let write_res = fs::write(&dest, html);
                this.update(cx, |app, cx| match write_res {
                    Ok(()) => {
                        let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                        app.say(
                            format!("Saved printable roadbook HTML ({stages} stages) to {name}"),
                            cx,
                        );
                    }
                    Err(err) => {
                        app.problem = Some(format!("HTML export failed: {err}").into());
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    #[cfg(test)]
    pub fn load_track_for_test(
        &mut self,
        track: GpxTrack,
        candidates: Vec<Campsite>,
        cx: &mut Context<Self>,
    ) {
        let track = Arc::new(track);
        self.track = Some(track.clone());
        if let Some(params) = self.current_query_params() {
            let (ticket, _) = self.query.start_query(params, false);
            self.query.finish_query(&ticket);
        }
        self.all_matches = Arc::new(match_campsites_to_track(
            candidates,
            &track,
            self.config.radius.get(),
            self.config.exclude_campervan_only,
        ));
        self.selected_id = self.all_matches.first().map(|m| m.campsite.id.clone());
        self.map
            .update(cx, |map, cx| map.set_track(Some(track), cx));
        self.sync_map_matches(cx);
        cx.notify();
    }

    fn current_query_params(&self) -> Option<QueryParams> {
        let track = self.track.as_ref()?;
        Some(QueryParams {
            track_fingerprint: track.fingerprint.clone(),
            radius_m: self.config.radius.meters(),
            exclude_campervan_only: self.config.exclude_campervan_only,
        })
    }

    fn run_corridor_query(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        let Some(params) = self.current_query_params() else {
            return;
        };
        let (ticket, clear_stale) = self.query.start_query(params, force_refresh);
        self.spawn_query_task(ticket, clear_stale, cx);
    }

    fn spawn_query_task(&mut self, ticket: QueryTicket, clear_stale: bool, cx: &mut Context<Self>) {
        let Some(track) = self.track.clone() else {
            return;
        };
        self.problem = None;
        if clear_stale {
            self.all_matches = Arc::new(Vec::new());
            self.selected_id = None;
            self.sync_map_matches(cx);
        }
        let radius = self.config.radius;
        let exclude_cc = self.config.exclude_campervan_only;
        let force_refresh = ticket.force_refresh;
        let dt = self.datatourisme_campsites.clone();
        let cache_dir = self.config.overpass_cache_dir();

        if !dt.is_empty() && track.bbox.overlaps_france() && self.all_matches.is_empty() {
            let preview = match_campsites_to_track((*dt).clone(), &track, radius.get(), exclude_cc);
            if !preview.is_empty() {
                self.all_matches = Arc::new(preview);
                self.sync_map_matches(cx);
            }
        }

        cx.notify();

        self.query_task =
            Some(cx.spawn(async move |this, cx| {
                let outcome = cx
                    .background_executor()
                    .spawn(async move {
                        sources::query_track_campsites(
                            &track,
                            radius,
                            exclude_cc,
                            &dt,
                            &cache_dir,
                            force_refresh,
                        )
                    })
                    .await;

                this.update(cx, |app, cx| {
                    match outcome {
                        Ok(res) => {
                            if !app.query.finish_query(&ticket) {
                                return;
                            }
                            app.all_matches = Arc::new(res.matches);
                            if app.selected_id.as_ref().is_none_or(|id| {
                                !app.all_matches.iter().any(|m| &m.campsite.id == id)
                            }) {
                                app.selected_id =
                                    app.all_matches.first().map(|m| m.campsite.id.clone());
                            }
                            if let Some(warn) = res.warning {
                                app.problem = Some(warn.into());
                            } else if force_refresh {
                                app.say(
                                    format!(
                                        "Refreshed: {} campsites ({} from OSM{})",
                                        app.all_matches.len(),
                                        res.overpass_count,
                                        if res.datatourisme_used {
                                            " + DATAtourisme"
                                        } else {
                                            ""
                                        }
                                    ),
                                    cx,
                                );
                            }
                            app.sync_map_matches(cx);
                        }
                        Err(err) => {
                            if !app.query.fail_query(&ticket) {
                                return;
                            }
                            app.problem = Some(err.into());
                        }
                    }
                    cx.notify();
                })
                .ok();
            }));
    }

    fn has_active_filters(&self, cx: &App) -> bool {
        self.only_with_phone
            || self.only_municipal
            || !self.star_filter.is_empty()
            || self.opening_filter.is_active()
            || !self.search_input.read(cx).text().trim().is_empty()
    }

    fn reset_filters(&mut self, cx: &mut Context<Self>) {
        self.only_with_phone = false;
        self.only_municipal = false;
        self.star_filter.clear();
        self.opening_filter = OpeningFilter::Any;
        self.include_unknown_dates = true;
        self.search_input.update(cx, |s, cx| s.clear(cx));
        self.date_input.update(cx, |s, cx| s.clear(cx));
        self.sync_map_matches(cx);
        cx.notify();
    }

    fn toggle_star(&mut self, star: u8, cx: &mut Context<Self>) {
        self.star_filter.toggle(star);
        self.sync_map_matches(cx);
        cx.notify();
    }

    fn matches_non_date_filters(&self, c: &Campsite, terms: &[String]) -> bool {
        if self.only_with_phone && !c.has_phone() {
            return false;
        }
        if self.only_municipal && !c.municipal {
            return false;
        }
        if !self.star_filter.matches(c.stars) {
            return false;
        }
        c.matches_search(terms)
    }

    fn search_terms(&self, cx: &App) -> Vec<String> {
        normalize_ascii_lower(self.search_input.read(cx).text().trim())
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    fn filtered_snapshot(&self, cx: &App) -> (Vec<usize>, usize, usize) {
        let terms = self.search_terms(cx);
        let date_active = self.opening_filter.is_active();
        let mut visible = Vec::with_capacity(self.all_matches.len());
        let mut closed = 0;
        let mut unknown = 0;
        for (idx, m) in self.all_matches.iter().enumerate() {
            if !self.matches_non_date_filters(&m.campsite, &terms) {
                continue;
            }
            match self.opening_filter.status(&m.campsite) {
                OpenStatus::Open => visible.push(idx),
                OpenStatus::Closed => {
                    if date_active {
                        closed += 1;
                    }
                }
                OpenStatus::Unknown => {
                    if date_active {
                        unknown += 1;
                    }
                    if self.include_unknown_dates {
                        visible.push(idx);
                    }
                }
            }
        }
        (visible, closed, unknown)
    }

    #[cfg(test)]
    fn date_status_counts(&self, cx: &App) -> (usize, usize) {
        let (_, closed, unknown) = self.filtered_snapshot(cx);
        (closed, unknown)
    }

    fn visible_matches(&self, cx: &App) -> Vec<MatchedCampsite> {
        let (indices, _, _) = self.filtered_snapshot(cx);
        indices
            .into_iter()
            .map(|i| self.all_matches[i].clone())
            .collect()
    }

    fn sync_map_matches(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_matches(cx);
        let selected_idx = self
            .selected_id
            .as_ref()
            .and_then(|id| visible.iter().position(|m| &m.campsite.id == id));
        let radius = self.config.radius.get();
        self.map.update(cx, |map, cx| {
            map.set_radius_km(radius, cx);
            map.set_matches(visible, cx);
            map.set_selected(selected_idx, false, cx);
        });
    }

    fn select_by_id(&mut self, id: String, pan_map: bool, cx: &mut Context<Self>) {
        self.selected_id = Some(id.clone());
        let (visible, _, _) = self.filtered_snapshot(cx);
        if let Some(idx) = visible
            .iter()
            .position(|&i| self.all_matches[i].campsite.id == id)
        {
            self.list_scroll
                .scroll_to_item(idx, ScrollStrategy::Nearest);
            self.map
                .update(cx, |map, cx| map.set_selected(Some(idx), pan_map, cx));
        }
        cx.notify();
    }

    fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let (visible, _, _) = self.filtered_snapshot(cx);
        if visible.is_empty() {
            return;
        }
        let current = self.selected_id.as_ref().and_then(|id| {
            visible
                .iter()
                .position(|&i| &self.all_matches[i].campsite.id == id)
        });
        let next = match current {
            Some(i) => (i as isize + delta).clamp(0, visible.len() as isize - 1) as usize,
            None => 0,
        };
        let id = self.all_matches[visible[next]].campsite.id.clone();
        self.select_by_id(id, true, cx);
    }

    fn copy_selected_phone(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id.as_deref() else {
            return;
        };
        let (visible, _, _) = self.filtered_snapshot(cx);
        let Some(phone) = visible
            .iter()
            .map(|&i| &self.all_matches[i].campsite)
            .find(|c| c.id == id)
            .map(|c| c.phone.clone())
        else {
            return;
        };
        match phone {
            Some(phone) => {
                cx.write_to_clipboard(ClipboardItem::new_string(phone.clone()));
                self.say(format!("Copied {phone}"), cx);
            }
            None => {
                self.say("Selected campsite has no phone number", cx);
            }
        }
    }

    fn copy_list_to_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(track) = &self.track else {
            return;
        };
        let visible = self.visible_matches(cx);
        if visible.is_empty() {
            self.say("No campsites to copy", cx);
            return;
        }
        let md = export::to_markdown(track, self.config.radius.get(), &visible);
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        self.say(
            format!(
                "Copied {} campsites (with phone numbers) to clipboard",
                visible.len()
            ),
            cx,
        );
    }

    fn export_with_format(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(track) = self.track.clone() else {
            return;
        };
        let visible = self.visible_matches(cx);
        if visible.is_empty() {
            self.say("No campsites to export", cx);
            return;
        }
        let _ = self.config.set_export_format(format);
        let content = export::format_export(format, &track, self.config.radius.get(), &visible);
        let suggested = export::suggested_filename(&track, format);
        let dir = track
            .path
            .parent()
            .filter(|p| p.is_dir())
            .map(PathBuf::from)
            .unwrap_or_else(crate::config::home_dir);
        let count = visible.len();

        let answer = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = answer.await {
                let write_res = fs::write(&dest, content);
                this.update(cx, |app, cx| match write_res {
                    Ok(()) => {
                        let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                        app.say(format!("Exported {count} campsites to {name}"), cx);
                    }
                    Err(err) => {
                        app.problem = Some(format!("Export failed: {err}").into());
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        if theme != self.config.theme {
            let res = self.config.set_theme(theme);
            apply_theme(theme, cx);
            self.report_setting(res, cx);
        }
    }

    pub fn set_text_percent(&mut self, percent: TextPercent, cx: &mut Context<Self>) {
        let res = self.config.set_text_percent(percent);
        self.report_setting(res, cx);
    }

    pub fn set_roadbook_font_percent(
        &mut self,
        percent: RoadbookFontPercent,
        cx: &mut Context<Self>,
    ) {
        if percent != self.config.roadbook_font_percent {
            let res = self.config.set_roadbook_font_percent(percent);
            self.report_setting(res, cx);
        }
    }

    pub fn set_radius(&mut self, radius: RadiusKm, _: &mut Window, cx: &mut Context<Self>) {
        if (radius.get() - self.config.radius.get()).abs() < 1e-6 {
            return;
        }
        let res = self.config.set_radius(radius);
        self.report_setting(res, cx);
        if self.track.is_some() {
            self.run_corridor_query(false, cx);
        } else {
            self.map
                .update(cx, |map, cx| map.set_radius_km(radius.get(), cx));
        }
    }

    pub fn set_show_map_tiles(&mut self, show: bool, cx: &mut Context<Self>) {
        if show != self.config.show_map_tiles {
            let res = self.config.set_show_map_tiles(show);
            self.map.update(cx, |map, cx| map.set_show_tiles(show, cx));
            self.report_setting(res, cx);
        }
    }

    pub fn set_exclude_campervan_only(&mut self, exclude: bool, cx: &mut Context<Self>) {
        if exclude != self.config.exclude_campervan_only {
            let res = self.config.set_exclude_campervan_only(exclude);
            self.report_setting(res, cx);
            if self.track.is_some() {
                self.run_corridor_query(false, cx);
            }
        }
    }

    fn report_setting(&mut self, result: io::Result<()>, cx: &mut Context<Self>) {
        if let Err(err) = result {
            self.problem = Some(format!("Couldn't save settings: {err}").into());
        }
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = self.settings_window
            && settings
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        if self.settings_opening {
            return;
        }
        let Some(app_window) = window.window_handle().downcast::<Self>() else {
            return;
        };
        self.settings_opening = true;
        let app = cx.entity();
        cx.spawn(async move |this, cx| {
            let opening = cx.update(|cx| SettingsWindow::open(app, app_window, cx));
            let opened = opening.await;
            this.update(cx, |this, cx| {
                this.settings_opening = false;
                match opened {
                    Ok(win) => this.settings_window = Some(win),
                    Err(err) => {
                        this.problem = Some(format!("Couldn't open Settings: {err}").into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_menu_open(&mut self, menu: OpenMenu, open: bool, cx: &mut Context<Self>) {
        if open {
            self.open_menu = Some(menu);
        } else if self.open_menu == Some(menu) {
            self.open_menu = None;
        }
        cx.notify();
    }

    fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcuts_open = !self.shortcuts_open;
        if self.shortcuts_open {
            self.open_menu = None;
            self.dialog_focus.focus(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn top_bar(
        &mut self,
        visible_count: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let corners = cx.corners();
        let has_track = self.track.is_some();

        let open_btn = with_tooltip(
            button("open-gpx", "Open GPX", ButtonVariant::Accent, cx)
                .h(rems(1.875))
                .child(icon(IconName::Folder).size(rems(0.9)))
                .on_click(cx.listener(|this, _, _, cx| this.prompt_open_gpx(cx))),
            format!("Open a .gpx itinerary ({})", shortcuts::OPEN_GPX),
        );

        let track_summary = self.track.as_ref().map(|track| {
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.bright)
                        .truncate()
                        .max_w(rems(14.))
                        .child(track.name.clone()),
                )
                .child(
                    div()
                        .text_color(t.secondary)
                        .flex_shrink_0()
                        .child(format!("{:.1} km", track.total_km)),
                )
        });

        let tab_switcher = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(corners.md)
            .border_1()
            .border_color(t.divider())
            .bg(t.normal_fill())
            .child(with_tooltip(
                button(
                    "tab-campsites",
                    "",
                    if self.active_tab == ActiveTab::Campsites {
                        ButtonVariant::Accent
                    } else {
                        ButtonVariant::Secondary
                    },
                    cx,
                )
                .accessibility_label("Campsites")
                .h(rems(1.625))
                .px(rems(0.55))
                .child(icon(IconName::Tent).size(rems(0.85)))
                .child("Campsites")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_active_tab(ActiveTab::Campsites, cx);
                })),
                format!("Campsites & map ({})", shortcuts::TAB_CAMPSITES),
            ))
            .child(with_tooltip(
                button(
                    "tab-roadbook",
                    "",
                    if self.active_tab == ActiveTab::Roadbook {
                        ButtonVariant::Accent
                    } else {
                        ButtonVariant::Secondary
                    },
                    cx,
                )
                .accessibility_label("Roadbook")
                .h(rems(1.625))
                .px(rems(0.55))
                .child(icon(IconName::BookOpen).size(rems(0.85)))
                .child("Roadbook")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_active_tab(ActiveTab::Roadbook, cx);
                })),
                format!("Printable roadbook ({})", shortcuts::TAB_ROADBOOK),
            ));

        let radius_items: Vec<MenuItem> = RadiusKm::PRESETS
            .iter()
            .map(|&km| {
                let active = (self.config.radius.get() - km).abs() < 0.05;
                MenuItem::new(RadiusKm::clamped(km).label()).checked(active)
            })
            .collect();
        let radius_menu = menu(
            "radius-menu",
            button(
                "radius-trigger",
                self.config.radius.label(),
                ButtonVariant::Outline,
                cx,
            )
            .h(rems(1.875))
            .child(icon(IconName::ChevronDown).size(rems(0.85))),
            radius_items,
            cx.listener(|this, &idx, window, cx| {
                if let Some(&km) = RadiusKm::PRESETS.get(idx) {
                    this.set_radius(RadiusKm::clamped(km), window, cx);
                }
            }),
        )
        .anchor(Anchor::TopLeft)
        .open(self.open_menu == Some(OpenMenu::Radius))
        .on_open_change(cx.listener(|this, open, _, cx| {
            this.set_menu_open(OpenMenu::Radius, *open, cx);
        }));

        let search_btn = with_tooltip(
            button("toggle-search", "", ButtonVariant::Secondary, cx)
                .h(rems(1.875))
                .selected(self.search_open)
                .accessibility_label("Filter campsites")
                .child(icon(IconName::Search).size(rems(0.95)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.search_open = !this.search_open;
                    if this.search_open {
                        let handle = this.search_input.read(cx).focus_handle(cx);
                        handle.focus(window, cx);
                    } else {
                        this.search_input.update(cx, |s, cx| s.clear(cx));
                        this.focus_handle.focus(window, cx);
                        this.sync_map_matches(cx);
                    }
                    cx.notify();
                })),
            format!("Filter campsites ({})", shortcuts::FIND),
        );

        let refresh_btn = has_track.then(|| {
            let busy = self.query.is_loading()
                || (self.active_tab == ActiveTab::Roadbook && self.places_loading);
            with_tooltip(
                button("refresh-overpass", "", ButtonVariant::Secondary, cx)
                    .h(rems(1.875))
                    .disabled(busy)
                    .accessibility_label("Refresh campsite query")
                    .child(icon(IconName::Refresh).size(rems(0.95)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.run_corridor_query(true, cx);
                        if this.active_tab == ActiveTab::Roadbook {
                            this.ensure_places_loaded(true, cx);
                        }
                    })),
                format!("Refresh Overpass query ({})", shortcuts::REFRESH),
            )
        });

        let mut export_items: Vec<MenuItem> = ExportFormat::ALL
            .iter()
            .map(|&fmt| {
                MenuItem::new(format!("Export {}", fmt.label()))
                    .checked(fmt == self.config.export_format)
                    .disabled(visible_count == 0)
            })
            .collect();
        export_items
            .push(MenuItem::new("Copy Markdown list (with phones)").disabled(visible_count == 0));

        let export_menu = menu(
            "export-menu",
            button("export-trigger", "Export", ButtonVariant::Outline, cx)
                .h(rems(1.875))
                .disabled(visible_count == 0)
                .child(icon(IconName::Download).size(rems(0.875)))
                .child(icon(IconName::ChevronDown).size(rems(0.8))),
            export_items,
            cx.listener(|this, &idx, _, cx| {
                if let Some(&fmt) = ExportFormat::ALL.get(idx) {
                    this.export_with_format(fmt, cx);
                } else {
                    this.copy_list_to_clipboard(cx);
                }
            }),
        )
        .anchor(Anchor::TopRight)
        .open(self.open_menu == Some(OpenMenu::Export))
        .on_open_change(cx.listener(|this, open, _, cx| {
            this.set_menu_open(OpenMenu::Export, *open, cx);
        }));

        let buttons_pad = self.title_bar.buttons_width(window);
        let left_win_controls = title_bar::client_controls_left("main-win", window, cx);
        let right_win_controls = title_bar::client_controls_right("main-win", window, cx);

        let header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(rems(0.75))
            .h(rems(BAR_HEIGHT))
            .px(rems(0.75))
            .when_some(buttons_pad, |el, w| el.pl(w))
            .border_b_1()
            .border_color(t.divider())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.625))
                    .min_w_0()
                    .children(left_win_controls)
                    .child(open_btn)
                    .children(track_summary),
            )
            .child(tab_switcher)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(rems(0.375))
                    .child(radius_menu)
                    .child(search_btn)
                    .children(refresh_btn)
                    .child(export_menu)
                    .when_some(right_win_controls, |row, controls| {
                        row.child(div().w(px(1.)).h(rems(1.1)).mx(rems(0.125)).bg(t.divider()))
                            .child(controls)
                    }),
            );

        self.title_bar.drags(header)
    }

    fn filter_bar(
        &mut self,
        closed_count: usize,
        unknown_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let any_active = self.has_active_filters(cx);
        let date_raw = self.date_input.read(cx).text().trim().to_owned();
        let invalid_date = !date_raw.is_empty() && parse_user_day_month(&date_raw).is_none();

        let star_pills = [
            (0u8, "Unrated", "Unrated campsites (non classés)"),
            (1, "1★", "1-star campsites"),
            (2, "2★", "2-star campsites"),
            (3, "3★", "3-star campsites"),
            (4, "4★", "4-star campsites"),
            (5, "5★", "5-star campsites"),
        ]
        .map(|(star, label, tip)| {
            with_tooltip(
                filter_pill(
                    ("star-pill", u64::from(star)),
                    label,
                    self.star_filter.contains(star),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_star(star, cx))),
                tip,
            )
        });

        let mut opening_items = vec![
            MenuItem::new("Any date").checked(self.opening_filter == OpeningFilter::Any),
            MenuItem::new("Open today").checked(self.opening_filter == OpeningFilter::Today),
            MenuItem::new("Open year-round")
                .checked(self.opening_filter == OpeningFilter::YearRound),
        ];
        for m in 1u8..=12 {
            opening_items.push(
                MenuItem::new(format!("Open in {}", month_full(m)))
                    .checked(self.opening_filter == OpeningFilter::Month(m)),
            );
        }

        let opening_menu = menu(
            "opening-menu",
            filter_pill(
                "opening-trigger",
                format!("Open: {}", self.opening_filter.label()),
                self.opening_filter.is_active(),
                cx,
            )
            .px(rems(0.5))
            .child(icon(IconName::ChevronDown).size(rems(0.8))),
            opening_items,
            cx.listener(|this, &idx, _, cx| {
                this.date_input.update(cx, |s, cx| s.clear(cx));
                this.opening_filter = match idx {
                    0 => OpeningFilter::Any,
                    1 => OpeningFilter::Today,
                    2 => OpeningFilter::YearRound,
                    n if (3..=14).contains(&n) => OpeningFilter::Month((n - 2) as u8),
                    _ => OpeningFilter::Any,
                };
                this.sync_map_matches(cx);
                cx.notify();
            }),
        )
        .anchor(Anchor::TopLeft)
        .open(self.open_menu == Some(OpenMenu::Opening))
        .on_open_change(cx.listener(|this, open, _, cx| {
            this.set_menu_open(OpenMenu::Opening, *open, cx);
        }));

        let custom_date = div().w(rems(6.75)).child(
            date_input("opening-date-input", &self.date_input, window, cx)
                .when(invalid_date, |el| el.border_color(t.danger)),
        );

        let date_active = self.opening_filter.is_active();
        let (mode_label, mode_tip) = if self.include_unknown_dates {
            let label = if date_active {
                format!("Exclude closed (-{closed_count})")
            } else {
                "Exclude closed".to_owned()
            };
            (
                label,
                "Excludes campsites confirmed closed on the selected date while keeping campsites whose dates are unknown. Click to switch to confirmed-open only.",
            )
        } else {
            let label = if date_active {
                format!("Confirmed open (-{})", closed_count + unknown_count)
            } else {
                "Confirmed open".to_owned()
            };
            (
                label,
                "Shows only campsites confirmed open on the selected date (hides both closed and unknown dates). Click to switch to exclude-closed only.",
            )
        };
        let date_mode_toggle = with_tooltip(
            filter_pill("opening-date-mode", mode_label, date_active, cx)
                .when(!date_active, |b| b.opacity(0.75))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.include_unknown_dates = !this.include_unknown_dates;
                    this.sync_map_matches(cx);
                    cx.notify();
                })),
            mode_tip,
        );

        let phone_pill = with_tooltip(
            filter_pill("filter-phone", "Phone", self.only_with_phone, cx)
                .px(rems(0.5))
                .child(icon(IconName::Phone).size(rems(0.75)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.only_with_phone = !this.only_with_phone;
                    this.sync_map_matches(cx);
                    cx.notify();
                })),
            "Only campsites with a phone number",
        );

        let municipal_pill = with_tooltip(
            filter_pill("filter-municipal", "Municipal", self.only_municipal, cx)
                .px(rems(0.5))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.only_municipal = !this.only_municipal;
                    this.sync_map_matches(cx);
                    cx.notify();
                })),
            "Only municipal campsites",
        );

        let reset_btn = any_active.then(|| {
            button("reset-filters", "Reset", ButtonVariant::Secondary, cx)
                .h(rems(1.65))
                .px(rems(0.45))
                .text_size(rems(0.6875))
                .text_color(t.danger)
                .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx)))
        });

        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap(rems(0.4))
            .px(rems(0.75))
            .py(rems(0.4))
            .border_b_1()
            .border_color(t.divider())
            .bg(t.surface.opacity(0.45))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.25))
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .text_color(t.secondary)
                            .mr(rems(0.15))
                            .child("Stars:"),
                    )
                    .children(star_pills),
            )
            .child(div().w(px(1.)).h(rems(1.1)).mx(rems(0.15)).bg(t.divider()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.3))
                    .child(opening_menu)
                    .child(custom_date)
                    .child(date_mode_toggle),
            )
            .child(div().w(px(1.)).h(rems(1.1)).mx(rems(0.15)).bg(t.divider()))
            .child(phone_pill)
            .child(municipal_pill)
            .children(reset_btn)
    }

    fn left_pane(
        &mut self,
        visible: Rc<Vec<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let rem = window.rem_size();
        let row_height = rems(4.6).to_pixels(rem);
        let count = visible.len();
        let selected_id = self.selected_id.clone();
        let opening_filter = self.opening_filter;
        let view = cx.entity();

        let search_bar = self.search_open.then(|| {
            div()
                .flex_shrink_0()
                .p(rems(0.5))
                .border_b_1()
                .border_color(t.divider())
                .child(search_input(
                    "campsite-filter",
                    &self.search_input,
                    window,
                    cx,
                ))
        });

        let list_body = if self.query.is_loading() && count == 0 {
            div()
                .p(rems(1.))
                .text_color(t.secondary)
                .child("Searching campsites along GPX route…")
                .into_any_element()
        } else if count == 0 {
            let msg = if self.has_active_filters(cx) && !self.all_matches.is_empty() {
                "No campsites match the active filters."
            } else if !self.query.current_displayed_matches() {
                "Could not load campsites for this radius. Press Refresh to retry."
            } else {
                "No campsites found within this corridor radius."
            };
            div()
                .p(rems(1.))
                .text_color(t.secondary)
                .child(msg)
                .into_any_element()
        } else {
            let visible_for_list = visible.clone();
            let all_matches = self.all_matches.clone();
            let list = uniform_list("campsite-rows", count, move |range, _, cx| {
                let theme = cx.theme().clone();
                let corners = cx.corners();
                range
                    .filter_map(|idx| {
                        let &match_idx = visible_for_list.get(idx)?;
                        let m = all_matches.get(match_idx)?;
                        let c = &m.campsite;
                        let is_selected = selected_id.as_deref() == Some(c.id.as_str());
                        let id_for_click = c.id.clone();
                        let app_handle = view.clone();

                        let stars = c
                            .stars
                            .map(|s| "★".repeat(usize::from(s)))
                            .unwrap_or_default();
                        let city_part = c
                            .city
                            .as_deref()
                            .map(|city| format!(" · {city}"))
                            .unwrap_or_default();
                        let meta_line = format!(
                            "km {:.1} · +{:.1} km {}{}",
                            m.route_km,
                            m.detour_km,
                            m.side.short(),
                            city_part
                        );

                        let (phone_color, phone_text) = match &c.phone {
                            Some(p) => (theme.success, p.clone()),
                            None => (theme.secondary.opacity(0.6), "No phone".into()),
                        };
                        let open_summary = c.opening_summary();
                        let open_badge_color = match opening_filter.status(c) {
                            OpenStatus::Open if opening_filter.is_active() => theme.success,
                            OpenStatus::Closed => theme.danger,
                            _ => theme.secondary,
                        };

                        Some(
                            div()
                                .id(("camp-row", idx))
                                .w_full()
                                .flex_shrink_0()
                                .overflow_hidden()
                                .h(row_height)
                                .pl(rems(0.75))
                                .pr(rems(0.95))
                                .py(rems(0.45))
                                .border_b_1()
                                .border_color(theme.divider())
                                .flex()
                                .flex_col()
                                .justify_between()
                                .cursor_pointer()
                                .bg(if is_selected {
                                    theme.selected_fill()
                                } else {
                                    transparent_black()
                                })
                                .hover(|style| style.bg(theme.hover_fill()))
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    let id = id_for_click.clone();
                                    app_handle.update(cx, |app, cx| {
                                        app.select_by_id(id, true, cx);
                                    });
                                })
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.375))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if is_selected {
                                                    theme.accent
                                                } else {
                                                    theme.bright
                                                })
                                                .child(c.name.clone()),
                                        )
                                        .when(!stars.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(rems(0.65))
                                                    .text_color(theme.warning)
                                                    .child(stars),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(rems(0.6875))
                                        .text_color(theme.secondary)
                                        .truncate()
                                        .child(meta_line),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(rems(0.375))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.25))
                                                .min_w_0()
                                                .text_size(rems(0.6875))
                                                .text_color(phone_color)
                                                .child(icon(IconName::Phone).size(rems(0.75)))
                                                .child(div().truncate().child(phone_text)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap(rems(0.3))
                                                .when_some(open_summary, |el, dates| {
                                                    el.child(
                                                        div()
                                                            .max_w(rems(7.5))
                                                            .truncate()
                                                            .text_size(rems(0.625))
                                                            .text_color(open_badge_color)
                                                            .child(dates),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .px(rems(0.3))
                                                        .py(px(1.))
                                                        .rounded(corners.sm)
                                                        .bg(theme.normal_fill())
                                                        .text_size(rems(0.6))
                                                        .text_color(theme.secondary)
                                                        .child(c.source.short()),
                                                ),
                                        ),
                                )
                                .into_any_element(),
                        )
                    })
                    .collect()
            })
            .track_scroll(&self.list_scroll)
            .size_full();

            let scroll_handle = self.list_scroll.0.borrow().base_handle.clone();
            div()
                .relative()
                .size_full()
                .child(list)
                .child(ui::scrollbar(
                    "campsite-scrollbar",
                    &scroll_handle,
                    window,
                    cx,
                ))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .w(rems(22.))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(t.divider())
            .children(search_bar)
            .child(div().flex_1().min_h_0().child(list_body))
    }

    fn detail_panel(&self, visible: &[usize], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let corners = cx.corners();

        let selected = self.selected_id.as_deref().and_then(|id| {
            visible
                .iter()
                .map(|&i| &self.all_matches[i])
                .find(|m| m.campsite.id == id)
        });
        let Some(selected) = selected else {
            return div()
                .flex_shrink_0()
                .h(rems(10.5))
                .border_t_1()
                .border_color(t.divider())
                .p(rems(1.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.secondary)
                .child("Select a campsite from the list or map to see its phone and details.");
        };

        let c = &selected.campsite;
        let phone = c.phone.clone();
        let email = c.email.clone();
        let website = c.website.clone();
        let osm_url = c.osm_url.clone().unwrap_or_else(|| {
            format!(
                "https://www.openstreetmap.org/?mlat={:.5}&mlon={:.5}#map=15/{:.5}/{:.5}",
                c.lat, c.lon, c.lat, c.lon
            )
        });

        let mut badges = Vec::new();
        if let Some(stars) = c.stars {
            badges.push(("★".repeat(usize::from(stars)), t.warning));
        }
        if c.municipal {
            badges.push(("Municipal".into(), t.accent));
        }
        if c.tents == Some(true) {
            badges.push(("Tents ✓".into(), t.success));
        }
        badges.push((c.source.label().into(), t.secondary));

        let address_line = c.full_address();
        let opening_summary = c.opening_summary();

        div()
            .flex_shrink_0()
            .min_h(rems(10.5))
            .border_t_1()
            .border_color(t.divider())
            .bg(t.surface.opacity(0.65))
            .p(rems(0.875))
            .flex()
            .flex_col()
            .gap(rems(0.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .min_w_0()
                            .child(icon(IconName::Tent).size(rems(1.1)).text_color(t.accent))
                            .child(
                                div()
                                    .text_size(rems(0.95))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.bright)
                                    .truncate()
                                    .child(c.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(rems(0.375))
                            .children(badges.into_iter().map(|(label, color)| {
                                div()
                                    .px(rems(0.45))
                                    .py(rems(0.125))
                                    .rounded(corners.sm)
                                    .border_1()
                                    .border_color(t.divider())
                                    .bg(t.normal_fill())
                                    .text_size(rems(0.65))
                                    .text_color(color)
                                    .child(label)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.75))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.375))
                                    .px(rems(0.55))
                                    .py(rems(0.25))
                                    .rounded(corners.md)
                                    .border_1()
                                    .border_color(if phone.is_some() {
                                        t.success.opacity(0.5)
                                    } else {
                                        t.divider()
                                    })
                                    .bg(t.normal_fill())
                                    .text_color(if phone.is_some() {
                                        t.success
                                    } else {
                                        t.secondary
                                    })
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(icon(IconName::Phone).size(rems(0.85)))
                                    .child(
                                        phone.clone().unwrap_or_else(|| "No phone listed".into()),
                                    ),
                            )
                            .when_some(phone, |row, _| {
                                row.child(with_tooltip(
                                    button("copy-phone-btn", "Copy", ButtonVariant::Outline, cx)
                                        .child(icon(IconName::Copy).size(rems(0.8)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.copy_selected_phone(cx);
                                        })),
                                    format!("Copy phone number ({})", shortcuts::COPY_PHONE),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.375))
                            .text_color(t.secondary)
                            .child(icon(IconName::MapPin).size(rems(0.85)).text_color(t.accent))
                            .child(format!(
                                "km {:.1} · +{:.2} km detour ({})",
                                selected.route_km,
                                selected.detour_km,
                                selected.side.label()
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.75))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(rems(0.2))
                            .min_w_0()
                            .text_size(rems(0.7))
                            .text_color(t.secondary)
                            .when_some(address_line, |col, addr| {
                                col.child(div().truncate().child(addr))
                            })
                            .when_some(email, |col, email| {
                                col.child(div().truncate().child(format!("Email: {email}")))
                            })
                            .when_some(opening_summary, |col, hours| {
                                col.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.25))
                                        .text_color(t.bright)
                                        .child(
                                            icon(IconName::Calendar)
                                                .size(rems(0.75))
                                                .text_color(t.accent),
                                        )
                                        .child(div().truncate().child(format!("Open: {hours}"))),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(rems(0.375))
                            .when_some(website, |row, url| {
                                row.child(
                                    button("open-website", "Website", ButtonVariant::Outline, cx)
                                        .child(icon(IconName::ExternalLink).size(rems(0.8)))
                                        .on_click(move |_, _, cx| cx.open_url(&url)),
                                )
                            })
                            .child(
                                button("open-osm", "OSM", ButtonVariant::Secondary, cx)
                                    .child(icon(IconName::ExternalLink).size(rems(0.8)))
                                    .on_click(move |_, _, cx| cx.open_url(&osm_url)),
                            ),
                    ),
            )
    }

    fn roadbook_bar(
        &mut self,
        roadbook: &Roadbook,
        visible_count: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let total_camps = self.all_matches.len();
        let filters_active = self.has_active_filters(cx);

        let step_items: Vec<MenuItem> = roadbook::STEP_PRESETS
            .iter()
            .map(|&km| {
                let active = (self.roadbook_step_km - km).abs() < 0.05;
                MenuItem::new(format!("Every {}", roadbook::format_step_label(km))).checked(active)
            })
            .collect();
        let step_menu = menu(
            "roadbook-step-menu",
            filter_pill(
                "roadbook-step-trigger",
                format!(
                    "Step: {}",
                    roadbook::format_step_label(self.roadbook_step_km)
                ),
                false,
                cx,
            )
            .px(rems(0.5))
            .child(icon(IconName::ChevronDown).size(rems(0.8))),
            step_items,
            cx.listener(|this, &idx, _, cx| {
                if let Some(&km) = roadbook::STEP_PRESETS.get(idx) {
                    this.roadbook_step_km = km;
                    cx.notify();
                }
            }),
        )
        .anchor(Anchor::TopLeft)
        .open(self.open_menu == Some(OpenMenu::RoadbookStep))
        .on_open_change(cx.listener(|this, open, _, cx| {
            this.set_menu_open(OpenMenu::RoadbookStep, *open, cx);
        }));

        let camps_toggle = with_tooltip(
            filter_pill(
                "roadbook-toggle-campsites",
                format!("Campsites ({})", roadbook.total_campsites),
                self.roadbook_show_campsites,
                cx,
            )
            .px(rems(0.5))
            .child(icon(IconName::Tent).size(rems(0.75)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.roadbook_show_campsites = !this.roadbook_show_campsites;
                cx.notify();
            })),
            "Interleave corridor campsites between stages",
        );

        let filter_scope = (self.roadbook_show_campsites && filters_active).then(|| {
            let label = if self.roadbook_use_filters {
                format!("Filtered ({visible_count}/{total_camps})")
            } else {
                format!("All ({total_camps})")
            };
            with_tooltip(
                filter_pill(
                    "roadbook-filter-scope",
                    label,
                    self.roadbook_use_filters,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.roadbook_use_filters = !this.roadbook_use_filters;
                    cx.notify();
                })),
                "Toggle between active campsite filters and all corridor campsites",
            )
        });

        let font_pct = self.config.roadbook_font_percent;
        let font_items: Vec<MenuItem> = RoadbookFontPercent::PRESETS
            .iter()
            .map(|&(pct, label)| MenuItem::new(label).checked(font_pct.get() == pct))
            .collect();
        let font_menu = menu(
            "roadbook-font-menu",
            filter_pill(
                "roadbook-font-trigger",
                format!("Text: {}%", font_pct.get()),
                font_pct != RoadbookFontPercent::default(),
                cx,
            )
            .px(rems(0.45))
            .child(icon(IconName::ChevronDown).size(rems(0.8))),
            font_items,
            cx.listener(|this, &idx, _, cx| {
                if let Some(&(pct, _)) = RoadbookFontPercent::PRESETS.get(idx) {
                    this.set_roadbook_font_percent(RoadbookFontPercent::nearest(pct), cx);
                }
            }),
        )
        .anchor(Anchor::TopLeft)
        .open(self.open_menu == Some(OpenMenu::RoadbookFont))
        .on_open_change(cx.listener(|this, open, _, cx| {
            this.set_menu_open(OpenMenu::RoadbookFont, *open, cx);
        }));

        let font_controls = div()
            .flex()
            .items_center()
            .gap(rems(0.2))
            .child(with_tooltip(
                button("roadbook-font-smaller", "−", ButtonVariant::Outline, cx)
                    .h(rems(1.65))
                    .w(rems(1.65))
                    .p_0()
                    .text_size(rems(0.75))
                    .disabled(font_pct == RoadbookFontPercent::MIN)
                    .accessibility_label("Decrease roadbook font size")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = this.config.roadbook_font_percent.smaller();
                        this.set_roadbook_font_percent(next, cx);
                    })),
                "Smaller roadbook font",
            ))
            .child(font_menu)
            .child(with_tooltip(
                button("roadbook-font-larger", "+", ButtonVariant::Outline, cx)
                    .h(rems(1.65))
                    .w(rems(1.65))
                    .p_0()
                    .text_size(rems(0.75))
                    .disabled(font_pct == RoadbookFontPercent::MAX)
                    .accessibility_label("Increase roadbook font size")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = this.config.roadbook_font_percent.larger();
                        this.set_roadbook_font_percent(next, cx);
                    })),
                "Larger roadbook font (easier to read while cycling)",
            ));

        let status_label = if self.places_loading {
            div()
                .text_size(rems(0.6875))
                .text_color(t.accent)
                .child("Loading towns & villages along route…")
        } else if let Some(warn) = self.places_warning.clone() {
            div()
                .max_w(rems(22.))
                .truncate()
                .text_size(rems(0.6875))
                .text_color(t.warning)
                .child(warn)
        } else {
            div()
                .text_size(rems(0.6875))
                .text_color(t.secondary)
                .child(format!(
                    "{} stages · {} places indexed",
                    roadbook.legs.len(),
                    self.places.len()
                ))
        };

        let print_btn = with_tooltip(
            button("roadbook-print", "", ButtonVariant::Accent, cx)
                .accessibility_label("Print roadbook")
                .h(rems(1.7))
                .px(rems(0.6))
                .text_size(rems(0.6875))
                .child(icon(IconName::Printer).size(rems(0.85)))
                .child("Print")
                .on_click(cx.listener(|this, _, _, cx| this.print_roadbook(cx))),
            format!("Open printable roadbook ({})", shortcuts::PRINT_ROADBOOK),
        );

        let pdf_btn = with_tooltip(
            button("roadbook-pdf", "", ButtonVariant::Outline, cx)
                .accessibility_label("Save PDF")
                .h(rems(1.7))
                .px(rems(0.55))
                .text_size(rems(0.6875))
                .child(icon(IconName::Download).size(rems(0.8)))
                .child("PDF")
                .on_click(cx.listener(|this, _, _, cx| this.save_roadbook_pdf(cx))),
            "Save printable A4 PDF",
        );

        let html_btn = with_tooltip(
            button("roadbook-html", "", ButtonVariant::Outline, cx)
                .accessibility_label("Save HTML")
                .h(rems(1.7))
                .px(rems(0.55))
                .text_size(rems(0.6875))
                .child(icon(IconName::FileText).size(rems(0.8)))
                .child("HTML")
                .on_click(cx.listener(|this, _, _, cx| this.save_roadbook_html(cx))),
            "Save standalone printable HTML",
        );

        let copy_btn = with_tooltip(
            button("roadbook-copy", "", ButtonVariant::Secondary, cx)
                .accessibility_label("Copy roadbook")
                .h(rems(1.7))
                .px(rems(0.5))
                .text_size(rems(0.6875))
                .child(icon(IconName::Copy).size(rems(0.8)))
                .child("Copy")
                .on_click(cx.listener(|this, _, _, cx| this.copy_roadbook_to_clipboard(cx))),
            format!("Copy roadbook Markdown ({})", shortcuts::COPY_LIST),
        );

        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(rems(0.5))
            .px(rems(0.75))
            .py(rems(0.4))
            .border_b_1()
            .border_color(t.divider())
            .bg(t.surface.opacity(0.45))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rems(0.4))
                    .min_w_0()
                    .child(step_menu)
                    .child(camps_toggle)
                    .children(filter_scope)
                    .child(div().w(px(1.)).h(rems(1.1)).mx(rems(0.1)).bg(t.divider()))
                    .child(font_controls)
                    .child(div().w(px(1.)).h(rems(1.1)).mx(rems(0.1)).bg(t.divider()))
                    .child(status_label),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(rems(0.35))
                    .child(copy_btn)
                    .child(html_btn)
                    .child(pdf_btn)
                    .child(print_btn),
            )
    }

    fn roadbook_workspace(
        &self,
        roadbook: &Roadbook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let paper_bg = rgb(0xffffff);
        let ink = rgb(0x18181b);
        let strong_ink = rgb(0x09090b);
        let muted = rgb(0x52525b);
        let subtle = rgb(0x71717a);
        let accent = rgb(0x1d4ed8);
        let pill_bg = rgb(0xeff6ff);
        let pill_border = rgb(0xbfdbfe);
        let pill_text = rgb(0x1e40af);
        let paper_border = rgb(0xd4d4d8);
        let row_divider = rgb(0xe4e4e7);
        let camp_bg = rgb(0xf4faf6);
        let camp_green = rgb(0x15803d);
        let star_amber = rgb(0xb45309);
        let badge_bg = rgb(0xe0f2fe);
        let badge_text = rgb(0x0369a1);

        let view = cx.entity();
        let step_label = roadbook::format_step_label(roadbook.step_km);
        let s = roadbook.font_scale();
        let hs = s.min(1.45);

        let loading_hint = self.places_loading.then(|| {
            div()
                .mt(rems(0.5))
                .px(rems(0.65))
                .py(rems(0.35))
                .rounded(px(4.))
                .bg(pill_bg)
                .border_1()
                .border_color(pill_border)
                .text_size(rems(0.7))
                .text_color(pill_text)
                .child("Fetching communes and places along your GPX route…")
        });

        let stage_rows: Vec<_> = roadbook
            .legs
            .iter()
            .map(|leg| {
                let from_disp = roadbook::abbreviate_place(&leg.from.name);
                let to_disp = roadbook::abbreviate_place(&leg.to.name);
                let camp_cards: Vec<_> = leg
                    .campsites
                    .iter()
                    .enumerate()
                    .map(|(c_idx, m)| {
                        let c = &m.campsite;
                        let camp_name = roadbook::abbreviate_campsite_name(&c.name);
                        let stars = c
                            .stars
                            .map(|n| "★".repeat(usize::from(n)))
                            .unwrap_or_default();
                        let pos_label = format!(
                            "km {:.1} · +{:.1} km {}",
                            m.route_km,
                            m.detour_km,
                            m.side.short()
                        );
                        let opening = c.opening_summary().map(|o| roadbook::compact_opening(&o));
                        let address = c.full_address().map(|a| roadbook::abbreviate_address(&a));
                        let phone_opt = c.phone.clone();
                        let camp_id_for_jump = c.id.clone();
                        let view_jump = view.clone();
                        let view_copy = view.clone();

                        let phone_el = match phone_opt {
                            Some(phone) => {
                                let phone_for_copy = phone.clone();
                                div()
                                    .id(("rb-phone", (leg.index as u64) * 1000 + c_idx as u64))
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.25 * hs))
                                    .min_w_0()
                                    .max_w_full()
                                    .cursor_pointer()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(camp_green)
                                    .hover(|st| st.opacity(0.75))
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        cx.stop_propagation();
                                        let num = phone_for_copy.clone();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            num.clone(),
                                        ));
                                        view_copy.update(cx, |app, cx| {
                                            app.say(format!("Copied {num}"), cx);
                                        });
                                    })
                                    .child(icon(IconName::Phone).size(rems(0.72 * hs)))
                                    .child(div().min_w_0().max_w_full().child(phone))
                                    .into_any_element()
                            }
                            None => div()
                                .min_w_0()
                                .text_color(subtle)
                                .child("Sans tél.")
                                .into_any_element(),
                        };

                        div()
                            .id(("rb-camp", (leg.index as u64) * 1000 + c_idx as u64))
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(rems(0.2 * s))
                            .px(rems(0.65 * hs))
                            .py(rems(0.4 * s))
                            .bg(camp_bg)
                            .border_l_2()
                            .border_color(camp_green)
                            .rounded_r(px(4.))
                            .cursor_pointer()
                            .hover(|st| st.bg(rgb(0xe8f5ec)))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let id = camp_id_for_jump.clone();
                                view_jump.update(cx, |app, cx| {
                                    app.active_tab = ActiveTab::Campsites;
                                    app.select_by_id(id, true, cx);
                                });
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(rems(0.35 * hs))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(rems(0.35 * hs))
                                            .min_w_0()
                                            .max_w_full()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_start()
                                                    .gap(rems(0.3 * hs))
                                                    .min_w_0()
                                                    .max_w_full()
                                                    .child(
                                                        div().pt(px(2. * hs)).child(
                                                            icon(IconName::Tent)
                                                                .size(rems(0.82 * hs))
                                                                .text_color(camp_green),
                                                        ),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .max_w_full()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_size(rems(0.78 * s))
                                                            .text_color(strong_ink)
                                                            .child(camp_name),
                                                    ),
                                            )
                                            .when(!stars.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(rems(0.6875 * s.min(1.8)))
                                                        .text_color(star_amber)
                                                        .child(stars),
                                                )
                                            })
                                            .when(c.municipal, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(rems(0.3 * hs))
                                                        .py(px(1.))
                                                        .rounded(px(3.))
                                                        .bg(badge_bg)
                                                        .text_size(rems(0.625 * s.min(1.8)))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(badge_text)
                                                        .child("Mun."),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .max_w_full()
                                            .text_size(rems(0.6875 * s))
                                            .text_color(muted)
                                            .child(pos_label),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_x(rems(0.65 * hs))
                                    .gap_y(rems(0.15 * s))
                                    .text_size(rems(0.7 * s))
                                    .text_color(muted)
                                    .child(phone_el)
                                    .when_some(opening, |row, open| {
                                        row.child(div().min_w_0().max_w_full().child(open))
                                    }),
                            )
                            .when_some(address, |card, addr| {
                                card.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(rems(0.7 * s))
                                        .text_color(muted)
                                        .child(addr),
                                )
                            })
                    })
                    .collect();

                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .py(rems(0.55 * s))
                    .border_b_1()
                    .border_color(row_divider)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap(rems(0.5 * hs))
                            .child(
                                div()
                                    .min_w(rems(1.4 * hs))
                                    .flex_shrink_0()
                                    .text_size(rems(0.7 * hs))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(subtle)
                                    .child(format!("{:02}", leg.index)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(rems(0.4 * hs))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .max_w_full()
                                            .font_weight(FontWeight::BOLD)
                                            .text_size(rems(0.84 * s))
                                            .text_color(ink)
                                            .child(from_disp),
                                    )
                                    .child(
                                        icon(IconName::ArrowRight)
                                            .size(rems(0.82 * s.min(1.8)))
                                            .text_color(accent),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .max_w_full()
                                            .font_weight(FontWeight::BOLD)
                                            .text_size(rems(0.84 * s))
                                            .text_color(ink)
                                            .child(to_disp),
                                    )
                                    .child(
                                        icon(IconName::ArrowRight)
                                            .size(rems(0.82 * s.min(1.8)))
                                            .text_color(accent),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(rems(0.45 * hs))
                                            .py(px(1.5 * hs))
                                            .rounded(px(4.))
                                            .bg(pill_bg)
                                            .border_1()
                                            .border_color(pill_border)
                                            .text_size(rems(0.74 * s))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pill_text)
                                            .child(format!("{:.1} km", leg.distance_km)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(rems(0.6875 * hs))
                                    .text_color(subtle)
                                    .child(format!("km {:.1}", leg.cumulative_km)),
                            ),
                    )
                    .when(!camp_cards.is_empty(), |stage| {
                        stage.child(
                            div()
                                .min_w_0()
                                .ml(rems(1.4 * hs))
                                .mt(rems(0.4 * hs))
                                .flex()
                                .flex_col()
                                .gap(rems(0.32 * hs))
                                .children(camp_cards),
                        )
                    })
            })
            .collect();

        let sheet = div()
            .w_full()
            .max_w(rems(50.))
            .min_w_0()
            .overflow_hidden()
            .mx_auto()
            .bg(paper_bg)
            .text_color(ink)
            .border_1()
            .border_color(paper_border)
            .rounded(px(4.))
            .px(rems(2.1))
            .py(rems(1.85))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .pb(rems(0.75 * hs))
                    .mb(rems(0.4 * hs))
                    .border_b_2()
                    .border_color(accent)
                    .flex()
                    .flex_col()
                    .gap(rems(0.25 * hs))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.5))
                            .text_size(rems(0.65 * hs))
                            .font_weight(FontWeight::BOLD)
                            .text_color(accent)
                            .child("ROADBOOK")
                            .child(format!(
                                "STEP ~{} · CORRIDOR ±{:.1} KM",
                                step_label.to_uppercase(),
                                roadbook.corridor_km
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(rems(1.2 * hs))
                            .font_weight(FontWeight::BOLD)
                            .text_color(strong_ink)
                            .child(roadbook.title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(rems(0.72 * hs))
                            .text_color(muted)
                            .child(format!(
                                "{:.1} km total · {} stages · {} campsites ({} with phone)",
                                roadbook.total_km,
                                roadbook.legs.len(),
                                roadbook.total_campsites,
                                roadbook.campsites_with_phone
                            )),
                    )
                    .children(loading_hint),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(stage_rows),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .mt(rems(1.))
                    .pt(rems(0.55))
                    .border_t_1()
                    .border_color(paper_border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(rems(0.5))
                    .text_size(rems(0.65))
                    .text_color(subtle)
                    .child(format!(
                        "Total: {:.1} km · {} stages · {} campsites",
                        roadbook.total_km,
                        roadbook.legs.len(),
                        roadbook.total_campsites
                    ))
                    .child("Vélo Camping · OpenStreetMap & DATAtourisme"),
            );

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(t.inset.opacity(0.65))
            .child(
                div()
                    .id("roadbook-preview-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.roadbook_scroll)
                    .px(rems(1.5))
                    .py(rems(1.25))
                    .child(sheet),
            )
            .child(ui::scrollbar(
                "roadbook-scrollbar",
                &self.roadbook_scroll,
                window,
                cx,
            ))
    }

    fn roadbook_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let corners = cx.corners();

        div()
            .flex_1()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(rems(2.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(rems(1.))
                    .max_w(rems(32.))
                    .p(rems(2.))
                    .rounded(corners.md)
                    .border_1()
                    .border_color(t.border)
                    .bg(t.surface.opacity(0.6))
                    .child(icon(IconName::BookOpen).size(rems(2.5)).text_color(t.accent))
                    .child(
                        div()
                            .text_size(rems(1.1))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.bright)
                            .child("Open a GPX itinerary to build a roadbook"),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_color(t.secondary)
                            .child("Generates a printable A4 stage-by-stage roadbook every 7 km snapped to the nearest town or village, with corridor campsites interleaved."),
                    )
                    .child(
                        button(
                            "roadbook-empty-open-gpx",
                            "Open GPX file…",
                            ButtonVariant::Accent,
                            cx,
                        )
                        .px(rems(1.25))
                        .py(rems(0.5))
                        .child(icon(IconName::Folder).size(rems(0.95)))
                        .on_click(cx.listener(|this, _, _, cx| this.prompt_open_gpx(cx))),
                    ),
            )
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let corners = cx.corners();
        let dt_summary = self.datatourisme_status_summary();

        div()
            .flex_1()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(rems(2.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(rems(1.))
                    .max_w(rems(32.))
                    .p(rems(2.))
                    .rounded(corners.md)
                    .border_1()
                    .border_color(t.border)
                    .bg(t.surface.opacity(0.6))
                    .child(icon(IconName::Tent).size(rems(2.5)).text_color(t.accent))
                    .child(
                        div()
                            .text_size(rems(1.1))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.bright)
                            .child("Drop a GPX itinerary or open a file"),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_color(t.secondary)
                            .child(format!(
                                "Finds campsites within {} of your route, ordered from start to finish, with phone numbers ready to export.",
                                self.config.radius.label()
                            )),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_size(rems(0.6875))
                            .text_color(t.secondary.opacity(0.85))
                            .child("Campsites only — gîtes, naturist camps, youth hostels, and campervan-only parking areas are excluded."),
                    )
                    .child(
                        button("empty-open-gpx", "Open GPX file…", ButtonVariant::Accent, cx)
                            .px(rems(1.25))
                            .py(rems(0.5))
                            .child(icon(IconName::Folder).size(rems(0.95)))
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_open_gpx(cx))),
                    )
                    .child(
                        div()
                            .mt(rems(0.5))
                            .text_size(rems(0.6875))
                            .text_color(t.secondary)
                            .child(dt_summary),
                    ),
            )
    }

    fn footer(&self, visible: &[usize], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let with_phone = visible
            .iter()
            .filter(|&&i| self.all_matches[i].campsite.has_phone())
            .count();
        let stats = if self.track.is_some() {
            if self.query.is_loading() {
                "Querying OpenStreetMap…".to_owned()
            } else {
                format!("{} campsites · {} with phone", visible.len(), with_phone)
            }
        } else {
            "No GPX loaded".to_owned()
        };

        let dt_badge = self.datatourisme_status_summary();
        let dt_syncing = self.is_datatourisme_syncing();

        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(rems(0.75))
            .h(rems(BAR_HEIGHT))
            .px(rems(0.625))
            .border_t_1()
            .border_color(t.divider())
            .text_size(rems(0.6875))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.375))
                    .child(with_tooltip(
                        button("open-settings", "", ButtonVariant::Secondary, cx)
                            .accessibility_label("Settings")
                            .child(icon(IconName::Settings).size(rems(0.95)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings(window, cx);
                            })),
                        format!("Settings ({})", shortcuts::SETTINGS),
                    ))
                    .child(with_tooltip(
                        button("open-shortcuts", "?", ButtonVariant::Secondary, cx)
                            .accessibility_label("Shortcuts")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_shortcuts(window, cx);
                            })),
                        format!("Keyboard shortcuts ({})", shortcuts::SHORTCUTS),
                    ))
                    .child(div().text_color(t.bright).child(stats)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.75))
                    .min_w_0()
                    .when_some(self.notice.clone(), |row, msg| {
                        row.child(
                            div()
                                .text_color(t.success)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(msg),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.25))
                            .text_color(if dt_syncing { t.accent } else { t.secondary })
                            .truncate()
                            .child(icon(IconName::Database).size(rems(0.75)))
                            .child(dt_badge),
                    ),
            )
    }

    fn shortcuts_dialog(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme().clone();
        let rows = shortcuts::ALL.map(|(keys, desc)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(1.))
                .py(rems(0.2))
                .child(div().text_color(t.secondary).child(desc))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.bright)
                        .child(keys),
                )
        });

        let popup =
            dialog_popup(cx)
                .child(dialog_title("Keyboard Shortcuts", cx))
                .child(div().flex().flex_col().gap(rems(0.125)).children(rows))
                .child(div().flex().justify_end().child(
                    button("close-shortcuts", "Close", ButtonVariant::Outline, cx).on_click(
                        cx.listener(|this, _, window, cx| this.toggle_shortcuts(window, cx)),
                    ),
                ));

        dialog(&self.dialog_focus)
            .popup(popup)
            .request_close(cx.listener(|this, _, window, cx| {
                this.shortcuts_open = false;
                this.focus_handle.focus(window, cx);
                cx.notify();
            }))
    }
}

impl Render for CampingApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let rem = self.config.rem_px(cx.global::<Desktop>().text_scale);
        window.set_rem_size(px(rem));
        if title_bar::DRAWN {
            self.title_bar
                .place_buttons(rems(BAR_HEIGHT).to_pixels(px(rem)), window);
        }

        let (visible_indices, closed_count, unknown_count) = self.filtered_snapshot(cx);
        let visible = Rc::new(visible_indices);
        let top = self.top_bar(visible.len(), window, cx);
        let roadbook = (self.active_tab == ActiveTab::Roadbook)
            .then(|| self.current_roadbook(cx))
            .flatten();
        let sub_bar = if self.track.is_some() {
            match self.active_tab {
                ActiveTab::Campsites => Some(
                    self.filter_bar(closed_count, unknown_count, window, cx)
                        .into_any_element(),
                ),
                ActiveTab::Roadbook => roadbook
                    .as_ref()
                    .map(|rb| self.roadbook_bar(rb, visible.len(), cx).into_any_element()),
            }
        } else {
            None
        };
        let footer = self.footer(&visible, cx);

        let problem_banner = self.problem.clone().map(|msg| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap(rems(0.5))
                .px(rems(0.75))
                .py(rems(0.4))
                .bg(t.danger.opacity(0.16))
                .border_b_1()
                .border_color(t.danger.opacity(0.4))
                .text_size(rems(0.75))
                .text_color(t.danger)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rems(0.375))
                        .min_w_0()
                        .child(icon(IconName::AlertCircle).size(rems(0.9)))
                        .child(div().truncate().child(msg)),
                )
                .child(
                    button("dismiss-problem", "", ButtonVariant::Danger, cx)
                        .p(px(2.))
                        .accessibility_label("Dismiss error")
                        .child(icon(IconName::Close).size(rems(0.8)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.problem = None;
                            cx.notify();
                        })),
                )
        });

        let workspace = match (self.active_tab, self.track.is_some()) {
            (ActiveTab::Campsites, true) => {
                let left = self.left_pane(visible.clone(), window, cx);
                let detail = self.detail_panel(&visible, cx);
                let right = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(desktop::content_background(cx))
                    .child(div().flex_1().min_h_0().child(self.map.clone()))
                    .child(detail);
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(left)
                    .child(right)
                    .into_any_element()
            }
            (ActiveTab::Campsites, false) => self.empty_state(cx).into_any_element(),
            (ActiveTab::Roadbook, true) => match roadbook.as_ref() {
                Some(rb) => self.roadbook_workspace(rb, window, cx).into_any_element(),
                None => self.roadbook_empty_state(cx).into_any_element(),
            },
            (ActiveTab::Roadbook, false) => self.roadbook_empty_state(cx).into_any_element(),
        };

        let root = div()
            .id("camping-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(desktop::root_background(window, cx))
            .font_family(t.mono_font)
            .text_size(rems(0.75))
            .text_color(t.foreground)
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open_gpx_path(path.clone(), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenGpx, _, cx| this.prompt_open_gpx(cx)))
            .on_action(cx.listener(|this, _: &ShowCampsitesTab, _, cx| {
                this.set_active_tab(ActiveTab::Campsites, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowRoadbookTab, _, cx| {
                this.set_active_tab(ActiveTab::Roadbook, cx);
            }))
            .on_action(cx.listener(|this, _: &PrintRoadbook, _, cx| {
                this.print_roadbook(cx);
            }))
            .on_action(cx.listener(|this, _: &FindCampsite, window, cx| {
                this.active_tab = ActiveTab::Campsites;
                this.search_open = true;
                let handle = this.search_input.read(cx).focus_handle(cx);
                handle.focus(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PreviousCampsite, _, cx| {
                this.step_selection(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &NextCampsite, _, cx| {
                this.step_selection(1, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshData, _, cx| {
                this.run_corridor_query(true, cx);
                if this.active_tab == ActiveTab::Roadbook {
                    this.ensure_places_loaded(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ExportDefault, _, cx| {
                let fmt = this.config.export_format;
                this.export_with_format(fmt, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyList, _, cx| {
                if this.active_tab == ActiveTab::Roadbook {
                    this.copy_roadbook_to_clipboard(cx);
                } else {
                    this.copy_list_to_clipboard(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyPhone, _, cx| {
                this.copy_selected_phone(cx);
            }))
            .on_action(cx.listener(|this, _: &FitMap, _, cx| {
                this.map.update(cx, |map, cx| map.fit_to_track(cx));
            }))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                if this.shortcuts_open {
                    this.shortcuts_open = false;
                    this.focus_handle.focus(window, cx);
                } else if this.search_open {
                    this.search_input.update(cx, |s, cx| s.clear(cx));
                    this.search_open = false;
                    this.focus_handle.focus(window, cx);
                    this.sync_map_matches(cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &IncreaseTextSize, _, cx| {
                let next = this.config.text_percent.larger();
                this.set_text_percent(next, cx);
            }))
            .on_action(cx.listener(|this, _: &DecreaseTextSize, _, cx| {
                let next = this.config.text_percent.smaller();
                this.set_text_percent(next, cx);
            }))
            .on_action(cx.listener(|this, _: &ResetTextSize, _, cx| {
                this.set_text_percent(TextPercent::default(), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcuts, window, cx| {
                this.toggle_shortcuts(window, cx);
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .child(top)
            .children(sub_bar)
            .children(problem_banner)
            .child(workspace)
            .child(footer)
            .when(self.shortcuts_open, |root| {
                root.child(self.shortcuts_dialog(cx))
            });

        title_bar::frame_client_window(root, window, cx)
    }
}

fn filter_pill(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> ui::Button {
    button(id, label, ButtonVariant::toggle(active), cx)
        .h(rems(1.65))
        .px(rems(0.45))
        .text_size(rems(0.6875))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campsite::{DataSource, OpeningPeriod},
        gpx::parse_gpx,
    };
    use gpui::{TestAppContext, VisualTestContext};

    fn test_window(cx: &mut TestAppContext) -> (Entity<CampingApp>, &mut VisualTestContext) {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::for_test(dir.path());
        std::mem::forget(dir);
        cx.add_window_view(|window, cx| {
            crate::theme::init(cx);
            ui::init(cx);
            init(cx);
            CampingApp::new(config, None, None, window, cx)
        })
    }

    #[gpui::test]
    fn loads_gpx_filters_stars_dates_and_copies_phone_and_list(cx: &mut TestAppContext) {
        let (app, cx) = test_window(cx);
        let gpx = r#"<gpx version="1.1"><trk><name>Test Loire</name><trkseg>
            <trkpt lat="47.50" lon="1.20"/>
            <trkpt lat="47.50" lon="1.40"/>
        </trkseg></trk></gpx>"#;
        let track = parse_gpx(gpx, "test").unwrap();

        let candidates = vec![
            Campsite {
                phone: Some("+33 2 54 20 46 96".into()),
                website: Some("https://cedres.fr".into()),
                postcode: Some("41150".into()),
                city: Some("Chaumont".into()),
                stars: Some(3),
                opening_hours: Some("15 Apr – 15 Oct".into()),
                opening_periods: vec![OpeningPeriod::new(4, 15, 10, 15).unwrap()],
                source: DataSource::Merged,
                ..Campsite::fixture("1", "Camping des Cèdres", 47.51, 1.25)
            },
            Campsite {
                city: Some("Blois".into()),
                municipal: true,
                ..Campsite::fixture("2", "Camping Sans Téléphone", 47.51, 1.35)
            },
            Campsite {
                phone: Some("+33 2 00 00 00 00".into()),
                tents: None,
                ..Campsite::fixture("3", "Camping Naturiste Interdit", 47.51, 1.30)
            },
        ];

        app.update(cx, |app, cx| {
            app.load_track_for_test(track, candidates, cx);
            assert_eq!(app.all_matches.len(), 2, "naturist camp must be excluded");
            app.copy_selected_phone(cx);
        });
        assert_eq!(
            cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
            Some("+33 2 54 20 46 96")
        );

        app.update(cx, |app, cx| {
            app.toggle_star(3, cx);
            assert_eq!(app.visible_matches(cx).len(), 1);
            assert_eq!(app.visible_matches(cx)[0].campsite.id, "1");

            app.toggle_star(0, cx);
            assert_eq!(app.visible_matches(cx).len(), 2);

            app.reset_filters(cx);
            app.opening_filter = OpeningFilter::DayMonth(MonthDay::new(6, 15).unwrap());
            assert_eq!(app.visible_matches(cx).len(), 2);
            assert_eq!(app.date_status_counts(cx), (0, 1));

            app.include_unknown_dates = false;
            assert_eq!(app.visible_matches(cx).len(), 1);
            assert_eq!(app.visible_matches(cx)[0].campsite.id, "1");

            app.include_unknown_dates = true;
            app.opening_filter = OpeningFilter::DayMonth(MonthDay::new(12, 25).unwrap());
            assert_eq!(app.date_status_counts(cx), (1, 1));
            assert_eq!(app.visible_matches(cx).len(), 1);
            assert_eq!(app.visible_matches(cx)[0].campsite.id, "2");

            app.include_unknown_dates = false;
            assert_eq!(app.visible_matches(cx).len(), 0);

            app.reset_filters(cx);
            app.only_with_phone = true;
            assert_eq!(app.visible_matches(cx).len(), 1);
            app.copy_list_to_clipboard(cx);
        });
        let list_md = cx.read_from_clipboard().and_then(|i| i.text()).unwrap();
        assert!(list_md.contains("Camping des Cèdres"));
        assert!(list_md.contains("+33 2 54 20 46 96"));
        assert!(list_md.contains("15 Apr – 15 Oct"));
        assert!(!list_md.contains("Camping Sans Téléphone"));
    }

    #[test]
    fn renders_map_markers_trace_full_width_dividers_and_export_menu() {
        use gpui::{AnyWindowHandle, AppContext as _, HeadlessAppContext, size};

        let out = std::env::var_os("CAMPING_SCREENSHOTS").map(PathBuf::from);
        if let Some(dir) = &out {
            fs::create_dir_all(dir).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::for_test(dir.path());
        config.show_map_tiles = true;

        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::current_platform(true).text_system(),
            Arc::new(crate::assets::Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(|cx| {
            crate::theme::init(cx);
            ui::init(cx);
            init(cx);
            apply_theme(ThemeMode::Dark, cx);
        });

        let window = cx
            .open_window(size(px(1180.), px(780.)), |window, cx| {
                cx.new(|cx| CampingApp::new(config, None, None, window, cx))
            })
            .unwrap();
        let any_window: AnyWindowHandle = window.into();

        let gpx = r#"<gpx version="1.1"><trk><name>Loire à Vélo — Blois à Tours</name><trkseg>
            <trkpt lat="47.5861" lon="1.3359"/>
            <trkpt lat="47.5179" lon="1.2481"/>
            <trkpt lat="47.4561" lon="1.1190"/>
            <trkpt lat="47.4126" lon="0.9827"/>
            <trkpt lat="47.4050" lon="0.8400"/>
            <trkpt lat="47.3941" lon="0.6848"/>
        </trkseg></trk></gpx>"#;
        let track = parse_gpx(gpx, "loire").unwrap();
        let candidates = vec![
            Campsite {
                phone: Some("+33 2 54 79 93 57".into()),
                email: Some("contact@valdeblois.fr".into()),
                website: Some("https://valdeblois.fr".into()),
                address: Some("Lac de Loire".into()),
                postcode: Some("41350".into()),
                city: Some("Vineuil".into()),
                stars: Some(3),
                opening_hours: Some("01 Apr – 30 Sep".into()),
                opening_periods: vec![OpeningPeriod::new(4, 1, 9, 30).unwrap()],
                source: DataSource::Merged,
                ..Campsite::fixture("1", "Val de Blois", 47.5940, 1.3510)
            },
            Campsite {
                phone: Some("+33 2 54 20 46 96".into()),
                website: Some("https://cedres.fr".into()),
                address: Some("10 Rue du Bac".into()),
                postcode: Some("41150".into()),
                city: Some("Chaumont-sur-Loire".into()),
                stars: Some(2),
                municipal: true,
                opening_hours: Some("15 Apr – 15 Oct".into()),
                opening_periods: vec![OpeningPeriod::new(4, 15, 10, 15).unwrap()],
                source: DataSource::Merged,
                ..Campsite::fixture("2", "Camping des Cèdres", 47.5080, 1.2481)
            },
            Campsite {
                municipal: true,
                ..Campsite::fixture("3", "Camp", 47.4607, 1.1409)
            },
            Campsite {
                phone: Some("+33 2 47 57 23 37".into()),
                website: Some("https://camping-amboise.com".into()),
                postcode: Some("37400".into()),
                city: Some("Amboise".into()),
                stars: Some(4),
                opening_hours: Some("01 Apr – 02 Nov".into()),
                opening_periods: vec![OpeningPeriod::new(4, 1, 11, 2).unwrap()],
                source: DataSource::DataTourisme,
                ..Campsite::fixture("4", "Camping de l'Île d'Or d'Amboise", 47.4180, 0.9901)
            },
            Campsite {
                phone: Some("+33 2 47 52 68 81".into()),
                postcode: Some("37210".into()),
                city: Some("Vouvray".into()),
                stars: Some(2),
                ..Campsite::fixture("5", "Camping du Bec de Cisse", 47.4084, 0.7973)
            },
        ];

        window
            .update(&mut cx, |app, _, cx| {
                app.load_track_for_test(track, candidates, cx);
                app.map.update(cx, |map, cx| {
                    map.inject_mock_tiles_for_bounds(size(px(828.), px(540.)), cx)
                });
            })
            .unwrap();
        let img = cx.capture_screenshot(any_window).unwrap();
        if let Some(dir) = &out {
            img.save(dir.join("01-map-and-list.png")).unwrap();
        }

        let (img_w, img_h) = img.dimensions();
        let sx = |pt: u32| pt * img_w / 1180;
        let sy = |pt: u32| pt * img_h / 780;
        let area_scale = ((img_w / 1180).max(1) * (img_h / 780).max(1)) as usize;

        let (mut blue_pins, mut green_pins, mut amber_pins, mut red_trace) = (0usize, 0, 0, 0);
        for y in sy(115)..sy(560) {
            for x in sx(365)..sx(1175) {
                let [r, g, b, _] = img.get_pixel(x, y).0;
                if b > 185 && b > r.saturating_add(80) && g < 145 {
                    blue_pins += 1;
                } else if g > 130 && g > r.saturating_add(45) && g > b.saturating_add(25) {
                    green_pins += 1;
                } else if r > 180 && (85..=155).contains(&g) && b < 45 {
                    amber_pins += 1;
                } else if r > 190 && g < 65 && b < 105 {
                    red_trace += 1;
                }
            }
        }
        assert!(
            blue_pins >= 80 * area_scale
                && green_pins >= 150 * area_scale
                && amber_pins >= 40 * area_scale,
            "campsite markers must render visibly on top of map tiles (blue={blue_pins}, green={green_pins}, amber={amber_pins}, scale={area_scale})"
        );
        assert!(
            red_trace >= 400 * area_scale,
            "GPX trace core must render with high contrast on map (red_trace={red_trace}, scale={area_scale})"
        );

        let left_x = sx(20);
        let right_x = sx(320);
        let step_above = sy(6).max(3);
        let mut divider_ys = Vec::new();
        for y in sy(120)..sy(480) {
            let left = img.get_pixel(left_x, y).0;
            let right = img.get_pixel(right_x, y).0;
            let above_left = img.get_pixel(left_x, y - step_above).0;
            let above_right = img.get_pixel(right_x, y - step_above).0;
            let luma = |p: [u8; 4]| u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2]);
            if luma(left) >= luma(above_left) + 12
                && luma(right) >= luma(above_right) + 12
                && left == right
                && divider_ys
                    .last()
                    .is_none_or(|&prev: &u32| y > prev + sy(20))
            {
                divider_ys.push(y);
            }
        }
        assert!(
            divider_ys.len() >= 5,
            "every left-pane row separator must span the full sidebar width (found {} at {:?})",
            divider_ys.len(),
            divider_ys
        );

        window
            .update(&mut cx, |app, _, cx| {
                app.open_menu = Some(OpenMenu::Export);
                cx.notify();
            })
            .unwrap();
        let menu_img = cx.capture_screenshot(any_window).unwrap();
        if let Some(dir) = &out {
            menu_img.save(dir.join("02-export-menu.png")).unwrap();
        }

        let (mut min_x, mut max_x, mut min_y, mut max_y) = (u32::MAX, 0u32, u32::MAX, 0u32);
        for y in sy(40)..sy(340) {
            for x in sx(780)..sx(1178) {
                if img.get_pixel(x, y) != menu_img.get_pixel(x, y) {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        let popup_w_pt = max_x.saturating_sub(min_x) * 1180 / img_w;
        let popup_h_pt = max_y.saturating_sub(min_y) * 780 / img_h;
        assert!(
            popup_w_pt >= 220 && (140..=195).contains(&popup_h_pt),
            "export popover menu must size to fit single-line labels cleanly (w={popup_w_pt}pt, h={popup_h_pt}pt)"
        );

        // Switch to the Roadbook tab and verify the printable A4 preview renders cleanly.
        window
            .update(&mut cx, |app, _, cx| {
                app.open_menu = None;
                app.set_places_for_test(
                    vec![
                        NamedPlace {
                            name: "Blois".into(),
                            kind: roadbook::PlaceKind::City,
                            lat: 47.5861,
                            lon: 1.3359,
                        },
                        NamedPlace {
                            name: "Chouzy-sur-Cisse".into(),
                            kind: roadbook::PlaceKind::Village,
                            lat: 47.5260,
                            lon: 1.2470,
                        },
                        NamedPlace {
                            name: "Chaumont-sur-Loire".into(),
                            kind: roadbook::PlaceKind::Village,
                            lat: 47.4800,
                            lon: 1.1850,
                        },
                        NamedPlace {
                            name: "Mosnes".into(),
                            kind: roadbook::PlaceKind::Village,
                            lat: 47.4561,
                            lon: 1.1190,
                        },
                        NamedPlace {
                            name: "Amboise".into(),
                            kind: roadbook::PlaceKind::Town,
                            lat: 47.4126,
                            lon: 0.9827,
                        },
                        NamedPlace {
                            name: "Montlouis-sur-Loire".into(),
                            kind: roadbook::PlaceKind::Town,
                            lat: 47.4050,
                            lon: 0.8400,
                        },
                        NamedPlace {
                            name: "Tours".into(),
                            kind: roadbook::PlaceKind::City,
                            lat: 47.3941,
                            lon: 0.6848,
                        },
                    ],
                    cx,
                );
                app.active_tab = ActiveTab::Roadbook;
                cx.notify();
            })
            .unwrap();
        let rb_img = cx.capture_screenshot(any_window).unwrap();
        if let Some(dir) = &out {
            rb_img.save(dir.join("03-roadbook-preview.png")).unwrap();
            let rb = window
                .update(&mut cx, |app, _, cx| app.current_roadbook(cx).unwrap())
                .unwrap();
            fs::write(dir.join("03-roadbook.pdf"), roadbook::to_pdf(&rb)).unwrap();
            fs::write(
                dir.join("03-roadbook.html"),
                roadbook::to_printable_html(&rb, false),
            )
            .unwrap();
        }
        let (mut white_paper, mut green_accent, mut blue_accent) = (0usize, 0, 0);
        for y in sy(100)..sy(720) {
            for x in sx(200)..sx(980) {
                let [r, g, b, _] = rb_img.get_pixel(x, y).0;
                if r >= 250 && g >= 250 && b >= 250 {
                    white_paper += 1;
                } else if g > 110 && g > r.saturating_add(35) && g > b.saturating_add(20) {
                    green_accent += 1;
                } else if b > 160 && b > r.saturating_add(60) {
                    blue_accent += 1;
                }
            }
        }
        assert!(
            white_paper >= 150_000 * area_scale
                && green_accent >= 400 * area_scale
                && blue_accent >= 800 * area_scale,
            "roadbook preview must render white printable sheet with blue stage accents and green campsite callouts (white={white_paper}, green={green_accent}, blue={blue_accent}, scale={area_scale})"
        );

        // At max 220% zoom, long campsite names and addresses must stay strictly inside the white paper sheet!
        window
            .update(&mut cx, |app, _, cx| {
                let mut long_matches = (*app.all_matches).clone();
                if let Some(first) = long_matches.first_mut() {
                    first.campsite.name =
                        "Camping Municipal des Bords de la Loire de Saint-Dyé-sur-Loire".into();
                    first.campsite.address =
                        Some("24 Avenue du Général de Gaulle, Route Départementale 951".into());
                }
                app.all_matches = Arc::new(long_matches);
                app.set_roadbook_font_percent(RoadbookFontPercent::MAX, cx);
            })
            .unwrap();
        let max_img = cx.capture_screenshot(any_window).unwrap();
        if let Some(dir) = &out {
            max_img.save(dir.join("05-roadbook-bike-220.png")).unwrap();
            let rb_max = window
                .update(&mut cx, |app, _, cx| app.current_roadbook(cx).unwrap())
                .unwrap();
            fs::write(
                dir.join("05-roadbook-bike-220.pdf"),
                roadbook::to_pdf(&rb_max),
            )
            .unwrap();
            fs::write(
                dir.join("05-roadbook-bike-220.html"),
                roadbook::to_printable_html(&rb_max, false),
            )
            .unwrap();
        }
        // Sheet is max_w(50rem) = 800pt centered in 1180pt -> x in [190, 990].
        // Verify desk margins outside [180, 1000] remain clean dark backdrop with zero overflow.
        let desk_ref = max_img.get_pixel(sx(40), sy(250)).0;
        let mut overflow_pixels = 0usize;
        for y in sy(120)..sy(720) {
            for x in (sx(20)..sx(175)).chain(sx(1005)..sx(1160)) {
                let p = max_img.get_pixel(x, y).0;
                let diff = (i16::from(p[0]) - i16::from(desk_ref[0])).abs()
                    + (i16::from(p[1]) - i16::from(desk_ref[1])).abs()
                    + (i16::from(p[2]) - i16::from(desk_ref[2])).abs();
                if diff > 18 {
                    overflow_pixels += 1;
                }
            }
        }
        assert_eq!(
            overflow_pixels, 0,
            "220% zoomed roadbook text must never overflow outside the white paper sheet margins"
        );
    }

    #[gpui::test]
    fn roadbook_tab_builds_stages_respects_filters_copies_and_prints(cx: &mut TestAppContext) {
        let (app, cx) = test_window(cx);
        let gpx = r#"<gpx version="1.1"><trk><name>Loire Sample</name><trkseg>
            <trkpt lat="47.5861" lon="1.3359"/>
            <trkpt lat="47.5179" lon="1.2481"/>
            <trkpt lat="47.4126" lon="0.9827"/>
        </trkseg></trk></gpx>"#;
        let track = parse_gpx(gpx, "loire").unwrap();

        let candidates = vec![
            Campsite {
                phone: Some("+33 2 54 20 46 96".into()),
                address: Some("10 Avenue du Général de Gaulle".into()),
                city: Some("Chaumont-sur-Loire".into()),
                stars: Some(3),
                ..Campsite::fixture("c1", "Camping des Cèdres", 47.5179, 1.2481)
            },
            Campsite {
                city: Some("Amboise".into()),
                ..Campsite::fixture("c2", "Camping Sans Téléphone", 47.4126, 0.9827)
            },
        ];

        let places = vec![
            NamedPlace {
                name: "Blois".into(),
                kind: roadbook::PlaceKind::City,
                lat: 47.5861,
                lon: 1.3359,
            },
            NamedPlace {
                name: "Chaumont-sur-Loire".into(),
                kind: roadbook::PlaceKind::Village,
                lat: 47.5179,
                lon: 1.2481,
            },
            NamedPlace {
                name: "Mosnes".into(),
                kind: roadbook::PlaceKind::Village,
                lat: 47.4650,
                lon: 1.1150,
            },
            NamedPlace {
                name: "Amboise".into(),
                kind: roadbook::PlaceKind::Town,
                lat: 47.4126,
                lon: 0.9827,
            },
        ];

        let print_path = app.update(cx, |app, cx| {
            app.load_track_for_test(track, candidates, cx);
            app.set_places_for_test(places, cx);
            app.active_tab = ActiveTab::Roadbook;
            assert_eq!(app.roadbook_step_km, 7.0);

            let rb = app.current_roadbook(cx).unwrap();
            assert_eq!(rb.legs.first().unwrap().from.name, "Blois");
            assert_eq!(rb.legs.last().unwrap().to.name, "Amboise");
            assert_eq!(rb.total_campsites, 2);

            app.only_with_phone = true;
            assert_eq!(app.current_roadbook(cx).unwrap().total_campsites, 1);
            app.roadbook_use_filters = false;
            assert_eq!(app.current_roadbook(cx).unwrap().total_campsites, 2);

            app.set_roadbook_font_percent(RoadbookFontPercent::nearest(160), cx);
            assert_eq!(app.current_roadbook(cx).unwrap().font_percent, 160);

            app.copy_roadbook_to_clipboard(cx);
            app.print_roadbook(cx);
            app.config.roadbook_cache_dir().join("roadbook-print.html")
        });

        let copied = cx.read_from_clipboard().and_then(|i| i.text()).unwrap();
        assert!(copied.contains("Blois →"));
        assert!(copied.contains("Camp. des Cèdres"));
        assert!(copied.contains("10 av. du Gén. de Gaulle"));

        let printed_html = fs::read_to_string(&print_path).expect("printable HTML written");
        assert!(printed_html.contains("window.print()"));
        assert!(printed_html.contains("--s: 1.60"));
        assert!(printed_html.contains("Blois"));
        assert!(printed_html.contains("Camp. des Cèdres"));
        assert!(printed_html.contains("10 av. du Gén. de Gaulle"));
    }

    #[gpui::test]
    fn rejects_non_gpx_files(cx: &mut TestAppContext) {
        let (app, cx) = test_window(cx);
        app.update(cx, |app, cx| {
            app.open_gpx_path(PathBuf::from("/tmp/route.kml"), cx);
            assert!(
                app.problem
                    .as_deref()
                    .is_some_and(|p| p.contains("Only .gpx"))
            );
        });
    }
}
