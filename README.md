# GlassBarRS v0.1

Ultra-lightweight **Glassline-inspired** Windows 11 menu bar and floating dock written in pure Rust (`eframe`/`egui` 0.31 + Win32), styled in **Ambient Translucent Mica**.

## Features (v0.1)
- **Top Glass Menu Bar**: active app title + `Min` / `Max` / `Quit`, `Flow` launcher button, Wi-Fi / Volume / Battery / Clock.
- **Glassline-Style Bento Control Center**: Wi-Fi / Bluetooth / Airplane card, Do Not Disturb (`Focus alerts muted`), Night Light, Keep Awake (real Win32 execution state), Display brightness slider (WMI), Sound volume slider (`VK_VOLUME_*`), full-width **Hide Taskbar** pill, **Taskbar Restore Ready** badge, Settings, and Quit. *(No Games option.)*
- **Bottom Glass Dock**: pinned apps, running dots, `1`–`9` keycap hints, cosine-bell hover magnification wave (`DOCK_WAVE_RADIUS`, `DOCK_MAX_EXTRA_SCALE` in `src/main.rs`), middle-click close, right-click quick menu, Downloads & Recycle Bin.
- **Safe Taskbar Hide & Auto-Restore**: hides the taskbar via Windows' own `SHAppBarMessage` auto-hide flag and restores it automatically on quit or exit.
- **Settings Window**: Appearance (`Mica`, opacity, corner radius, icon size, hover wave, top/bottom position), Taskbar & Safety (`Start with Windows`, `Restore Taskbar Now`), and Pinned Apps manager.

## Build via GitHub Actions
1. Create a new GitHub repo (e.g., `GlassBar-RS`).
2. Upload the contents of this zip (including `.github/workflows/build.yml`).
3. Open **Actions** → wait for `build-windows` to finish → download **GlassBarRS-windows-x64**.
