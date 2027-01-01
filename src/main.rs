#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod ui;
use gpui::{App, AppContext, TitlebarOptions, WindowBounds, WindowOptions, px, size};
gpui::actions!(token_usage, [Quit]);

fn main() {
    if token_usage::development() {
        token_usage::config::use_development_folder();
    }
    // A downloaded exe copies itself, starts the installed copy, and exits.
    // The lock belongs to the process that continues on and opens the window.
    #[cfg(windows)]
    token_usage::install::install_and_handoff();
    let in_tray = token_usage::startup::in_tray();
    #[cfg(any(windows, target_os = "linux"))]
    if !ui::claim_single_instance(in_tray) {
        std::process::exit(0);
    }
    let app = gpui_platform::application().with_assets(ui::assets());
    app.on_reopen(ui::reopen);
    app.run(move |cx: &mut App| {
        gpui_component::init(cx);
        ui::load_fonts(cx);
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        let quit = if cfg!(target_os = "macos") {
            "cmd-q"
        } else {
            "ctrl-q"
        };
        cx.bind_keys([gpui::KeyBinding::new(quit, Quit, None)]);
        #[cfg(target_os = "macos")]
        cx.set_menus(vec![gpui::Menu {
            name: "Token Usage".into(),
            items: vec![gpui::MenuItem::action("Quit Token Usage", Quit)],
            disabled: false,
        }]);
        let (bounds, display_id) = ui::opening_place(cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id,
                // Hidden until asked for. Linux has no such state: it is
                // minimized below, as closing it does.
                show: !in_tray,
                focus: !in_tray,
                window_min_size: Some(size(px(420.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(ui::window_title().into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                #[cfg(windows)]
                ui::follow_screens(window);
                #[cfg(target_os = "linux")]
                if in_tray {
                    window.minimize_window();
                }
                let dashboard = cx.new(|cx| ui::Dashboard::new(in_tray, window, cx));
                cx.new(|cx| gpui_component::Root::new(dashboard, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            let result = opened.await;
            cx.update(|cx| {
                if result.is_err() {
                    eprintln!("Token Usage could not open its native window");
                    cx.quit();
                } else if !in_tray {
                    cx.activate(true);
                }
            });
        })
        .detach();
    });
}
