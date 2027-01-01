use gpui::{App, Bounds, DisplayId, Pixels, Window, point, px, size};

/// The app's name in notifications and beside the tray icon.
pub const APP_NAME: &str = "Token Usage";

/// Native window title. The Windows single-instance lookup uses this exact text,
/// so a build from `cargo run` has its own and does not find the installed app.
pub fn window_title() -> &'static str {
    if token_usage::development() {
        "Token Usage (development)"
    } else {
        APP_NAME
    }
}

/// Room for the title bar above the window's content, and for a taskbar below.
const TITLE_BAR: f32 = 32.;
const TASKBAR: f32 = 48.;
/// The size of a first start, on a screen that has room for it.
const FIRST_SIZE: (f32, f32) = (1280., 860.);

/// Where the window opens: where it was last left, if that spot is still on a
/// screen, otherwise centered on the main display.
pub fn opening_place(cx: &App) -> (Bounds<Pixels>, Option<DisplayId>) {
    let saved = token_usage::config::Placement::load()
        .map(|p| Bounds::new(point(px(p.x), px(p.y)), size(px(p.width), px(p.height))));
    let screens = cx
        .displays()
        .into_iter()
        .map(|display| (display.bounds(), display.id()))
        .collect::<Vec<_>>();
    if let Some((bounds, display)) = saved.and_then(|saved| {
        let grip = Bounds::new(
            saved.origin + point(px(40.), px(10.)),
            size(px(120.), px(40.)),
        );
        let (screen, id) = screens
            .iter()
            .find(|(screen, _)| screen.intersects(&grip))?;
        Some((reachable(saved, *screen), *id))
    }) {
        // Windows puts a window on its main display unless told which one.
        return (bounds, cfg!(windows).then_some(display));
    }
    let screen = cx.primary_display().map_or_else(
        || Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.))),
        |display| display.bounds(),
    );
    (centered(screen), None)
}

/// The room a screen has for the window's content.
fn room(screen: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        screen.origin + point(px(0.), px(TITLE_BAR)),
        size(
            screen.size.width,
            screen.size.height - px(TITLE_BAR + TASKBAR),
        ),
    )
}
fn centered(screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let room = room(screen);
    let wanted = size(px(FIRST_SIZE.0), px(FIRST_SIZE.1));
    Bounds::centered_at(room.center(), wanted.min(&room.size))
}
/// The same place, with the title bar on the screen and no larger than it.
fn reachable(mut window: Bounds<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let room = room(screen);
    window.size = window.size.min(&room.size);
    window.origin.y = window.origin.y.max(room.origin.y);
    window
}

/// Switch to a menu-bar app only after its tray icon is available.
#[cfg(target_os = "macos")]
pub fn configure_tray_app() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    let mtm = MainThreadMarker::new().expect("GPUI runs on the main thread");
    NSApplication::sharedApplication(mtm)
        .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
}

/// The same for Linux, where a start with the computer leaves the app in the tray
/// and its menu entry would open a second one, with its own icon and alerts.
///
/// The running app holds a lock on a file in the data folder and listens beside
/// it. The system drops the lock when the app ends, however it ends.
#[cfg(target_os = "linux")]
pub fn claim_single_instance(in_tray: bool) -> bool {
    let Ok(folder) = token_usage::config::data_dir() else {
        return true;
    };
    claim_in(&folder, in_tray)
}
#[cfg(target_os = "linux")]
static CALLS: std::sync::Mutex<Option<std::os::unix::net::UnixListener>> =
    std::sync::Mutex::new(None);
#[cfg(target_os = "linux")]
fn claim_in(folder: &std::path::Path, in_tray: bool) -> bool {
    use std::{fs, os::unix::net};
    // A build from `cargo run` opens beside the installed app.
    let name = if token_usage::development() {
        "instance-dev"
    } else {
        "instance"
    };
    let door = folder.join(format!("{name}.sock"));
    let lock = fs::create_dir_all(folder)
        .and_then(|()| fs::File::create(folder.join(format!("{name}.lock"))));
    let Ok(lock) = lock else {
        // Opening the window is safer than exiting when there can be no lock.
        return true;
    };
    match lock.try_lock() {
        Ok(()) => {
            // Held until this process ends.
            std::mem::forget(lock);
            let _ = fs::remove_file(&door);
            *CALLS.lock().unwrap_or_else(|poison| poison.into_inner()) =
                net::UnixListener::bind(&door).ok();
            true
        }
        Err(fs::TryLockError::Error(_)) => true,
        // Without an answer the running app cannot be shown, so this one opens.
        Err(fs::TryLockError::WouldBlock) => !in_tray && net::UnixStream::connect(&door).is_err(),
    }
}
/// Calls `show` each time the app is started again.
#[cfg(target_os = "linux")]
pub fn on_second_start(show: impl Fn() + Send + 'static) {
    let calls = CALLS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take();
    if let Some(calls) = calls {
        std::thread::spawn(move || calls.incoming().flatten().for_each(|_| show()));
    }
}

/// Hide the native window without minimizing it or destroying the dashboard.
pub fn hide(window: &Window, cx: &App) {
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = native_handle(window) {
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindowAsync};
        // Queue visibility changes so native callbacks cannot re-enter GPUI's update.
        // Hiding removes the taskbar entry without changing the window's placement.
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
    }
    #[cfg(target_os = "macos")]
    cx.hide();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    window.minimize_window();
    let _ = (window, cx);
}

/// Explicitly show a hidden window before asking GPUI to focus it.
pub fn show(window: &Window, cx: &App) {
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = native_handle(window) {
        use windows::Win32::UI::WindowsAndMessaging::ShowWindowAsync;
        unsafe {
            let _ = ShowWindowAsync(hwnd, visibility_command(hwnd));
        }
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        let mtm = MainThreadMarker::new().expect("GPUI runs on the main thread");
        NSApplication::sharedApplication(mtm).unhideWithoutActivation();
    }
    cx.activate(true);
    window.activate_window();
}

/// The scale of the screen the tray icon is on. The window can be on another
/// one, with another scale.
pub fn scale_at(icon: &tray_icon::Rect) -> Option<f32> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
            UI::{
                HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
                WindowsAndMessaging::USER_DEFAULT_SCREEN_DPI,
            },
        };
        let middle = POINT {
            x: icon.position.x as i32 + icon.size.width as i32 / 2,
            y: icon.position.y as i32 + icon.size.height as i32 / 2,
        };
        let (mut across, mut down) = (0, 0);
        // Writes the two numbers it is given.
        unsafe {
            let screen = MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST);
            GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut across, &mut down).ok()?;
        }
        (across > 0).then(|| across as f32 / USER_DEFAULT_SCREEN_DPI as f32)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = icon;
        None
    }
}

/// Makes room for the quick view on macOS, without bringing the window along.
///
/// Closing the window hides the whole app, and the app shows no window at all
/// until it is unhidden, which brings back every window it had. So this one is
/// taken off the screen first. `show` puts it back.
#[cfg(target_os = "macos")]
pub fn unhide_without(window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    let mtm = MainThreadMarker::new().expect("GPUI runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    if app.isHidden() {
        if let Some(window) = ns_window(window) {
            window.orderOut(None);
        }
        app.unhideWithoutActivation();
    }
}

#[cfg(target_os = "macos")]
fn ns_window(window: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // The handle is the content NSView. It stays valid for this call.
    unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() }.window()
}

/// Leaves the window as it is when a screen is connected, removed or wakes up.
///
/// GPUI answers that by showing a window whose screen it no longer knows, in its
/// normal size, whether it was hidden, minimized or maximized. Windows moves open windows between screens
/// itself. It leaves a hidden one where it was, so that one is moved when shown.
#[cfg(target_os = "windows")]
pub fn follow_screens(window: &Window) {
    if let Some(hwnd) = native_handle(window) {
        watch_screens(hwnd);
    }
}

#[cfg(target_os = "windows")]
fn watch_screens(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                DefWindowProcW, WINDOWPOS, WM_DISPLAYCHANGE, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
            },
        },
    };
    const ID: usize = 1;
    /// Sees each message before GPUI does.
    unsafe extern "system" fn before_gpui(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        unsafe {
            match message {
                WM_DISPLAYCHANGE => return DefWindowProcW(hwnd, message, wparam, lparam),
                WM_WINDOWPOSCHANGING => {
                    // Windows passes the move it is about to make, to be changed here.
                    if let Some(place) = (lparam.0 as *mut WINDOWPOS).as_mut() {
                        show_on_a_screen(hwnd, place);
                    }
                }
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(hwnd, Some(before_gpui), ID);
                }
                _ => {}
            }
            DefSubclassProc(hwnd, message, wparam, lparam)
        }
    }
    // Runs on the thread that owns the window, as this call requires.
    let _ = unsafe { SetWindowSubclass(hwnd, Some(before_gpui), ID, 0) };
}

/// Moves a window that is about to appear onto the nearest screen, if the one it
/// was on is gone.
#[cfg(target_os = "windows")]
fn show_on_a_screen(
    hwnd: windows::Win32::Foundation::HWND,
    place: &mut windows::Win32::UI::WindowsAndMessaging::WINDOWPOS,
) {
    use windows::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
            MonitorFromRect,
        },
        UI::WindowsAndMessaging::{GetWindowRect, IsIconic, SWP_NOMOVE, SWP_SHOWWINDOW},
    };
    let mut at = RECT::default();
    unsafe {
        // Windows places a minimized window itself, and a move sets its own place.
        if !place.flags.contains(SWP_SHOWWINDOW | SWP_NOMOVE)
            || IsIconic(hwnd).as_bool()
            || GetWindowRect(hwnd, &mut at).is_err()
        {
            return;
        }
        let title = RECT {
            bottom: at.top + TITLE_BAR as i32,
            ..at
        };
        if !MonitorFromRect(&title, MONITOR_DEFAULTTONULL).is_invalid() {
            return;
        }
        let mut screen = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let nearest = MonitorFromRect(&at, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(nearest, &mut screen).as_bool() {
            return;
        }
        let room = screen.rcWork;
        place.x = at
            .left
            .min(room.right - (at.right - at.left))
            .max(room.left);
        place.y = at.top.min(room.bottom - (at.bottom - at.top)).max(room.top);
        place.flags &= !SWP_NOMOVE;
    }
}

/// Whether the window is on the screen. Only Windows can show it from outside.
pub fn visible(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    return native_handle(window).is_some_and(|hwnd| {
        unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) }.as_bool()
    });
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        false
    }
}

#[cfg(target_os = "windows")]
fn native_handle(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(windows::Win32::Foundation::HWND(
            handle.hwnd.get() as *mut std::ffi::c_void
        )),
        _ => None,
    }
}

/// `Some(true)` opens the window in this process. `Some(false)` means another
/// window was restored and this process should exit. `None` means the other
/// process still holds the lock and its window is not up yet.
#[cfg(any(windows, test))]
fn single_instance_action(owns_lock: bool, found_window: bool) -> Option<bool> {
    if owns_lock {
        Some(true)
    } else if found_window {
        Some(false)
    } else {
        None
    }
}

/// Take the per-session window lock. Returns false when another live window
/// process holds it; that window is brought forward and the caller exits.
///
/// `in_tray` is a start with the computer: with the app already running there is
/// nothing to do, and nobody asked for its window.
///
/// Call this only after the per-user install handoff. The installer starts the
/// installed executable and exits first, so it never holds the lock.
///
/// The lock is taken before the window exists. A second launch keeps its mutex
/// handle and waits. If that owner exits first, this launch takes the abandoned
/// mutex and opens the window instead of leaving none.
#[cfg(windows)]
pub fn claim_single_instance(in_tray: bool) -> bool {
    use windows::{
        Win32::{
            Foundation::{
                CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, SetLastError, WIN32_ERROR,
            },
            System::Threading::CreateMutexW,
        },
        core::w,
    };

    let name = if token_usage::development() {
        w!("Local\\dev.chirag.token-usage.development")
    } else {
        w!("Local\\dev.chirag.token-usage")
    };
    const ATTEMPTS: u32 = 50;
    const WAIT_MS: u32 = 100;

    let handle = unsafe {
        // CreateMutex leaves a stale last-error when it creates the object.
        SetLastError(WIN32_ERROR(0));
        match CreateMutexW(None, true, name) {
            Ok(handle) => handle,
            // Opening the window is safer than exiting when the lock cannot be created.
            Err(_) => return true,
        }
    };
    if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        // HANDLE does not close on drop. Keep the kernel object until this
        // process exits so a later launch can find the window.
        let _held = Box::leak(Box::new(handle));
        return true;
    }

    if in_tray {
        let _ = unsafe { CloseHandle(handle) };
        return false;
    }

    // bInitialOwner does not grant ownership when the mutex already exists.
    // Keep this handle open: if the owner exits, the mutex stays abandoned
    // instead of disappearing, and WaitForSingleObject reports that.
    for _ in 0..ATTEMPTS {
        let found = find_usage_window();
        let found_window = found.is_some();
        if let Some(hwnd) = found {
            bring_forward(hwnd);
        }
        let owns = acquired(handle, if found_window { 0 } else { WAIT_MS });
        match single_instance_action(owns, found_window) {
            Some(true) => {
                let _held = Box::leak(Box::new(handle));
                return true;
            }
            Some(false) => {
                let _ = unsafe { CloseHandle(handle) };
                return false;
            }
            None => {}
        }
    }

    let found = find_usage_window();
    let found_window = found.is_some();
    if let Some(hwnd) = found {
        bring_forward(hwnd);
    }
    if single_instance_action(acquired(handle, 0), found_window) == Some(true) {
        let _held = Box::leak(Box::new(handle));
        return true;
    }
    let _ = unsafe { CloseHandle(handle) };
    false
}

#[cfg(windows)]
fn find_usage_window() -> Option<windows::Win32::Foundation::HWND> {
    use windows::{Win32::UI::WindowsAndMessaging::FindWindowW, core::HSTRING, core::w};
    unsafe { FindWindowW(w!("Zed::Window"), &HSTRING::from(window_title())).ok() }
}

#[cfg(windows)]
fn acquired(handle: windows::Win32::Foundation::HANDLE, wait_ms: u32) -> bool {
    use windows::Win32::{
        Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::WaitForSingleObject,
    };
    let status = unsafe { WaitForSingleObject(handle, wait_ms) };
    status == WAIT_OBJECT_0 || status == WAIT_ABANDONED
}

#[cfg(target_os = "windows")]
fn bring_forward(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::{
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
            ShowWindow,
        },
    };
    unsafe {
        let _ = ShowWindow(hwnd, visibility_command(hwnd));
        let foreground = GetForegroundWindow();
        let current = GetCurrentThreadId();
        let foreground_thread = GetWindowThreadProcessId(foreground, None);
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let attached_foreground = foreground_thread != 0
            && foreground_thread != current
            && AttachThreadInput(current, foreground_thread, true).as_bool();
        let attached_target = target_thread != 0
            && target_thread != current
            && target_thread != foreground_thread
            && AttachThreadInput(current, target_thread, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        if attached_target {
            let _ = AttachThreadInput(current, target_thread, false);
        }
        if attached_foreground {
            let _ = AttachThreadInput(current, foreground_thread, false);
        }
    }
}

#[cfg(target_os = "windows")]
fn visibility_command(
    hwnd: windows::Win32::Foundation::HWND,
) -> windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SW_SHOW};
    if unsafe { IsIconic(hwnd).as_bool() } {
        SW_RESTORE
    } else {
        SW_SHOW
    }
}

/// Paint the native title bar for the app theme. Light mode stays light.
pub fn apply_theme(window: &gpui::Window, dark: bool) {
    let colors = super::theme::title_bar_colors(dark);
    #[cfg(target_os = "macos")]
    apply_macos_title_bar(window, dark, colors);
    #[cfg(target_os = "windows")]
    apply_windows_title_bar(window, colors, dark);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (window, dark, colors);
}

#[cfg(target_os = "macos")]
fn apply_macos_title_bar(window: &gpui::Window, dark: bool, colors: super::theme::TitleBarColors) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSColor,
    };
    let _main = MainThreadMarker::new().expect("GPUI runs on the main thread");
    let Some(ns_window) = ns_window(window) else {
        return;
    };
    let name = if dark {
        unsafe { NSAppearanceNameDarkAqua }
    } else {
        unsafe { NSAppearanceNameAqua }
    };
    if let Some(appearance) = NSAppearance::appearanceNamed(name) {
        ns_window.setAppearance(Some(&appearance));
    }
    let color = NSColor::colorWithSRGBRed_green_blue_alpha(
        unit(colors.background, 16),
        unit(colors.background, 8),
        unit(colors.background, 0),
        1.0,
    );
    ns_window.setBackgroundColor(Some(&color));
}

#[cfg(target_os = "windows")]
fn apply_windows_title_bar(
    window: &gpui::Window,
    colors: super::theme::TitleBarColors,
    dark: bool,
) {
    use windows::{
        Win32::Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
        },
        core::BOOL,
    };
    let Some(hwnd) = native_handle(window) else {
        return;
    };
    let dark_mode = BOOL::from(dark);
    let caption = colorref(colors.background);
    let text = colorref(colors.text);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &caption as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            &text as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &caption as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(target_os = "macos")]
fn unit(rgb: u32, shift: u32) -> f64 {
    ((rgb >> shift) & 0xff) as f64 / 255.0
}

#[cfg(target_os = "windows")]
fn colorref(rgb: u32) -> u32 {
    let red = (rgb >> 16) & 0xff;
    let green = (rgb >> 8) & 0xff;
    let blue = rgb & 0xff;
    (blue << 16) | (green << 8) | red
}

#[cfg(test)]
mod tests {
    use super::{APP_NAME, centered, reachable, single_instance_action, window_title};
    use gpui::{Bounds, Pixels, point, px, size};

    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_start_on_linux_calls_the_first() {
        use super::{claim_in, on_second_start};
        let folder = tempfile::tempdir().unwrap();
        assert!(claim_in(folder.path(), false));
        let (shown, calls) = std::sync::mpsc::channel();
        on_second_start(move || shown.send(()).unwrap());
        // With the computer: nobody asked for the window.
        assert!(!claim_in(folder.path(), true));
        assert!(calls.try_recv().is_err());
        assert!(!claim_in(folder.path(), false));
        let wait = std::time::Duration::from_secs(5);
        assert!(calls.recv_timeout(wait).is_ok());
    }

    #[test]
    fn a_first_start_shows_the_title_bar_on_every_screen() {
        // Full HD at 100, 125 and 150 percent, and an old laptop.
        for (width, height) in [(1920., 1080.), (1536., 864.), (1280., 720.), (1366., 768.)] {
            let window = centered(area(0., 0., width, height));
            assert!(window.top() >= px(32.), "{width}x{height}: {window:?}");
            assert!(
                window.bottom() <= px(height),
                "{width}x{height}: {window:?}"
            );
            assert!(window.left() >= px(0.) && window.right() <= px(width));
        }
        assert_eq!(
            centered(area(0., 0., 1920., 1080.)).size,
            size(px(1280.), px(860.))
        );
    }

    #[test]
    fn a_window_left_on_a_larger_screen_stays_within_reach() {
        let screen = area(1920., 0., 1280., 720.);
        assert_eq!(
            reachable(area(2000., 2., 1600., 900.), screen),
            area(2000., 32., 1280., 640.)
        );
        let fine = area(2000., 60., 800., 600.);
        assert_eq!(reachable(fine, screen), fine);
    }

    #[cfg(windows)]
    #[test]
    fn a_hidden_window_waits_through_a_change_of_screens() {
        use windows::{
            Win32::{
                Foundation::{HWND, LPARAM, LRESULT, WPARAM},
                Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow},
                UI::{
                    Shell::{DefSubclassProc, SetWindowSubclass},
                    WindowsAndMessaging::{
                        CreateWindowExW, DestroyWindow, IsWindowVisible, SW_HIDE, SW_SHOW,
                        SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
                        SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WM_DISPLAYCHANGE,
                        WS_OVERLAPPEDWINDOW,
                    },
                },
            },
            core::w,
        };
        /// What GPUI does when the screen its window was on has gone.
        unsafe extern "system" fn like_gpui(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            _: usize,
            _: usize,
        ) -> LRESULT {
            if message == WM_DISPLAYCHANGE {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
                return LRESULT(0);
            }
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }
        let title = w!("Change of screens");
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                title,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                400,
                300,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            assert!(SetWindowSubclass(hwnd, Some(like_gpui), 2, 0).as_bool());
            let shown = || IsWindowVisible(hwnd).as_bool();
            SendMessageW(hwnd, WM_DISPLAYCHANGE, None, None);
            assert!(shown(), "the stand-in shows the window as GPUI does");

            let _ = ShowWindow(hwnd, SW_HIDE);
            super::watch_screens(hwnd);
            SendMessageW(hwnd, WM_DISPLAYCHANGE, None, None);
            assert!(!shown());

            // The screen it was on is gone. Opening it must not leave it there.
            let away = 30_000;
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(hwnd, None, away, away, 0, 0, flags).unwrap();
            assert!(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL).is_invalid());
            let _ = ShowWindow(hwnd, SW_SHOW);
            assert!(shown());
            assert!(!MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL).is_invalid());
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn a_test_build_does_not_look_for_the_installed_window() {
        assert_eq!(APP_NAME, "Token Usage");
        assert_eq!(window_title() == APP_NAME, !token_usage::development());
    }

    #[test]
    fn a_second_launch_leaves_when_it_can_see_the_window() {
        assert_eq!(single_instance_action(false, true), Some(false));
    }

    #[test]
    fn a_second_launch_opens_when_the_owner_has_released_the_lock() {
        assert_eq!(single_instance_action(true, false), Some(true));
        assert_eq!(single_instance_action(true, true), Some(true));
    }

    #[test]
    fn a_second_launch_waits_while_the_owner_has_no_window() {
        assert_eq!(single_instance_action(false, false), None);
    }
}
