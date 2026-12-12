//! Platform quirks the editor works around.

/// Set this environment variable (to anything but `0`) to run the editor through X11
/// (XWayland on a Wayland session). The windowing library has no drag and drop under
/// Wayland, so files dropped from the file manager only arrive this way.
pub const X11_ENV: &str = "OPENTONE_X11";

/// Whether the user asked for X11 with [`X11_ENV`].
pub fn x11_requested() -> bool {
    std::env::var(X11_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Whether files dropped onto the window can never arrive: a native Wayland session.
pub fn file_drops_unavailable() -> bool {
    cfg!(target_os = "linux")
        && std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty())
        && !x11_requested()
}

/// Where the pointer is, in the window's points. Files dropped from the file manager come
/// with no position (winit 0.30 drops it on every platform), but the drop arrives as the
/// button is released, so the pointer is still where they were dropped: this asks the
/// system for it. `None` if it cannot say, or without a native window (as in tests, where
/// egui's own pointer is the one to use).
pub fn pointer_in_window(ctx: &eframe::egui::Context) -> Option<eframe::egui::Pos2> {
    let (inner, native_ppp) = ctx.input(|i| {
        let viewport = i.viewport();
        (viewport.inner_rect, viewport.native_pixels_per_point)
    });
    let inner = inner?;
    let pixels = system_pointer_pixels(native_ppp.unwrap_or(1.0))?;
    // `inner` is the window's position in physical pixels over egui's points scale.
    let ppp = ctx.pixels_per_point();
    Some(eframe::egui::pos2(pixels.x / ppp, pixels.y / ppp) - inner.min.to_vec2())
}

/// The pointer's position on the desktop, in physical pixels from its top left (the space
/// winit gives window positions in).
#[cfg(target_os = "linux")]
fn system_pointer_pixels(_native_ppp: f32) -> Option<eframe::egui::Pos2> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    // Drops only arrive through X11 (XWayland on a Wayland session), so ask the X server.
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let pointer = connection.query_pointer(root).ok()?.reply().ok()?;
    Some(eframe::egui::pos2(
        f32::from(pointer.root_x),
        f32::from(pointer.root_y),
    ))
}

#[cfg(windows)]
fn system_pointer_pixels(_native_ppp: f32) -> Option<eframe::egui::Pos2> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is a valid, writable POINT for the call's duration.
    let ok = unsafe { GetCursorPos(&mut point) } != 0;
    ok.then(|| eframe::egui::pos2(point.x as f32, point.y as f32))
}

#[cfg(target_os = "macos")]
fn system_pointer_pixels(native_ppp: f32) -> Option<eframe::egui::Pos2> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    let main_thread = MainThreadMarker::new()?;
    // In points, from the bottom left of the primary screen (the one with the menu bar);
    // winit measures from its top left, in pixels.
    let location = NSEvent::mouseLocation();
    let primary = NSScreen::screens(main_thread).firstObject()?;
    let height = primary.frame().size.height;
    Some(eframe::egui::pos2(
        location.x as f32 * native_ppp,
        (height - location.y) as f32 * native_ppp,
    ))
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn system_pointer_pixels(_native_ppp: f32) -> Option<eframe::egui::Pos2> {
    None
}
