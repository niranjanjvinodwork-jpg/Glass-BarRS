#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod platform;

use chrono::Local;
use config::{default_quick_tiles, load_config, save_config, AppConfig, PinnedApp, QuickTile, TileAction};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};
use platform::{BatteryInfo, RunningWindow, ScreenMetrics};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// --- Ambient Translucent Mica Palette (matches NotchRS Option B) ---
const SHELL_RGB: [u8; 3] = [17, 23, 38];
const CARD_RGB: [u8; 3] = [27, 36, 56];
const CARD_HOVER_RGB: [u8; 3] = [36, 48, 74];
const OUTER_SEAM: Color32 = Color32::from_rgb(66, 86, 128);
const INNER_SEAM: Color32 = Color32::from_rgb(44, 58, 88);
const ACCENT_BLUE: Color32 = Color32::from_rgb(56, 152, 245);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(242, 246, 255);
const TEXT_MUTED: Color32 = Color32::from_rgb(158, 174, 204);
const OK_GREEN: Color32 = Color32::from_rgb(62, 208, 134);
const DANGER_RED: Color32 = Color32::from_rgb(239, 98, 98);

// Color presets for Quick Tile customization
const TILE_COLORS: [(&str, [u8; 3]); 6] = [
    ("Sky", [56, 152, 245]),
    ("Amber", [245, 176, 65]),
    ("Green", [62, 208, 134]),
    ("Violet", [139, 118, 248]),
    ("Coral", [239, 98, 98]),
    ("Slate", [108, 130, 166]),
];

// --- Easy-to-tune Dock Hover Wave Constants ---
const DOCK_WAVE_RADIUS: f32 = 108.0;
const DOCK_MAX_EXTRA_SCALE: f32 = 0.36;
const DOCK_LERP_FACTOR: f32 = 0.28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    QuickTiles,
    Safety,
    PinnedApps,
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
    open_settings_requested: bool,
    quit_requested: bool,
    dock_ctx_idx: Option<usize>,
    last_dock_hover_x: Option<f32>,
    dock_scales: Vec<f32>,
    last_dock_geom: [f32; 4],
    fg_fullscreen: bool,
}

struct GlassBarApp {
    shared: Arc<Mutex<SharedState>>,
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
    last_brightness_push: Instant,
    pending_brightness: Option<u8>,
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
            open_settings_requested: false,
            quit_requested: false,
            dock_ctx_idx: None,
            last_dock_hover_x: None,
            dock_scales: Vec::new(),
            last_dock_geom: [0.0; 4],
            fg_fullscreen: false,
        }));

        Self {
            shared,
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
            last_brightness_push: Instant::now(),
            pending_brightness: None,
            last_top_size: vec2(0.0, 0.0),
            top_hwnd: 0,
            dock_hwnd: 0,
            last_opacity_applied: -1.0,
        }
    }

    fn shell_color(cfg: &AppConfig) -> Color32 {
        let alpha = if cfg.mica_enabled {
            (cfg.opacity.clamp(0.45, 1.0) * 245.0).round() as u8
        } else {
            255
        };
        Color32::from_rgba_unmultiplied(SHELL_RGB[0], SHELL_RGB[1], SHELL_RGB[2], alpha)
    }

    fn card_color(hovered: bool) -> Color32 {
        let base = if hovered { CARD_HOVER_RGB } else { CARD_RGB };
        Color32::from_rgba_unmultiplied(base[0], base[1], base[2], 215)
    }

    fn sync_top_geometry(
        &mut self,
        ctx: &egui::Context,
        screen: ScreenMetrics,
        cfg: &AppConfig,
    ) {
        let bar_w = (screen.width - 24.0).max(320.0);
        let enabled_tiles = cfg.quick_tiles.iter().filter(|t| t.enabled).count();
        let cols = cfg.tile_columns.clamp(2, 4);
        let tile_rows = (enabled_tiles + cols - 1) / cols;

        let fg_full = self.shared.lock().map(|s| s.fg_fullscreen).unwrap_or(false);
        let bar_h = if fg_full && !self.control_open {
            4.0
        } else if !self.control_open {
            38.0
        } else if self.cc_edit_mode {
            560.0_f32.min(screen.height - 96.0)
        } else {
            let mut h = 152.0; // bar + DND + hide taskbar + footer
            if cfg.show_connectivity_card {
                h += 132.0;
            }
            if tile_rows > 0 {
                h += tile_rows as f32 * 64.0 + 10.0;
            }
            if cfg.show_display_slider {
                h += 58.0;
            }
            if cfg.show_sound_slider {
                h += 58.0;
            }
            h.clamp(240.0, (screen.height - 96.0).max(360.0))
        };

        let desired = vec2(bar_w, bar_h);
        if (desired - self.last_top_size).length() > 1.0 {
            let y = if cfg.bar_at_top {
                8.0
            } else {
                (screen.height - bar_h - 8.0).max(8.0)
            };
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(12.0, y)));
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
                if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
                    s.screen = ScreenMetrics {
                        width: ms.x.max(640.0),
                        height: ms.y.max(480.0),
                    };
                } else {
                    let ppp = ctx.pixels_per_point().max(1.0);
                    let raw = platform::screen_metrics();
                    s.screen = ScreenMetrics {
                        width: (raw.width / ppp).max(640.0),
                        height: (raw.height / ppp).max(480.0),
                    };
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

        if let Some(target) = self.pending_brightness {
            if now.duration_since(self.last_brightness_push) >= Duration::from_millis(180) {
                platform::set_brightness_percent(target);
                self.pending_brightness = None;
                self.last_brightness_push = now;
            }
        }

        let (cfg_snapshot, screen, active_win, battery) = {
            let s = self.shared.lock().unwrap();
            (s.cfg.clone(), s.screen, s.active.clone(), s.battery)
        };
        if self.top_hwnd == 0 {
            self.top_hwnd = platform::find_window_by_title("GlassBarRS TopBar");
        }
        if self.dock_hwnd == 0 {
            self.dock_hwnd = platform::find_window_by_title("GlassBarRS Dock");
        }
        let target_alpha = if cfg_snapshot.mica_enabled {
            cfg_snapshot.opacity.clamp(0.45, 1.0)
        } else {
            1.0
        };
        if (target_alpha - self.last_opacity_applied).abs() > 0.01 {
            platform::apply_window_opacity(self.top_hwnd, target_alpha);
            platform::apply_window_opacity(self.dock_hwnd, target_alpha);
            self.last_opacity_applied = target_alpha;
        }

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
        self.sync_top_geometry(ctx, screen, &cfg_snapshot);

        // --- TOP MENU BAR + CONTROL CENTER ---
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let shell_col = Self::shell_color(&cfg_snapshot);
                let radius = CornerRadius::same(cfg_snapshot.corner_radius.min(18.0) as u8);

                let top_frame = egui::Frame::NONE
                    .fill(shell_col)
                    .corner_radius(radius)
                    .stroke(Stroke::new(1.0, OUTER_SEAM))
                    .inner_margin(egui::Margin::symmetric(14, 5));

                let hide_strip = self.shared.lock().map(|s| s.fg_fullscreen).unwrap_or(false) && !self.control_open;
                if hide_strip {
                    if ctx.input(|i| i.pointer.hover_pos()).is_some() {
                        if let Ok(mut s) = self.shared.lock() {
                            s.fg_fullscreen = false;
                        }
                    }
                } else {
                    top_frame.show(ui, |ui| {
                    ui.set_min_height(26.0);
                    ui.horizontal(|ui| {
                        let (dot_rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        let c = dot_rect.center();
                        let diamond = vec![
                            pos2(c.x, c.y - 7.0),
                            pos2(c.x + 7.0, c.y),
                            pos2(c.x, c.y + 7.0),
                            pos2(c.x - 7.0, c.y),
                        ];
                        ui.painter()
                            .add(egui::Shape::convex_polygon(diamond, ACCENT_BLUE, Stroke::NONE));

                        ui.add_space(4.0);
                        let active_label = active_win
                            .as_ref()
                            .map(|w| w.app_name.clone())
                            .unwrap_or_else(|| "Desktop".into());
                        ui.label(
                            RichText::new(active_label)
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );

                        ui.add_space(8.0);
                        if let Some(ref w) = active_win {
                            if subtle_bar_btn(ui, "Min") {
                                platform::minimize_window(w.hwnd);
                            }
                            if subtle_bar_btn(ui, "Max") {
                                platform::toggle_maximize_window(w.hwnd);
                            }
                            if subtle_bar_btn(ui, "Quit") {
                                platform::close_window(w.hwnd);
                            }
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let clock_raw = Local::now().format("%a %d %b  %I:%M %p").to_string();
                            let clock_str = clock_raw.replace("  0", "  ");
                            let clock_bg = if self.control_open {
                                Color32::from_rgba_unmultiplied(56, 152, 245, 70)
                            } else {
                                Color32::TRANSPARENT
                            };
                            let clock_stroke = if self.control_open {
                                Stroke::new(1.0, ACCENT_BLUE)
                            } else {
                                Stroke::NONE
                            };
                            let clock_btn = egui::Button::new(
                                RichText::new(clock_str).size(12.5).color(TEXT_PRIMARY),
                            )
                            .fill(clock_bg)
                            .stroke(clock_stroke)
                            .corner_radius(CornerRadius::same(10));
                            if ui.add(clock_btn).clicked() {
                                self.control_open = !self.control_open;
                                if !self.control_open {
                                    self.cc_edit_mode = false;
                                }
                            }

                            ui.add_space(4.0);
                            if battery.present {
                                let b_col = if battery.charging {
                                    OK_GREEN
                                } else if battery.percent <= 20 {
                                    DANGER_RED
                                } else {
                                    TEXT_PRIMARY
                                };
                                let glyph = if battery.charging { "+" } else { "" };
                                ui.label(
                                    RichText::new(format!("{}{}%", battery.percent, glyph))
                                        .size(12.0)
                                        .color(b_col),
                                );
                            }

                            if subtle_bar_btn(ui, "Vol") {
                                self.control_open = !self.control_open;
                            }
                            if subtle_bar_btn(ui, "Wi-Fi") {
                                self.control_open = !self.control_open;
                            }

                            let flow_btn = egui::Button::new(
                                RichText::new("Flow").size(12.0).color(TEXT_PRIMARY),
                            )
                            .fill(Color32::from_rgba_unmultiplied(40, 54, 82, 180))
                            .stroke(Stroke::new(1.0, INNER_SEAM))
                            .corner_radius(CornerRadius::same(9));
                            if ui.add(flow_btn).clicked() {
                                platform::launch_target("flowrs.exe");
                            }
                        });
                    });
                });

                }

                if self.control_open {
                    ui.add_space(8.0);
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let panel_frame = egui::Frame::NONE
                            .fill(shell_col)
                            .corner_radius(CornerRadius::same(20))
                            .stroke(Stroke::new(1.0, OUTER_SEAM))
                            .inner_margin(egui::Margin::same(14));

                        panel_frame.show(ui, |ui| {
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.set_width(360.0);
                                self.draw_control_center(ui, ctx);
                            });
                        });
                    });
                }
            });

        // --- BOTTOM FLOATING GLASS DOCK (SECOND VIEWPORT) ---
        let dock_shared = Arc::clone(&self.shared);
        let dock_id = ViewportId::from_hash_of("glassbar_dock_viewport");
        let (dock_w, dock_h, dock_x, dock_y) = {
            let s = self.shared.lock().unwrap();
            let count = s.cfg.pinned_apps.len() + 2;
            let slot = s.cfg.dock_icon_size + 14.0;
            let max_w = (s.screen.width - 16.0).max(320.0);
            let w = (count as f32 * slot + 128.0).clamp(320.0, max_w);
            let h = (s.cfg.dock_icon_size * (1.0 + DOCK_MAX_EXTRA_SCALE) + 52.0).max(108.0);
            let x = ((s.screen.width - w) * 0.5).max(8.0);
            let y = if s.cfg.bar_at_top {
                (s.screen.height - h - 12.0).clamp(60.0, (s.screen.height - h - 4.0).max(60.0))
            } else {
                54.0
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
            draw_dock_viewport(dctx, &dock_shared);
        });

        // --- SETTINGS WINDOW (THIRD VIEWPORT) ---
        if self.settings_open {
            let mut open = self.settings_open;
            let settings_shared = Arc::clone(&self.shared);
            let settings_id = ViewportId::from_hash_of("glassbar_settings_viewport");
            let settings_builder = ViewportBuilder::default()
                .with_title("GlassBarRS v0.2 — Settings")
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
                            .fill(Color32::from_rgb(17, 23, 38))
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
                                                    color: [56, 152, 245],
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
                                                "GlassBarRS v0.2 · Pure Rust · Zero Telemetry",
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

        if self.pending_brightness.is_some() || self.control_open || self.settings_open {
            ctx.request_repaint_after(Duration::from_millis(120));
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

        // Top section: Connectivity card (optional) + Do Not Disturb
        if s.cfg.show_connectivity_card {
            ui.columns(2, |cols| {
                let conn_frame = egui::Frame::NONE
                    .fill(Self::card_color(false))
                    .corner_radius(CornerRadius::same(14))
                    .stroke(Stroke::new(1.0, INNER_SEAM))
                    .inner_margin(egui::Margin::same(10));
                conn_frame.show(&mut cols[0], |ui| {
                    ui.set_min_height(112.0);
                    if conn_row(
                        ui,
                        "W",
                        "Wi-Fi",
                        if s.wifi_on { "Connected" } else { "Off" },
                        s.wifi_on,
                    ) {
                        s.wifi_on = !s.wifi_on;
                        platform::launch_target("ms-settings:network-wifi");
                    }
                    ui.add_space(4.0);
                    if conn_row(
                        ui,
                        "B",
                        "Bluetooth",
                        if s.bluetooth_on { "On" } else { "Off" },
                        s.bluetooth_on,
                    ) {
                        s.bluetooth_on = !s.bluetooth_on;
                        platform::launch_target("ms-settings:bluetooth");
                    }
                    ui.add_space(4.0);
                    if conn_row(
                        ui,
                        "A",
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
                    let tip_frame = egui::Frame::NONE
                        .fill(Self::card_color(false))
                        .corner_radius(CornerRadius::same(14))
                        .stroke(Stroke::new(1.0, INNER_SEAM))
                        .inner_margin(egui::Margin::same(10));
                    tip_frame.show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(if s.dark_mode {
                                "Theme: Dark"
                            } else {
                                "Theme: Light"
                            })
                            .size(11.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Tap Edit below to customize tiles")
                                .size(10.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            });
            ui.add_space(8.0);
        } else {
            draw_dnd_card(ui, &mut s.dnd_on);
            ui.add_space(8.0);
        }

        // --- EDITABLE QUICK TILES GRID (2 / 3 / 4 columns) ---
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
                    if square_tile(&mut ui_cols[col_i], &tile.glyph, &tile.label, active, active_col)
                    {
                        clicked_tile = Some(tile.action.clone());
                    }
                }
            });
            ui.add_space(6.0);
        }

        if let Some(action) = clicked_tile {
            execute_tile_action(action, &mut s);
        }

        // Display Brightness slider card (optional)
        if s.cfg.show_display_slider {
            let disp_frame = egui::Frame::NONE
                .fill(Self::card_color(false))
                .corner_radius(CornerRadius::same(14))
                .stroke(Stroke::new(1.0, INNER_SEAM))
                .inner_margin(egui::Margin::symmetric(12, 8));
            disp_frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Display").size(12.0).strong().color(TEXT_PRIMARY));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}%", s.brightness))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
                let mut b = s.brightness as f32;
                if ui
                    .add(
                        egui::Slider::new(&mut b, 10.0..=100.0)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .changed()
                {
                    s.brightness = b.round() as u8;
                    self.pending_brightness = Some(s.brightness);
                }
            });
            ui.add_space(6.0);
        }

        // Sound Volume slider card (optional)
        if s.cfg.show_sound_slider {
            let snd_frame = egui::Frame::NONE
                .fill(Self::card_color(false))
                .corner_radius(CornerRadius::same(14))
                .stroke(Stroke::new(1.0, INNER_SEAM))
                .inner_margin(egui::Margin::symmetric(12, 8));
            snd_frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Sound").size(12.0).strong().color(TEXT_PRIMARY));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button(if s.muted { "Unmute" } else { "Mute" }).clicked() {
                            s.muted = !s.muted;
                            platform::volume_toggle_mute();
                        }
                        ui.label(
                            RichText::new(format!("{}%", s.volume))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
                let old_vol = s.volume as i32;
                let mut v = s.volume as f32;
                if ui
                    .add(
                        egui::Slider::new(&mut v, 0.0..=100.0)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .changed()
                {
                    let new_vol = v.round() as i32;
                    let diff_steps = (new_vol - old_vol) / 2;
                    if diff_steps != 0 {
                        platform::volume_step(diff_steps);
                    }
                    s.volume = new_vol.clamp(0, 100) as u8;
                }
            });
            ui.add_space(6.0);
        }

        // Full-width Hide Taskbar pill (zero Games option)
        let hide_frame = egui::Frame::NONE
            .fill(Self::card_color(s.cfg.hide_taskbar))
            .corner_radius(CornerRadius::same(12))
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
                    4.5,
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
                    .size(12.5)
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

        // Footer: Safe Restore badge + Edit + Settings + Quit
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(9.0, 9.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, OK_GREEN);
            ui.label(
                RichText::new("Taskbar Restore Ready")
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
    // Layout switches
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
                    .fill(Color32::from_rgba_unmultiplied(27, 36, 56, 200))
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
                                .desired_width(110.0)
                                .char_limit(18),
                        );
                        // Clickable color swatch dot to cycle presets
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
                .desired_width(30.0)
                .char_limit(2)
                .hint_text("G"),
        );
        ui.add(
            egui::TextEdit::singleline(new_label)
                .desired_width(105.0)
                .hint_text("Label"),
        );
        ui.add(
            egui::TextEdit::singleline(new_cmd)
                .desired_width(135.0)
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
        .corner_radius(CornerRadius::same(14))
        .stroke(Stroke::new(
            1.0,
            if *dnd_on { ACCENT_BLUE } else { INNER_SEAM },
        ))
        .inner_margin(egui::Margin::same(10));
    let dnd_resp = dnd_frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            ui.painter().circle_filled(
                r.center(),
                13.0,
                if *dnd_on {
                    ACCENT_BLUE
                } else {
                    Color32::from_rgb(50, 62, 86)
                },
            );
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "D",
                FontId::proportional(13.0),
                TEXT_PRIMARY,
            );
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(if *dnd_on {
                        "Do Not Disturb · On"
                    } else {
                        "Do Not Disturb · Off"
                    })
                    .size(12.0)
                    .strong()
                    .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Focus alerts muted")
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
            .fill(Color32::from_rgba_unmultiplied(44, 58, 86, 200))
            .stroke(Stroke::new(1.0, INNER_SEAM))
            .corner_radius(CornerRadius::same(8)),
    )
    .clicked()
}

fn draw_dock_viewport(ctx: &egui::Context, shared: &Arc<Mutex<SharedState>>) {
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
            let bar_h = base + 20.0;
            let bar_bottom = avail.bottom() - 4.0;
            let bar_top = bar_bottom - bar_h;
            let base_y = bar_bottom - 14.0;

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
                (cfg.opacity.clamp(0.45, 1.0) * 240.0).round() as u8
            } else {
                255
            };
            let shell =
                Color32::from_rgba_unmultiplied(SHELL_RGB[0], SHELL_RGB[1], SHELL_RGB[2], alpha);
            let radius = CornerRadius::same(cfg.corner_radius.min(22.0) as u8);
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
                        Stroke::new(1.0, OUTER_SEAM),
                    );
                    cursor_x += 16.0;
                }

                let scale = s.dock_scales[i];
                let size = base * scale;
                let cx = cursor_x + size * 0.5;
                let cy = base_y - size * 0.5 - (scale - 1.0) * 10.0;
                let icon_rect = Rect::from_center_size(pos2(cx, cy), vec2(size, size));
                cursor_x += size + gap;

                let (label, glyph, col, id_tag) = if i < total_apps {
                    let app = &cfg.pinned_apps[i];
                    (
                        app.name.as_str(),
                        app.glyph.as_str(),
                        Color32::from_rgb(app.color[0], app.color[1], app.color[2]),
                        Id::new(("dock_icon", i)),
                    )
                } else if i == total_apps {
                    (
                        "Downloads",
                        "DL",
                        Color32::from_rgb(46, 134, 193),
                        Id::new("dock_downloads"),
                    )
                } else {
                    (
                        "Recycle Bin",
                        "Bin",
                        Color32::from_rgb(76, 92, 118),
                        Id::new("dock_bin"),
                    )
                };

                let resp = ui.interact(icon_rect, id_tag, Sense::click());
                let cr = CornerRadius::same((size * 0.24).round() as u8);
                ui.painter().rect_filled(icon_rect, cr, col);
                if scale > 1.10 {
                    ui.painter().rect_stroke(
                        icon_rect.expand(1.5),
                        cr,
                        Stroke::new(1.4, ACCENT_BLUE),
                        StrokeKind::Inside,
                    );
                }
                let font_scale = if i < total_apps { 0.40 } else { 0.30 };
                ui.painter().text(
                    icon_rect.center(),
                    Align2::CENTER_CENTER,
                    glyph,
                    FontId::proportional((size * font_scale).round()),
                    TEXT_PRIMARY,
                );

                if i < total_apps {
                    let needle = label.to_lowercase();
                    let is_running = s.running.iter().any(|w| {
                        w.app_name.to_lowercase().contains(&needle)
                            || w.title.to_lowercase().contains(&needle)
                    });
                    if is_running {
                        ui.painter()
                            .circle_filled(pos2(cx, bar_rect.bottom() - 6.0), 2.5, ACCENT_BLUE);
                    }
                    if cfg.show_keycaps && i < 9 {
                        ui.painter().text(
                            pos2(cx, icon_rect.top() - 7.0),
                            Align2::CENTER_CENTER,
                            format!("{}", i + 1),
                            FontId::proportional(8.5),
                            Color32::from_rgba_unmultiplied(158, 174, 204, 165),
                        );
                    }
                }

                if resp.hovered() {
                    let tip_pos = pos2(cx, (icon_rect.top() - 13.0).max(avail.top() + 8.0));
                    ui.painter().text(
                        tip_pos,
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(11.5),
                        TEXT_PRIMARY,
                    );
                }
                if resp.clicked() {
                    if i < total_apps {
                        launch_idx = Some(i);
                    } else if i == total_apps {
                        platform::launch_target("shell:Downloads");
                    } else {
                        platform::launch_target("shell:RecycleBinFolder");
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
                                .fill(Color32::from_rgb(22, 30, 48))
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

fn conn_row(ui: &mut egui::Ui, glyph: &str, title: &str, sub: &str, active: bool) -> bool {
    let resp = ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
        ui.painter().circle_filled(
            r.center(),
            13.0,
            if active {
                ACCENT_BLUE
            } else {
                Color32::from_rgb(54, 66, 90)
            },
        );
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(12.0),
            TEXT_PRIMARY,
        );
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(12.0).strong().color(TEXT_PRIMARY));
            ui.label(RichText::new(sub).size(10.0).color(TEXT_MUTED));
        });
    });
    resp.response.interact(Sense::click()).clicked()
}

fn square_tile(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    active: bool,
    active_col: Color32,
) -> bool {
    let frame = egui::Frame::NONE
        .fill(GlassBarApp::card_color(active))
        .corner_radius(CornerRadius::same(13))
        .stroke(Stroke::new(
            1.0,
            if active { active_col } else { INNER_SEAM },
        ))
        .inner_margin(egui::Margin::symmetric(4, 8));
    let resp = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
            ui.painter().circle_filled(
                r.center(),
                11.0,
                if active {
                    active_col
                } else {
                    Color32::from_rgb(54, 66, 90)
                },
            );
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                glyph,
                FontId::proportional(11.0),
                TEXT_PRIMARY,
            );
            ui.add_space(2.0);
            ui.label(RichText::new(label).size(10.5).color(TEXT_PRIMARY));
        });
    });
    resp.response.interact(Sense::click()).clicked()
}

fn main() -> eframe::Result<()> {
    let screen = platform::screen_metrics();
    let bar_w = (screen.width - 24.0).clamp(600.0, 1280.0);

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("GlassBarRS TopBar")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_taskbar(false)
            .with_position(pos2(12.0, 8.0))
            .with_inner_size(vec2(bar_w, 38.0)),
        ..Default::default()
    };

    eframe::run_native(
        "GlassBarRS TopBar",
        options,
        Box::new(|cc| Ok(Box::new(GlassBarApp::new(cc)))),
    )
}
