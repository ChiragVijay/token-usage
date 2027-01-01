use super::*;
use token_usage::{model::Provider, startup};

impl Dashboard {
    // ----- Connections ----------------------------------------------------

    /// One row per account: who it is, whether it is working, where its data
    /// comes from, and one switch.
    pub(super) fn connections(&self, cx: &Context<Self>) -> Div {
        let recalled = self.connections_view.is_none().then(|| {
            token_usage::connections::Reading::new(self.config.clone()).recall(self.data())
        });
        let view = self
            .connections_view
            .as_ref()
            .unwrap_or_else(|| recalled.as_ref().unwrap());
        Provider::ALL
            .into_iter()
            .enumerate()
            .fold(self.card(), |card, (index, provider)| {
                card.child(self.connection_account(view, provider, index > 0, cx))
            })
    }
    pub(super) fn connection_account(
        &self,
        view: &token_usage::connections::View,
        provider: Provider,
        divider: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        let row = view.row(provider);
        let on = row.on;
        let hint = row.hint.clone();
        let labels = row
            .hint_label
            .iter()
            .cloned()
            .chain(row.found.iter().cloned())
            .collect::<Vec<_>>();
        let status = self.data().providers.get(provider.index());
        let detected = status.is_some_and(|status| status.detected);
        let gap = status.map(|status| {
            let checking = self.loading || self.refreshing;
            outlook::gap(status, self.config.online, checking)
        });
        // The status line already says when sign-in is missing. A failed check may
        // mention it as one thing to look at, and that stays.
        let needs_sign_in = gap != Some(outlook::Gap::Failed)
            && status.is_some_and(|status| {
                status.detected && !(status.connected && status.checked_at.is_some())
            });
        let summary = row.caption.clone().and_then(|caption| {
            let kept = caption
                .split(token_usage::analytics::separator())
                .filter(|part| !(needs_sign_in && part.to_lowercase().contains("sign")))
                .collect::<Vec<_>>();
            (!kept.is_empty()).then(|| {
                kept.join(", ")
                    .replace(", Cached", ", cached")
                    .replace(", Live", ", live")
            })
        });
        let (dot, state) = match status {
            _ if !on => (theme.faint, "Off".to_string()),
            Some(_) if gap == Some(outlook::Gap::NoKey) => (
                theme.faint,
                "Local history only. Connect OpenCode Go to see limits".to_string(),
            ),
            Some(status) if status.connected && status.checked_at.is_some() => {
                let checked = status
                    .checked_at
                    .map(|at| {
                        let minutes = (self.now - at).num_minutes();
                        if minutes < 1 {
                            "checked just now".to_string()
                        } else if minutes < 60 {
                            format!("checked {minutes} min ago")
                        } else {
                            format!(
                                "checked {}",
                                at.with_timezone(&chrono::Local).format("%b %-d, %H:%M")
                            )
                        }
                    })
                    .unwrap_or_default();
                // The plan is in the caption below, so it is not repeated here.
                (theme.good, format!("Connected, {checked}"))
            }
            Some(status) if status.detected => (
                theme.warn,
                format!(
                    "Found on this computer. {}",
                    match gap {
                        Some(outlook::Gap::Checking) => "Checking its limits",
                        Some(outlook::Gap::Offline) => "Online checks are off",
                        Some(outlook::Gap::Tool) => "Its command-line tool is missing or too old",
                        Some(outlook::Gap::Failed) => "The last check failed",
                        _ => "Sign in to see limits",
                    }
                ),
            ),
            _ => (theme.faint, "Not found on this computer".to_string()),
        };
        let state = match summary {
            Some(summary) if on => format!("{state}. {summary}"),
            _ => state,
        };
        let action = if hint.is_some() {
            "Remove"
        } else if provider == Provider::Cursor {
            "Import CSV"
        } else {
            "Add folder"
        };
        div()
            .when(divider, |row| {
                row.border_t_1().border_color(rgb(theme.grid))
            })
            .py(px(SPACE_S))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .size(px(32.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .bg(rgb(tint(provider, dark)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(usage::logo(provider, dark).size(px(17.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_2XS))
                    .child(
                        div()
                            .text_size(px(TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(TYPE_CAPTION))
                            .text_color(rgb(theme.muted))
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(dot)),
                            )
                            .child(div().truncate().child(state)),
                    )
                    .when(on && !labels.is_empty(), |column| {
                        column.child(
                            div()
                                .truncate()
                                .font_family(mono_font())
                                .text_size(px(TYPE_CAPTION - 1.))
                                .text_color(rgb(theme.faint))
                                .child(labels.join(", ")),
                        )
                    }),
            )
            .when(on, |row| {
                row.child(self.button(
                    format!("hint-{}", provider.key()),
                    action,
                    None,
                    false,
                    UiAction::ConnectionHint(provider),
                    cx,
                ))
            })
            .child(
                div()
                    .h(px(CONTROL_HEIGHT))
                    .flex()
                    .items_center()
                    .child(self.toggle(
                        &format!("include-{}", provider.key()),
                        on,
                        move |view, on, _, cx| {
                            // Turning on an account this computer did not find keeps it listed.
                            view.config.show_hidden[provider.index()] = on && !detected;
                            view.set_connection(provider, on, cx)
                        },
                        cx,
                    )),
            )
    }
    pub(super) fn toggle(
        &self,
        id: &str,
        on: bool,
        change: impl Fn(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        let change = std::rc::Rc::new(change);
        let change_key = change.clone();
        let (track, knob) = if on {
            (theme.focus, 0xffffff)
        } else {
            (theme.off, 0xffffff)
        };
        div()
            .id(SharedString::from(id.to_owned()))
            .focusable()
            .tab_index(0)
            .w(px(44.))
            .h(px(26.))
            .flex_shrink_0()
            .rounded_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .px(px(2.))
            .border_1()
            .border_color(rgb(track))
            .bg(rgb(track))
            .when(on, |track| track.justify_end())
            .when(self.keyboard, |track| {
                track.focus(move |style| style.border_color(rgb(theme.ink)))
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                change(view, !on, window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" || event.keystroke.key == "space" {
                    change_key(view, !on, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(div().size(px(20.)).rounded_full().bg(rgb(knob)))
    }

    // ----- Settings -------------------------------------------------------

    /// Settings: tools first, then how the app looks, refreshes, sits in
    /// the tray and updates. Each group has its name beside its rows.
    pub(super) fn settings(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let narrow = width < 700.;
        let tray_name = if cfg!(target_os = "macos") {
            "Menu bar"
        } else {
            "System tray"
        };
        let (tray_dot, tray_state) = if self.tray_ready {
            (theme.good, "On")
        } else if self.tray_error.is_some() {
            (theme.danger, "Unavailable")
        } else {
            (theme.faint, "Starting")
        };
        let intervals = token_usage::config::REFRESH_INTERVALS
            .into_iter()
            .map(|seconds| {
                (
                    seconds,
                    match seconds {
                        300 => "5 min",
                        600 => "10 min",
                        1800 => "30 min",
                        3600 => "1 hour",
                        _ => "Custom",
                    },
                )
            })
            .collect::<Vec<_>>();
        let section = |heading: &'static str, note: Option<&'static str>, card: Div| {
            div()
                .pt(px(22.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .flex()
                .when(narrow, |section| section.flex_col().gap(px(SPACE_2XS)))
                .when(!narrow, |section| section.items_start().gap(px(48.)))
                .child(
                    div()
                        .when(!narrow, |words| {
                            words.w(px(240.)).flex_shrink_0().pt(px(SPACE_S))
                        })
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(TYPE_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(heading),
                        )
                        .when_some(note, |words, note| {
                            words.child(label(note, theme).line_height(relative(1.45)))
                        }),
                )
                .child(card.when(!narrow, |card| card.flex_1().min_w_0()))
        };
        let content = layout::content_width(width, height);
        div()
            .w(px(content.min(1080.)))
            .flex_shrink_0()
            .pt(px(SPACE_XS))
            .pb(px(SPACE_XL))
            .flex()
            .flex_col()
            .gap(px(SPACE_L))
            .child(
                div()
                    .text_size(px(28.))
                    .line_height(relative(1.2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(section(
                "Tools",
                Some("Turn one off to leave it out of every total. Folders and imports add history the app did not find on its own."),
                self.connections(cx),
            ))
            .child(section(
                "Look",
                Some("How the app appears on this computer."),
                self.card()
                    .child(self.setting_row(
                        "Theme",
                        "",
                        false,
                        self.pills(
                            "appearance",
                            vec![(false, "Light"), (true, "Dark")],
                            self.config.dark,
                            |dark| if dark { UiAction::SetDark(true) } else { UiAction::SetDark(false) },
                            28.,
                            cx,
                        )
                        .into_any_element(),
                    ))
                    .child(self.setting_row(
                        "Privacy mode",
                        "Hide amounts, tokens, project names and paths on screen. Exports keep real values.",
                        true,
                        self.toggle(
                            "privacy-toggle",
                            self.config.privacy,
                            |view, _, window, cx| view.perform(UiAction::Privacy, window, cx),
                            cx,
                        )
                        .into_any_element(),
                    )),
            ))
            .child(section(
                "Refresh",
                Some("Costs are what providers report, or estimates at public API rates. They are not your bill."),
                self.card()
                    .child(self.setting_row(
                        "Check every",
                        if narrow { "" } else { "Checks limits and reads new history in the background" },
                        false,
                        self.pills(
                            "interval",
                            intervals,
                            self.config.refresh_seconds,
                            UiAction::Interval,
                            28.,
                            cx,
                        )
                        .into_any_element(),
                    ))
                    .child(self.setting_row(
                        "Online checks",
                        "Ask providers for live limits and download model prices. Off keeps everything local.",
                        true,
                        self.toggle(
                            "online-toggle",
                            self.config.online,
                            |view, _, window, cx| view.perform(UiAction::Online, window, cx),
                            cx,
                        )
                        .into_any_element(),
                    )),
            ))
            .child(section(
                "In the background",
                Some("Limits at a glance, without opening the window."),
                self.card()
                    .child(self.setting_row(
                        tray_name,
                        self.tray_error.as_deref().unwrap_or(if self.tray_keeps_running() {
                            "Closing the window keeps Token Usage running here"
                        } else {
                            "Closing the window quits the app"
                        }),
                        false,
                        div()
                            .flex()
                            .items_center()
                            .gap(px(SPACE_S))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(TYPE_CAPTION))
                                    .text_color(rgb(theme.muted))
                                    .child(div().size(px(7.)).rounded_full().bg(rgb(tray_dot)))
                                    .child(tray_state),
                            )
                            .child(self.button("settings-quick", "Quick view", None, false, UiAction::Compact, cx))
                            .child(self.button("settings-quit", "Quit", None, false, UiAction::Quit, cx))
                            .into_any_element(),
                    ))
                    .child(self.setting_row(
                        "Alerts",
                        &self.alerts_note(),
                        true,
                        self.toggle(
                            "alerts-toggle",
                            self.config.alerts,
                            |view, _, window, cx| view.perform(UiAction::Alerts, window, cx),
                            cx,
                        )
                        .into_any_element(),
                    ))
                    .child(self.setting_row(
                        "Open at startup",
                        self.startup_note(),
                        true,
                        self.toggle(
                            "startup-toggle",
                            self.system
                                .is_some_and(|system| system.startup == startup::State::On),
                            |view, _, window, cx| view.perform(UiAction::Startup, window, cx),
                            cx,
                        )
                        .into_any_element(),
                    )),
            ))
            .child(section(
                "About",
                Some("Nothing is installed until you choose to."),
                self.card().child({
                    let note = if let Some(version) = &self.update_delayed {
                        format!("{version} delayed. The next launch asks again.")
                    } else {
                        "Looks for a new release on GitHub once a day".into()
                    };
                    self.setting_row(
                        &format!("Token Usage {}", token_usage::update::current_version()),
                        &note,
                        false,
                        self.button(
                            "settings-update",
                            if self.update_checking { "Checking" } else { "Check for updates" },
                            None,
                            false,
                            if self.update_checking { UiAction::Noop } else { UiAction::CheckUpdate },
                            cx,
                        )
                        .into_any_element(),
                    )
                }),
            ))
    }
    /// What alerts do, or what keeps them from working.
    fn alerts_note(&self) -> String {
        if self.config.alerts {
            if self.system.is_some_and(|system| system.alerts_blocked) {
                return if cfg!(target_os = "macos") {
                    "Notifications for Token Usage are off in System Settings"
                } else {
                    "Notifications for Token Usage are off in Windows Settings"
                }
                .into();
            }
            if let Some(error) = &self.alert_error {
                return error.clone();
            }
            if !self.config.online {
                return "Needs online checks, which are off".into();
            }
        }
        "A notification when a tool will run out before it resets, and when it has reset".into()
    }
    fn startup_note(&self) -> &'static str {
        match self.system.map(|system| system.startup) {
            Some(startup::State::Blocked) if cfg!(windows) => {
                "Switched off in Windows, under Startup apps. Turn it on here to allow it again."
            }
            Some(startup::State::Blocked) if cfg!(target_os = "macos") => {
                "Switched off in System Settings, under Login Items"
            }
            Some(startup::State::Unavailable) if token_usage::development() => {
                "Only the installed app can do this, not a build from cargo run"
            }
            Some(startup::State::Unavailable) => {
                "Move Token Usage to the Applications folder to use this"
            }
            _ if cfg!(target_os = "macos") => {
                "Starts in the menu bar when you sign in to this computer"
            }
            _ => "Starts in the tray when you sign in to this computer",
        }
    }
    /// A group of rows, divided by hairlines.
    pub(super) fn card(&self) -> Div {
        div().flex().flex_col()
    }
    /// A settings row: a name with a line of help, and its control.
    pub(super) fn setting_row(
        &self,
        name: &str,
        description: &str,
        divider: bool,
        control: AnyElement,
    ) -> Div {
        let theme = self.theme();
        div()
            .min_h(px(64.))
            .py(px(SPACE_S))
            .when(divider, |row| {
                row.border_t_1().border_color(rgb(theme.grid))
            })
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .child(name.to_owned()),
                    )
                    .when(!description.is_empty(), |text| {
                        text.child(
                            div()
                                .text_size(px(TYPE_CAPTION))
                                .text_color(rgb(theme.muted))
                                .child(description.to_owned()),
                        )
                    }),
            )
            .child(control)
    }
    pub(super) fn update_banner(&self, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let text = if self.update_busy {
            "Downloading the update.".to_owned()
        } else if let Some(offer) = &self.update_offer {
            format!("Version {} is available.", offer.version)
        } else {
            "A new version is available.".to_owned()
        };
        div()
            // Clicks stay on the bar instead of reaching what it covers.
            .occlude()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .right(px(0.))
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .bg(rgb(theme.ink))
            .text_color(rgb(theme.panel))
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(TYPE_BODY))
                    .child(text),
            )
            .when(!self.update_busy, |bar| {
                bar.child(self.button(
                    "update-now",
                    "Update now",
                    None,
                    false,
                    UiAction::UpdateNow,
                    cx,
                ))
                .child(self.button(
                    "update-delay",
                    "Delay",
                    None,
                    false,
                    UiAction::UpdateDelay,
                    cx,
                ))
            })
    }
}
