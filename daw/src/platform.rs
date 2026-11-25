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
