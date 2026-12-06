use super::*;
use token_usage::model::Provider;

impl Dashboard {
    // ----- Connections ----------------------------------------------------

    pub(super) fn connections(&self, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let recalled = self.connections_view.is_none().then(|| {
            token_usage::connections::Reading::new(self.config.clone()).recall(self.data())
        });
        let view = self
            .connections_view
            .as_ref()
            .unwrap_or_else(|| recalled.as_ref().unwrap());
        div().w_full().max_w(px(760.)).mx_auto().child(
            panel(theme).p(px(0.)).overflow_hidden().children(
                Provider::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, provider)| {
                        self.connection_account(view, provider, index > 0, cx)
                    }),
            ),
        )
    }
    pub(super) fn connection_account(
        &self,
        view: &token_usage::connections::View,
        provider: Provider,
        divider: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme();
        let row = view.row(provider);
        let on = row.on;
        let hint = row.hint.clone();
        let labels = row
            .hint_label
            .iter()
            .cloned()
            .chain(row.found.iter().cloned())
            .collect::<Vec<_>>();
        div()
            .when(divider, |row| {
                row.border_t_1().border_color(rgb(theme.line))
            })
            .px(px(SPACE_M))
            .py(px(SPACE_M))
            .flex()
            .items_start()
            .gap(px(SPACE_S))
            .child(provider_mark(provider, self.config.dark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .child(
                        div()
                            .min_h(px(CONTROL_HEIGHT))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(SPACE_2XS))
                            .child(title(row.title.to_owned(), theme))
                            .when_some(row.caption.clone(), |column, summary| {
                                column.child(caption(summary, theme).truncate())
                            }),
                    )
                    .when(on, |column| {
                        let action = if hint.is_some() {
                            "Clear"
                        } else if provider == Provider::Cursor {
                            "Import CSV"
                        } else {
                            "Add folder"
                        };
                        column
                            .children(labels.iter().map(|text| {
                                div()
                                    .h(px(CONTROL_HEIGHT))
                                    .pl(px(SPACE_S))
                                    .rounded(px(RADIUS))
                                    .bg(rgb(theme.bg))
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_font())
                                            .text_size(px(TYPE_CAPTION))
                                            .text_color(rgb(theme.muted))
                                            .child(text.clone()),
                                    )
                            }))
                            .child(self.button(
                                format!("hint-{}", provider.key()),
                                action,
                                None,
                                false,
                                UiAction::ConnectionHint(provider),
                                cx,
                            ))
                    }),
            )
            .child(
                div()
                    .h(px(CONTROL_HEIGHT))
                    .flex()
                    .items_center()
                    .child(self.toggle(
                        &format!("include-{}", provider.key()),
                        on,
                        move |view, on, _, cx| view.set_connection(provider, on, cx),
                        cx,
                    )),
            )
    }
    pub(super) fn set_listed(&mut self, provider: Provider, on: bool, cx: &mut Context<Self>) {
        let index = provider.index();
        let detected = self
            .data()
            .providers
            .get(index)
            .is_some_and(|status| status.detected);
        self.config.enabled[index] = on;
        self.config.show_hidden[index] = on && !detected;
        self.save(cx);
        self.refresh(cx);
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
            (theme.ink, theme.panel)
        } else {
            (theme.line, theme.panel)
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

    pub(super) fn settings(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let narrow = width < 700.;
        let intervals = token_usage::config::REFRESH_INTERVALS
            .into_iter()
            .map(|seconds| {
                Segment::new(
                    if seconds >= 3600 {
                        format!("{}h", seconds / 3600)
                    } else {
                        format!("{}m", seconds / 60)
                    },
                    self.config.refresh_seconds == seconds,
                    UiAction::Interval(seconds),
                )
            })
            .collect();
        let tray = if self.tray.is_some() {
            "Active"
        } else if self.tray_attempted {
            "Unavailable"
        } else {
            "Starting"
        };
        let section = |name: &str| {
            panel(theme).p(px(0.)).child(
                div()
                    .px(px(SPACE_M))
                    .pt(px(SPACE_M))
                    .pb(px(SPACE_XS))
                    .child(title(name.to_owned(), theme)),
            )
        };
        div()
            .w_full()
            .max_w(px(760.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(
                section("Display")
                    .child(
                        self.preference_row(
                            "Appearance",
                            "",
                            self.segmented(
                                "appearance",
                                vec![
                                    Segment::new(
                                        "Light",
                                        !self.config.dark,
                                        if self.config.dark {
                                            UiAction::Dark
                                        } else {
                                            UiAction::Noop
                                        },
                                    ),
                                    Segment::new(
                                        "Dark",
                                        self.config.dark,
                                        if self.config.dark {
                                            UiAction::Noop
                                        } else {
                                            UiAction::Dark
                                        },
                                    ),
                                ],
                                64.,
                                cx,
                            )
                            .into_any_element(),
                        ),
                    )
                    .child(
                        self.preference_row(
                            "Privacy mode",
                            "Hide amounts, tokens, projects and paths",
                            self.toggle(
                                "privacy-toggle",
                                self.config.privacy,
                                |view, _, window, cx| view.perform(UiAction::Privacy, window, cx),
                                cx,
                            )
                            .into_any_element(),
                        ),
                    ),
            )
            .child(Provider::ALL.into_iter().fold(
                section("Agents"),
                |panel, provider| {
                    let found = self
                        .data()
                        .providers
                        .get(provider.index())
                        .is_some_and(|status| status.detected);
                    let listed = self.data().providers.get(provider.index()).is_some_and(
                        |status| token_usage::config::listed_on_dashboard(&self.config, status),
                    );
                    panel.child(self.preference_row(
                        provider.account_name(),
                        if found {
                            "Found on this machine"
                        } else {
                            "Not found"
                        },
                        self.toggle(
                            &format!("show-agent-{}", provider.key()),
                            listed,
                            move |view, on, _, cx| view.set_listed(provider, on, cx),
                            cx,
                        )
                        .into_any_element(),
                    ))
                },
            ))
            .child(
                section("Data").child(
                    self.preference_row(
                        "Network access",
                        "Allow provider account checks and model price downloads",
                        self.toggle(
                            "online-toggle",
                            self.config.online,
                            |view, _, window, cx| view.perform(UiAction::Online, window, cx),
                            cx,
                        ).into_any_element(),
                    ),
                ).child(
                    self.preference_row(
                        "Automatic refresh",
                        if narrow {
                            ""
                        } else {
                            "Costs are reported or estimated at API rates and exclude subscriptions"
                        },
                        self.segmented("interval", intervals, 44., cx)
                            .into_any_element(),
                    ),
                ),
            )
            .child(
                section(if cfg!(target_os = "macos") {
                    "Menu bar"
                } else {
                    "System tray"
                })
                .child(
                    self.preference_row(
                        tray,
                        self.tray_error
                            .as_deref()
                            .unwrap_or(if self.tray.is_some() {
                                if cfg!(target_os = "macos") {
                                    "Closing hides to the menu bar"
                                } else {
                                    "Closing hides to the system tray"
                                }
                            } else {
                                "Closing the window quits the app"
                            }),
                        div()
                            .flex()
                            .gap(px(SPACE_XS))
                            .child(self.button(
                                "settings-quick",
                                "Quick view",
                                Some("overview"),
                                false,
                                UiAction::Compact,
                                cx,
                            ))
                            .child(self.button(
                                "settings-quit",
                                "Quit",
                                None,
                                false,
                                UiAction::Quit,
                                cx,
                            ))
                            .into_any_element(),
                    ),
                ),
            )
            .child(section("Updates").child({
                let note = if let Some(version) = &self.config.update_delayed {
                    format!("{version} delayed. The next launch asks again.")
                } else {
                    "Checks the latest stable GitHub release".into()
                };
                self.preference_row(
                    &format!("Version {}", token_usage::update::current_version()),
                    &note,
                    self.button(
                        "settings-update",
                        if self.update_checking {
                            "Checking"
                        } else {
                            "Check for updates"
                        },
                        None,
                        false,
                        if self.update_checking {
                            UiAction::Noop
                        } else {
                            UiAction::CheckUpdate
                        },
                        cx,
                    )
                    .into_any_element(),
                )
            }))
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
    pub(super) fn preference_row(&self, name: &str, description: &str, control: AnyElement) -> Div {
        let theme = self.theme();
        div()
            .min_h(px(56.))
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .border_t_1()
            .border_color(rgb(theme.grid))
            .flex()
            .items_center()
            .gap(px(SPACE_L))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_2XS))
                    .child(div().text_size(px(TYPE_BODY)).child(name.to_owned()))
                    .when(!description.is_empty(), |text| {
                        text.child(caption(description.to_owned(), theme))
                    }),
            )
            .child(control)
    }
}
