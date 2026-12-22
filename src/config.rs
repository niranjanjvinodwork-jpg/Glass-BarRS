use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinnedApp {
    pub name: String,
    pub path: String,
    pub glyph: String,
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum TileAction {
    KeepAwake,
    MuteToggle,
    DarkModeToggle,
    LockPc,
    HideTaskbarToggle,
    Screenshot,
    TaskManager,
    Calculator,
    TouchKeyboard,
    OpenUri(String),
    LaunchApp(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickTile {
    pub id: String,
    pub label: String,
    pub glyph: String,
    pub color: [u8; 3],
    pub enabled: bool,
    pub action: TileAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub mica_enabled: bool,
    pub opacity: f32,
    pub corner_radius: f32,
    pub dock_icon_size: f32,
    pub hover_wave: bool,
    pub bar_at_top: bool,
    pub hide_taskbar: bool,
    pub show_keycaps: bool,
    pub show_connectivity_card: bool,
    pub show_display_slider: bool,
    pub show_sound_slider: bool,
    pub tile_columns: usize,
    pub quick_tiles: Vec<QuickTile>,
    pub pinned_apps: Vec<PinnedApp>,
}

pub fn default_quick_tiles() -> Vec<QuickTile> {
    vec![
        QuickTile {
            id: "night_light".into(),
            label: "Night Light".into(),
            glyph: "N".into(),
            color: [245, 176, 65],
            enabled: true,
            action: TileAction::OpenUri("ms-settings:nightlight".into()),
        },
        QuickTile {
            id: "keep_awake".into(),
            label: "Keep Awake".into(),
            glyph: "K".into(),
            color: [56, 152, 245],
            enabled: true,
            action: TileAction::KeepAwake,
        },
        QuickTile {
            id: "dark_mode".into(),
            label: "Dark Mode".into(),
            glyph: "D".into(),
            color: [139, 118, 248],
            enabled: true,
            action: TileAction::DarkModeToggle,
        },
        QuickTile {
            id: "screenshot".into(),
            label: "Snip".into(),
            glyph: "S".into(),
            color: [62, 208, 134],
            enabled: true,
            action: TileAction::Screenshot,
        },
        QuickTile {
            id: "mute".into(),
            label: "Mute".into(),
            glyph: "M".into(),
            color: [239, 98, 98],
            enabled: true,
            action: TileAction::MuteToggle,
        },
        QuickTile {
            id: "lock_pc".into(),
            label: "Lock PC".into(),
            glyph: "L".into(),
            color: [239, 98, 98],
            enabled: true,
            action: TileAction::LockPc,
        },
        QuickTile {
            id: "task_mgr".into(),
            label: "Task Mgr".into(),
            glyph: "T".into(),
            color: [62, 208, 134],
            enabled: false,
            action: TileAction::TaskManager,
        },
        QuickTile {
            id: "calc".into(),
            label: "Calc".into(),
            glyph: "+=".into(),
            color: [108, 130, 166],
            enabled: false,
            action: TileAction::Calculator,
        },
        QuickTile {
            id: "hotspot".into(),
            label: "Hotspot".into(),
            glyph: "H".into(),
            color: [56, 152, 245],
            enabled: false,
            action: TileAction::OpenUri("ms-settings:network-mobilehotspot".into()),
        },
        QuickTile {
            id: "vpn".into(),
            label: "VPN".into(),
            glyph: "V".into(),
            color: [139, 118, 248],
            enabled: false,
            action: TileAction::OpenUri("ms-settings:network-vpn".into()),
        },
        QuickTile {
            id: "power".into(),
            label: "Power".into(),
            glyph: "P".into(),
            color: [245, 176, 65],
            enabled: false,
            action: TileAction::OpenUri("ms-settings:powersleep".into()),
        },
        QuickTile {
            id: "touch_kb".into(),
            label: "Touch KB".into(),
            glyph: "KB".into(),
            color: [108, 130, 166],
            enabled: false,
            action: TileAction::TouchKeyboard,
        },
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            mica_enabled: true,
            opacity: 0.84,
            corner_radius: 18.0,
            dock_icon_size: 46.0,
            hover_wave: true,
            bar_at_top: true,
            hide_taskbar: true,
            show_keycaps: false,
            show_connectivity_card: true,
            show_display_slider: true,
            show_sound_slider: true,
            tile_columns: 3,
            quick_tiles: default_quick_tiles(),
            pinned_apps: vec![
                PinnedApp {
                    name: "Explorer".into(),
                    path: "explorer.exe".into(),
                    glyph: "E".into(),
                    color: [244, 188, 66],
                },
                PinnedApp {
                    name: "Chrome".into(),
                    path: "chrome.exe".into(),
                    glyph: "C".into(),
                    color: [66, 133, 244],
                },
                PinnedApp {
                    name: "VS Code".into(),
                    path: "code".into(),
                    glyph: "V".into(),
                    color: [56, 152, 245],
                },
                PinnedApp {
                    name: "Terminal".into(),
                    path: "wt.exe".into(),
                    glyph: ">_".into(),
                    color: [74, 86, 112],
                },
                PinnedApp {
                    name: "Spotify".into(),
                    path: "spotify".into(),
                    glyph: "S".into(),
                    color: [34, 197, 94],
                },
                PinnedApp {
                    name: "Notepad".into(),
                    path: "notepad.exe".into(),
                    glyph: "N".into(),
                    color: [120, 178, 224],
                },
            ],
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    let dirs = ProjectDirs::from("com", "glassbarrs", "GlassBarRS")?;
    Some(dirs.config_dir().join("config.json"))
}

pub fn load_config() -> AppConfig {
    if let Some(path) = config_path() {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                if cfg.quick_tiles.is_empty() {
                    cfg.quick_tiles = default_quick_tiles();
                }
                if !(2..=4).contains(&cfg.tile_columns) {
                    cfg.tile_columns = 3;
                }
                return cfg;
            }
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) {
    if let Some(path) = config_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(cfg) {
            let _ = fs::write(path, raw);
        }
    }
}
