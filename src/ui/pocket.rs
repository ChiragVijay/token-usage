//! The quick view: the same three tabs as the window, sized for a glance.
use super::usage::{Mode, RANGES, alpha, logo, meter, range_label, when};
use super::*;

/// The quick view's window size.
pub const POCKET_SIZE: (f32, f32) = (380., 580.);

impl Dashboard {
    pub(super) fn compact_view(&self, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        let analysis = self.analysis_or_empty(self.derived.overview.value(), self.period, None);
        let limits = self.limit_rows();
        let first_out = limits.iter().filter_map(|row| row.out_at).min();
        let short = match self.period {
            Period::Today => " today".to_string(),
            period => format!(" {}", range_label(period, true)),
        };
        let tabs = [
            (
                Mode::Limits,
                "Limits".to_string(),
                if self.config.privacy {
                    analytics::hidden_value().to_string()
                } else if let Some(at) = first_out {
                    when(at)
                } else if limits.iter().any(|row| row.main.is_some()) {
                    "On pace".into()
                } else {
                    analytics::empty_value().into()
                },
                first_out.is_some(),
            ),
            (
                Mode::Cost,
                format!("Cost{short}"),
                self.spend(&analysis.totals),
                false,
            ),
            (
                Mode::Tokens,
                format!("Tokens{short}"),
                self.number(analysis.totals.tokens.total()),
                false,
            ),
        ];
        let now = self.now;
        // (provider, value, fill, bar color, note, note color, value faint)
        let mut rows: Vec<(Provider, String, f32, u32, String, u32, bool)> = vec![];
        let mut sub = String::new();
        match self.mode {
            Mode::Limits => {
                for row in &limits {
                    let Some(limit) = &row.main else { continue };
                    let out = row.out_at;
                    let note = if self.config.privacy {
                        "Hidden".to_string()
                    } else if let Some(out) = out {
                        format!("Out {}", when(out))
                    } else if let Some(reset) = limit.resets_at.filter(|at| *at > now) {
                        format!("Resets {}", when(reset))
                    } else {
                        "No reset date".into()
                    };
                    rows.push((
                        row.provider,
                        if self.config.privacy {
                            analytics::hidden_value().into()
                        } else {
                            format!("{:.0}% left", limit.remaining())
                        },
                        if self.config.privacy {
                            0.
                        } else {
                            (limit.remaining() / 100.) as f32
                        },
                        if out.is_some() {
                            theme.danger
                        } else {
                            color(row.provider, dark)
                        },
                        note,
                        if out.is_some() {
                            theme.danger
                        } else {
                            theme.faint
                        },
                        false,
                    ));
                }
            }
            Mode::Cost | Mode::Tokens => {
                let cost = self.mode == Mode::Cost;
                let value = |totals: &analytics::Totals| {
                    if cost {
                        totals.spend().unwrap_or(0.)
                    } else {
                        totals.tokens.total() as f64
                    }
                };
                let total: f64 = analysis.providers.iter().map(value).sum();
                let mut list = self
                    .visible_accounts()
                    .into_iter()
                    .map(|status| {
                        (
                            status.provider,
                            &analysis.providers[status.provider.index()],
                        )
                    })
                    .filter(|(_, totals)| totals.events > 0)
                    .collect::<Vec<_>>();
                list.sort_by(|a, b| value(b.1).total_cmp(&value(a.1)));
                let top = list
                    .first()
                    .map(|(_, t)| value(t))
                    .unwrap_or(0.)
                    .max(f64::MIN_POSITIVE);
                for (provider, totals) in list {
                    let unpriced = cost && totals.spend().is_none();
                    rows.push((
                        provider,
                        if cost {
                            totals
                                .spend()
                                .map(|v| self.money(v))
                                .unwrap_or_else(|| "Not priced".into())
                        } else {
                            self.number(totals.tokens.total())
                        },
                        (value(totals) / top) as f32,
                        color(provider, dark),
                        if unpriced {
                            "No price reported".into()
                        } else if total > 0. {
                            format!("{:.0}% of total", value(totals) / total * 100.)
                        } else {
                            String::new()
                        },
                        theme.faint,
                        unpriced,
                    ));
                }
                if !self.config.privacy {
                    let sessions = analysis.totals.sessions;
                    sub = format!(
                        "{} {}, {}",
                        views::grouped(sessions),
                        if sessions == 1 { "session" } else { "sessions" },
                        if cost {
                            format!("{} tokens", self.number(analysis.totals.tokens.total()))
                        } else {
                            self.spend(&analysis.totals)
                        }
                    );
                }
            }
        }
        let updated = self
            .data()
            .refreshed_at
            .map(|at| {
                let minutes = (now - at).num_minutes();
                if self.refreshing {
                    "Refreshing".to_string()
                } else if minutes < 1 {
                    "Updated just now".to_string()
                } else if minutes < 60 {
                    format!("Updated {minutes} min ago")
                } else {
                    format!(
                        "Updated {}",
                        at.with_timezone(&chrono::Local).format("%H:%M")
                    )
                }
            })
            .unwrap_or_else(|| {
                if self.loading {
                    "Loading history".into()
                } else {
                    "Not synced".into()
                }
            });
        let empty = rows.is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.bg))
            .child(
                div()
                    .flex()
                    .px(px(6.))
                    .pt(px(6.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .children(tabs.into_iter().map(|(mode, name, value, alarm)| {
                        let active = self.mode == mode;
                        div()
                            .id(SharedString::from(format!("pocket-tab-{name}")))
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .px(px(10.))
                            .pt(px(10.))
                            .pb(px(SPACE_S))
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.mode = mode;
                                view.hovered = None;
                                window.focus(&view.focus);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(TYPE_CAPTION))
                                    .truncate()
                                    .text_color(rgb(if active { theme.ink } else { theme.muted }))
                                    .when(active, |text| text.font_weight(FontWeight::SEMIBOLD))
                                    .child(name),
                            )
                            .child(
                                tabular(div())
                                    .mt(px(SPACE_2XS))
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .text_color(rgb(match (active, alarm) {
                                        (true, true) => theme.danger,
                                        (true, false) => theme.ink,
                                        _ => theme.faint,
                                    }))
                                    .child(value),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(10.))
                                    .right(px(10.))
                                    .bottom(px(-1.))
                                    .h(px(2.))
                                    .rounded(px(1.))
                                    .when(active, |bar| bar.bg(rgb(theme.ink))),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(SPACE_M))
                    .pr(px(SPACE_S))
                    .pt(px(10.))
                    .pb(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(sub),
                    )
                    .child(
                        self.pills(
                            "pocket-range",
                            RANGES
                                .into_iter()
                                .map(|period| (period, range_label(period, true)))
                                .collect(),
                            self.period,
                            UiAction::Period,
                            true,
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("pocket-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(SPACE_XS))
                    .when(empty, |list| {
                        list.child(div().p(px(SPACE_XS)).child(caption(
                            if self.loading {
                                "Loading history"
                            } else if self.mode == Mode::Limits {
                                "No account reports a limit"
                            } else {
                                "No usage in this range"
                            },
                            theme,
                        )))
                    })
                    .children(rows.into_iter().map(
                        |(provider, value, fill, bar, note, note_color, faint)| {
                            div()
                                .px(px(SPACE_XS))
                                .py(px(9.))
                                .rounded(px(8.))
                                .hover(|s| s.bg(rgb(theme.wash)))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(SPACE_XS))
                                        .child(logo(provider, dark))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(provider.account_name()),
                                        )
                                        .child(
                                            tabular(div())
                                                .text_color(rgb(if faint {
                                                    theme.faint
                                                } else {
                                                    theme.ink
                                                }))
                                                .child(value),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .mt(px(6.))
                                        .ml(px(22.))
                                        .child(div().flex_1().child(meter(
                                            fill,
                                            bar,
                                            theme.track,
                                            3.,
                                        )))
                                        .child(
                                            tabular(div())
                                                .min_w(px(112.))
                                                .flex()
                                                .justify_end()
                                                .text_size(px(TYPE_CAPTION))
                                                .text_color(rgb(note_color))
                                                .child(note),
                                        ),
                                )
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_XS))
                    .pl(px(SPACE_M))
                    .pr(px(10.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .child(
                        tabular(div())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(updated),
                    )
                    .child(self.ghost_button(
                        "pocket-refresh",
                        "refresh",
                        "Refresh",
                        false,
                        UiAction::Refresh,
                        cx,
                    ))
                    .child(
                        div()
                            .id("pocket-open")
                            .h(px(28.))
                            .px(px(SPACE_S))
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .bg(rgb(theme.well))
                            .hover(|s| s.bg(alpha(theme.ink, 0.1)))
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.perform(UiAction::Page(Page::Usage), window, cx)
                            }))
                            .child("Open Token Usage"),
                    ),
            )
    }
}
