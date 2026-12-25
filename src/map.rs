use crate::{
    assets::{IconName, icon},
    campsite::MatchedCampsite,
    config::write_atomically,
    gpx::GpxTrack,
    theme::{ActiveTheme, Appearance},
    ui::{ButtonVariant, button, with_tooltip},
};
use gpui::{
    Bounds, ContentMask, Context, Corners, EventEmitter, FontWeight, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Render, RenderImage, ScrollDelta,
    ScrollEvent, Size, Styled, Window, canvas, div, fill, point, prelude::*, px, rems, rgb, size,
};
use image::{Frame, RgbaImage};
use std::{
    collections::HashMap,
    f64::consts::PI,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const TILE_SIZE: f64 = 256.0;
const MIN_ZOOM: f64 = 4.0;
const MAX_ZOOM: f64 = 17.0;
const MAX_CONCURRENT_TILE_FETCHES: usize = 4;
const USER_AGENT: &str = concat!("camping-gpui/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct TileKey {
    z: u8,
    x: i32,
    y: i32,
}

enum TileSlot {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

#[derive(Clone, Copy, Debug)]
pub enum MapEvent {
    SelectCampsite(usize),
    ToggleTiles,
}

pub struct MapView {
    center_lat: f64,
    center_lon: f64,
    zoom: f64,
    track: Option<Arc<GpxTrack>>,
    simplified_track: Vec<(f64, f64)>,
    radius_km: f64,
    matches: Vec<MatchedCampsite>,
    selected: Option<usize>,
    hovered: Option<usize>,
    show_tiles: bool,
    tiles_dir: PathBuf,
    tiles: HashMap<TileKey, TileSlot>,
    in_flight_tiles: usize,
    needs_fit: bool,
    last_bounds: Bounds<Pixels>,
    drag_start: Option<(Point<Pixels>, f64, f64)>,
    dragged: bool,
}

impl EventEmitter<MapEvent> for MapView {}

impl MapView {
    pub fn new(tiles_dir: PathBuf, show_tiles: bool) -> Self {
        Self {
            // Default view centered on France
            center_lat: 46.6,
            center_lon: 2.4,
            zoom: 6.0,
            track: None,
            simplified_track: Vec::new(),
            radius_km: 5.0,
            matches: Vec::new(),
            selected: None,
            hovered: None,
            show_tiles,
            tiles_dir,
            tiles: HashMap::new(),
            in_flight_tiles: 0,
            needs_fit: false,
            last_bounds: Bounds::default(),
            drag_start: None,
            dragged: false,
        }
    }

    pub fn set_track(&mut self, track: Option<Arc<GpxTrack>>, cx: &mut Context<Self>) {
        self.simplified_track = track
            .as_ref()
            .map(|t| {
                // Keep reasonable visual detail for rendering without choking path tessellation.
                let step = (t.points.len() / 2500).max(1);
                t.points
                    .iter()
                    .step_by(step)
                    .map(|p| (p.lat, p.lon))
                    .collect()
            })
            .unwrap_or_default();
        self.track = track;
        self.needs_fit = self.track.is_some();
        cx.notify();
    }

    pub fn set_radius_km(&mut self, radius_km: f64, cx: &mut Context<Self>) {
        self.radius_km = radius_km;
        cx.notify();
    }

    pub fn set_matches(&mut self, matches: Vec<MatchedCampsite>, cx: &mut Context<Self>) {
        self.matches = matches;
        self.hovered = None;
        cx.notify();
    }

    pub fn set_selected(&mut self, selected: Option<usize>, pan: bool, cx: &mut Context<Self>) {
        self.selected = selected;
        if pan && let Some(idx) = selected && let Some(m) = self.matches.get(idx) {
            self.center_lat = m.campsite.lat;
            self.center_lon = m.campsite.lon;
            if self.zoom < 11.0 {
                self.zoom = 11.5;
            }
        }
        cx.notify();
    }

    pub fn set_show_tiles(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_tiles = show;
        cx.notify();
    }

    pub fn clear_tile_memory(&mut self, cx: &mut Context<Self>) {
        self.tiles.clear();
        cx.notify();
    }

    #[cfg(test)]
    pub fn inject_mock_tiles_for_bounds(&mut self, cx: &mut Context<Self>) {
        let mut img = RgbaImage::from_fn(256, 256, |x, y| {
            // Light OSM-like beige land + subtle road grid lines (BGRA order)
            if x % 64 == 0 || y % 64 == 0 {
                image::Rgba([195, 215, 225, 255])
            } else {
                image::Rgba([225, 238, 232, 255])
            }
        });
        for px_bytes in img.as_chunks_mut::<4>().0 {
            px_bytes.swap(0, 2);
        }
        let tile = Arc::new(RenderImage::new(vec![Frame::new(img)]));
        for z in 9u8..=12 {
            let n = 1i32 << z;
            let (cx_n, cy_n) = lat_lon_to_norm(self.center_lat, self.center_lon);
            let tx0 = (cx_n * f64::from(n)).floor() as i32;
            let ty0 = (cy_n * f64::from(n)).floor() as i32;
            for ty in (ty0 - 3).max(0)..=(ty0 + 3).min(n - 1) {
                for tx in (tx0 - 4)..=(tx0 + 4) {
                    let key = TileKey {
                        z,
                        x: tx.rem_euclid(n),
                        y: ty,
                    };
                    self.tiles.insert(key, TileSlot::Ready(tile.clone()));
                }
            }
        }
        cx.notify();
    }

    pub fn fit_to_track(&mut self, cx: &mut Context<Self>) {
        if self.track.is_some() {
            if self.last_bounds.size.width > px(20.) && self.last_bounds.size.height > px(20.) {
                self.apply_fit(self.last_bounds.size);
            } else {
                self.needs_fit = true;
            }
            cx.notify();
        }
    }

    fn apply_fit(&mut self, viewport: Size<Pixels>) {
        let Some(track) = &self.track else {
            return;
        };
        let b = track.bbox;
        let pad_lat = (self.radius_km / 111.0).max(0.02);
        let cos_lat = ((b.min_lat + b.max_lat) * 0.5)
            .to_radians()
            .cos()
            .abs()
            .max(0.1);
        let pad_lon = (self.radius_km / (111.0 * cos_lat)).max(0.02);

        let min_lat = (b.min_lat - pad_lat).clamp(-85.0, 85.0);
        let max_lat = (b.max_lat + pad_lat).clamp(-85.0, 85.0);
        let min_lon = (b.min_lon - pad_lon).clamp(-180.0, 180.0);
        let max_lon = (b.max_lon + pad_lon).clamp(-180.0, 180.0);

        self.center_lat = 0.5 * (min_lat + max_lat);
        self.center_lon = 0.5 * (min_lon + max_lon);

        let (x0, y0) = lat_lon_to_norm(max_lat, min_lon);
        let (x1, y1) = lat_lon_to_norm(min_lat, max_lon);
        let dx = (x1 - x0).abs().max(1e-6);
        let dy = (y1 - y0).abs().max(1e-6);

        let usable_w = (f32::from(viewport.width) as f64 * 0.86).max(64.0);
        let usable_h = (f32::from(viewport.height) as f64 * 0.86).max(64.0);

        let zx = (usable_w / (dx * TILE_SIZE)).log2();
        let zy = (usable_h / (dy * TILE_SIZE)).log2();
        self.zoom = zx.min(zy).clamp(MIN_ZOOM, 15.0);
        self.needs_fit = false;
    }

    fn project_to_screen(&self, lat: f64, lon: f64, bounds: Bounds<Pixels>) -> Point<Pixels> {
        let scale = TILE_SIZE * 2f64.powf(self.zoom);
        let (cx, cy) = lat_lon_to_norm(self.center_lat, self.center_lon);
        let (px_n, py_n) = lat_lon_to_norm(lat, lon);
        let sx = f32::from(bounds.center().x) as f64 + (px_n - cx) * scale;
        let sy = f32::from(bounds.center().y) as f64 + (py_n - cy) * scale;
        point(px(sx as f32), px(sy as f32))
    }

    fn screen_to_lat_lon(&self, pos: Point<Pixels>, bounds: Bounds<Pixels>) -> (f64, f64) {
        let scale = TILE_SIZE * 2f64.powf(self.zoom);
        let (cx, cy) = lat_lon_to_norm(self.center_lat, self.center_lon);
        let nx = cx + (f32::from(pos.x) as f64 - f32::from(bounds.center().x) as f64) / scale;
        let ny = cy + (f32::from(pos.y) as f64 - f32::from(bounds.center().y) as f64) / scale;
        norm_to_lat_lon(nx, ny)
    }

    fn hit_test_marker(&self, pos: Point<Pixels>, bounds: Bounds<Pixels>) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (idx, m) in self.matches.iter().enumerate() {
            let pt = self.project_to_screen(m.campsite.lat, m.campsite.lon, bounds);
            let dist = (f32::from(pt.x - pos.x)).hypot(f32::from(pt.y - pos.y));
            if dist <= 14.0 && best.is_none_or(|(_, d)| dist < d) {
                best = Some((idx, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }

    fn ensure_visible_tiles(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if !self.show_tiles || bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO
        {
            return;
        }
        let z = self.zoom.round().clamp(MIN_ZOOM, MAX_ZOOM) as u8;
        let n = 1i32 << z;
        let tile_scale = TILE_SIZE * f64::from(n);
        let scale = TILE_SIZE * 2f64.powf(self.zoom);
        let (cx_n, cy_n) = lat_lon_to_norm(self.center_lat, self.center_lon);
        let half_w = f32::from(bounds.size.width) as f64 / (2.0 * scale);
        let half_h = f32::from(bounds.size.height) as f64 / (2.0 * scale);

        let x_min = ((cx_n - half_w) * f64::from(n)).floor() as i32;
        let x_max = ((cx_n + half_w) * f64::from(n)).floor() as i32;
        let y_min = (((cy_n - half_h) * f64::from(n)).floor() as i32).clamp(0, n - 1);
        let y_max = (((cy_n + half_h) * f64::from(n)).floor() as i32).clamp(0, n - 1);
        let _ = tile_scale;

        for ty in y_min..=y_max {
            for tx in x_min..=x_max {
                if self.in_flight_tiles >= MAX_CONCURRENT_TILE_FETCHES {
                    return;
                }
                let wx = tx.rem_euclid(n);
                let key = TileKey { z, x: wx, y: ty };
                if self.tiles.contains_key(&key) {
                    continue;
                }
                self.tiles.insert(key, TileSlot::Loading);
                self.in_flight_tiles += 1;
                let dir = self.tiles_dir.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { load_or_fetch_tile(key, &dir) })
                        .await;
                    this.update(cx, |map, cx| {
                        map.in_flight_tiles = map.in_flight_tiles.saturating_sub(1);
                        match result {
                            Ok(img) => {
                                // Keep tile cache bounded in RAM.
                                if map.tiles.len() > 256 {
                                    map.tiles.retain(|k, _| k.z == key.z);
                                }
                                map.tiles.insert(key, TileSlot::Ready(img));
                            }
                            Err(_) => {
                                map.tiles.insert(key, TileSlot::Failed);
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    fn zoom_by(&mut self, delta: f64, anchor: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let next_zoom = (self.zoom + delta).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next_zoom - self.zoom).abs() < 1e-4 {
            return;
        }
        if let Some(pos) = anchor
            && self.last_bounds.size.width > Pixels::ZERO
        {
            let (lat_before, lon_before) = self.screen_to_lat_lon(pos, self.last_bounds);
            self.zoom = next_zoom;
            let (lat_after, lon_after) = self.screen_to_lat_lon(pos, self.last_bounds);
            self.center_lat = (self.center_lat + (lat_before - lat_after)).clamp(-85.0, 85.0);
            self.center_lon = wrap_lon(self.center_lon + (lon_before - lon_after));
        } else {
            self.zoom = next_zoom;
        }
        cx.notify();
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag_start = Some((event.position, self.center_lat, self.center_lon));
        self.dragged = false;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((start_pos, start_lat, start_lon)) = self.drag_start {
            let dx = f32::from(event.position.x - start_pos.x) as f64;
            let dy = f32::from(event.position.y - start_pos.y) as f64;
            if dx.hypot(dy) > 4.0 {
                self.dragged = true;
            }
            if self.dragged {
                let scale = TILE_SIZE * 2f64.powf(self.zoom);
                let (nx, ny) = lat_lon_to_norm(start_lat, start_lon);
                let (lat, lon) = norm_to_lat_lon(nx - dx / scale, (ny - dy / scale).clamp(0.01, 0.99));
                self.center_lat = lat.clamp(-85.0, 85.0);
                self.center_lon = wrap_lon(lon);
                cx.notify();
                return;
            }
        }

        let next_hover = self.hit_test_marker(event.position, self.last_bounds);
        if next_hover != self.hovered {
            self.hovered = next_hover;
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let was_drag = self.dragged;
        self.drag_start = None;
        self.dragged = false;
        if !was_drag && let Some(idx) = self.hit_test_marker(event.position, self.last_bounds) {
            self.selected = Some(idx);
            cx.emit(MapEvent::SelectCampsite(idx));
            cx.notify();
        }
    }

    fn on_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dy = match event.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y) as f64 / 120.0,
            ScrollDelta::Lines(l) => l.y as f64 * 0.45,
        };
        if dy.abs() > 1e-4 {
            let _ = window;
            self.zoom_by(dy.clamp(-1.0, 1.0), Some(event.position), cx);
        }
    }
}

impl Render for MapView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let corners = cx.corners();
        let entity = cx.entity();
        let has_track = self.track.is_some();
        let show_tiles = self.show_tiles;
        let selected_label = self.selected.and_then(|idx| {
            self.matches
                .get(idx)
                .map(|m| (m.campsite.name.clone(), m.campsite.phone.clone()))
        });

        let map_canvas = canvas(
            {
                let entity = entity.clone();
                move |bounds, _, cx| {
                    entity.update(cx, |map, cx| {
                        map.last_bounds = bounds;
                        if map.needs_fit && bounds.size.width > px(20.) && bounds.size.height > px(20.)
                        {
                            map.apply_fit(bounds.size);
                        }
                        map.ensure_visible_tiles(bounds, cx);
                    });
                }
            },
            {
                let entity = entity.clone();
                let theme = t.clone();
                move |bounds, _, window, cx| {
                    let map = entity.read(cx);
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        // Layer 1: Base background + OSM raster tiles (or vector grid).
                        // Separate GPUI paint layers guarantee back-to-front ordering across
                        // Quads, Paths, and PolychromeSprites (tiles).
                        window.paint_layer(|window| {
                            window.paint_quad(fill(bounds, theme.inset));
                            if map.show_tiles {
                                paint_tiles(map, bounds, window);
                            } else {
                                paint_vector_grid(map, bounds, &theme, window);
                            }
                        });

                        // Layer 2: Subtle dark-mode dim over bright OSM tiles.
                        if map.show_tiles && theme.appearance == Appearance::Dark {
                            window.paint_layer(|window| {
                                window.paint_quad(fill(bounds, theme.background.opacity(0.22)));
                            });
                        }

                        // Layer 3: Translucent ±radius corridor band.
                        if map.simplified_track.len() >= 2 {
                            window.paint_layer(|window| {
                                paint_corridor(map, bounds, window);
                            });
                        }

                        // Layer 4: High-contrast GPX trace (dark halo + white casing + vivid core).
                        if map.simplified_track.len() >= 2 {
                            window.paint_layer(|window| {
                                paint_track_line(map, bounds, window);
                            });
                        }

                        // Layer 5: Start/End markers + all campsite markers on top of everything.
                        window.paint_layer(|window| {
                            paint_track_endpoints(map, bounds, window);
                            paint_markers(map, bounds, &theme, window);
                        });
                    });
                }
            },
        )
        .size_full();

        let controls = div()
            .absolute()
            .top(rems(0.625))
            .right(rems(0.625))
            .flex()
            .flex_col()
            .gap(rems(0.25))
            .p(rems(0.25))
            .rounded(corners.md)
            .border_1()
            .border_color(t.border)
            .bg(t.background.opacity(0.92))
            .child(with_tooltip(
                button("map-zoom-in", "", ButtonVariant::Secondary, cx)
                    .p(rems(0.375))
                    .accessibility_label("Zoom in")
                    .child(icon(IconName::ZoomIn).size(rems(0.95)))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0, None, cx))),
                "Zoom in",
            ))
            .child(with_tooltip(
                button("map-zoom-out", "", ButtonVariant::Secondary, cx)
                    .p(rems(0.375))
                    .accessibility_label("Zoom out")
                    .child(icon(IconName::ZoomOut).size(rems(0.95)))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(-1.0, None, cx))),
                "Zoom out",
            ))
            .when(has_track, |col| {
                col.child(with_tooltip(
                    button("map-fit", "", ButtonVariant::Secondary, cx)
                        .p(rems(0.375))
                        .accessibility_label("Fit to track")
                        .child(icon(IconName::Maximize).size(rems(0.95)))
                        .on_click(cx.listener(|this, _, _, cx| this.fit_to_track(cx))),
                    "Fit map to track",
                ))
            })
            .child(with_tooltip(
                button("map-tiles-toggle", "", ButtonVariant::Secondary, cx)
                    .p(rems(0.375))
                    .selected(show_tiles)
                    .accessibility_label("Toggle OSM map tiles")
                    .child(icon(IconName::Globe).size(rems(0.95)))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(MapEvent::ToggleTiles))),
                if show_tiles {
                    "Switch to vector-only map"
                } else {
                    "Show OpenStreetMap tiles"
                },
            ));

        let legend = div()
            .absolute()
            .top(rems(0.625))
            .left(rems(0.625))
            .flex()
            .items_center()
            .gap(rems(0.625))
            .px(rems(0.625))
            .py(rems(0.3))
            .rounded(corners.md)
            .border_1()
            .border_color(t.border)
            .bg(t.background.opacity(0.9))
            .text_size(rems(0.6875))
            .text_color(t.secondary)
            .child(legend_dot(rgb(0x16a34a).into(), "Phone"))
            .child(legend_dot(rgb(0xd97706).into(), "No phone"))
            .when_some(selected_label, |el, (name, phone)| {
                el.child(div().w(px(1.)).h(rems(0.8)).bg(t.divider()))
                    .child(
                        div()
                            .max_w(rems(16.))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.bright)
                            .child(match phone {
                                Some(p) => format!("{name} · {p}"),
                                None => name,
                            }),
                    )
            });

        let attribution = show_tiles.then(|| {
            div()
                .absolute()
                .bottom(rems(0.375))
                .right(rems(0.5))
                .px(rems(0.45))
                .py(rems(0.15))
                .rounded(corners.sm)
                .bg(t.background.opacity(0.82))
                .text_size(rems(0.625))
                .text_color(t.secondary)
                .child("© OpenStreetMap contributors")
        });

        div()
            .id("map-view")
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor_grab()
            .when(self.hovered.is_some(), |el| el.cursor_pointer())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(map_canvas)
            .child(legend)
            .child(controls)
            .children(attribution)
    }
}

fn legend_dot(color: gpui::Hsla, label: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(rems(0.25))
        .child(div().size(px(8.)).rounded(px(999.)).bg(color))
        .child(label)
}

fn paint_tiles(map: &MapView, bounds: Bounds<Pixels>, window: &mut Window) {
    let z = map.zoom.round().clamp(MIN_ZOOM, MAX_ZOOM) as u8;
    let n = 1i32 << z;
    let scale = TILE_SIZE * 2f64.powf(map.zoom);
    let tile_px = scale / f64::from(n);
    let (cx_n, cy_n) = lat_lon_to_norm(map.center_lat, map.center_lon);

    let half_w = f32::from(bounds.size.width) as f64 / (2.0 * scale);
    let half_h = f32::from(bounds.size.height) as f64 / (2.0 * scale);
    let x_min = ((cx_n - half_w) * f64::from(n)).floor() as i32;
    let x_max = ((cx_n + half_w) * f64::from(n)).floor() as i32;
    let y_min = (((cy_n - half_h) * f64::from(n)).floor() as i32).clamp(0, n - 1);
    let y_max = (((cy_n + half_h) * f64::from(n)).floor() as i32).clamp(0, n - 1);

    let center_x = f32::from(bounds.center().x) as f64;
    let center_y = f32::from(bounds.center().y) as f64;

    for ty in y_min..=y_max {
        for tx in x_min..=x_max {
            let wx = tx.rem_euclid(n);
            let key = TileKey { z, x: wx, y: ty };
            let Some(TileSlot::Ready(img)) = map.tiles.get(&key) else {
                continue;
            };
            let left = center_x + (f64::from(tx) / f64::from(n) - cx_n) * scale;
            let top = center_y + (f64::from(ty) / f64::from(n) - cy_n) * scale;
            let tile_bounds = Bounds::new(
                point(px(left.floor() as f32), px(top.floor() as f32)),
                size(px(tile_px.ceil() as f32 + 1.0), px(tile_px.ceil() as f32 + 1.0)),
            );
            let _ = window.paint_image(
                tile_bounds,
                tile_bounds,
                Corners::default(),
                img.clone(),
                0,
                false,
            );
        }
    }
}

fn paint_vector_grid(
    map: &MapView,
    bounds: Bounds<Pixels>,
    theme: &crate::theme::Theme,
    window: &mut Window,
) {
    let step = if map.zoom >= 11.0 {
        0.1
    } else if map.zoom >= 8.0 {
        0.5
    } else {
        2.0
    };
    let (lat_top, lon_left) = map.screen_to_lat_lon(bounds.origin, bounds);
    let (lat_bot, lon_right) =
        map.screen_to_lat_lon(bounds.bottom_right(), bounds);

    let grid_color = theme.foreground.opacity(0.07);
    let mut lon = (lon_left / step).floor() * step;
    while lon <= lon_right {
        let p = map.project_to_screen(map.center_lat, lon, bounds);
        window.paint_quad(fill(
            Bounds::new(point(p.x, bounds.top()), size(px(1.), bounds.size.height)),
            grid_color,
        ));
        lon += step;
    }
    let mut lat = (lat_bot / step).floor() * step;
    while lat <= lat_top {
        let p = map.project_to_screen(lat, map.center_lon, bounds);
        window.paint_quad(fill(
            Bounds::new(point(bounds.left(), p.y), size(bounds.size.width, px(1.))),
            grid_color,
        ));
        lat += step;
    }
}

fn paint_corridor(map: &MapView, bounds: Bounds<Pixels>, window: &mut Window) {
    let meters_per_px =
        156_543.033_92 * map.center_lat.to_radians().cos().abs().max(0.1) / 2f64.powf(map.zoom);
    let corridor_px = ((map.radius_km * 2000.0) / meters_per_px).clamp(10.0, 460.0) as f32;

    let mut corridor_builder = PathBuilder::stroke(px(corridor_px));
    let mut first = true;
    for &(lat, lon) in &map.simplified_track {
        let pt = map.project_to_screen(lat, lon, bounds);
        if first {
            corridor_builder.move_to(pt);
            first = false;
        } else {
            corridor_builder.line_to(pt);
        }
    }
    if let Ok(corridor) = corridor_builder.build() {
        let tint: gpui::Hsla = rgb(0xe11d48).into();
        window.paint_path(corridor, tint.opacity(0.14));
    }
}

fn paint_track_line(map: &MapView, bounds: Bounds<Pixels>, window: &mut Window) {
    let mut shadow_builder = PathBuilder::stroke(px(9.0));
    let mut casing_builder = PathBuilder::stroke(px(6.2));
    let mut core_builder = PathBuilder::stroke(px(3.6));
    let mut first = true;
    for &(lat, lon) in &map.simplified_track {
        let pt = map.project_to_screen(lat, lon, bounds);
        if first {
            shadow_builder.move_to(pt);
            casing_builder.move_to(pt);
            core_builder.move_to(pt);
            first = false;
        } else {
            shadow_builder.line_to(pt);
            casing_builder.line_to(pt);
            core_builder.line_to(pt);
        }
    }

    if let Ok(shadow) = shadow_builder.build() {
        let dark: gpui::Hsla = rgb(0x09090b).into();
        window.paint_path(shadow, dark.opacity(0.85));
    }
    if let Ok(casing) = casing_builder.build() {
        window.paint_path(casing, rgb(0xffffff));
    }
    if let Ok(core) = core_builder.build() {
        window.paint_path(core, rgb(0xe11d48));
    }
}

fn paint_track_endpoints(map: &MapView, bounds: Bounds<Pixels>, window: &mut Window) {
    if let Some(&(lat, lon)) = map.simplified_track.first() {
        paint_marker_pin(
            map.project_to_screen(lat, lon, bounds),
            6.0,
            rgb(0x0ea5e9).into(),
            window,
        );
    }
    if let Some(&(lat, lon)) = map.simplified_track.last() {
        paint_marker_pin(
            map.project_to_screen(lat, lon, bounds),
            6.0,
            rgb(0x111827).into(),
            window,
        );
    }
}

fn paint_markers(
    map: &MapView,
    bounds: Bounds<Pixels>,
    theme: &crate::theme::Theme,
    window: &mut Window,
) {
    let phone_fill: gpui::Hsla = rgb(0x16a34a).into();
    let no_phone_fill: gpui::Hsla = rgb(0xd97706).into();
    let selected_fill: gpui::Hsla = rgb(0x2563eb).into();

    // Draw unselected markers first, then hovered/selected on top so they're never occluded.
    for (idx, m) in map.matches.iter().enumerate() {
        if map.selected == Some(idx) || map.hovered == Some(idx) {
            continue;
        }
        let pt = map.project_to_screen(m.campsite.lat, m.campsite.lon, bounds);
        if !bounds.contains(&pt) {
            continue;
        }
        let color = if m.campsite.has_phone() {
            phone_fill
        } else {
            no_phone_fill
        };
        paint_marker_pin(pt, 5.5, color, window);
    }

    if let Some(idx) = map.hovered
        && map.selected != Some(idx)
        && let Some(m) = map.matches.get(idx)
    {
        let pt = map.project_to_screen(m.campsite.lat, m.campsite.lon, bounds);
        let color = if m.campsite.has_phone() {
            phone_fill
        } else {
            no_phone_fill
        };
        let mut halo = fill(
            Bounds::new(point(pt.x - px(12.), pt.y - px(12.)), size(px(24.), px(24.))),
            theme.accent.opacity(0.32),
        );
        halo.corner_radii = px(12.).into();
        window.paint_quad(halo);
        paint_marker_pin(pt, 7.0, color, window);
    }

    if let Some(idx) = map.selected
        && let Some(m) = map.matches.get(idx)
    {
        let pt = map.project_to_screen(m.campsite.lat, m.campsite.lon, bounds);
        let mut ring = fill(
            Bounds::new(point(pt.x - px(15.), pt.y - px(15.)), size(px(30.), px(30.))),
            selected_fill.opacity(0.35),
        );
        ring.corner_radii = px(15.).into();
        window.paint_quad(ring);
        paint_marker_pin(pt, 8.0, selected_fill, window);
    }
}

fn paint_marker_pin(
    center: Point<Pixels>,
    radius: f32,
    inner: gpui::Hsla,
    window: &mut Window,
) {
    // Dark outer shadow ring -> crisp white ring -> saturated inner dot.
    // Note: paint_quad expects corner_radii <= half the quad size.
    let shadow_r = radius + 3.0;
    let mut shadow = fill(
        Bounds::new(
            point(center.x - px(shadow_r), center.y - px(shadow_r)),
            size(px(shadow_r * 2.), px(shadow_r * 2.)),
        ),
        gpui::Hsla::from(rgb(0x09090b)).opacity(0.78),
    );
    shadow.corner_radii = px(shadow_r).into();
    window.paint_quad(shadow);

    let white_r = radius + 1.8;
    let mut outer = fill(
        Bounds::new(
            point(center.x - px(white_r), center.y - px(white_r)),
            size(px(white_r * 2.), px(white_r * 2.)),
        ),
        rgb(0xffffff),
    );
    outer.corner_radii = px(white_r).into();
    window.paint_quad(outer);

    let mut dot = fill(
        Bounds::new(
            point(center.x - px(radius), center.y - px(radius)),
            size(px(radius * 2.), px(radius * 2.)),
        ),
        inner,
    );
    dot.corner_radii = px(radius).into();
    window.paint_quad(dot);
}

fn load_or_fetch_tile(key: TileKey, cache_dir: &Path) -> Result<Arc<RenderImage>, String> {
    let tile_dir = cache_dir.join(key.z.to_string()).join(key.x.to_string());
    let tile_name = format!("{}.png", key.y);
    let tile_path = tile_dir.join(&tile_name);

    let png_bytes = if let Ok(bytes) = fs::read(&tile_path) {
        bytes
    } else {
        let url = format!("https://tile.openstreetmap.org/{}/{}/{}.png", key.z, key.x, key.y);
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent(USER_AGENT)
            .build()
            .new_agent();
        let mut resp = agent
            .get(&url)
            .call()
            .map_err(|err| format!("tile fetch failed: {err}"))?;
        let bytes = resp
            .body_mut()
            .read_to_vec()
            .map_err(|err| format!("tile body failed: {err}"))?;
        let _ = write_atomically(&tile_dir, &tile_name, &bytes);
        bytes
    };

    let mut rgba: RgbaImage = image::load_from_memory(&png_bytes)
        .map_err(|err| format!("tile decode failed: {err}"))?
        .into_rgba8();
    // GPUI RenderImage expects BGRA pixel layout.
    for px_bytes in rgba.as_chunks_mut::<4>().0 {
        px_bytes.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![Frame::new(rgba)])))
}

fn lat_lon_to_norm(lat: f64, lon: f64) -> (f64, f64) {
    let lat_rad = lat.clamp(-85.0511, 85.0511).to_radians();
    let x = (lon + 180.0) / 360.0;
    let y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) / 2.0;
    (x, y)
}

fn norm_to_lat_lon(x: f64, y: f64) -> (f64, f64) {
    let lon = x * 360.0 - 180.0;
    let n = PI * (1.0 - 2.0 * y);
    let lat = n.sinh().atan().to_degrees();
    (lat, lon)
}

fn wrap_lon(mut lon: f64) -> f64 {
    while lon > 180.0 {
        lon -= 360.0;
    }
    while lon < -180.0 {
        lon += 360.0;
    }
    lon
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_mercator_roundtrips() {
        for (lat, lon) in [(47.5179, 1.2481), (48.8566, 2.3522), (43.2965, 5.3698)] {
            let (x, y) = lat_lon_to_norm(lat, lon);
            let (lat2, lon2) = norm_to_lat_lon(x, y);
            assert!((lat - lat2).abs() < 1e-6);
            assert!((lon - lon2).abs() < 1e-6);
        }
    }
}
