//! Monitors and setting wallpapers through `IDesktopWallpaper` (section 9.4).

use std::path::Path;

use serde::Serialize;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{DESKTOP_SLIDESHOW_STATE, DSS_SLIDESHOW, DWPOS_FILL, DWPOS_SPAN, DesktopWallpaper, IDesktopWallpaper};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_NORMAL, SendMessageTimeoutW};
use windows::core::{PCWSTR, PWSTR, w};

use crate::paths::wide_long;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Monitor {
    /// Device path from `GetMonitorDevicePathAt`.
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub struct Desktop {
    dw: IDesktopWallpaper,
}

impl Desktop {
    pub fn new() -> windows::core::Result<Desktop> {
        // The Windows wallpaper position is left alone: the picture is rendered at the exact monitor size,
        // so "fill", "fit", "stretch", "center" and "tile" all show it the same way
        let dw: IDesktopWallpaper = unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)? };
        Ok(Desktop { dw })
    }

    /// Whether the object still responds. It lives in the Explorer process, so after Explorer restarts
    /// every call returns an error and the object has to be created again.
    pub fn alive(&self) -> bool {
        unsafe { self.dw.GetMonitorDevicePathCount() }.is_ok()
    }

    /// The "span" position stretches one picture over all monitors, and separate pictures per monitor do
    /// not work with it. Only this one is replaced, with "fill". Returns whether it was replaced.
    pub fn fix_span(&self) -> bool {
        unsafe {
            if self.dw.GetPosition().is_ok_and(|p| p == DWPOS_SPAN) {
                return self.dw.SetPosition(DWPOS_FILL).is_ok();
            }
        }
        false
    }

    /// Connected monitors. Disconnected ones (they have no rectangle) are skipped.
    pub fn monitors(&self) -> Vec<Monitor> {
        let mut out = Vec::new();
        unsafe {
            let count = self.dw.GetMonitorDevicePathCount().unwrap_or(0);
            for i in 0..count {
                let Ok(p) = self.dw.GetMonitorDevicePathAt(i) else { continue };
                let id = take_pwstr(p);
                let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
                let Ok(r) = self.dw.GetMonitorRECT(PCWSTR(wide.as_ptr())) else { continue };
                let (w, h) = ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32);
                if w == 0 || h == 0 {
                    continue;
                }
                out.push(Monitor { id, x: r.left, y: r.top, width: w, height: h });
            }
        }
        out
    }

    pub fn set(&self, monitor_id: &str, path: &Path) -> windows::core::Result<()> {
        let id: Vec<u16> = monitor_id.encode_utf16().chain(Some(0)).collect();
        // The real file path: if the program was started from an MSIX package, its AppData is redirected
        // to the package folder, and Explorer cannot find the file by the original path (error 0x80070002)
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        // Explorer does not need the \\?\ prefix for a short path. It is removed only from paths like
        // \\?\C:\…: a network path \\?\UNC\… would become invalid without it.
        let mut p: Vec<u16> = wide_long(&real);
        let drive_path = p.len() > 6 && p[..4] == [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16] && p[5] == b':' as u16;
        if drive_path && p.len() < 250 {
            p.drain(..4);
        }
        enable_fade();
        unsafe { self.dw.SetWallpaper(PCWSTR(id.as_ptr()), PCWSTR(p.as_ptr())) }
    }

    pub fn get(&self, monitor_id: &str) -> Option<String> {
        let id: Vec<u16> = monitor_id.encode_utf16().chain(Some(0)).collect();
        unsafe { self.dw.GetWallpaper(PCWSTR(id.as_ptr())).ok().map(|p| take_pwstr(p)) }
    }

    /// Whether the built-in Windows slideshow is on. DSS_ENABLED only means that a slideshow is
    /// allowed; whether one is set up now is shown by DSS_SLIDESHOW.
    pub fn slideshow_enabled(&self) -> bool {
        unsafe { self.dw.GetStatus().map(|s: DESKTOP_SLIDESHOW_STATE| s.0 & DSS_SLIDESHOW.0 != 0).unwrap_or(false) }
    }
}

/// Turns on the smooth wallpaper change used by the Windows slideshow. Without it `SetWallpaper`
/// switches the picture instantly. The undocumented message 0x52C asks the desktop window `Progman`
/// to create a `WorkerW` layer, through which Explorer fades the new wallpaper in over the old one.
/// The layer is lost when Explorer restarts, so the message is sent before every change: if the
/// layer already exists, Explorer replies at once. There is no fade if animation effects are off
/// in Windows (Settings → Accessibility → Visual effects).
fn enable_fade() {
    unsafe {
        let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) else { return };
        // A timeout, so that a hung Explorer does not stop the core thread
        let _ = SendMessageTimeoutW(progman, 0x52C, WPARAM(0), LPARAM(0), SMTO_NORMAL, 500, None);
    }
}

unsafe fn take_pwstr(p: PWSTR) -> String {
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}
