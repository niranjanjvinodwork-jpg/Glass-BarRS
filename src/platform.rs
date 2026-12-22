use std::process::Command;

#[derive(Debug, Clone)]
pub struct RunningWindow {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub app_name: String,
}

#[derive(Debug, Clone, Copy)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: bool,
    pub present: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ScreenMetrics {
    pub width: f32,
    pub height: f32,
}

pub struct ExtractedIcon {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub const APP_RUN_NAME: &str = "GlassBarRS";

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::Power::{
        GetSystemPowerStatus, SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED,
        ES_SYSTEM_REQUIRED, SYSTEM_POWER_STATUS,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_SZ,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        keybd_event, KEYEVENTF_KEYUP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
    };
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE,
        APPBARDATA,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, EnumWindows, FindWindowW, GetForegroundWindow, GetIconInfo, GetSystemMetrics, IsZoomed,
        GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow,
        SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow, GWL_EXSTYLE, HICON, ICONINFO,
        LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
        SW_SHOW, WM_CLOSE, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const THEME_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    static TASKBAR_HIDDEN_BY_US: AtomicBool = AtomicBool::new(false);
    static ORIGINAL_AUTOHIDE: AtomicBool = AtomicBool::new(false);
    static ORIGINAL_CAPTURED: AtomicBool = AtomicBool::new(false);

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn screen_metrics() -> ScreenMetrics {
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(1280) as f32;
            let h = GetSystemMetrics(SM_CYSCREEN).max(720) as f32;
            ScreenMetrics { width: w, height: h }
        }
    }

    pub fn battery_info() -> BatteryInfo {
        let mut status = SYSTEM_POWER_STATUS {
            ACLineStatus: 0,
            BatteryFlag: 0,
            BatteryLifePercent: 255,
            SystemStatusFlag: 0,
            BatteryLifeTime: 0,
            BatteryFullLifeTime: 0,
        };
        let ok = unsafe { GetSystemPowerStatus(&mut status) };
        if ok == 0 || status.BatteryFlag == 128 || status.BatteryLifePercent == 255 {
            return BatteryInfo {
                percent: 100,
                charging: true,
                present: false,
            };
        }
        BatteryInfo {
            percent: status.BatteryLifePercent.min(100),
            charging: status.ACLineStatus == 1,
            present: true,
        }
    }

    /// Resolve common Windows 11 app executables so real icons always load even from short names.
    fn resolve_icon_source(target: &str) -> (String, i32) {
        let low = target.to_lowercase();
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let appdata = std::env::var("APPDATA").unwrap_or_default();

        let candidates: Vec<String> = if low == "explorer.exe" || low.contains("explorer") {
            vec!["C:\\Windows\\explorer.exe".into()]
        } else if low == "chrome.exe" || low.contains("chrome") {
            vec![
                "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe".into(),
                "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe".into(),
                format!("{}\\Google\\Chrome\\Application\\chrome.exe", local),
            ]
        } else if low == "code" || low.contains("vscode") || low.contains("vs code") {
            vec![
                format!("{}\\Programs\\Microsoft VS Code\\Code.exe", local),
                "C:\\Program Files\\Microsoft VS Code\\Code.exe".into(),
            ]
        } else if low == "wt.exe" || low.contains("terminal") {
            vec![
                format!("{}\\Microsoft\\WindowsApps\\wt.exe", local),
                "C:\\Windows\\System32\\cmd.exe".into(),
            ]
        } else if low.contains("spotify") {
            vec![
                format!("{}\\Spotify\\Spotify.exe", appdata),
                format!("{}\\Microsoft\\WindowsApps\\Spotify.exe", local),
            ]
        } else if low == "notepad.exe" || low.contains("notepad") {
            vec!["C:\\Windows\\System32\\notepad.exe".into()]
        } else if low == "ms-settings:" || low.contains("settings") {
            return ("C:\\Windows\\System32\\shell32.dll".into(), 316);
        } else if low == "shell:downloads" {
            return ("C:\\Windows\\System32\\imageres.dll".into(), 175);
        } else if low == "shell:recyclebinfolder" {
            return ("C:\\Windows\\System32\\shell32.dll".into(), 31);
        } else {
            vec![target.to_string()]
        };

        for c in candidates {
            if Path::new(&c).exists() {
                return (c, 0);
            }
        }
        (target.to_string(), 0)
    }

    pub fn extract_app_icon(target: &str) -> Option<ExtractedIcon> {
        let (path, idx) = resolve_icon_source(target);
        let wide = to_wide(&path);
        unsafe {
            let mut large: HICON = std::ptr::null_mut();
            let count = ExtractIconExW(wide.as_ptr(), idx, &mut large, std::ptr::null_mut(), 1);
            if count == 0 || large.is_null() {
                return None;
            }
            let result = icon_to_rgba(large);
            DestroyIcon(large);
            result
        }
    }

    unsafe fn icon_to_rgba(hicon: HICON) -> Option<ExtractedIcon> {
        let mut info = ICONINFO {
            fIcon: 0,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: std::ptr::null_mut(),
            hbmColor: std::ptr::null_mut(),
        };
        if GetIconInfo(hicon, &mut info) == 0 {
            return None;
        }
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() {
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
            return None;
        }

        let size: usize = 32;
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed(); 1],
        };

        let mut buf = vec![0u8; size * size * 4];
        let bitmap = if !info.hbmColor.is_null() {
            info.hbmColor
        } else {
            info.hbmMask
        };
        let rows = GetDIBits(
            hdc,
            bitmap,
            0,
            size as u32,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        DeleteDC(hdc);
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask);
        }
        if rows == 0 {
            return None;
        }

        // Convert BGRA -> RGBA and guard against all-zero alpha icons
        let mut any_alpha = false;
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            if px[3] > 0 {
                any_alpha = true;
            }
        }
        if !any_alpha {
            for px in buf.chunks_exact_mut(4) {
                if px[0] > 0 || px[1] > 0 || px[2] > 0 {
                    px[3] = 255;
                }
            }
        }

        Some(ExtractedIcon {
            width: size,
            height: size,
            rgba: buf,
        })
    }

    pub fn set_keep_awake(enabled: bool) {
        unsafe {
            if enabled {
                SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
            } else {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }

    pub fn is_dark_mode() -> bool {
        let sub = to_wide(THEME_KEY);
        let name = to_wide("AppsUseLightTheme");
        let mut hkey = std::ptr::null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
                return true;
            }
            let mut val: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let status = RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut val as *mut u32 as *mut u8,
                &mut size,
            );
            RegCloseKey(hkey);
            if status == 0 {
                val == 0
            } else {
                true
            }
        }
    }

    pub fn set_dark_mode(dark: bool) {
        let sub = to_wide(THEME_KEY);
        let apps_name = to_wide("AppsUseLightTheme");
        let sys_name = to_wide("SystemUsesLightTheme");
        let val: u32 = if dark { 0 } else { 1 };
        let mut hkey = std::ptr::null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_WRITE, &mut hkey) != 0 {
                return;
            }
            let bytes = val.to_le_bytes();
            RegSetValueExW(
                hkey,
                apps_name.as_ptr(),
                0,
                REG_DWORD,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
            RegSetValueExW(
                hkey,
                sys_name.as_ptr(),
                0,
                REG_DWORD,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
            RegCloseKey(hkey);
        }
    }

    pub fn lock_workstation() {
        std::thread::spawn(|| {
            let _ = Command::new("rundll32.exe")
                .args(["user32.dll,LockWorkStation"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        });
    }

    pub fn apply_window_opacity(hwnd_raw: isize, opacity: f32) {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = hwnd_raw as HWND;
        let alpha = (opacity.clamp(0.45, 1.0) * 255.0).round() as u8;
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if (ex & (WS_EX_LAYERED as isize)) == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_LAYERED as isize));
            }
            SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
        }
    }

    pub fn find_window_by_title(title: &str) -> isize {
        let wide = to_wide(title);
        unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) as isize }
    }

    pub fn set_taskbar_hidden(hide: bool) {
        let tray_class = to_wide("Shell_TrayWnd");
        let secondary_class = to_wide("Shell_SecondaryTrayWnd");
        unsafe {
            let hwnd = FindWindowW(tray_class.as_ptr(), std::ptr::null());
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                uCallbackMessage: 0,
                uEdge: 0,
                rc: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                lParam: 0,
            };

            if !ORIGINAL_CAPTURED.swap(true, Ordering::SeqCst) {
                let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
                ORIGINAL_AUTOHIDE.store((state & (ABS_AUTOHIDE as usize)) != 0, Ordering::SeqCst);
            }

            if hide {
                abd.lParam = (ABS_AUTOHIDE | ABS_ALWAYSONTOP) as isize;
                SHAppBarMessage(ABM_SETSTATE, &mut abd);
                if !hwnd.is_null() {
                    ShowWindow(hwnd, SW_HIDE);
                }
                let sec = FindWindowW(secondary_class.as_ptr(), std::ptr::null());
                if !sec.is_null() {
                    ShowWindow(sec, SW_HIDE);
                }
                TASKBAR_HIDDEN_BY_US.store(true, Ordering::SeqCst);
            } else {
                restore_taskbar();
            }
        }
    }

    pub fn restore_taskbar() {
        let tray_class = to_wide("Shell_TrayWnd");
        let secondary_class = to_wide("Shell_SecondaryTrayWnd");
        unsafe {
            let hwnd = FindWindowW(tray_class.as_ptr(), std::ptr::null());
            let was_auto = ORIGINAL_AUTOHIDE.load(Ordering::SeqCst);
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                uCallbackMessage: 0,
                uEdge: 0,
                rc: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                lParam: if was_auto {
                    (ABS_AUTOHIDE | ABS_ALWAYSONTOP) as isize
                } else {
                    ABS_ALWAYSONTOP as isize
                },
            };
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_SHOW);
            }
            let sec = FindWindowW(secondary_class.as_ptr(), std::ptr::null());
            if !sec.is_null() {
                ShowWindow(sec, SW_SHOW);
            }
            TASKBAR_HIDDEN_BY_US.store(false, Ordering::SeqCst);
        }
    }

    pub fn is_foreground_fullscreen() -> bool {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return false;
            }
            let zoomed = IsZoomed(hwnd) != 0;
            let len = GetWindowTextLengthW(hwnd);
            if len > 0 {
                let mut buf = vec![0u16; (len + 1) as usize];
                let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
                if copied > 0 {
                    let title = OsString::from_wide(&buf[..copied as usize])
                        .to_string_lossy()
                        .to_string();
                    if title.starts_with("GlassBarRS")
                        || title == "Program Manager"
                        || title == "Windows Input Experience"
                    {
                        return false;
                    }
                }
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rc) == 0 {
                return false;
            }
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            zoomed || (w >= sw - 8 && h >= sh - 48)
        }
    }

    pub fn get_active_window() -> Option<RunningWindow> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return None;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
            if copied <= 0 {
                return None;
            }
            let title = OsString::from_wide(&buf[..copied as usize])
                .to_string_lossy()
                .to_string();
            if title.starts_with("GlassBarRS") {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let app_name = extract_app_name(&title);
            Some(RunningWindow {
                hwnd: hwnd as isize,
                pid,
                title,
                app_name,
            })
        }
    }

    fn extract_app_name(title: &str) -> String {
        for sep in [" - ", " — ", " | "] {
            if let Some(last) = title.rsplit(sep).next() {
                let trimmed = last.trim();
                if !trimmed.is_empty() && trimmed.len() <= 24 {
                    return trimmed.to_string();
                }
            }
        }
        title.chars().take(20).collect()
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if (ex & (WS_EX_TOOLWINDOW as isize)) != 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        if copied <= 0 {
            return 1;
        }
        let title = OsString::from_wide(&buf[..copied as usize])
            .to_string_lossy()
            .to_string();
        if title.is_empty()
            || title.starts_with("GlassBarRS")
            || title == "Program Manager"
            || title == "Windows Input Experience"
        {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let list = &mut *(lparam as *mut Vec<RunningWindow>);
        list.push(RunningWindow {
            hwnd: hwnd as isize,
            pid,
            app_name: extract_app_name(&title),
            title,
        });
        1
    }

    pub fn list_running_windows() -> Vec<RunningWindow> {
        let mut out: Vec<RunningWindow> = Vec::new();
        unsafe {
            EnumWindows(Some(enum_cb), &mut out as *mut Vec<RunningWindow> as LPARAM);
        }
        out
    }

    pub fn focus_window(hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = hwnd_raw as HWND;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }

    pub fn minimize_window(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            unsafe {
                ShowWindow(hwnd_raw as HWND, SW_MINIMIZE);
            }
        }
    }

    pub fn toggle_maximize_window(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            unsafe {
                ShowWindow(hwnd_raw as HWND, SW_MAXIMIZE);
            }
        }
    }

    pub fn close_window(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_CLOSE, 0, 0);
            }
        }
    }

    pub fn force_kill_pid(pid: u32) {
        if pid == 0 {
            return;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !handle.is_null() {
                TerminateProcess(handle, 1);
            }
        }
    }

    pub fn volume_step(delta: i32) {
        let vk = if delta >= 0 {
            VK_VOLUME_UP
        } else {
            VK_VOLUME_DOWN
        };
        let steps = delta.abs().min(10);
        unsafe {
            for _ in 0..steps {
                keybd_event(vk as u8, 0, 0, 0);
                keybd_event(vk as u8, 0, KEYEVENTF_KEYUP, 0);
            }
        }
    }

    pub fn volume_toggle_mute() {
        unsafe {
            keybd_event(VK_VOLUME_MUTE as u8, 0, 0, 0);
            keybd_event(VK_VOLUME_MUTE as u8, 0, KEYEVENTF_KEYUP, 0);
        }
    }

    /// Read live Windows display brightness percentage (0-100) via WMI.
    pub fn read_brightness_percent() -> Option<u8> {
        let ps = "$b = (Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty CurrentBrightness); if ($null -eq $b) { $b = (Get-WmiObject -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty CurrentBrightness) }; Write-Output $b";
        let out = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        s.parse::<u8>().ok().map(|v| v.clamp(0, 100))
    }

    /// Read live Windows master volume percentage & mute state via CoreAudio (only called when Control Center is open).
    pub fn read_volume_and_mute() -> Option<(u8, bool)> {
        let ps = r#"
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
[Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioEndpointVolume {
  int f0(); int f1(); int f2(); int f3(); int f4(); int f5();
  int GetMasterVolumeLevelScalar(out float pfLevel);
  int f7(); int f8(); int f9(); int f10(); int f11();
  int GetMute(out bool pbMute);
}
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid iid, int clsCtx, IntPtr p, out IAudioEndpointVolume vol); }
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int f0(); int GetDefaultAudioEndpoint(int df, int role, out IMMDevice dev); }
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator {}
public class VolReader {
  public static string Read() {
    var en = (IMMDeviceEnumerator)(new MMDeviceEnumerator());
    IMMDevice dev; en.GetDefaultAudioEndpoint(0, 1, out dev);
    Guid iid = typeof(IAudioEndpointVolume).GUID;
    IAudioEndpointVolume vol; dev.Activate(ref iid, 23, IntPtr.Zero, out vol);
    float lvl; vol.GetMasterVolumeLevelScalar(out lvl);
    bool mute; vol.GetMute(out mute);
    return Math.Round(lvl * 100) + "," + (mute ? "1" : "0");
  }
}
'@
[VolReader]::Read()
"#;
        let out = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let mut parts = s.split(',');
        let vol = parts.next()?.trim().parse::<u8>().ok()?.min(100);
        let muted = parts.next()?.trim() == "1";
        Some((vol, muted))
    }

    fn hw_worker_tx() -> &'static std::sync::mpsc::Sender<String> {
        use std::io::Write;
        use std::process::Stdio;
        use std::sync::{mpsc, OnceLock};

        static TX: OnceLock<mpsc::Sender<String>> = OnceLock::new();
        TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<String>();
            std::thread::spawn(move || {
                let init = r#"
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
[Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioEndpointVolume {
  int f0(); int f1(); int f2(); int f3();
  int SetMasterVolumeLevelScalar(float fLevel, Guid ctx);
  int f5();
  int GetMasterVolumeLevelScalar(out float pfLevel);
  int f7(); int f8(); int f9(); int f10(); int f11();
  int GetMute(out bool pbMute);
}
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid iid, int clsCtx, IntPtr p, out IAudioEndpointVolume vol); }
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int f0(); int GetDefaultAudioEndpoint(int df, int role, out IMMDevice dev); }
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator {}
public class FastVol {
  static IAudioEndpointVolume GetVol() {
    var en = (IMMDeviceEnumerator)(new MMDeviceEnumerator());
    IMMDevice dev; en.GetDefaultAudioEndpoint(0, 1, out dev);
    Guid iid = typeof(IAudioEndpointVolume).GUID;
    IAudioEndpointVolume vol; dev.Activate(ref iid, 23, IntPtr.Zero, out vol);
    return vol;
  }
  public static void Set(float v) { GetVol().SetMasterVolumeLevelScalar(v, Guid.Empty); }
}
'@
$brObj = $null
try { $brObj = Get-WmiObject -Namespace root/WMI -Class WmiMonitorBrightnessMethods -ErrorAction SilentlyContinue | Select-Object -First 1 } catch {}
while ($null -ne ($line = [Console]::In.ReadLine())) {
  if ($line.StartsWith("V ")) {
    try { [FastVol]::Set([float]::Parse($line.Substring(2), [System.Globalization.CultureInfo]::InvariantCulture)) } catch {}
  } elseif ($line.StartsWith("B ")) {
    try {
      $val = [int]$line.Substring(2)
      if ($null -eq $brObj) { $brObj = Get-WmiObject -Namespace root/WMI -Class WmiMonitorBrightnessMethods -ErrorAction SilentlyContinue | Select-Object -First 1 }
      if ($null -ne $brObj) { $null = $brObj.WmiSetBrightness(1, $val) }
    } catch {}
  }
}
"#;
                if let Ok(mut child) = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", init])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        for cmd in rx {
                            if writeln!(stdin, "{}", cmd).is_err() {
                                break;
                            }
                            let _ = stdin.flush();
                        }
                    }
                }
            });
            tx
        })
    }

    pub fn set_volume_percent(percent: u8) {
        let p = (percent.clamp(0, 100) as f32) / 100.0;
        let _ = hw_worker_tx().send(format!("V {:.3}", p));
    }

    pub fn set_brightness_percent(percent: u8) {
        let p = percent.clamp(5, 100);
        let _ = hw_worker_tx().send(format!("B {}", p));
    }

    pub fn open_start_menu() {
        unsafe {
            keybd_event(0x5B, 0, 0, 0); // VK_LWIN down
            keybd_event(0x5B, 0, KEYEVENTF_KEYUP, 0); // VK_LWIN up
        }
    }

    pub fn launch_target(target: &str) {
        if target.eq_ignore_ascii_case("start") {
            open_start_menu();
            return;
        }
        let target = target.to_string();
        std::thread::spawn(move || {
            let _ = Command::new("cmd")
                .args(["/C", "start", "", &target])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        });
    }

    pub fn is_autostart_enabled() -> bool {
        let sub = to_wide(RUN_KEY);
        let name = to_wide(APP_RUN_NAME);
        let mut hkey = std::ptr::null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
                return false;
            }
            let mut size = 0u32;
            let status = RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            );
            RegCloseKey(hkey);
            status == 0 && size > 0
        }
    }

    pub fn set_autostart(enabled: bool) {
        let sub = to_wide(RUN_KEY);
        let name = to_wide(APP_RUN_NAME);
        let mut hkey = std::ptr::null_mut();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_WRITE, &mut hkey) != 0 {
                return;
            }
            if enabled {
                if let Ok(exe) = std::env::current_exe() {
                    let val = format!("\"{}\"", exe.to_string_lossy());
                    let wide = to_wide(&val);
                    RegSetValueExW(
                        hkey,
                        name.as_ptr(),
                        0,
                        REG_SZ,
                        wide.as_ptr() as *const u8,
                        (wide.len() * 2) as u32,
                    );
                }
            } else {
                RegDeleteValueW(hkey, name.as_ptr());
            }
            RegCloseKey(hkey);
        }
    }
}

#[cfg(not(windows))]
mod win {
    use super::*;

    pub fn screen_metrics() -> ScreenMetrics {
        ScreenMetrics {
            width: 1366.0,
            height: 768.0,
        }
    }
    pub fn battery_info() -> BatteryInfo {
        BatteryInfo {
            percent: 84,
            charging: false,
            present: true,
        }
    }
    pub fn extract_app_icon(_target: &str) -> Option<ExtractedIcon> {
        None
    }
    pub fn set_keep_awake(_enabled: bool) {}
    pub fn is_dark_mode() -> bool {
        true
    }
    pub fn set_dark_mode(_dark: bool) {}
    pub fn lock_workstation() {}
    pub fn apply_window_opacity(_hwnd_raw: isize, _opacity: f32) {}
    pub fn find_window_by_title(_title: &str) -> isize {
        0
    }
    pub fn set_taskbar_hidden(_hide: bool) {}
    pub fn restore_taskbar() {}
    pub fn is_foreground_fullscreen() -> bool {
        false
    }
    pub fn get_active_window() -> Option<RunningWindow> {
        Some(RunningWindow {
            hwnd: 1,
            pid: 0,
            title: "Google Chrome".into(),
            app_name: "Chrome".into(),
        })
    }
    pub fn list_running_windows() -> Vec<RunningWindow> {
        vec![]
    }
    pub fn focus_window(_hwnd_raw: isize) {}
    pub fn minimize_window(_hwnd_raw: isize) {}
    pub fn toggle_maximize_window(_hwnd_raw: isize) {}
    pub fn close_window(_hwnd_raw: isize) {}
    pub fn force_kill_pid(_pid: u32) {}
    pub fn volume_step(_delta: i32) {}
    pub fn volume_toggle_mute() {}
    pub fn read_brightness_percent() -> Option<u8> {
        None
    }
    pub fn read_volume_and_mute() -> Option<(u8, bool)> {
        None
    }
    pub fn set_volume_percent(_percent: u8) {}
    pub fn set_brightness_percent(_percent: u8) {}
    pub fn open_start_menu() {}
    pub fn launch_target(_target: &str) {}
    pub fn is_autostart_enabled() -> bool {
        false
    }
    pub fn set_autostart(_enabled: bool) {}
}

pub use win::*;
