//! Native Windows (Win32 / DWM / COM Shell) helpers for QuickShare+.

use std::ffi::OsStr;
use std::io::Cursor;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::ColorType;
use tauri::window::{Effect, EffectsBuilder};
use tauri::WebviewWindow;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{S_FALSE, S_OK, SIZE};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND, POINT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_HDROP};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Shell::DROPFILES;
use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Strip Windows `\\?\` / `\\?\UNC\` verbatim prefixes before passing paths to legacy Win32/Shell
/// APIs (`PlaySoundW`, `SHCreateItemFromParsingName`, `CF_HDROP`, Explorer) that reject them.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    qsp_core::safety::normalize_for_prefix(path)
}

/// Whether the app runs from an MSIX package (the Microsoft Store build).
pub fn is_packaged() -> bool {
    use windows_sys::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    let mut len = 0u32;
    // SAFETY: a zero length with a null buffer only asks whether there is a package name.
    unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) != APPMODEL_ERROR_NO_PACKAGE }
}

fn read_personalize_dword(value_name: &str) -> Option<u32> {
    let subkey = to_wide_null(OsStr::new(
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
    ));
    let val = to_wide_null(OsStr::new(value_name));
    let mut data: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(data)
}

/// Returns true when the Windows taskbar is configured to use a light theme.
pub fn is_light_taskbar() -> bool {
    read_personalize_dword("SystemUsesLightTheme") == Some(1)
}

/// Returns true when Windows apps are configured to use dark mode.
pub fn is_dark_app_theme() -> bool {
    read_personalize_dword("AppsUseLightTheme") == Some(0)
}

/// Apply Windows 11 rounded corners, initial dark title bar, and native Mica/Acrylic backdrop.
/// Safely no-ops on Windows 10 where those effects are unsupported.
pub fn apply_window_backdrop(win: &WebviewWindow, is_main: bool, dark_mode: bool) {
    if let Ok(hwnd) = win.hwnd() {
        let use_dark: i32 = i32::from(dark_mode);
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd.0 as HWND,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&use_dark as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
        if !is_main {
            let corner_pref: u32 = DWMWCP_ROUND as u32;
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd.0 as HWND,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    (&corner_pref as *const u32).cast(),
                    size_of::<u32>() as u32,
                );
            }
        }
    }
    if !is_main {
        let effects = EffectsBuilder::new().effect(Effect::Acrylic).build();
        let _ = win.set_effects(effects);
    } else {
        let effects = EffectsBuilder::new().effect(Effect::Mica).build();
        let _ = win.set_effects(effects);
    }
}

/// Reveal a window without stealing keyboard focus or activating the app,
/// while keeping tao's internal `WindowFlags::VISIBLE` state synchronized.
pub fn show_window_no_activate(win: &WebviewWindow) {
    let _ = win.set_focusable(false);
    let _ = win.show();
    let _ = win.set_focusable(true);
}

/// Hide a window even if tao's cached visibility is out of step and its `hide()` did nothing.
pub fn force_hide(win: &tauri::Window) {
    if let Ok(hwnd) = win.hwnd() {
        unsafe {
            ShowWindow(hwnd.0 as HWND, SW_HIDE);
        }
    }
}

/// Non-blocking native `.wav` playback using Win32 `PlaySoundW`.
pub fn play_wav_async(path: &Path) {
    let clean = strip_verbatim_prefix(path);
    let wide = to_wide_null(clean.as_os_str());
    unsafe {
        let _ = PlaySoundW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

unsafe fn set_global_bytes(format: u32, data: &[u8]) -> Result<(), String> {
    let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, data.len());
    if hmem.is_null() {
        return Err("Failed to allocate clipboard memory.".into());
    }
    let ptr = GlobalLock(hmem);
    if ptr.is_null() {
        let _ = GlobalFree(hmem);
        return Err("Failed to lock clipboard memory.".into());
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
    let _ = GlobalUnlock(hmem);
    if SetClipboardData(format, hmem as HANDLE).is_null() {
        let _ = GlobalFree(hmem);
        return Err("Failed to write data to clipboard.".into());
    }
    Ok(())
}

/// Write `CF_HDROP` for file paste into Explorer/apps, plus optional `CF_DIB` and `PNG`
/// formats when copying a single image.
pub fn copy_files_to_clipboard(
    paths: &[PathBuf],
    single_image_png: Option<&[u8]>,
    single_image_dib: Option<&[u8]>,
) -> Result<(), String> {
    let mut opened = false;
    for _ in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if !opened {
        return Err("Could not open Windows clipboard (in use by another app).".into());
    }
    let _guard = ClipboardGuard;

    unsafe {
        if EmptyClipboard() == 0 {
            return Err("Failed to clear Windows clipboard.".into());
        }
    }

    // Build DROPFILES header + double-null-terminated UTF-16 path list
    let header_size = size_of::<DROPFILES>();
    let mut utf16_paths: Vec<u16> = Vec::new();
    for p in paths {
        let clean = strip_verbatim_prefix(p);
        utf16_paths.extend(clean.as_os_str().encode_wide());
        utf16_paths.push(0);
    }
    utf16_paths.push(0);

    let total_bytes = header_size + utf16_paths.len() * size_of::<u16>();
    let mut hdrop_buf = vec![0u8; total_bytes];
    let dropfiles = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&dropfiles as *const DROPFILES).cast::<u8>(),
            hdrop_buf.as_mut_ptr(),
            header_size,
        );
        std::ptr::copy_nonoverlapping(
            utf16_paths.as_ptr().cast::<u8>(),
            hdrop_buf.as_mut_ptr().add(header_size),
            utf16_paths.len() * size_of::<u16>(),
        );
        set_global_bytes(CF_HDROP as u32, &hdrop_buf)?;
    }

    if let Some(dib) = single_image_dib {
        unsafe {
            let _ = set_global_bytes(CF_DIB as u32, dib);
        }
    }
    if let Some(png) = single_image_png {
        let fmt_name = to_wide_null(OsStr::new("PNG"));
        let png_fmt = unsafe { RegisterClipboardFormatW(fmt_name.as_ptr()) };
        if png_fmt != 0 {
            unsafe {
                let _ = set_global_bytes(png_fmt, png);
            }
        }
    }

    Ok(())
}

struct ComGuard(bool);

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct HBitmapGuard(HBITMAP);

impl Drop for HBitmapGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0 .0));
        }
    }
}

/// Extract a native Windows Shell thumbnail (works for photos, videos, and PDFs)
/// encoded as JPEG bytes if within `max_bytes`.
pub fn shell_thumbnail_jpeg(path: &Path, max_size: i32, max_bytes: usize) -> Option<Vec<u8>> {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com = ComGuard(hr == S_OK || hr == S_FALSE);

    let clean = strip_verbatim_prefix(path);
    let wide = to_wide_null(clean.as_os_str());
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;

    let hbmp = unsafe {
        factory.GetImage(
            SIZE {
                cx: max_size,
                cy: max_size,
            },
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
        )
    }
    .ok()?;
    let _hbmp_guard = HBitmapGuard(hbmp);

    let mut bm = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(hbmp.0),
            size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        return None;
    }

    let w = bm.bmWidth;
    let h = bm.bmHeight;
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let hdc = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbmp,
            0,
            h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = ReleaseDC(None, hdc);
    }
    if lines == 0 {
        return None;
    }

    // Convert BGRA to RGB for JPEG encoding.
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in bgra.as_chunks::<4>().0 {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }

    let mut jpeg = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), 82);
    encoder
        .encode(&rgb, w as u32, h as u32, ColorType::Rgb8.into())
        .ok()?;

    if !jpeg.is_empty() && jpeg.len() <= max_bytes {
        Some(jpeg)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_verbatim_prefix_normalizes_drive_and_unc_paths() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\Users\demo\Downloads\a.jpg")),
            PathBuf::from(r"C:\Users\demo\Downloads\a.jpg")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\file.txt")),
            PathBuf::from(r"\\server\share\file.txt")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Users\demo\a.jpg")),
            PathBuf::from(r"C:\Users\demo\a.jpg")
        );
    }

    #[test]
    fn shell_thumbnail_handles_regular_and_verbatim_paths() {
        let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("icons")
            .join("128x128.png");
        let jpeg = shell_thumbnail_jpeg(&icon, 160, 256 * 1024)
            .expect("thumbnail from regular path");
        assert!(jpeg.starts_with(&[0xFF, 0xD8]), "expected JPEG SOI header");

        let canonical = std::fs::canonicalize(&icon).expect("canonicalize icon");
        let jpeg_verbatim = shell_thumbnail_jpeg(&canonical, 160, 256 * 1024)
            .expect("thumbnail from canonical verbatim path");
        assert!(jpeg_verbatim.starts_with(&[0xFF, 0xD8]));
    }

    #[test]
    fn is_light_taskbar_runs_safely() {
        let _ = is_light_taskbar();
    }
}
