use super::*;
use token_usage::model::Provider;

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
        // The status line already says when sign-in is missing.
        let needs_sign_in = status.is_some_and(|status| {
            status.detected && !(status.connected && status.checked_at.is_some())
        });
        let summary = row.caption.clone().and_then(|caption| {
            let kept = caption
                .split(token_usage::analytics::separator())
                .filter(|part| !(needs_sign_in && part.to_lowercase().contains("sign")))
                .collect::<Vec<_>>();
            (!kept.is_empty()).then(|| kept.join(token_usage::analytics::separator()))
        });
        let (dot, state) = match status {
            _ if !on => (theme.faint, "Off".to_string()),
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
                "Found on this computer. Sign in to see limits.".to_string(),
            ),
            _ => (theme.faint, "Not found on this computer".to_string()),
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
                row.border_t_1().border_color(rgb(theme.line))
            })
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .flex()
            .items_start()
            .gap(px(SPACE_S))
            .child(
                div()
                    .size(px(30.))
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
                    .when(on, |column| {
                        column
                            .when_some(summary, |column, summary| {
                                column.child(caption(summary, theme).truncate())
                            })
                            .child(
                                div()
                                    .pt(px(SPACE_2XS))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .children(labels.iter().map(|text| {
                                        div()
                                            .max_w_full()
                                            .min_w_0()
                                            .h(px(24.))
                                            .px(px(SPACE_XS))
                                            .rounded(px(6.))
                                            .bg(rgb(theme.wash))
                                            .flex()
                                            .items_center()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(mono_font())
                                                    .text_size(px(TYPE_CAPTION - 1.))
                                                    .text_color(rgb(theme.muted))
                                                    .child(text.clone()),
                                            )
                                    }))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "hint-{}",
                                                provider.key()
                                            )))
                                            .h(px(24.))
                                            .px(px(SPACE_XS))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .text_size(px(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme.focus))
                                            .hover(|s| s.bg(rgb(theme.wash)))
                                            .on_click(cx.listener(move |view, _, window, cx| {
                                                view.perform(
                                                    UiAction::ConnectionHint(provider),
                                                    window,
                                                    cx,
                                                )
                                            }))
                                            .child(action),
                                    ),
                            )
                    }),
            )
            .child(div().h(px(30.)).flex().items_center().child(self.toggle(
                &format!("include-{}", provider.key()),
                on,
                move |view, on, _, cx| {
                    // Turning on an account this computer did not find keeps it listed.
                    view.config.show_hidden[provider.index()] = on && !detected;
                    view.set_connection(provider, on, cx)
                },
                cx,
            )))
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
            (theme.track, 0xffffff)
        };
        div()
            .id(SharedString::from(id.to_owned()))
            .focusable()
            .tab_index(0)
            .w(px(36.))
            .h(px(20.))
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
            .focus(move |style| style.border_color(rgb(theme.focus)))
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
            .child(div().size(px(14.)).rounded_full().bg(rgb(knob)))
    }

    // ----- Settings -------------------------------------------------------

    /// Settings: accounts first, then how the app looks, refreshes, sits in
    /// the tray and updates. Each group is one card of rows.
    pub(super) fn settings(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let narrow = width < 700.;
        let tray_name = if cfg!(target_os = "macos") {
            "Menu bar"
        } else {
            "System tray"
        };
        let (tray_dot, tray_state) = if self.tray.is_some() {
            (theme.good, "On")
        } else if self.tray_attempted {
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
                .flex()
                .flex_col()
                .gap(px(SPACE_XS))
                .child(
                    div()
                        .px(px(SPACE_2XS))
                        .text_size(px(TYPE_BODY - 1.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.ink))
                        .child(heading),
                )
                .child(card)
                .when_some(note, |section, note| {
                    section.child(div().px(px(SPACE_2XS)).child(caption(note, theme)))
                })
        };
        let content = layout::content_width(width, height);
        div()
            .w(px(content.min(760.)))
            .flex_shrink_0()
            .pt(px(SPACE_XS))
            .pb(px(SPACE_XL))
            .flex()
            .flex_col()
            .gap(px(SPACE_L + 4.))
            .child(section(
                "Accounts",
                Some("Turn an account off to leave it out of every total. Folders and imports add history the app did not find on its own."),
                self.connections(cx),
            ))
            .child(section(
                "Appearance",
                None,
                self.card()
                    .child(self.setting_row(
                        ("theme", 0x5e5ce6),
                        "Theme",
                        "",
                        false,
                        self.pills(
                            "appearance",
                            vec![(false, "Light"), (true, "Dark")],
                            self.config.dark,
                            |dark| if dark { UiAction::SetDark(true) } else { UiAction::SetDark(false) },
                            true,
                            cx,
                        )
                        .into_any_element(),
                    ))
                    .child(self.setting_row(
                        ("privacy", 0x8e8e93),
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
                "Refresh and data",
                Some("Costs are what providers report, or estimates at public API rates. They are not your subscription bill."),
                self.card()
                    .child(self.setting_row(
                        ("refresh", 0x30b0c7),
                        "Refresh every",
                        if narrow { "" } else { "Checks limits and reads new history in the background" },
                        false,
                        self.pills(
                            "interval",
                            intervals,
                            self.config.refresh_seconds,
                            UiAction::Interval,
                            true,
                            cx,
                        )
                        .into_any_element(),
                    ))
                    .child(self.setting_row(
                        ("network", 0x34c759),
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
                tray_name,
                None,
                self.card().child(
                    self.setting_row(
                        ("tray", 0xff9500),
                        tray_name,
                        self.tray_error.as_deref().unwrap_or(if self.tray.is_some() {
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
                    ),
                ),
            ))
            .child(section(
                "About",
                None,
                self.card().child({
                    let note = if let Some(version) = &self.config.update_delayed {
                        format!("{version} delayed. The next launch asks again.")
                    } else {
                        "Checks the latest stable release on GitHub".into()
                    };
                    self.setting_row(
                        ("update", 0x007aff),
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
    /// A rounded group of rows.
    pub(super) fn card(&self) -> Div {
        let theme = self.theme();
        div()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .overflow_hidden()
            .flex()
            .flex_col()
    }
    /// A settings row: a colored glyph tile, a name with a line of help, and its control.
    pub(super) fn setting_row(
        &self,
        tile: (&'static str, u32),
        name: &str,
        description: &str,
        divider: bool,
        control: AnyElement,
    ) -> Div {
        let theme = self.theme();
        div()
            .min_h(px(56.))
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .when(divider, |row| {
                row.border_t_1().border_color(rgb(theme.line))
            })
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .child(
                div()
                    .size(px(30.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .bg(rgb(tile.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        gpui::svg()
                            .path(tile.0)
                            .size(px(17.))
                            .text_color(rgb(0xffffff)),
                    ),
            )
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
