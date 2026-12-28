use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuId, MenuItem, PredefinedMenuItem},
};

/// Hover text only. The menu bar and tray title stay empty.
pub const TOOLTIP: &str = "Token Usage";

/// No title beside the icon. Limits and usage stay in the window.
pub fn menu_bar_title() -> Option<&'static str> {
    None
}

const OPEN: &str = "open";
const QUICK: &str = "quick";
const REFRESH: &str = "refresh";
const QUIT: &str = "quit";

pub struct Tray {
    /// `None` on Linux, where the icon lives on the GTK thread.
    pub icon: Option<TrayIcon>,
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

fn build() -> anyhow::Result<TrayIcon> {
    let menu = Menu::new();
    menu.append_items(&[
        &MenuItem::with_id(OPEN, "Open Token Usage", true, None),
        &MenuItem::with_id(QUICK, "Quick view", true, None),
        &MenuItem::with_id(REFRESH, "Refresh usage", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(QUIT, "Quit Token Usage", true, None),
    ])?;
    let icon = TrayIconBuilder::new()
        .with_icon(glyph(false, light_taskbar())?)
        .with_tooltip(TOOLTIP)
        .with_menu(Box::new(menu))
        .with_icon_as_template(cfg!(target_os = "macos"))
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()?;
    icon.set_title(menu_bar_title());
    Ok(icon)
}

fn ids(icon: Option<TrayIcon>) -> Tray {
    Tray {
        icon,
        overview: MenuId::new(OPEN),
        compact: MenuId::new(QUICK),
        refresh: MenuId::new(REFRESH),
        quit: MenuId::new(QUIT),
        shown: (false, light_taskbar()),
    }
}

impl Tray {
    /// Shows or clears the alert dot, and follows a taskbar theme change.
    pub fn show(&mut self, alert: bool) {
        let wanted = (alert, light_taskbar());
        if wanted == self.shown {
            return;
        }
        self.shown = wanted;
        #[cfg(not(target_os = "linux"))]
        if let (Some(icon), Ok(image)) = (&self.icon, glyph(wanted.0, wanted.1)) {
            // The template call does nothing outside macOS, and still answers Ok.
            #[cfg(target_os = "macos")]
            let _ = icon.set_icon_with_as_template(Some(image), true);
            #[cfg(not(target_os = "macos"))]
            let _ = icon.set_icon(Some(image));
        }
        #[cfg(target_os = "linux")]
        gtk::glib::MainContext::default().invoke(move || {
            LINUX_ICON.with(|cell| {
                if let (Some(icon), Ok(image)) = (cell.borrow().as_ref(), glyph(wanted.0, false)) {
                    let _ = icon.set_icon(Some(image));
                }
            });
        });
    }
}

#[cfg(target_os = "linux")]
thread_local! {
    /// The tray icon, owned by the GTK thread that created it.
    static LINUX_ICON: std::cell::RefCell<Option<TrayIcon>> = const { std::cell::RefCell::new(None) };
}

#[cfg(not(target_os = "linux"))]
pub fn create() -> anyhow::Result<Tray> {
    build().map(|icon| ids(Some(icon)))
}

/// GTK owns the tray on Linux and must run its own loop. The icon is built and
/// kept on that thread; menu clicks still arrive on tray-icon's global channel.
#[cfg(target_os = "linux")]
pub fn create() -> anyhow::Result<Tray> {
    let (ready, started) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            if let Err(error) = gtk::init() {
                let _ = ready.send(Err(anyhow::anyhow!("GTK could not start: {error}")));
                return;
            }
            match build() {
                Ok(icon) => {
                    LINUX_ICON.with(|cell| *cell.borrow_mut() = Some(icon));
                    let _ = ready.send(Ok(()));
                    gtk::main();
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        })?;
    started
        .recv()
        .map_err(|_| anyhow::anyhow!("The tray thread stopped"))??;
    Ok(ids(None))
}

#[cfg(test)]
mod tests {
    #[test]
    fn tray_shows_the_icon_without_a_title() {
        assert!(super::menu_bar_title().is_none());
        assert_eq!(super::TOOLTIP, "Token Usage");
        assert!(super::TOOLTIP.is_ascii());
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
