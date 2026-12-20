//! The few things that need each operating system's own API: keeping the island above everything,
//! file icons for launcher pins, the Windows Start menu shortcut, and screenshots for "Ask".
#![allow(unused_variables)]
use std::path::Path;

/// macOS: float above full-screen apps and the menu bar, on every desktop, without a Dock icon.
pub fn setup_window(win: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior};
        if let Ok(ptr) = win.ns_window() {
            let w: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
            w.setLevel(1000); // NSScreenSaverWindowLevel, like Electron's 'screen-saver' level
            w.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::IgnoresCycle);
            w.setHasShadow(false);
        }
    }
}

/// The system's icon for a file, folder or app, as a PNG data: URL.
pub fn file_icon(path: &Path) -> Option<String> {
    use base64::Engine;
    let png = file_icon_png(path)?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

#[cfg(windows)]
fn file_icon_png(path: &Path) -> Option<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(PCWSTR(wide.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let mut ii = ICONINFO::default();
        let got = GetIconInfo(info.hIcon, &mut ii).is_ok();
        let size = 32i32;
        let mut px = vec![0u8; (size * size * 4) as usize];
        let mut ok_bits = false;
        if got && !ii.hbmColor.is_invalid() {
            let dc = CreateCompatibleDC(None);
            let mut bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size,
                biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            ok_bits = GetDIBits(dc, ii.hbmColor, 0, size as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS) > 0;
            let _ = DeleteDC(dc);
        }
        if got {
            let _ = DeleteObject(ii.hbmColor.into());
            let _ = DeleteObject(ii.hbmMask.into());
        }
        let _ = DestroyIcon(info.hIcon);
        if !ok_bits {
            return None;
        }
        let no_alpha = px.chunks(4).all(|p| p[3] == 0);
        for p in px.chunks_mut(4) {
            p.swap(0, 2); // BGRA -> RGBA
            if no_alpha { p[3] = 255; }
        }
        Some(crate::icon::encode_png(size as u32, size as u32, &px))
    }
}

#[cfg(target_os = "macos")]
fn file_icon_png(path: &Path) -> Option<Vec<u8>> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
    use objc2_foundation::{NSDictionary, NSString};
    let ws = NSWorkspace::sharedWorkspace();
    let image = ws.iconForFile(&NSString::from_str(&path.to_string_lossy()));
    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    let bytes = png.to_vec();
    (bytes.len() < 400_000).then_some(bytes)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn file_icon_png(_path: &Path) -> Option<Vec<u8>> {
    None
}

/// Windows: keep a Start menu shortcut, so searching "Pulse" from the Start button finds and opens it, and so
/// Windows shows Pulse's notifications under its name. Recreated on every launch so it always points at
/// wherever this copy of Pulse lives.
pub fn ensure_start_menu_shortcut(app_id: &str) {
    #[cfg(windows)]
    if let Err(e) = win_shortcut(app_id) {
        eprintln!("Start menu shortcut: {e}");
    }
}

#[cfg(windows)]
fn win_shortcut(app_id: &str) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{IShellLinkW, SetCurrentProcessExplicitAppUserModelID, ShellLink};
    let exe = std::env::current_exe().map_err(|_| windows::core::Error::empty())?;
    let dir = dirs::data_dir().ok_or_else(windows::core::Error::empty)?.join("Microsoft").join("Windows").join("Start Menu").join("Programs");
    let lnk = dir.join("Pulse.lnk");
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(app_id))?;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(exe.parent().unwrap_or(&exe).as_os_str()))?;
        link.SetDescription(&HSTRING::from("Pulse: a living island for your desktop"))?;
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
        // matches the app, so notifications and the taskbar group under Pulse
        let store: IPropertyStore = link.cast()?;
        let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 }; // PKEY_AppUserModel_ID
        store.SetValue(&key, &PROPVARIANT::from(app_id))?;
        store.Commit()?;
        let _ = std::fs::create_dir_all(&dir);
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
    }
    Ok(())
}

/// Saves a PNG of the main screen to `out`. The caller hides the island first.
pub fn capture_screen(out: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut c = crate::util::command("/usr/sbin/screencapture");
        c.args(["-x", "-m"]).arg(out);
        let ok = c.status().map(|s| s.success()).unwrap_or(false);
        // without Screen Recording permission, macOS gives a picture of the desktop only, or nothing
        if !ok || !out.exists() {
            return Err("Pulse needs Screen Recording permission: System Settings → Privacy & Security → Screen Recording → turn on Pulse, then restart Pulse.".into());
        }
        return Ok(());
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bmp.into());
        let copied = BitBlt(dc, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY).is_ok();
        SelectObject(dc, old);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h,
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let rows = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if !copied || rows == 0 {
            return Err("Could not capture the screen.".into());
        }
        for p in px.chunks_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        return std::fs::write(out, crate::icon::encode_png(w as u32, h as u32, &px)).map_err(|e| e.to_string());
    }
    #[allow(unreachable_code)]
    Err("Screenshots aren't supported on this system yet.".into())
}
