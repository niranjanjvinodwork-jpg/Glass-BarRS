#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod platform;

use chrono::Local;
use config::{
    default_quick_tiles, load_config, save_config, AppConfig, PinnedApp, QuickTile, TileAction,
};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, ColorImage, CornerRadius, FontId, Id, Layout, Rect,
    RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId,
};
use platform::{BatteryInfo, RunningWindow, ScreenMetrics};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// --- macOS-inspired Ambient Translucent Mica Palette ---
const SHELL_RGB: [u8; 3] = [20, 25, 38];
const CARD_RGB: [u8; 3] = [34, 42, 60];
const CARD_HOVER_RGB: [u8; 3] = [44, 54, 76];
const OUTER_SEAM: Color32 = Color32::from_rgba_premultiplied(44, 44, 44, 44);
const INNER_SEAM: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
const ACCENT_BLUE: Color32 = Color32::from_rgb(10, 132, 255); // macOS systemBlue
const TEXT_PRIMARY: Color32 = Color32::from_rgb(245, 247, 255);
const TEXT_MUTED: Color32 = Color32::from_rgb(168, 180, 204);
const OK_GREEN: Color32 = Color32::from_rgb(48, 209, 88);
const DANGER_RED: Color32 = Color32::from_rgb(255, 69, 58);

const TILE_COLORS: [(&str, [u8; 3]); 6] = [
    ("Blue", [10, 132, 255]),
    ("Amber", [255, 159, 10]),
    ("Green", [48, 209, 88]),
    ("Indigo", [94, 92, 230]),
    ("Red", [255, 69, 58]),
    ("Slate", [110, 126, 156]),
];

// --- Easy-to-tune Dock Hover Wave Constants ---
const DOCK_WAVE_RADIUS: f32 = 108.0;
const DOCK_MAX_EXTRA_SCALE: f32 = 0.42;
const DOCK_LERP_FACTOR: f32 = 0.28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    QuickTiles,
    Safety,
    PinnedApps,
}

#[derive(Clone)]
struct SyncSnapshot {
    brightness: Option<u8>,
    volume: Option<u8>,
    muted: Option<bool>,
}

#[derive(Clone)]
struct SharedState {
    cfg: AppConfig,
    running: Vec<RunningWindow>,
    active: Option<RunningWindow>,
    battery: BatteryInfo,
    screen: ScreenMetrics,
    autostart: bool,
    keep_awake: bool,
    dark_mode: bool,
    muted: bool,
    dnd_on: bool,
    night_light_on: bool,
    wifi_on: bool,
    bluetooth_on: bool,
    airplane_on: bool,
    brightness: u8,
    volume: u8,
    user_dragging_brightness: bool,
    user_dragging_volume: bool,
    open_settings_requested: bool,
    quit_requested: bool,
    dock_ctx_idx: Option<usize>,
    last_dock_hover_x: Option<f32>,
    dock_scales: Vec<f32>,
    last_dock_geom: [f32; 4],
    fg_fullscreen: bool,
    pending_sync: Option<SyncSnapshot>,
}

struct GlassBarApp {
    shared: Arc<Mutex<SharedState>>,
    icon_cache: Arc<Mutex<HashMap<String, Option<TextureHandle>>>>,
    control_open: bool,
    cc_edit_mode: bool,
    settings_open: bool,
    settings_tab: SettingsTab,
    new_app_name: String,
    new_app_path: String,
    new_tile_label: String,
    new_tile_glyph: String,
    new_tile_cmd: String,
    new_tile_color_idx: usize,
    last_poll: Instant,
    last_hw_sync: Instant,
    sync_in_flight: Arc<std::sync::atomic::AtomicBool>,
    last_brightness_push: Instant,
    pending_brightness: Option<u8>,
    last_volume_push: Instant,
    pending_volume: Option<u8>,
    last_top_size: Vec2,
    top_hwnd: isize,
    dock_hwnd: isize,
    last_opacity_applied: f32,
}

impl GlassBarApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let cfg = load_config();
        let screen = platform::screen_metrics();
        let battery = platform::battery_info();
        let autostart = platform::is_autostart_enabled();
        let dark_mode = platform::is_dark_mode();

        if cfg.hide_taskbar {
            platform::set_taskbar_hidden(true);
        }

        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = Color32::TRANSPARENT;
        style.visuals.window_fill = Color32::TRANSPARENT;
        style.spacing.item_spacing = vec2(6.0, 6.0);
        cc.egui_ctx.set_style(style);

        let shared = Arc::new(Mutex::new(SharedState {
            cfg,
            running: platform::list_running_windows(),
            active: platform::get_active_window(),
            battery,
            screen,
            autostart,
            keep_awake: false,
            dark_mode,
            muted: false,
            dnd_on: false,
            night_light_on: false,
            wifi_on: true,
            bluetooth_on: true,
            airplane_on: false,
            brightness: 75,
            volume: 65,
            user_dragging_brightness: false,
            user_dragging_volume: false,
            open_settings_requested: false,
            quit_requested: false,
            dock_ctx_idx: None,
            last_dock_hover_x: None,
            dock_scales: Vec::new(),
            last_dock_geom: [0.0; 4],
            fg_fullscreen: false,
            pending_sync: None,
        }));

        Self {
            shared,
            icon_cache: Arc::new(Mutex::new(HashMap::new())),
            control_open: false,
            cc_edit_mode: false,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            new_app_name: String::new(),
            new_app_path: String::new(),
            new_tile_label: String::new(),
            new_tile_glyph: String::new(),
            new_tile_cmd: String::new(),
            new_tile_color_idx: 0,
            last_poll: Instant::now() - Duration::from_secs(2),
            last_hw_sync: Instant::now() - Duration::from_secs(10),
            sync_in_flight: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            last_brightness_push: Instant::now(),
            pending_brightness: None,
            last_volume_push: Instant::now(),
            pending_volume: None,
            last_top_size: vec2(0.0, 0.0),
            top_hwnd: 0,
            dock_hwnd: 0,
            last_opacity_applied: -1.0,
        }
    }

    fn trigger_hw_sync(&mut self) {
        if self
            .sync_in_flight
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let flag = Arc::clone(&self.sync_in_flight);
        std::thread::spawn(move || {
            let bright = platform::read_brightness_percent();
            let vol_mute = platform::read_volume_and_mute();
            if let Ok(mut s) = shared.lock() {
                s.pending_sync = Some(SyncSnapshot {
                    brightness: bright,
                    volume: vol_mute.map(|(v, _)| v),
                    muted: vol_mute.map(|(_, m)| m),
                });
            }
            flag.store(false, std::sync::atomic::Ordering::SeqCst);
        });
        self.last_hw_sync = Instant::now();
    }

    fn shell_color(cfg: &AppConfig) -> Color32 {
        let alpha = if cfg.mica_enabled {
            (cfg.opacity.clamp(0.48, 1.0) * 238.0).round() as u8
        } else {
            255
        };
        Color32::from_rgba_unmultiplied(SHELL_RGB[0], SHELL_RGB[1], SHELL_RGB[2], alpha)
    }

    fn card_color(hovered: bool) -> Color32 {
        let base = if hovered { CARD_HOVER_RGB } else { CARD_RGB };
        Color32::from_rgba_unmultiplied(base[0], base[1], base[2], 196)
    }

    fn sync_top_geometry(
        &mut self,
        ctx: &egui::Context,
        screen: ScreenMetrics,
        cfg: &AppConfig,
    ) {
        let fg_full = self.shared.lock().map(|s| s.fg_fullscreen).unwrap_or(false);
        let bar_w = (screen.width - 20.0).max(320.0);
        let enabled_tiles = cfg.quick_tiles.iter().filter(|t| t.enabled).count();
        let cols = cfg.tile_columns.clamp(2, 4);
        let tile_rows = (enabled_tiles + cols - 1) / cols;

        let bar_h = if fg_full && !self.control_open {
            4.0
        } else if !self.control_open {
            34.0
        } else if self.cc_edit_mode {
            640.0_f32.min((screen.height - 64.0).max(460.0))
        } else {
            let mut h = 224.0; // top bar + style selector + panel margins + Hide Taskbar + footer + safety pad
            if cfg.show_connectivity_card {
                h += 140.0;
            } else {
                h += 66.0;
            }
            if tile_rows > 0 {
                h += tile_rows as f32 * 68.0 + 14.0;
            }
            if cfg.show_display_slider {
                h += 76.0;
            }
            if cfg.show_sound_slider {
                h += 76.0;
            }
            h.clamp(340.0, (screen.height - 48.0).max(500.0))
        };

        let desired = vec2(bar_w, bar_h);
        if (desired - self.last_top_size).length() > 1.0 {
            let y = if cfg.bar_at_top {
                6.0
            } else {
                (screen.height - bar_h - 6.0).max(6.0)
            };
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(10.0, y)));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(desired));
            self.last_top_size = desired;
        }
    }
}

impl Drop for GlassBarApp {
    fn drop(&mut self) {
        platform::set_keep_awake(false);
        platform::restore_taskbar();
    }
}

impl eframe::App for GlassBarApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        if now.duration_since(self.last_poll) >= Duration::from_millis(850) {
            if let Ok(mut s) = self.shared.lock() {
                s.active = platform::get_active_window();
                s.fg_fullscreen = platform::is_foreground_fullscreen();
                s.running = platform::list_running_windows();
                s.battery = platform::battery_info();
                if let Some(snap) = s.pending_sync.take() {
                    if !s.user_dragging_brightness {
                        if let Some(b) = snap.brightness {
                            s.brightness = b;
                        }
                    }
                    if !s.user_dragging_volume {
                        if let Some(v) = snap.volume {
                            s.volume = v;
                        }
                        if let Some(m) = snap.muted {
                            s.muted = m;
                        }
                    }
                }
                if s.open_settings_requested {
                    s.open_settings_requested = false;
                    self.settings_open = true;
                }
                if s.quit_requested {
                    platform::restore_taskbar();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
            }
            self.last_poll = now;
        }

        // Real-time Display & Sound sync while Control Center is open (zero idle overhead when closed)
        if self.control_open && now.duration_since(self.last_hw_sync) >= Duration::from_millis(1800) {
            self.trigger_hw_sync();
        }

        // Debounced writes to Windows brightness & CoreAudio master volume
        if let Some(target) = self.pending_brightness {
            if now.duration_since(self.last_brightness_push) >= Duration::from_millis(140) {
                platform::set_brightness_percent(target);
                self.pending_brightness = None;
                self.last_brightness_push = now;
            }
        }
        if let Some(target) = self.pending_volume {
            if now.duration_since(self.last_volume_push) >= Duration::from_millis(160) {
                platform::set_volume_percent(target);
                self.pending_volume = None;
                self.last_volume_push = now;
            }
        }

        let (cfg_snapshot, screen, active_win, battery) = {
            let s = self.shared.lock().unwrap();
            (s.cfg.clone(), s.screen, s.active.clone(), s.battery)
        };
        let logical_screen = if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
            ScreenMetrics {
                width: ms.x.max(640.0),
                height: ms.y.max(480.0),
            }
        } else {
            let ppp = ctx.pixels_per_point().max(1.0);
            ScreenMetrics {
                width: (screen.width / ppp).max(640.0),
                height: (screen.height / ppp).max(480.0),
            }
        };
        if let Ok(mut s) = self.shared.lock() {
            s.screen = logical_screen;
        }
        let screen = logical_screen;

        if self.top_hwnd == 0 {
            self.top_hwnd = platform::find_window_by_title("GlassBarRS TopBar");
        }
        if self.dock_hwnd == 0 {
            self.dock_hwnd = platform::find_window_by_title("GlassBarRS Dock");
        }
        let target_alpha = if cfg_snapshot.mica_enabled {
            cfg_snapshot.opacity.clamp(0.48, 1.0)
        } else {
            1.0
        };
        if (target_alpha - self.last_opacity_applied).abs() > 0.01 {
            platform::apply_window_opacity(self.top_hwnd, target_alpha);
            platform::apply_window_opacity(self.dock_hwnd, target_alpha);
            self.last_opacity_applied = target_alpha;
        }

        self.sync_top_geometry(ctx, screen, &cfg_snapshot);

        // --- macOS-STYLE TOP MENU BAR + VERTICAL CONTROL CENTER ---
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let shell_col = Self::shell_color(&cfg_snapshot);
                let radius = CornerRadius::same(cfg_snapshot.corner_radius.min(14.0) as u8);

                let hide_strip = self
                    .shared
                    .lock()
                    .map(|s| s.fg_fullscreen)
                    .unwrap_or(false)
                    && !self.control_open;

                if hide_strip {
                    if ctx.input(|i| i.pointer.hover_pos()).is_some() {
                        if let Ok(mut s) = self.shared.lock() {
                            s.fg_fullscreen = false;
                        }
                    }
                } else {
                    let top_frame = egui::Frame::NONE
                        .fill(shell_col)
                        .corner_radius(radius)
                        .stroke(Stroke::new(1.0, OUTER_SEAM))
                        .inner_margin(egui::Margin::symmetric(14, 4));

                    top_frame.show(ui, |ui| {
                        ui.set_min_height(24.0);
                        ui.horizontal(|ui| {
                            // Minimal macOS-like geometric diamond logo
                            let (dot_rect, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            let c = dot_rect.center();
                            let diamond = vec![
                                pos2(c.x, c.y - 6.0),
                                pos2(c.x + 6.0, c.y),
                                pos2(c.x, c.y + 6.0),
                                pos2(c.x - 6.0, c.y),
                            ];
                            ui.painter().add(egui::Shape::convex_polygon(
                                diamond,
                                TEXT_PRIMARY,
                                Stroke::NONE,
                            ));

                            ui.add_space(6.0);
                            let active_label = active_win
                                .as_ref()
                                .map(|w| w.app_name.clone())
                                .unwrap_or_else(|| "Finder".into());
                            ui.label(
                                RichText::new(active_label)
                                    .size(12.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );

                            ui.add_space(8.0);
                            if let Some(ref w) = active_win {
                                if subtle_bar_btn(ui, "Minimize") {
                                    platform::minimize_window(w.hwnd);
                                }
                                if subtle_bar_btn(ui, "Zoom") {
                                    platform::toggle_maximize_window(w.hwnd);
                                }
                                if subtle_bar_btn(ui, "Quit") {
                                    platform::close_window(w.hwnd);
                                }
                            }

                            // Right side: macOS vector status icons + battery pill + clock
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let clock_raw =
                                    Local::now().format("%a %d %b  %I:%M %p").to_string();
                                let clock_str = clock_raw.replace("  0", "  ");
                                let clock_bg = if self.control_open {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 38)
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let clock_btn = egui::Button::new(
                                    RichText::new(clock_str).size(12.0).color(TEXT_PRIMARY),
                                )
                                .fill(clock_bg)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8));
                                if ui.add(clock_btn).clicked() {
                                    self.control_open = !self.control_open;
                                    if self.control_open {
                                        self.trigger_hw_sync();
                                    } else {
                                        self.cc_edit_mode = false;
                                    }
                                }

                                // Control Center toggle icon (two mini macOS sliders)
                                let (cc_r, cc_resp) =
                                    ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
                                draw_control_center_glyph(ui.painter(), cc_r.center(), TEXT_PRIMARY);
                                if cc_resp.clicked() {
                                    self.control_open = !self.control_open;
                                    if self.control_open {
                                        self.trigger_hw_sync();
                                    } else {
                                        self.cc_edit_mode = false;
                                    }
                                }

                                // macOS battery capsule with dynamic fill
                                if battery.present {
                                    ui.add_space(2.0);
                                    let (br, _) =
                                        ui.allocate_exact_size(vec2(24.0, 12.0), Sense::hover());
                                    draw_battery_glyph(ui.painter(), br, battery.percent, battery.charging);
                                    ui.label(
                                        RichText::new(format!("{}%", battery.percent))
                                            .size(11.5)
                                            .color(TEXT_PRIMARY),
                                    );
                                }

                                // Aya-style top-bar status icons (dim when off/muted)
                                let (vol_on, bt_on, wifi_on) = self
                                    .shared
                                    .lock()
                                    .map(|s| (!s.muted && s.volume > 0, s.bluetooth_on, s.wifi_on))
                                    .unwrap_or((true, true, true));

                                let (vr, vresp) =
                                    ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                                draw_vector_icon(
                                    ui.painter(),
                                    if vol_on { "sound" } else { "mute" },
                                    vr.center(),
                                    13.0,
                                    if vol_on { TEXT_PRIMARY } else { TEXT_MUTED },
                                );
                                if vresp.clicked() {
                                    self.control_open = !self.control_open;
                                    if self.control_open {
                                        self.trigger_hw_sync();
                                    }
                                }

                                let (btr, btresp) =
                                    ui.allocate_exact_size(vec2(16.0, 18.0), Sense::click());
                                draw_vector_icon(
                                    ui.painter(),
                                    "bluetooth",
                                    btr.center(),
                                    12.0,
                                    if bt_on { TEXT_PRIMARY } else { TEXT_MUTED },
                                );
                                if btresp.clicked() {
                                    self.control_open = !self.control_open;
                                    if self.control_open {
                                        self.trigger_hw_sync();
                                    }
                                }

                                let (wr, wresp) =
                                    ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                                draw_vector_icon(
                                    ui.painter(),
                                    "wifi",
                                    wr.center(),
                                    13.0,
                                    if wifi_on { TEXT_PRIMARY } else { TEXT_MUTED },
                                );
                                if wresp.clicked() {
                                    self.control_open = !self.control_open;
                                    if self.control_open {
                                        self.trigger_hw_sync();
                                    }
                                }

                                // Flow launcher pill
                                let flow_btn = egui::Button::new(
                                    RichText::new("Flow").size(11.5).color(TEXT_PRIMARY),
                                )
                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 24))
                                .stroke(Stroke::new(1.0, INNER_SEAM))
                                .corner_radius(CornerRadius::same(7));
                                if ui.add(flow_btn).clicked() {
                                    platform::launch_target("flowrs.exe");
                                }
                            });
                        });
                    });
                }

                // Right-anchored vertical macOS Control Center (full height, never collapses or scrolls off)
                if self.control_open {
                    let cc_w = 344.0;
                    let cc_x = (screen.width - 20.0 - cc_w - 30.0).max(8.0);
                    egui::Area::new(Id::new("glassbar_cc_area"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(pos2(cc_x, 42.0))
                        .show(ctx, |ui| {
                            let panel_frame = egui::Frame::NONE
                                .fill(shell_col)
                                .corner_radius(CornerRadius::same(22))
                                .stroke(Stroke::new(1.0, OUTER_SEAM))
                                .inner_margin(egui::Margin::same(14));

                            panel_frame.show(ui, |ui| {
                                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                    ui.set_width(cc_w);
                                    self.draw_control_center(ui, ctx);
                                });
                            });
                        });
                }
            });

        // --- BOTTOM FLOATING macOS GLASS DOCK WITH REAL WINDOWS 11 ICONS ---
        let dock_shared = Arc::clone(&self.shared);
        let dock_icons = Arc::clone(&self.icon_cache);
        let dock_id = ViewportId::from_hash_of("glassbar_dock_viewport");
        let (dock_w, dock_h, dock_x, dock_y) = {
            let s = self.shared.lock().unwrap();
            let count = s.cfg.pinned_apps.len() + 2;
            let slot = s.cfg.dock_icon_size + 14.0;
            let max_w = (s.screen.width - 16.0).max(320.0);
            let w = (count as f32 * slot + 148.0).clamp(320.0, max_w);
            let h = (s.cfg.dock_icon_size * (1.0 + DOCK_MAX_EXTRA_SCALE) + 52.0).max(114.0);
            let x = ((s.screen.width - w) * 0.5).max(8.0);
            let y = if s.cfg.bar_at_top {
                (s.screen.height - h - 10.0).clamp(60.0, (s.screen.height - h - 4.0).max(60.0))
            } else {
                48.0
            };
            (w, h, x, y)
        };

        let dock_builder = ViewportBuilder::default()
            .with_title("GlassBarRS Dock")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_taskbar(false)
            .with_position(pos2(dock_x, dock_y))
            .with_inner_size(vec2(dock_w, dock_h));

        ctx.show_viewport_deferred(dock_id, dock_builder, move |dctx, _class| {
            let geom = [dock_x, dock_y, dock_w, dock_h];
            let changed = {
                let mut s = dock_shared.lock().unwrap();
                let diff = (0..4).any(|k| (s.last_dock_geom[k] - geom[k]).abs() > 0.5);
                if diff {
                    s.last_dock_geom = geom;
                }
                diff
            };
            if changed {
                dctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(dock_x, dock_y)));
                dctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(dock_w, dock_h)));
            }
            draw_dock_viewport(dctx, &dock_shared, &dock_icons);
        });

        // --- SETTINGS WINDOW ---
        if self.settings_open {
            let mut open = self.settings_open;
            let settings_shared = Arc::clone(&self.shared);
            let settings_id = ViewportId::from_hash_of("glassbar_settings_viewport");
            let settings_builder = ViewportBuilder::default()
                .with_title("GlassBarRS v0.3 — Settings")
                .with_inner_size(vec2(700.0, 500.0))
                .with_resizable(false)
                .with_transparent(true)
                .with_decorations(true);

            let mut tab = self.settings_tab;
            let mut new_name = self.new_app_name.clone();
            let mut new_path = self.new_app_path.clone();
            let mut nt_label = self.new_tile_label.clone();
            let mut nt_glyph = self.new_tile_glyph.clone();
            let mut nt_cmd = self.new_tile_cmd.clone();
            let mut nt_color = self.new_tile_color_idx;

            ctx.show_viewport_immediate(settings_id, settings_builder, |sctx, _class| {
                if sctx.input(|i| i.viewport().close_requested()) {
                    open = false;
                }
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::NONE
                            .fill(Color32::from_rgb(20, 25, 38))
                            .inner_margin(egui::Margin::same(16)),
                    )
                    .show(sctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(154.0);
                                if settings_nav_btn(ui, "Appearance", tab == SettingsTab::Appearance) {
                                    tab = SettingsTab::Appearance;
                                }
                                if settings_nav_btn(ui, "Quick Tiles", tab == SettingsTab::QuickTiles) {
                                    tab = SettingsTab::QuickTiles;
                                }
                                if settings_nav_btn(ui, "Taskbar & Safety", tab == SettingsTab::Safety) {
                                    tab = SettingsTab::Safety;
                                }
                                if settings_nav_btn(ui, "Pinned Apps", tab == SettingsTab::PinnedApps) {
                                    tab = SettingsTab::PinnedApps;
                                }
                            });

                            ui.separator();

                            ui.vertical(|ui| {
                                let mut s = settings_shared.lock().unwrap();
                                match tab {
                                    SettingsTab::Appearance => {
                                        ui.label(
                                            RichText::new("Appearance")
                                                .size(18.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(6.0);
                                        ui.checkbox(&mut s.cfg.mica_enabled, "Mica Translucency");
                                        ui.add(
                                            egui::Slider::new(&mut s.cfg.opacity, 0.55..=1.0)
                                                .text("Opacity"),
                                        );
                                        ui.add(
                                            egui::Slider::new(&mut s.cfg.corner_radius, 8.0..=24.0)
                                                .text("Corner Radius (px)"),
                                        );
                                        ui.add(
                                            egui::Slider::new(&mut s.cfg.dock_icon_size, 36.0..=64.0)
                                                .text("Dock Icon Size (px)"),
                                        );
                                        ui.checkbox(&mut s.cfg.hover_wave, "Hover Magnification Wave");
                                        ui.checkbox(&mut s.cfg.show_keycaps, "Show 1–9 Keycap Badges");
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("Menu Bar Position:").color(TEXT_MUTED),
                                            );
                                            if ui
                                                .selectable_label(s.cfg.bar_at_top, "Top")
                                                .clicked()
                                            {
                                                s.cfg.bar_at_top = true;
                                            }
                                            if ui
                                                .selectable_label(!s.cfg.bar_at_top, "Bottom")
                                                .clicked()
                                            {
                                                s.cfg.bar_at_top = false;
                                            }
                                        });
                                    }
                                    SettingsTab::QuickTiles => {
                                        ui.label(
                                            RichText::new("Quick Tiles Customization")
                                                .size(18.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        draw_quick_tiles_editor(
                                            ui,
                                            &mut s.cfg,
                                            &mut nt_label,
                                            &mut nt_glyph,
                                            &mut nt_cmd,
                                            &mut nt_color,
                                            260.0,
                                        );
                                    }
                                    SettingsTab::Safety => {
                                        ui.label(
                                            RichText::new("Taskbar & Safety")
                                                .size(18.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(6.0);
                                        if ui
                                            .checkbox(
                                                &mut s.cfg.hide_taskbar,
                                                "Hide Windows Taskbar",
                                            )
                                            .changed()
                                        {
                                            platform::set_taskbar_hidden(s.cfg.hide_taskbar);
                                        }
                                        if ui
                                            .checkbox(&mut s.autostart, "Start with Windows")
                                            .changed()
                                        {
                                            platform::set_autostart(s.autostart);
                                        }
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(
                                                "Safe Taskbar Restore is always active: quitting, crashing, or toggling off immediately restores your default Windows taskbar without modifying system files.",
                                            )
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(12.0);
                                        if ui.button("Restore Taskbar Now").clicked() {
                                            s.cfg.hide_taskbar = false;
                                            platform::restore_taskbar();
                                        }
                                    }
                                    SettingsTab::PinnedApps => {
                                        ui.label(
                                            RichText::new("Pinned Dock Apps")
                                                .size(18.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        let mut move_up: Option<usize> = None;
                                        let mut remove_idx: Option<usize> = None;
                                        egui::ScrollArea::vertical()
                                            .max_height(260.0)
                                            .show(ui, |ui| {
                                                for (idx, app) in
                                                    s.cfg.pinned_apps.iter().enumerate()
                                                {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(&app.name)
                                                                .color(TEXT_PRIMARY),
                                                        );
                                                        ui.label(
                                                            RichText::new(&app.path)
                                                                .size(11.0)
                                                                .color(TEXT_MUTED),
                                                        );
                                                        if idx > 0 && ui.small_button("↑").clicked()
                                                        {
                                                            move_up = Some(idx);
                                                        }
                                                        if ui.small_button("Remove").clicked() {
                                                            remove_idx = Some(idx);
                                                        }
                                                    });
                                                }
                                            });
                                        if let Some(i) = move_up {
                                            s.cfg.pinned_apps.swap(i, i - 1);
                                        }
                                        if let Some(i) = remove_idx {
                                            s.cfg.pinned_apps.remove(i);
                                        }
                                        ui.separator();
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut new_name)
                                                    .desired_width(110.0)
                                                    .hint_text("App name"),
                                            );
                                            ui.add(
                                                egui::TextEdit::singleline(&mut new_path)
                                                    .desired_width(180.0)
                                                    .hint_text("exe or full path"),
                                            );
                                            if ui.button("+ Add").clicked()
                                                && !new_name.trim().is_empty()
                                                && !new_path.trim().is_empty()
                                            {
                                                let glyph = new_name
                                                    .trim()
                                                    .chars()
                                                    .next()
                                                    .unwrap_or('A')
                                                    .to_uppercase()
                                                    .to_string();
                                                s.cfg.pinned_apps.push(PinnedApp {
                                                    name: new_name.trim().to_string(),
                                                    path: new_path.trim().to_string(),
                                                    glyph,
                                                    color: [10, 132, 255],
                                                });
                                                new_name.clear();
                                                new_path.clear();
                                            }
                                        });
                                    }
                                }

                                ui.add_space(12.0);
                                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(
                                                "GlassBarRS v0.3 · macOS Style · Pure Rust",
                                            )
                                            .size(11.0)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            let save_btn = egui::Button::new(
                                                RichText::new("Save").color(TEXT_PRIMARY),
                                            )
                                            .fill(ACCENT_BLUE)
                                            .corner_radius(CornerRadius::same(8));
                                            if ui.add(save_btn).clicked() {
                                                save_config(&s.cfg);
                                            }
                                        });
                                    });
                                });
                            });
                        });
                    });
            });

            self.settings_open = open;
            self.settings_tab = tab;
            self.new_app_name = new_name;
            self.new_app_path = new_path;
            self.new_tile_label = nt_label;
            self.new_tile_glyph = nt_glyph;
            self.new_tile_cmd = nt_cmd;
            self.new_tile_color_idx = nt_color;
        }

        if self.pending_brightness.is_some()
            || self.pending_volume.is_some()
            || self.control_open
            || self.settings_open
        {
            ctx.request_repaint_after(Duration::from_millis(80));
        } else {
            ctx.request_repaint_after(Duration::from_millis(900));
        }
    }
}

impl GlassBarApp {
    fn draw_control_center(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut s = self.shared.lock().unwrap();

        if self.cc_edit_mode {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Edit Quick Tiles")
                        .size(14.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let done_btn = egui::Button::new(
                        RichText::new("Done").size(12.0).color(TEXT_PRIMARY),
                    )
                    .fill(ACCENT_BLUE)
                    .corner_radius(CornerRadius::same(8));
                    if ui.add(done_btn).clicked() {
                        save_config(&s.cfg);
                        self.cc_edit_mode = false;
                    }
                });
            });
            ui.add_space(6.0);
            draw_quick_tiles_editor(
                ui,
                &mut s.cfg,
                &mut self.new_tile_label,
                &mut self.new_tile_glyph,
                &mut self.new_tile_cmd,
                &mut self.new_tile_color_idx,
                310.0,
            );
            return;
        }

        // Aya Notch-style Glass Preset Bar (Liquid Glass / Dark Glass / Flat)
        ui.horizontal(|ui| {
            let presets: [(&str, bool, f32); 3] = [
                ("Liquid", true, 0.72),
                ("Dark", true, 0.88),
                ("Flat", false, 1.00),
            ];
            for (lbl, mica, op) in presets {
                let active = s.cfg.mica_enabled == mica && (s.cfg.opacity - op).abs() < 0.08;
                let btn = egui::Button::new(
                    RichText::new(lbl)
                        .size(11.0)
                        .strong()
                        .color(if active { TEXT_PRIMARY } else { TEXT_MUTED }),
                )
                .fill(if active {
                    ACCENT_BLUE
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 20)
                })
                .stroke(Stroke::new(1.0, INNER_SEAM))
                .corner_radius(CornerRadius::same(10));
                if ui.add_sized([108.0, 24.0], btn).clicked() {
                    s.cfg.mica_enabled = mica;
                    s.cfg.opacity = op;
                    save_config(&s.cfg);
                }
            }
        });
        ui.add_space(6.0);

        // Top 2-column Bento grid (Connectivity card | DND + Dark Mode summary)
        if s.cfg.show_connectivity_card {
            ui.columns(2, |cols| {
                let conn_frame = egui::Frame::NONE
                    .fill(Self::card_color(false))
                    .corner_radius(CornerRadius::same(16))
                    .stroke(Stroke::new(1.0, INNER_SEAM))
                    .inner_margin(egui::Margin::same(10));
                conn_frame.show(&mut cols[0], |ui| {
                    ui.set_min_height(108.0);
                    if conn_row(
                        ui,
                        "wifi",
                        "Wi-Fi",
                        if s.wifi_on { "Connected" } else { "Off" },
                        s.wifi_on,
                    ) {
                        s.wifi_on = !s.wifi_on;
                        platform::launch_target("ms-settings:network-wifi");
                    }
                    ui.add_space(5.0);
                    if conn_row(
                        ui,
                        "bluetooth",
                        "Bluetooth",
                        if s.bluetooth_on { "On" } else { "Off" },
                        s.bluetooth_on,
                    ) {
                        s.bluetooth_on = !s.bluetooth_on;
                        platform::launch_target("ms-settings:bluetooth");
                    }
                    ui.add_space(5.0);
                    if conn_row(
                        ui,
                        "airplane",
                        "Airplane",
                        if s.airplane_on { "On" } else { "Off" },
                        s.airplane_on,
                    ) {
                        s.airplane_on = !s.airplane_on;
                        platform::launch_target("ms-settings:network-airplanemode");
                    }
                });

                cols[1].vertical(|ui| {
                    draw_dnd_card(ui, &mut s.dnd_on);
                    ui.add_space(6.0);
                    let theme_frame = egui::Frame::NONE
                        .fill(Self::card_color(s.dark_mode))
                        .corner_radius(CornerRadius::same(16))
                        .stroke(Stroke::new(1.0, INNER_SEAM))
                        .inner_margin(egui::Margin::same(10));
                    let resp = theme_frame.show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                            ui.painter().circle_filled(
                                r.center(),
                                12.5,
                                if s.dark_mode {
                                    Color32::from_rgb(94, 92, 230)
                                } else {
                                    Color32::from_rgb(70, 82, 108)
                                },
                            );
                            draw_vector_icon(ui.painter(), "dark", r.center(), 13.0, TEXT_PRIMARY);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(if s.dark_mode {
                                        "Dark Mode"
                                    } else {
                                        "Light Mode"
                                    })
                                    .size(12.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new("Tap to toggle")
                                        .size(10.0)
                                        .color(TEXT_MUTED),
                                );
                            });
                        });
                    });
                    if resp.response.interact(Sense::click()).clicked() {
                        s.dark_mode = !s.dark_mode;
                        platform::set_dark_mode(s.dark_mode);
                    }
                });
            });
            ui.add_space(8.0);
        } else {
            draw_dnd_card(ui, &mut s.dnd_on);
            ui.add_space(8.0);
        }

        // Editable Quick Tiles Grid with crisp macOS vector icons
        let enabled_indices: Vec<usize> = s
            .cfg
            .quick_tiles
            .iter()
            .enumerate()
            .filter_map(|(i, t)| if t.enabled { Some(i) } else { None })
            .collect();
        let cols = s.cfg.tile_columns.clamp(2, 4);
        let mut clicked_tile: Option<TileAction> = None;

        for chunk in enabled_indices.chunks(cols) {
            ui.columns(cols, |ui_cols| {
                for (col_i, &tile_idx) in chunk.iter().enumerate() {
                    let tile = &s.cfg.quick_tiles[tile_idx];
                    let active = tile_is_active(&tile.action, &s);
                    let active_col = Color32::from_rgb(tile.color[0], tile.color[1], tile.color[2]);
                    let icon_kind = icon_kind_for_tile(tile);
                    if mac_square_tile(&mut ui_cols[col_i], icon_kind, &tile.glyph, &tile.label, active, active_col) {
                        clicked_tile = Some(tile.action.clone());
                    }
                }
            });
            ui.add_space(6.0);
        }

        if let Some(action) = clicked_tile {
            execute_tile_action(action, &mut s);
        }

        // macOS-style Display Brightness Capsule Slider (real-time synced)
        if s.cfg.show_display_slider {
            let (new_val, dragging) =
                draw_mac_pill_slider(ui, "Display", "sun", s.brightness, 10, 100, false);
            s.user_dragging_brightness = dragging;
            if let Some(v) = new_val {
                s.brightness = v;
                self.pending_brightness = Some(v);
            }
            ui.add_space(6.0);
        }

        // macOS-style Sound Volume Capsule Slider (real-time synced)
        if s.cfg.show_sound_slider {
            let (new_val, dragging) =
                draw_mac_pill_slider(ui, "Sound", if s.muted { "mute" } else { "sound" }, s.volume, 0, 100, s.muted);
            s.user_dragging_volume = dragging;
            if let Some(v) = new_val {
                s.volume = v;
                s.muted = v == 0;
                self.pending_volume = Some(v);
            }
            ui.add_space(6.0);
        }

        // Full-width Hide Taskbar pill (no Games option)
        let hide_frame = egui::Frame::NONE
            .fill(Self::card_color(s.cfg.hide_taskbar))
            .corner_radius(CornerRadius::same(13))
            .stroke(Stroke::new(
                1.0,
                if s.cfg.hide_taskbar {
                    ACCENT_BLUE
                } else {
                    INNER_SEAM
                },
            ))
            .inner_margin(egui::Margin::symmetric(12, 8));
        let hide_resp = hide_frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(
                    dot.center(),
                    4.2,
                    if s.cfg.hide_taskbar {
                        ACCENT_BLUE
                    } else {
                        TEXT_MUTED
                    },
                );
                ui.label(
                    RichText::new(if s.cfg.hide_taskbar {
                        "Hide Taskbar (ON)"
                    } else {
                        "Hide Taskbar (OFF)"
                    })
                    .size(12.0)
                    .strong()
                    .color(TEXT_PRIMARY),
                );
            });
        });
        if hide_resp.response.interact(Sense::click()).clicked() {
            s.cfg.hide_taskbar = !s.cfg.hide_taskbar;
            platform::set_taskbar_hidden(s.cfg.hide_taskbar);
            save_config(&s.cfg);
        }

        ui.add_space(8.0);

        // Footer: Safe Taskbar Restore badge + Edit + Settings + Quit
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, OK_GREEN);
            ui.label(
                RichText::new("Restore Ready")
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if footer_btn(ui, "Quit") {
                    platform::restore_taskbar();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                if footer_btn(ui, "Settings") {
                    self.settings_open = true;
                    self.control_open = false;
                }
                if footer_btn(ui, "Edit") {
                    self.cc_edit_mode = true;
                }
            });
        });
    }
}

/// Thick white-filled macOS Control Center pill slider with embedded vector icon
fn draw_mac_pill_slider(
    ui: &mut egui::Ui,
    title: &str,
    icon_kind: &str,
    value: u8,
    min_v: u8,
    max_v: u8,
    muted: bool,
) -> (Option<u8>, bool) {
    let mut updated = None;
    let mut dragging = false;
    let clamped_val = value.clamp(min_v, max_v);
    let card = egui::Frame::NONE
        .fill(GlassBarApp::card_color(false))
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0, INNER_SEAM))
        .inner_margin(egui::Margin::symmetric(12, 7));

    card.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.0).strong().color(TEXT_PRIMARY));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(if muted {
                        "Muted".into()
                    } else {
                        format!("{}%", clamped_val)
                    })
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            });
        });
        ui.add_space(4.0);
        let desired = vec2(ui.available_width(), 22.0);
        let (rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
        let cr = CornerRadius::same(11);

        // Background track
        ui.painter()
            .rect_filled(rect, cr, Color32::from_rgba_unmultiplied(255, 255, 255, 34));

        let range = (max_v - min_v).max(1) as f32;
        let frac = ((clamped_val - min_v) as f32 / range).clamp(0.0, 1.0);
        let fill_w = (rect.width() * frac).max(22.0);
        let fill_rect = Rect::from_min_size(rect.min, vec2(fill_w, rect.height()));
        ui.painter().rect_filled(
            fill_rect,
            cr,
            if muted {
                Color32::from_rgba_unmultiplied(220, 226, 240, 140)
            } else {
                Color32::from_rgb(245, 247, 252)
            },
        );

        // Thumb circle outline at fill edge
        let thumb_cx = (fill_rect.right() - 12.0).clamp(rect.left() + 12.0, rect.right() - 12.0);
        ui.painter().circle_stroke(
            pos2(thumb_cx, rect.center().y),
            10.5,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 35)),
        );

        // Embedded icon on left side of track
        draw_vector_icon(
            ui.painter(),
            icon_kind,
            pos2(rect.left() + 14.0, rect.center().y),
            12.0,
            Color32::from_rgb(56, 62, 78),
        );

        if resp.clicked() || resp.dragged() {
            dragging = true;
            if let Some(pos) = resp.interact_pointer_pos() {
                let nf = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                let nv = (min_v as f32 + nf * range).round() as u8;
                if nv != value {
                    updated = Some(nv);
                }
            }
        }
    });

    (updated, dragging)
}

fn icon_kind_for_tile(tile: &QuickTile) -> &'static str {
    match tile.action {
        TileAction::KeepAwake => "awake",
        TileAction::MuteToggle => "mute",
        TileAction::DarkModeToggle => "dark",
        TileAction::LockPc => "lock",
        TileAction::HideTaskbarToggle => "taskbar",
        TileAction::Screenshot => "snip",
        TileAction::TaskManager => "pulse",
        TileAction::Calculator => "calc",
        TileAction::TouchKeyboard => "kb",
        TileAction::OpenUri(ref u) if u.contains("nightlight") => "sun",
        TileAction::OpenUri(ref u) if u.contains("hotspot") => "hotspot",
        TileAction::OpenUri(ref u) if u.contains("vpn") => "vpn",
        TileAction::OpenUri(ref u) if u.contains("power") => "power",
        _ => "custom",
    }
}

fn draw_control_center_glyph(painter: &egui::Painter, c: egui::Pos2, col: Color32) {
    let s = Stroke::new(1.3, col);
    // Top pill slider
    painter.rect_stroke(
        Rect::from_center_size(pos2(c.x, c.y - 3.5), vec2(12.0, 5.0)),
        CornerRadius::same(3),
        s,
        StrokeKind::Inside,
    );
    painter.circle_filled(pos2(c.x + 3.0, c.y - 3.5), 2.0, col);
    // Bottom pill slider
    painter.rect_stroke(
        Rect::from_center_size(pos2(c.x, c.y + 3.5), vec2(12.0, 5.0)),
        CornerRadius::same(3),
        s,
        StrokeKind::Inside,
    );
    painter.circle_filled(pos2(c.x - 3.0, c.y + 3.5), 2.0, col);
}

fn draw_battery_glyph(painter: &egui::Painter, rect: Rect, percent: u8, charging: bool) {
    let body = Rect::from_min_max(rect.min, pos2(rect.right() - 2.5, rect.bottom()));
    painter.rect_stroke(
        body,
        CornerRadius::same(3),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(245, 247, 255, 190)),
        StrokeKind::Inside,
    );
    let inner = body.shrink(2.0);
    let fill_w = (inner.width() * (percent as f32 / 100.0)).clamp(2.0, inner.width());
    let fill_col = if charging {
        OK_GREEN
    } else if percent <= 20 {
        DANGER_RED
    } else {
        TEXT_PRIMARY
    };
    painter.rect_filled(
        Rect::from_min_size(inner.min, vec2(fill_w, inner.height())),
        CornerRadius::same(1),
        fill_col,
    );
    painter.rect_filled(
        Rect::from_min_size(pos2(body.right() + 0.5, body.center().y - 2.2), vec2(2.0, 4.4)),
        CornerRadius::same(1),
        Color32::from_rgba_unmultiplied(245, 247, 255, 180),
    );
}

/// Crisp Apple-style minimal vector icons drawn straight with egui Painter (no font glyphs needed)
fn draw_vector_icon(painter: &egui::Painter, kind: &str, c: egui::Pos2, sz: f32, col: Color32) {
    let r = sz * 0.5;
    let st = Stroke::new(1.5, col);
    match kind {
        "wifi" => {
            for rad in [r * 0.95, r * 0.62, r * 0.32] {
                let pts: Vec<egui::Pos2> = (0..=8)
                    .map(|k| {
                        let a = -std::f32::consts::FRAC_PI_4 * 3.0
                            + (std::f32::consts::FRAC_PI_2 * k as f32 / 8.0);
                        pos2(c.x + rad * a.cos(), c.y + r * 0.45 + rad * a.sin())
                    })
                    .collect();
                painter.add(egui::Shape::line(pts, st));
            }
            painter.circle_filled(pos2(c.x, c.y + r * 0.55), 1.4, col);
        }
        "bluetooth" => {
            let pts = vec![
                pos2(c.x - r * 0.35, c.y - r * 0.35),
                pos2(c.x + r * 0.4, c.y + r * 0.35),
                pos2(c.x, c.y + r * 0.78),
                pos2(c.x, c.y - r * 0.78),
                pos2(c.x + r * 0.4, c.y - r * 0.35),
                pos2(c.x - r * 0.35, c.y + r * 0.35),
            ];
            painter.add(egui::Shape::line(pts, st));
        }
        "airplane" => {
            painter.line_segment([pos2(c.x - r * 0.65, c.y), pos2(c.x + r * 0.65, c.y)], Stroke::new(1.8, col));
            painter.line_segment([pos2(c.x - r * 0.1, c.y - r * 0.62), pos2(c.x + r * 0.25, c.y)], st);
            painter.line_segment([pos2(c.x - r * 0.1, c.y + r * 0.62), pos2(c.x + r * 0.25, c.y)], st);
            painter.line_segment([pos2(c.x - r * 0.55, c.y - r * 0.3), pos2(c.x - r * 0.35, c.y)], st);
            painter.line_segment([pos2(c.x - r * 0.55, c.y + r * 0.3), pos2(c.x - r * 0.35, c.y)], st);
        }
        "moon" => {
            painter.circle_filled(c, r * 0.68, col);
            painter.circle_filled(pos2(c.x + r * 0.32, c.y - r * 0.24), r * 0.56, Color32::from_rgb(38, 46, 66));
        }
        "sun" => {
            painter.circle_filled(c, r * 0.36, col);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                painter.line_segment(
                    [
                        pos2(c.x + r * 0.55 * a.cos(), c.y + r * 0.55 * a.sin()),
                        pos2(c.x + r * 0.85 * a.cos(), c.y + r * 0.85 * a.sin()),
                    ],
                    Stroke::new(1.3, col),
                );
            }
        }
        "awake" => {
            painter.rect_stroke(
                Rect::from_center_size(pos2(c.x - 1.0, c.y + r * 0.18), vec2(r * 0.95, r * 0.78)),
                CornerRadius::same(2),
                st,
                StrokeKind::Inside,
            );
            painter.line_segment([pos2(c.x - r * 0.25, c.y - r * 0.35), pos2(c.x - r * 0.25, c.y - r * 0.68)], Stroke::new(1.2, col));
            painter.line_segment([pos2(c.x + r * 0.1, c.y - r * 0.35), pos2(c.x + r * 0.1, c.y - r * 0.68)], Stroke::new(1.2, col));
        }
        "dark" => {
            painter.circle_stroke(c, r * 0.65, st);
            let pts: Vec<egui::Pos2> = (0..=10)
                .map(|k| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * k as f32 / 10.0;
                    pos2(c.x + r * 0.62 * a.cos(), c.y + r * 0.62 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        "sound" => {
            let pts = vec![
                pos2(c.x - r * 0.65, c.y - r * 0.25),
                pos2(c.x - r * 0.28, c.y - r * 0.25),
                pos2(c.x + r * 0.08, c.y - r * 0.58),
                pos2(c.x + r * 0.08, c.y + r * 0.58),
                pos2(c.x - r * 0.28, c.y + r * 0.25),
                pos2(c.x - r * 0.65, c.y + r * 0.25),
            ];
            painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
            let wave: Vec<egui::Pos2> = (0..=6)
                .map(|k| {
                    let a = -0.9 + 1.8 * k as f32 / 6.0;
                    pos2(c.x + r * 0.15 + r * 0.42 * a.cos(), c.y + r * 0.42 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(wave, st));
        }
        "mute" => {
            let pts = vec![
                pos2(c.x - r * 0.65, c.y - r * 0.25),
                pos2(c.x - r * 0.28, c.y - r * 0.25),
                pos2(c.x + r * 0.08, c.y - r * 0.58),
                pos2(c.x + r * 0.08, c.y + r * 0.58),
                pos2(c.x - r * 0.28, c.y + r * 0.25),
                pos2(c.x - r * 0.65, c.y + r * 0.25),
            ];
            painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
            painter.line_segment([pos2(c.x + r * 0.28, c.y - r * 0.26), pos2(c.x + r * 0.72, c.y + r * 0.26)], st);
            painter.line_segment([pos2(c.x + r * 0.72, c.y - r * 0.26), pos2(c.x + r * 0.28, c.y + r * 0.26)], st);
        }
        "lock" => {
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x, c.y + r * 0.22), vec2(r * 1.0, r * 0.8)),
                CornerRadius::same(2),
                col,
            );
            painter.circle_stroke(pos2(c.x, c.y - r * 0.22), r * 0.34, st);
        }
        "snip" => {
            let o = r * 0.62;
            let t = r * 0.3;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let cx = c.x + sx * o;
                let cy = c.y + sy * o;
                painter.line_segment([pos2(cx, cy), pos2(cx - sx * t, cy)], st);
                painter.line_segment([pos2(cx, cy), pos2(cx, cy - sy * t)], st);
            }
        }
        "pulse" => {
            let pts = vec![
                pos2(c.x - r * 0.75, c.y),
                pos2(c.x - r * 0.3, c.y),
                pos2(c.x - r * 0.1, c.y - r * 0.55),
                pos2(c.x + r * 0.15, c.y + r * 0.52),
                pos2(c.x + r * 0.35, c.y),
                pos2(c.x + r * 0.75, c.y),
            ];
            painter.add(egui::Shape::line(pts, st));
        }
        "calc" => {
            for dx in [-r * 0.3, r * 0.3] {
                for dy in [-r * 0.3, r * 0.3] {
                    painter.circle_filled(pos2(c.x + dx, c.y + dy), 1.8, col);
                }
            }
        }
        "hotspot" => {
            painter.circle_stroke(pos2(c.x - r * 0.22, c.y), r * 0.42, st);
            painter.circle_stroke(pos2(c.x + r * 0.22, c.y), r * 0.42, st);
        }
        "vpn" => {
            let pts = vec![
                pos2(c.x, c.y - r * 0.7),
                pos2(c.x + r * 0.58, c.y - r * 0.35),
                pos2(c.x + r * 0.45, c.y + r * 0.35),
                pos2(c.x, c.y + r * 0.75),
                pos2(c.x - r * 0.45, c.y + r * 0.35),
                pos2(c.x - r * 0.58, c.y - r * 0.35),
            ];
            painter.add(egui::Shape::closed_line(pts, st));
        }
        "power" => {
            let pts: Vec<egui::Pos2> = (0..=14)
                .map(|k| {
                    let a = -std::f32::consts::FRAC_PI_2 + 0.5 + (std::f32::consts::TAU - 1.0) * k as f32 / 14.0;
                    pos2(c.x + r * 0.6 * a.cos(), c.y + r * 0.6 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(pts, st));
            painter.line_segment([pos2(c.x, c.y - r * 0.78), pos2(c.x, c.y - r * 0.1)], st);
        }
        "kb" => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(r * 1.45, r * 0.92)),
                CornerRadius::same(2),
                st,
                StrokeKind::Inside,
            );
            for dx in [-r * 0.38, 0.0, r * 0.38] {
                painter.circle_filled(pos2(c.x + dx, c.y - 1.0), 1.0, col);
            }
            painter.line_segment([pos2(c.x - r * 0.35, c.y + r * 0.22), pos2(c.x + r * 0.35, c.y + r * 0.22)], Stroke::new(1.2, col));
        }
        _ => {
            painter.circle_filled(c, r * 0.45, col);
        }
    }
}

fn tile_is_active(action: &TileAction, s: &SharedState) -> bool {
    match action {
        TileAction::KeepAwake => s.keep_awake,
        TileAction::MuteToggle => s.muted,
        TileAction::DarkModeToggle => s.dark_mode,
        TileAction::HideTaskbarToggle => s.cfg.hide_taskbar,
        TileAction::OpenUri(u) if u == "ms-settings:nightlight" => s.night_light_on,
        _ => false,
    }
}

fn execute_tile_action(action: TileAction, s: &mut SharedState) {
    match action {
        TileAction::KeepAwake => {
            s.keep_awake = !s.keep_awake;
            platform::set_keep_awake(s.keep_awake);
        }
        TileAction::MuteToggle => {
            s.muted = !s.muted;
            platform::volume_toggle_mute();
        }
        TileAction::DarkModeToggle => {
            s.dark_mode = !s.dark_mode;
            platform::set_dark_mode(s.dark_mode);
        }
        TileAction::LockPc => {
            platform::lock_workstation();
        }
        TileAction::HideTaskbarToggle => {
            s.cfg.hide_taskbar = !s.cfg.hide_taskbar;
            platform::set_taskbar_hidden(s.cfg.hide_taskbar);
            save_config(&s.cfg);
        }
        TileAction::Screenshot => {
            platform::launch_target("ms-screenclip:");
        }
        TileAction::TaskManager => {
            platform::launch_target("taskmgr.exe");
        }
        TileAction::Calculator => {
            platform::launch_target("calc.exe");
        }
        TileAction::TouchKeyboard => {
            platform::launch_target("osk.exe");
        }
        TileAction::OpenUri(uri) => {
            if uri == "ms-settings:nightlight" {
                s.night_light_on = !s.night_light_on;
            }
            platform::launch_target(&uri);
        }
        TileAction::LaunchApp(cmd) => {
            platform::launch_target(&cmd);
        }
    }
}

fn draw_quick_tiles_editor(
    ui: &mut egui::Ui,
    cfg: &mut AppConfig,
    new_label: &mut String,
    new_glyph: &mut String,
    new_cmd: &mut String,
    new_color_idx: &mut usize,
    scroll_height: f32,
) {
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut cfg.show_connectivity_card, "Connectivity");
        ui.checkbox(&mut cfg.show_display_slider, "Display");
        ui.checkbox(&mut cfg.show_sound_slider, "Sound");
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Columns:").size(12.0).color(TEXT_MUTED));
        for c in 2..=4 {
            if ui
                .selectable_label(cfg.tile_columns == c, format!("{}", c))
                .clicked()
            {
                cfg.tile_columns = c;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Reset Defaults").clicked() {
                cfg.quick_tiles = default_quick_tiles();
                cfg.tile_columns = 3;
                cfg.show_connectivity_card = true;
                cfg.show_display_slider = true;
                cfg.show_sound_slider = true;
                save_config(cfg);
            }
        });
    });

    ui.separator();

    let mut swap_pair: Option<(usize, usize)> = None;
    let mut remove_idx: Option<usize> = None;

    egui::ScrollArea::vertical()
        .max_height(scroll_height)
        .show(ui, |ui| {
            let len = cfg.quick_tiles.len();
            for i in 0..len {
                let tile = &mut cfg.quick_tiles[i];
                let card = egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(34, 42, 60, 200))
                    .corner_radius(CornerRadius::same(10))
                    .stroke(Stroke::new(1.0, INNER_SEAM))
                    .inner_margin(egui::Margin::symmetric(8, 5));
                card.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut tile.enabled, "");
                        ui.add(
                            egui::TextEdit::singleline(&mut tile.glyph)
                                .desired_width(28.0)
                                .char_limit(2),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut tile.label)
                                .desired_width(102.0)
                                .char_limit(18),
                        );
                        let cur_col = Color32::from_rgb(tile.color[0], tile.color[1], tile.color[2]);
                        let (sr, sresp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                        ui.painter().circle_filled(sr.center(), 8.0, cur_col);
                        if sresp.on_hover_text("Cycle accent color").clicked() {
                            let next_idx = TILE_COLORS
                                .iter()
                                .position(|(_, rgb)| *rgb == tile.color)
                                .map(|p| (p + 1) % TILE_COLORS.len())
                                .unwrap_or(0);
                            tile.color = TILE_COLORS[next_idx].1;
                        }
                        if i > 0 && ui.small_button("↑").clicked() {
                            swap_pair = Some((i, i - 1));
                        }
                        if i + 1 < len && ui.small_button("↓").clicked() {
                            swap_pair = Some((i, i + 1));
                        }
                        if tile.id.starts_with("custom_") && ui.small_button("X").clicked() {
                            remove_idx = Some(i);
                        }
                    });
                });
                ui.add_space(3.0);
            }
        });

    if let Some((a, b)) = swap_pair {
        cfg.quick_tiles.swap(a, b);
    }
    if let Some(i) = remove_idx {
        cfg.quick_tiles.remove(i);
    }

    ui.separator();
    ui.label(
        RichText::new("Add Custom Tile (app, folder, URL, or ms-settings:)")
            .size(11.0)
            .color(TEXT_MUTED),
    );
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(new_glyph)
                .desired_width(28.0)
                .char_limit(2)
                .hint_text("G"),
        );
        ui.add(
            egui::TextEdit::singleline(new_label)
                .desired_width(98.0)
                .hint_text("Label"),
        );
        ui.add(
            egui::TextEdit::singleline(new_cmd)
                .desired_width(126.0)
                .hint_text("calc.exe / URL"),
        );
        let swatch = TILE_COLORS[*new_color_idx % TILE_COLORS.len()].1;
        let (sr, sresp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
        ui.painter()
            .circle_filled(sr.center(), 8.0, Color32::from_rgb(swatch[0], swatch[1], swatch[2]));
        if sresp.on_hover_text("Pick color").clicked() {
            *new_color_idx = (*new_color_idx + 1) % TILE_COLORS.len();
        }
        if ui.button("+").clicked() && !new_label.trim().is_empty() && !new_cmd.trim().is_empty() {
            let label = new_label.trim().to_string();
            let glyph = if new_glyph.trim().is_empty() {
                label.chars().next().unwrap_or('T').to_uppercase().to_string()
            } else {
                new_glyph.trim().to_string()
            };
            let cmd = new_cmd.trim().to_string();
            let action = if cmd.starts_with("ms-") || cmd.starts_with("http") {
                TileAction::OpenUri(cmd)
            } else {
                TileAction::LaunchApp(cmd)
            };
            let id = format!(
                "custom_{}_{}",
                label.to_lowercase().replace(' ', "_"),
                cfg.quick_tiles.len() + 1
            );
            cfg.quick_tiles.push(QuickTile {
                id,
                label,
                glyph,
                color: swatch,
                enabled: true,
                action,
            });
            save_config(cfg);
            new_label.clear();
            new_glyph.clear();
            new_cmd.clear();
        }
    });
}

fn draw_dnd_card(ui: &mut egui::Ui, dnd_on: &mut bool) {
    let dnd_frame = egui::Frame::NONE
        .fill(GlassBarApp::card_color(*dnd_on))
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(
            1.0,
            if *dnd_on { ACCENT_BLUE } else { INNER_SEAM },
        ))
        .inner_margin(egui::Margin::same(10));
    let dnd_resp = dnd_frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            ui.painter().circle_filled(
                r.center(),
                12.5,
                if *dnd_on {
                    Color32::from_rgb(94, 92, 230)
                } else {
                    Color32::from_rgb(66, 76, 98)
                },
            );
            draw_vector_icon(ui.painter(), "moon", r.center(), 13.0, TEXT_PRIMARY);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(if *dnd_on { "Focus · On" } else { "Focus · Off" })
                        .size(12.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Do Not Disturb")
                        .size(10.0)
                        .color(TEXT_MUTED),
                );
            });
        });
    });
    if dnd_resp.response.interact(Sense::click()).clicked() {
        *dnd_on = !*dnd_on;
        platform::launch_target("ms-settings:quiethours");
    }
}

fn footer_btn(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(TEXT_PRIMARY))
            .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 24))
            .stroke(Stroke::new(1.0, INNER_SEAM))
            .corner_radius(CornerRadius::same(8)),
    )
    .clicked()
}

fn get_or_load_icon(
    ctx: &egui::Context,
    cache: &Arc<Mutex<HashMap<String, Option<TextureHandle>>>>,
    key: &str,
) -> Option<TextureHandle> {
    let mut map = cache.lock().unwrap();
    if let Some(existing) = map.get(key) {
        return existing.clone();
    }
    let handle = platform::extract_app_icon(key).map(|icon| {
        let img = ColorImage::from_rgba_unmultiplied([icon.width, icon.height], &icon.rgba);
        ctx.load_texture(format!("win_icon_{}", key), img, TextureOptions::LINEAR)
    });
    map.insert(key.to_string(), handle.clone());
    handle
}

fn draw_dock_viewport(
    ctx: &egui::Context,
    shared: &Arc<Mutex<SharedState>>,
    icon_cache: &Arc<Mutex<HashMap<String, Option<TextureHandle>>>>,
) {
    let mut s = shared.lock().unwrap();
    let cfg = s.cfg.clone();
    let total_apps = cfg.pinned_apps.len();
    let total_items = total_apps + 2;
    if s.dock_scales.len() != total_items {
        s.dock_scales = vec![1.0; total_items];
    }

    let hover_pos = ctx.input(|i| i.pointer.hover_pos());
    let base = cfg.dock_icon_size;
    let gap = 12.0;

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            let bar_h = base + 18.0;
            let bar_bottom = avail.bottom() - 4.0;
            let bar_top = bar_bottom - bar_h;
            let base_y = bar_bottom - 12.0;

            let active_hover_x = hover_pos
                .filter(|p| {
                    p.x >= avail.left() + 8.0
                        && p.x <= avail.right() - 8.0
                        && p.y >= avail.top()
                        && p.y <= avail.bottom()
                })
                .map(|p| p.x);

            let nom_slot = base + gap;
            let nom_total_w = total_items as f32 * nom_slot + 20.0;
            let nom_start_x = avail.center().x - nom_total_w * 0.5;

            let mut animating = false;
            for i in 0..total_items {
                let extra_div = if i >= total_apps { 14.0 } else { 0.0 };
                let nom_cx = nom_start_x + i as f32 * nom_slot + nom_slot * 0.5 + extra_div;
                let target = if cfg.hover_wave {
                    if let Some(hx) = active_hover_x {
                        let dist = (hx - nom_cx).abs();
                        if dist < DOCK_WAVE_RADIUS {
                            let t = dist / DOCK_WAVE_RADIUS;
                            let bell = 0.5 * (1.0 + (std::f32::consts::PI * t).cos());
                            1.0 + DOCK_MAX_EXTRA_SCALE * bell
                        } else {
                            1.0
                        }
                    } else {
                        1.0
                    }
                } else {
                    1.0
                };
                let cur = s.dock_scales[i];
                let next = cur + (target - cur) * DOCK_LERP_FACTOR;
                if (target - next).abs() > 0.004 {
                    s.dock_scales[i] = next;
                    animating = true;
                } else {
                    s.dock_scales[i] = target;
                }
            }

            let mut total_w = 28.0 + 18.0;
            for i in 0..total_items {
                total_w += base * s.dock_scales[i] + gap;
            }
            let max_pill_w = (avail.width() - 12.0).max(260.0);
            let clamped_w = total_w.min(max_pill_w);
            let pill_left = avail.center().x - clamped_w * 0.5;
            let bar_rect =
                Rect::from_min_max(pos2(pill_left, bar_top), pos2(pill_left + clamped_w, bar_bottom));

            let alpha = if cfg.mica_enabled {
                (cfg.opacity.clamp(0.48, 1.0) * 215.0).round() as u8
            } else {
                255
            };
            let shell =
                Color32::from_rgba_unmultiplied(SHELL_RGB[0], SHELL_RGB[1], SHELL_RGB[2], alpha);
            let radius = CornerRadius::same(cfg.corner_radius.min(20.0) as u8);
            ui.painter().rect_filled(bar_rect, radius, shell);
            ui.painter()
                .rect_stroke(bar_rect, radius, Stroke::new(1.0, OUTER_SEAM), StrokeKind::Inside);

            let mut cursor_x = pill_left + 16.0;
            let mut launch_idx: Option<usize> = None;
            let mut close_idx: Option<usize> = None;

            for i in 0..total_items {
                if i == total_apps {
                    let div_x = cursor_x + 2.0;
                    ui.painter().line_segment(
                        [
                            pos2(div_x, bar_rect.top() + 12.0),
                            pos2(div_x, bar_rect.bottom() - 12.0),
                        ],
                        Stroke::new(1.0, INNER_SEAM),
                    );
                    cursor_x += 16.0;
                }

                let scale = s.dock_scales[i];
                let size = base * scale;
                let cx = cursor_x + size * 0.5;
                let cy = base_y - size * 0.5 - (scale - 1.0) * 3.5;
                let icon_rect = Rect::from_center_size(pos2(cx, cy), vec2(size, size));
                cursor_x += size + gap;

                let (label, target_path, glyph, col, id_tag) = if i < total_apps {
                    let app = &cfg.pinned_apps[i];
                    (
                        app.name.as_str(),
                        app.path.as_str(),
                        app.glyph.as_str(),
                        Color32::from_rgb(app.color[0], app.color[1], app.color[2]),
                        Id::new(("dock_icon", i)),
                    )
                } else if i == total_apps {
                    (
                        "Downloads",
                        "shell:Downloads",
                        "DL",
                        Color32::from_rgb(46, 134, 193),
                        Id::new("dock_downloads"),
                    )
                } else {
                    (
                        "Recycle Bin",
                        "shell:RecycleBinFolder",
                        "Bin",
                        Color32::from_rgb(76, 92, 118),
                        Id::new("dock_bin"),
                    )
                };

                let resp = ui.interact(icon_rect, id_tag, Sense::click());

                // Aya Icons theme: uniform frosted-glass squircle frame around every dock icon
                let tile_cr = CornerRadius::same((size * 0.26).round() as u8);
                let tile_fill = if resp.hovered() {
                    Color32::from_rgba_unmultiplied(64, 76, 102, 210)
                } else {
                    Color32::from_rgba_unmultiplied(38, 46, 66, 175)
                };
                let tile_rim = if resp.hovered() {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 105)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 40)
                };
                ui.painter().rect_filled(icon_rect, tile_cr, tile_fill);
                ui.painter().rect_stroke(icon_rect, tile_cr, Stroke::new(1.0, tile_rim), StrokeKind::Inside);

                let inner = icon_rect.shrink(size * 0.16);
                let isz = inner.width();

                // Crisp vector icons for Start, Settings & Store; native extracted .exe icons inside the glass squircle
                if target_path.eq_ignore_ascii_case("start") {
                    let p = inner.shrink(isz * 0.08);
                    let gap_p = (isz * 0.08).max(1.5);
                    let hw = (p.width() - gap_p) * 0.5;
                    let hh = (p.height() - gap_p) * 0.5;
                    let cr = CornerRadius::same(2);
                    let c1 = Color32::from_rgb(10, 132, 255);
                    let c2 = Color32::from_rgb(64, 172, 255);
                    ui.painter().rect_filled(Rect::from_min_size(p.min, vec2(hw, hh)), cr, c2);
                    ui.painter().rect_filled(Rect::from_min_size(pos2(p.min.x + hw + gap_p, p.min.y), vec2(hw, hh)), cr, c1);
                    ui.painter().rect_filled(Rect::from_min_size(pos2(p.min.x, p.min.y + hh + gap_p), vec2(hw, hh)), cr, c1);
                    ui.painter().rect_filled(Rect::from_min_size(pos2(p.min.x + hw + gap_p, p.min.y + hh + gap_p), vec2(hw, hh)), cr, c2);
                } else if target_path.to_lowercase().starts_with("ms-settings") {
                    let c = inner.center();
                    let r_outer = isz * 0.42;
                    let r_inner = isz * 0.18;
                    for k in 0..8 {
                        let a = (k as f32) * std::f32::consts::FRAC_PI_4;
                        let p1 = pos2(c.x + a.cos() * (r_outer * 0.65), c.y + a.sin() * (r_outer * 0.65));
                        let p2 = pos2(c.x + a.cos() * r_outer, c.y + a.sin() * r_outer);
                        ui.painter().line_segment([p1, p2], Stroke::new((isz * 0.14).max(2.2), Color32::from_rgb(120, 196, 255)));
                    }
                    ui.painter().circle_stroke(c, r_outer * 0.72, Stroke::new((isz * 0.14).max(2.2), Color32::from_rgb(235, 245, 255)));
                    ui.painter().circle_filled(c, r_inner * 0.85, tile_fill);
                } else if target_path.to_lowercase().starts_with("ms-windows-store") {
                    let cr = CornerRadius::same((isz * 0.18).round() as u8);
                    let body = Rect::from_min_max(
                        pos2(inner.left() + isz * 0.08, inner.top() + isz * 0.22),
                        pos2(inner.right() - isz * 0.08, inner.bottom() - isz * 0.04),
                    );
                    ui.painter().rect_stroke(
                        Rect::from_center_size(
                            pos2(inner.center().x, body.top()),
                            vec2(isz * 0.42, isz * 0.30),
                        ),
                        CornerRadius::same(5),
                        Stroke::new(2.0, Color32::from_rgb(230, 236, 246)),
                        StrokeKind::Outside,
                    );
                    ui.painter().rect_filled(body, cr, Color32::from_rgb(245, 247, 252));
                    let sq = (isz * 0.17).max(4.0);
                    let sg = (isz * 0.04).max(1.2);
                    let sc = body.center();
                    ui.painter().rect_filled(Rect::from_min_size(pos2(sc.x - sq - sg * 0.5, sc.y - sq - sg * 0.5), vec2(sq, sq)), CornerRadius::same(1), Color32::from_rgb(242, 80, 34));
                    ui.painter().rect_filled(Rect::from_min_size(pos2(sc.x + sg * 0.5, sc.y - sq - sg * 0.5), vec2(sq, sq)), CornerRadius::same(1), Color32::from_rgb(127, 186, 0));
                    ui.painter().rect_filled(Rect::from_min_size(pos2(sc.x - sq - sg * 0.5, sc.y + sg * 0.5), vec2(sq, sq)), CornerRadius::same(1), Color32::from_rgb(0, 164, 239));
                    ui.painter().rect_filled(Rect::from_min_size(pos2(sc.x + sg * 0.5, sc.y + sg * 0.5), vec2(sq, sq)), CornerRadius::same(1), Color32::from_rgb(255, 185, 0));
                } else if let Some(tex) = get_or_load_icon(ctx, icon_cache, target_path) {
                    ui.painter().image(
                        tex.id(),
                        inner,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    let cr = CornerRadius::same((isz * 0.24).round() as u8);
                    ui.painter().rect_filled(inner, cr, col);
                    let font_scale = if i < total_apps { 0.42 } else { 0.34 };
                    ui.painter().text(
                        inner.center(),
                        Align2::CENTER_CENTER,
                        glyph,
                        FontId::proportional((isz * font_scale).round()),
                        TEXT_PRIMARY,
                    );
                }

                // Clean macOS running indicator dot (pure white/light pill dot under active apps)
                if i < total_apps {
                    let needle = label.to_lowercase();
                    let is_running = s.running.iter().any(|w| {
                        w.app_name.to_lowercase().contains(&needle)
                            || w.title.to_lowercase().contains(&needle)
                    });
                    if is_running {
                        ui.painter().circle_filled(
                            pos2(cx, bar_rect.bottom() - 5.5),
                            2.2,
                            Color32::from_rgba_unmultiplied(245, 247, 255, 225),
                        );
                    }
                    if cfg.show_keycaps && i < 9 {
                        ui.painter().text(
                            pos2(cx, icon_rect.top() - 7.0),
                            Align2::CENTER_CENTER,
                            format!("{}", i + 1),
                            FontId::proportional(8.5),
                            Color32::from_rgba_unmultiplied(200, 212, 232, 160),
                        );
                    }
                }

                if resp.hovered() {
                    let tip_text = label;
                    let tip_pos = pos2(cx, (icon_rect.top() - 15.0).max(avail.top() + 10.0));
                    let tip_rect = Rect::from_center_size(
                        tip_pos,
                        vec2((tip_text.len() as f32 * 6.8 + 14.0).max(46.0), 18.0),
                    );
                    ui.painter().rect_filled(
                        tip_rect,
                        CornerRadius::same(7),
                        Color32::from_rgba_unmultiplied(24, 30, 44, 225),
                    );
                    ui.painter().rect_stroke(
                        tip_rect,
                        CornerRadius::same(7),
                        Stroke::new(1.0, INNER_SEAM),
                        StrokeKind::Inside,
                    );
                    ui.painter().text(
                        tip_pos,
                        Align2::CENTER_CENTER,
                        tip_text,
                        FontId::proportional(11.0),
                        TEXT_PRIMARY,
                    );
                }

                if resp.clicked() {
                    if i < total_apps {
                        launch_idx = Some(i);
                    } else {
                        platform::launch_target(target_path);
                    }
                }
                if i < total_apps {
                    if resp.middle_clicked() {
                        close_idx = Some(i);
                    }
                    if resp.secondary_clicked() {
                        s.dock_ctx_idx = Some(i);
                    }
                }
            }

            if let Some(i) = launch_idx {
                let app = &s.cfg.pinned_apps[i];
                let needle = app.name.to_lowercase();
                if let Some(win) = s.running.iter().find(|w| {
                    w.app_name.to_lowercase().contains(&needle)
                        || w.title.to_lowercase().contains(&needle)
                }) {
                    platform::focus_window(win.hwnd);
                } else {
                    platform::launch_target(&app.path);
                }
            }
            if let Some(i) = close_idx {
                let needle = s.cfg.pinned_apps[i].name.to_lowercase();
                if let Some(win) = s.running.iter().find(|w| {
                    w.app_name.to_lowercase().contains(&needle)
                        || w.title.to_lowercase().contains(&needle)
                }) {
                    platform::close_window(win.hwnd);
                }
            }

            if active_hover_x != s.last_dock_hover_x || animating {
                s.last_dock_hover_x = active_hover_x;
                ctx.request_repaint_after(Duration::from_millis(16));
            } else if active_hover_x.is_some() {
                ctx.request_repaint_after(Duration::from_millis(32));
            } else {
                ctx.request_repaint_after(Duration::from_millis(900));
            }

            if let Some(idx) = s.dock_ctx_idx {
                if let Some(app) = s.cfg.pinned_apps.get(idx).cloned() {
                    let mut close_menu = false;
                    egui::Window::new(format!("{}##ctx", app.name))
                        .collapsible(false)
                        .resizable(false)
                        .title_bar(false)
                        .anchor(Align2::CENTER_TOP, vec2(0.0, 2.0))
                        .frame(
                            egui::Frame::NONE
                                .fill(Color32::from_rgb(24, 30, 44))
                                .corner_radius(CornerRadius::same(12))
                                .stroke(Stroke::new(1.0, OUTER_SEAM))
                                .inner_margin(egui::Margin::same(8)),
                        )
                        .show(ctx, |ui| {
                            ui.label(RichText::new(&app.name).strong().color(TEXT_PRIMARY));
                            ui.horizontal(|ui| {
                                if ui.small_button("Open").clicked() {
                                    platform::launch_target(&app.path);
                                    close_menu = true;
                                }
                                if ui.small_button("Force Quit").clicked() {
                                    let needle = app.name.to_lowercase();
                                    if let Some(win) = s
                                        .running
                                        .iter()
                                        .find(|w| w.app_name.to_lowercase().contains(&needle))
                                    {
                                        platform::force_kill_pid(win.pid);
                                    }
                                    close_menu = true;
                                }
                                if ui.small_button("Settings").clicked() {
                                    s.open_settings_requested = true;
                                    close_menu = true;
                                }
                                if ui.small_button("X").clicked() {
                                    close_menu = true;
                                }
                            });
                        });
                    if close_menu {
                        s.dock_ctx_idx = None;
                    }
                } else {
                    s.dock_ctx_idx = None;
                }
            }
        });
}

fn subtle_bar_btn(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.0).color(TEXT_MUTED))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(6)),
    )
    .clicked()
}

fn settings_nav_btn(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let fill = if active {
        ACCENT_BLUE
    } else {
        Color32::TRANSPARENT
    };
    let text_col = if active { TEXT_PRIMARY } else { TEXT_MUTED };
    ui.add_sized(
        [ui.available_width(), 32.0],
        egui::Button::new(RichText::new(label).size(13.0).color(text_col))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(9)),
    )
    .clicked()
}

fn conn_row(ui: &mut egui::Ui, icon_kind: &str, title: &str, sub: &str, active: bool) -> bool {
    let resp = ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
        ui.painter().circle_filled(
            r.center(),
            13.0,
            if active {
                ACCENT_BLUE
            } else {
                Color32::from_rgb(66, 76, 98)
            },
        );
        draw_vector_icon(ui.painter(), icon_kind, r.center(), 13.0, TEXT_PRIMARY);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(12.0).strong().color(TEXT_PRIMARY));
            ui.label(RichText::new(sub).size(10.0).color(TEXT_MUTED));
        });
    });
    resp.response.interact(Sense::click()).clicked()
}

fn mac_square_tile(
    ui: &mut egui::Ui,
    icon_kind: &str,
    fallback_glyph: &str,
    label: &str,
    active: bool,
    active_col: Color32,
) -> bool {
    let frame = egui::Frame::NONE
        .fill(GlassBarApp::card_color(active))
        .corner_radius(CornerRadius::same(14))
        .stroke(Stroke::new(
            1.0,
            if active { active_col } else { INNER_SEAM },
        ))
        .inner_margin(egui::Margin::symmetric(4, 8));
    let resp = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            ui.painter().circle_filled(
                r.center(),
                12.0,
                if active {
                    active_col
                } else {
                    Color32::from_rgb(66, 76, 98)
                },
            );
            if icon_kind == "custom" {
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    fallback_glyph,
                    FontId::proportional(11.0),
                    TEXT_PRIMARY,
                );
            } else {
                draw_vector_icon(ui.painter(), icon_kind, r.center(), 12.5, TEXT_PRIMARY);
            }
            ui.add_space(2.0);
            ui.label(RichText::new(label).size(10.0).color(TEXT_PRIMARY));
        });
    });
    resp.response.interact(Sense::click()).clicked()
}

fn main() -> eframe::Result<()> {
    let screen = platform::screen_metrics();
    let bar_w = (screen.width - 20.0).clamp(600.0, 1280.0);

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("GlassBarRS TopBar")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_taskbar(false)
            .with_position(pos2(10.0, 6.0))
            .with_inner_size(vec2(bar_w, 34.0)),
        ..Default::default()
    };

    eframe::run_native(
        "GlassBarRS TopBar",
        options,
        Box::new(|cc| Ok(Box::new(GlassBarApp::new(cc)))),
    )
}
