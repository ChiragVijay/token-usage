#[cfg(target_os = "macos")]
use gpui::{Bounds, Pixels, point, px, size};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuId, MenuItem, PredefinedMenuItem},
};

/// macOS would write a title beside the icon, so there is none. Linux shows it
/// in the hover text and in its list of tray icons.
fn title() -> Option<&'static str> {
    cfg!(target_os = "linux").then(super::window_title)
}

const OPEN: &str = "open";
const QUICK: &str = "quick";
const REFRESH: &str = "refresh";
const QUIT: &str = "quit";

pub struct Tray {
    icon: TrayIcon,
    pub overview: MenuId,
    pub compact: MenuId,
    pub refresh: MenuId,
    pub quit: MenuId,
    /// The icon shown now: whether it carries the alert dot, and whether it is
    /// the dark glyph for a light taskbar.
    shown: (bool, bool),
}

/// The tray glyph for this platform. `alert` adds a dot: an allowance will run
/// out before it resets. `light_bar` picks the dark glyph for a light taskbar.
fn glyph(alert: bool, light_bar: bool) -> anyhow::Result<Icon> {
    let (pixels, size): (&[u8], u32) = if cfg!(target_os = "macos") {
        // A template image: macOS tints it for the menu bar.
        if alert {
            (include_bytes!("../../assets/tray/mac-alert.rgba"), 64)
        } else {
            (include_bytes!("../../assets/tray/mac.rgba"), 64)
        }
    } else if cfg!(target_os = "windows") {
        match (alert, light_bar) {
            (false, true) => (include_bytes!("../../assets/tray/black.rgba"), 32),
            (true, true) => (include_bytes!("../../assets/tray/black-alert.rgba"), 32),
            (false, false) => (include_bytes!("../../assets/tray/white.rgba"), 32),
            (true, false) => (include_bytes!("../../assets/tray/white-alert.rgba"), 32),
        }
    } else if alert {
        (include_bytes!("../../assets/tray/linux-alert.rgba"), 64)
    } else {
        (include_bytes!("../../assets/tray/linux.rgba"), 64)
    };
    Ok(Icon::from_rgba(pixels.to_vec(), size, size)?)
}

/// Windows taskbars can be light or dark independently of apps. Other systems
/// either tint the icon themselves (macOS) or use a dark panel (most Linux).
fn light_taskbar() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
        use windows::core::w;
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        // Reads one DWORD into a local of that size.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut std::ffi::c_void),
                Some(&mut size),
            )
        };
        status.is_ok() && value == 1
    }
    #[cfg(not(target_os = "windows"))]
    false
}

impl Tray {
    /// Shows or clears the alert dot, and follows a taskbar theme change.
    pub fn show(&mut self, alert: bool) {
        let wanted = (alert, light_taskbar());
        if wanted == self.shown {
            return;
        }
        self.shown = wanted;
        if let Ok(image) = glyph(wanted.0, wanted.1) {
            // The template call does nothing outside macOS, and still answers Ok.
            #[cfg(target_os = "macos")]
            let _ = self.icon.set_icon_with_as_template(Some(image), true);
            #[cfg(not(target_os = "macos"))]
            let _ = self.icon.set_icon(Some(image));
        }
    }

    /// The hover text: the app's name, and `note` under it.
    pub fn hover(&self, note: Option<String>) {
        // Linux shows the title above it, which is the name already.
        let name = (!cfg!(target_os = "linux")).then(|| super::window_title().to_string());
        let lines = [name, note].into_iter().flatten().collect::<Vec<_>>();
        let _ = self.icon.set_tooltip(Some(lines.join("\n")));
    }

    /// Where the icon is, and the screen it is on, both measured from the top
    /// left of the main screen. Screens can differ in scale, and GPUI does not
    /// say where each one is, so this asks macOS.
    #[cfg(target_os = "macos")]
    pub fn place(&self) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSScreen;
        use objc2_foundation::NSRect;
        let mtm = MainThreadMarker::new()?;
        let window = self.icon.ns_status_item()?.button(mtm)?.window()?;
        let main = NSScreen::screens(mtm).firstObject()?.frame();
        // macOS measures upwards from the bottom of the main screen.
        let from_top = |area: NSRect| {
            let top = main.size.height - area.origin.y - area.size.height;
            Bounds::new(
                point(px(area.origin.x as f32), px(top as f32)),
                size(px(area.size.width as f32), px(area.size.height as f32)),
            )
        };
        Some((from_top(window.frame()), from_top(window.screen()?.frame())))
    }
}

pub fn create() -> anyhow::Result<Tray> {
    let menu = Menu::new();
    menu.append_items(&[
        &MenuItem::with_id(OPEN, "Open Token Usage", true, None),
        &MenuItem::with_id(QUICK, "Quick view", true, None),
        &MenuItem::with_id(REFRESH, "Refresh usage", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(QUIT, "Quit Token Usage", true, None),
    ])?;
    // A left click opens the quick view, and a right click this menu. Some Linux
    // desktops decide for themselves and open the menu on both.
    let icon = TrayIconBuilder::new()
        .with_id("token-usage")
        .with_icon(glyph(false, light_taskbar())?)
        .with_menu(Box::new(menu))
        .with_icon_as_template(cfg!(target_os = "macos"))
        .with_menu_on_left_click(false)
        .build()?;
    icon.set_title(title());
    let tray = Tray {
        icon,
        overview: MenuId::new(OPEN),
        compact: MenuId::new(QUICK),
        refresh: MenuId::new(REFRESH),
        quit: MenuId::new(QUIT),
        shown: (false, light_taskbar()),
    };
    tray.hover(None);
    Ok(tray)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_linux_gets_a_title() {
        assert_eq!(super::title().is_some(), cfg!(target_os = "linux"));
    }

    #[test]
    fn every_glyph_decodes() {
        for alert in [false, true] {
            for light in [false, true] {
                assert!(super::glyph(alert, light).is_ok());
            }
        }
    }
}
