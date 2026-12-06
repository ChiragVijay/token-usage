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
    let pixels = if cfg!(target_os = "macos") {
        include_bytes!("../../assets/TrayIconTemplate.rgba").to_vec()
    } else {
        include_bytes!("../../assets/TrayIcon.rgba").to_vec()
    };
    let icon = TrayIconBuilder::new()
        .with_icon(Icon::from_rgba(pixels, 32, 32)?)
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
    }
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
                Ok(_icon) => {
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
}
