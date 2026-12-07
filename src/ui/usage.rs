//! The main window: Limits, Cost and Tokens behind one row of tabs, each tab
//! showing its own headline value, with a time range beside them.
use super::*;
use chrono::{DateTime, Duration as Span, Local, TimeZone, Timelike};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use token_usage::{
    analytics::{Analysis, Totals},
    model::{LimitWindow, ProviderStatus},
    runway,
};

/// How far ahead the runway bars look.
const HORIZON_HOURS: i64 = 7 * 24;
pub(super) const HEADER_HEIGHT: f32 = 52.;
const CHART_HEIGHT: f32 = 280.;
const AXIS_WIDTH: f32 = 44.;
const ICON_SMALL: f32 = 14.;
const LOGO: f32 = 14.;
/// Breakdown rows past this many are left out; the table is a summary.
const BREAKDOWN_ROWS: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Limits,
    Cost,
    Tokens,
}
impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Limits => "Limits",
            Self::Cost => "Cost",
            Self::Tokens => "Tokens",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::Limits => "limits",
            Self::Cost => "cost",
            Self::Tokens => "tokens",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Model,
    Project,
    Day,
}

/// The ranges offered in the window, shortest first.
pub const RANGES: [Period; 4] = [Period::Today, Period::Week, Period::Month, Period::Quarter];

pub(super) fn range_label(period: Period, narrow: bool) -> &'static str {
    match (period, narrow) {
        (Period::Today, _) => "Today",
        (Period::Week, false) => "7 days",
        (Period::Month, false) => "30 days",
        (Period::Quarter, false) => "90 days",
        (Period::Week, true) => "7d",
        (Period::Month, true) => "30d",
        (Period::Quarter, true) => "90d",
        (Period::TwoHours, _) => "2 hours",
        (Period::Day, _) => "24 hours",
    }
}

/// "Sun 08:20" in local time.
pub(super) fn when(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%a %H:%M").to_string()
}

/// "3h 1m", "2d 4h", "12m".
fn span(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let minutes = (to - from).num_minutes().max(0);
    let (days, hours, mins) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// The part of a limit's label after "Weekly · ", for windows scoped to a model.
fn scope_of(label: &str) -> Option<&str> {
    let separator = analytics::separator();
    label.split_once(separator).map(|(_, scope)| scope)
}

fn page_pad(width: f32) -> f32 {
    if width < 720. {
        SPACE_M
    } else if width < 1100. {
        SPACE_XL
    } else {
        48.
    }
}

pub(super) fn alpha(color: u32, alpha: f32) -> Rgba {
    let mut color = rgb(color);
    color.a = alpha;
    color
}

/// One account's limits, ready to draw.
pub(super) struct LimitRow {
    pub(super) provider: Provider,
    pub(super) plan: String,
    pub(super) session: Option<LimitWindow>,
    pub(super) main: Option<LimitWindow>,
    pub(super) out_at: Option<DateTime<Utc>>,
    pub(super) stale: bool,
}

impl Dashboard {
    // ----- Shell ----------------------------------------------------------

    /// Header, then the page. Every page shares it.
    pub(super) fn shell(&self, width: f32, content: AnyElement, cx: &Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.top_bar(width, cx))
            .child(
                div()
                    .id(SharedString::from(format!("scroll-{}", self.page.title())))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
    }

    fn top_bar(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let pad = page_pad(width);
        let updated = if self.refreshing {
            "Refreshing".to_string()
        } else if self.loading {
            "Loading history".to_string()
        } else {
            self.data()
                .refreshed_at
                .map(|at| {
                    let minutes = (self.now - at).num_minutes();
                    if minutes < 1 {
                        "Updated just now".to_string()
                    } else if minutes < 60 {
                        format!("Updated {minutes} min ago")
                    } else {
                        format!("Updated {}", at.with_timezone(&Local).format("%H:%M"))
                    }
                })
                .unwrap_or_else(|| "Not synced".into())
        };
        let on_usage = self.page == Page::Usage;
        div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(pad - SPACE_XS))
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .id("crumb-usage")
                    .px(px(SPACE_XS))
                    .py(px(SPACE_2XS))
                    .rounded(px(RADIUS))
                    .cursor_pointer()
                    .text_color(rgb(if on_usage { theme.muted } else { theme.ink }))
                    .when(!on_usage, |crumb| crumb.hover(|s| s.bg(rgb(theme.wash))))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.perform(UiAction::Page(Page::Usage), window, cx)
                    }))
                    .child("Usage"),
            )
            .child(div().text_color(rgb(theme.faint)).child("/"))
            .child(if on_usage {
                self.account_crumb(cx).into_any_element()
            } else {
                div()
                    .px(px(SPACE_XS))
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.page.title())
                    .into_any_element()
            })
            .child(div().flex_1())
            .when(width >= 560., |row| {
                row.child(
                    tabular(div())
                        .text_size(px(TYPE_CAPTION))
                        .text_color(rgb(theme.faint))
                        .mr(px(SPACE_2XS))
                        .child(updated),
                )
            })
            .child(self.ghost_button(
                "top-refresh",
                "refresh",
                "Refresh (Ctrl+R)",
                false,
                UiAction::Refresh,
                cx,
            ))
            .child(self.ghost_button(
                "top-activity",
                "activity",
                "Activity",
                self.page == Page::Activity,
                UiAction::Page(if self.page == Page::Activity {
                    Page::Usage
                } else {
                    Page::Activity
                }),
                cx,
            ))
            .child(self.ghost_button(
                "top-settings",
                "settings",
                "Settings",
                self.page == Page::Settings,
                UiAction::Page(if self.page == Page::Settings {
                    Page::Usage
                } else {
                    Page::Settings
                }),
                cx,
            ))
    }

    /// A borderless square icon button for the header.
    pub(super) fn ghost_button(
        &self,
        id: &'static str,
        glyph: &'static str,
        tooltip: &'static str,
        active: bool,
        action: UiAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        div()
            .id(id)
            .size(px(28.))
            .flex_shrink_0()
            .rounded(px(RADIUS))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(active, |button| button.bg(rgb(theme.wash)))
            .hover(|s| s.bg(rgb(theme.wash)))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(tooltip).build(window, cx)
            })
            .on_click(
                cx.listener(move |view, _, window, cx| view.perform(action.clone(), window, cx)),
            )
            .child(
                icon(glyph, theme)
                    .size(px(ICON_SMALL + 1.))
                    .text_color(rgb(if active { theme.ink } else { theme.muted })),
            )
    }

    /// "All accounts" in the breadcrumb, a menu of accounts.
    fn account_crumb(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = self.theme();
        let weak = cx.weak_entity();
        let provider = self.provider;
        let options = std::iter::once(None)
            .chain(self.visible_accounts().iter().map(|s| Some(s.provider)))
            .collect::<Vec<_>>();
        let variant = gpui_component::button::ButtonCustomVariant::new(cx)
            .color(rgb(theme.bg).into())
            .foreground(rgb(theme.ink).into())
            .border(rgb(theme.bg).into())
            .hover(rgb(theme.wash).into())
            .active(rgb(theme.wash).into());
        use gpui_component::Sizable;
        use gpui_component::button::{Button, ButtonVariants};
        Button::new("crumb-account")
            .small()
            .h(px(26.))
            .px(px(SPACE_XS))
            .rounded(px(RADIUS))
            .custom(variant)
            .child(
                div()
                    .text_size(px(TYPE_BODY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.ink))
                    .child(
                        provider
                            .map(Provider::account_name)
                            .unwrap_or("All accounts"),
                    ),
            )
            .child(
                icon("chevron", theme)
                    .size(px(12.))
                    .text_color(rgb(theme.muted)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for option in &options {
                    let option = *option;
                    let view = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(
                            option.map(Provider::account_name).unwrap_or("All accounts"),
                        )
                        .checked(provider == option)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.perform(UiAction::Provider(option), window, cx)
                            });
                        }),
                    );
                }
                menu
            })
    }

    // ----- Usage page -------------------------------------------------------

    pub(super) fn usage_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let pad = page_pad(width);
        let body = match self.mode {
            Mode::Limits => self.limits_body(width, cx),
            Mode::Cost | Mode::Tokens => self.flow_body(width, cx),
        };
        div().flex().flex_col().child(self.tabs(width, cx)).child(
            div()
                .px(px(pad))
                .pt(px(SPACE_L + 4.))
                .pb(px(40.))
                .child(body),
        )
    }

    pub(super) fn limit_rows(&self) -> Vec<LimitRow> {
        let now = self.now;
        self.visible_accounts()
            .into_iter()
            .filter(|status| self.provider.is_none_or(|p| p == status.provider))
            .map(|status: &ProviderStatus| {
                let main = runway::binding(status, now).cloned();
                LimitRow {
                    provider: status.provider,
                    plan: status
                        .plan
                        .as_deref()
                        .map(views::plan_name)
                        .unwrap_or_default(),
                    session: runway::session(status).cloned(),
                    out_at: main.as_ref().and_then(|limit| runway::runs_out(limit, now)),
                    main,
                    stale: status.stale && status.checked_at.is_none(),
                }
            })
            .collect()
    }

    /// The analysis behind the tabs and the page: the range, for the chosen account.
    pub(super) fn current(&self) -> Arc<Analysis> {
        let value = if self.provider.is_some() {
            self.derived.scoped.value()
        } else {
            self.derived.overview.value()
        };
        self.analysis_or_empty(value, self.period, self.provider)
    }

    fn tabs(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let pad = page_pad(width);
        let narrow = width < 900.;
        let analysis = self.current();
        let rows = self.limit_rows();
        let first_out = rows.iter().filter_map(|row| row.out_at).min();
        let limits_value = if self.config.privacy {
            analytics::hidden_value().to_string()
        } else if let Some(at) = first_out {
            when(at)
        } else if rows.iter().any(|row| row.main.is_some()) {
            "On pace".into()
        } else {
            analytics::empty_value().into()
        };
        let range = range_label(self.period, false).to_lowercase();
        let tabs = [
            (
                Mode::Limits,
                limits_value,
                String::new(),
                first_out.is_some(),
            ),
            (
                Mode::Cost,
                self.spend(&analysis.totals),
                range.clone(),
                false,
            ),
            (
                Mode::Tokens,
                self.number(analysis.totals.tokens.total()),
                range,
                false,
            ),
        ];
        div()
            .flex()
            .items_end()
            .gap(px(if narrow { 0. } else { SPACE_XS }))
            .pt(px(SPACE_L))
            .px(px(pad - 14.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .children(tabs.into_iter().map(|(mode, value, hint, alarm)| {
                let active = self.mode == mode;
                div()
                    .id(SharedString::from(format!("tab-{}", mode.label())))
                    .relative()
                    .flex_shrink_0()
                    .when(narrow, |tab| tab.flex_1().min_w_0())
                    .when(!narrow, |tab| tab.min_w(px(188.)))
                    .px(px(14.))
                    .pt(px(SPACE_S))
                    .pb(px(SPACE_M))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.perform(UiAction::Mode(mode), window, cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(TYPE_BODY - 1.))
                            .text_color(rgb(if active { theme.ink } else { theme.muted }))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .child(
                                icon(mode.icon(), theme)
                                    .size(px(ICON_SMALL))
                                    .text_color(rgb(if active { theme.ink } else { theme.muted })),
                            )
                            .child(mode.label())
                            .when(!hint.is_empty() && !narrow, |row| {
                                row.child(
                                    div()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(rgb(theme.faint))
                                        .child(hint),
                                )
                            }),
                    )
                    .child(
                        tabular(div())
                            .mt(px(10.))
                            .text_size(px(if narrow { 22. } else { 30. }))
                            .line_height(relative(1.))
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
                            .left(px(14.))
                            .right(px(14.))
                            .bottom(px(-1.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .when(active, |bar| bar.bg(rgb(theme.ink))),
                    )
            }))
            .child(div().flex_1())
            // Limits always look at the live allowance, so a range does nothing there.
            .when(self.mode != Mode::Limits, |row| {
                row.child(div().pb(px(SPACE_M)).child(self.range_control(narrow, cx)))
            })
    }

    /// A pill segmented control: a quiet well with the chosen item raised.
    pub(super) fn pills<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        items: Vec<(T, &'static str)>,
        current: T,
        action: fn(T) -> UiAction,
        small: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        div()
            .flex()
            .flex_shrink_0()
            .p(px(if small { 2. } else { 3. }))
            .rounded(px(if small { 7. } else { 9. }))
            .bg(rgb(theme.well))
            .children(items.into_iter().enumerate().map(|(index, (value, text))| {
                let active = value == current;
                div()
                    .id(SharedString::from(format!("{id}-{index}")))
                    .h(px(if small { 22. } else { 28. }))
                    .px(px(if small { 9. } else { 13. }))
                    .flex()
                    .items_center()
                    .rounded(px(if small { 5. } else { 7. }))
                    .cursor_pointer()
                    .text_size(px(if small { TYPE_CAPTION } else { TYPE_BODY - 1. }))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { theme.ink } else { theme.muted }))
                    .when(active, |pill| {
                        pill.bg(rgb(theme.chip)).when(!dark, |pill| {
                            pill.shadow(vec![BoxShadow {
                                color: hsla(0., 0., 0., 0.12),
                                offset: point(px(0.), px(1.)),
                                blur_radius: px(2.),
                                spread_radius: px(0.),
                            }])
                        })
                    })
                    .when(!active, |pill| pill.hover(|s| s.text_color(rgb(theme.ink))))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.perform(action(value), window, cx)
                    }))
                    .child(text)
            }))
    }

    pub(super) fn range_control(&self, narrow: bool, cx: &Context<Self>) -> Div {
        self.pills(
            "range",
            RANGES
                .into_iter()
                .map(|period| (period, range_label(period, narrow)))
                .collect(),
            self.period,
            UiAction::Period,
            false,
            cx,
        )
    }

    // ----- Limits -----------------------------------------------------------

    fn limits_body(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let rows = self.limit_rows();
        if rows.is_empty() {
            return div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(SPACE_S))
                .child(
                    div()
                        .text_size(px(TYPE_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No accounts yet"),
                )
                .child(label(
                    "Connect an account to see its limits and usage.",
                    theme,
                ))
                .child(self.button(
                    "limits-connect",
                    "Connect accounts",
                    None,
                    false,
                    UiAction::Page(Page::Settings),
                    cx,
                ));
        }
        let narrow = width < 860.;
        let now = self.now;
        let horizon = Span::hours(HORIZON_HOURS);
        let at = move |time: DateTime<Utc>| -> f32 {
            ((time - now).num_seconds() as f32 / horizon.num_seconds() as f32).clamp(0., 1.)
        };
        // Day marks along the runway header: now, then each local midnight.
        let mut marks = vec![(0f32, "Now".to_string(), true)];
        let today = now.with_timezone(&Local).date_naive();
        for day in 1..=7 {
            let date = today + Span::days(day);
            if let Some(midnight) = Local
                .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap_or_default())
                .earliest()
            {
                let x = at(midnight.with_timezone(&Utc));
                if x > 0.06 && x < 0.97 {
                    marks.push((x, midnight.format("%a").to_string(), false));
                }
            }
        }
        let columns =
            |account: AnyElement, session: AnyElement, runway: AnyElement, left: AnyElement| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(if narrow { SPACE_M } else { 28. }))
                    .child(
                        div()
                            .w(px(if narrow { 150. } else { 200. }))
                            .flex_shrink_0()
                            .min_w_0()
                            .child(account),
                    )
                    .when(!narrow, |row| {
                        row.child(div().w(px(150.)).flex_shrink_0().child(session))
                    })
                    .child(div().flex_1().min_w_0().child(runway))
                    .child(
                        div()
                            .w(px(if narrow { 110. } else { 140. }))
                            .flex_shrink_0()
                            .child(left),
                    )
            };
        let header = columns(
            label("Account", theme)
                .text_size(px(TYPE_BODY - 1.))
                .into_any_element(),
            label("5-hour session", theme)
                .text_size(px(TYPE_BODY - 1.))
                .into_any_element(),
            div()
                .relative()
                .h(px(18.))
                .children(marks.into_iter().map(|(x, text, now)| {
                    div()
                        .absolute()
                        .left(relative(x))
                        .text_size(px(TYPE_CAPTION))
                        .text_color(rgb(if now { theme.ink } else { theme.faint }))
                        .when(now, |mark| mark.font_weight(FontWeight::MEDIUM))
                        .child(text)
                }))
                .into_any_element(),
            label("Left", theme)
                .text_size(px(TYPE_BODY - 1.))
                .text_right()
                .into_any_element(),
        )
        .pb(px(10.))
        .border_b_1()
        .border_color(rgb(theme.line));
        let privacy = self.config.privacy;
        let dark = self.config.dark;
        let body = rows.into_iter().map(|row| {
            let account = div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SPACE_XS))
                        .text_size(px(TYPE_BODY))
                        .child(logo(row.provider, dark))
                        .child(div().truncate().child(row.provider.account_name())),
                )
                .when(!row.plan.is_empty(), |cell| {
                    cell.child(
                        caption(row.plan.clone(), theme)
                            .text_color(rgb(theme.muted))
                            .ml(px(LOGO + SPACE_XS))
                            .truncate(),
                    )
                });
            let session = match &row.session {
                Some(limit) if !privacy => {
                    // A session past its reset time is full again; the next
                    // refresh confirms it.
                    let reset = limit.expired(now);
                    let left = if reset { 100. } else { limit.remaining() };
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            tabular(div())
                                .flex()
                                .justify_between()
                                .text_size(px(TYPE_CAPTION))
                                .child(
                                    div()
                                        .text_color(rgb(if left <= 10. {
                                            theme.danger
                                        } else {
                                            theme.ink
                                        }))
                                        .child(format!("{left:.0}% left")),
                                )
                                .child(div().text_color(rgb(theme.faint)).child(if reset {
                                    "Just reset".to_string()
                                } else {
                                    limit.resets_at.map(|at| span(now, at)).unwrap_or_default()
                                })),
                        )
                        .child(meter(
                            left as f32 / 100.,
                            if left <= 10. {
                                theme.danger
                            } else {
                                color(row.provider, dark)
                            },
                            theme.track,
                            4.,
                        ))
                }
                Some(_) => caption("Hidden", theme),
                None => div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(caption("No session limit", theme))
                    .child(meter(0., theme.bar, theme.track, 4.)),
            };
            let runway = self.runway_bar(&row, now, at);
            let left = match &row.main {
                Some(limit) if !privacy => {
                    let alarm = row.out_at.is_some();
                    let note = if let Some(out) = row.out_at {
                        format!("Out {}", when(out))
                    } else if let Some(reset) = limit.resets_at.filter(|at| *at > now) {
                        format!("Resets {}", when(reset))
                    } else if limit.expired(now) {
                        "Refresh needed".into()
                    } else {
                        "No reset date".into()
                    };
                    let note = match scope_of(&limit.label) {
                        Some(scope) => format!("{scope}: {}", lower_first(&note)),
                        None => note,
                    };
                    // Credit allowances read like the rest, in percent, with the
                    // balance beside the reset.
                    let note = match &limit.credits {
                        Some(credits) => {
                            format!("{}, {}", credits_left(credits), lower_first(&note))
                        }
                        None => note,
                    };
                    let value = format!("{:.0}%", limit.remaining());
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(2.))
                        .child(
                            tabular(div())
                                .text_size(px(TYPE_BODY - 1.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if alarm { theme.danger } else { theme.ink }))
                                .child(value),
                        )
                        .child(
                            tabular(div())
                                .text_size(px(TYPE_CAPTION))
                                .text_color(rgb(if alarm { theme.danger } else { theme.faint }))
                                .truncate()
                                .child(note),
                        )
                }
                Some(_) => div().flex().justify_end().child(caption("Hidden", theme)),
                None => div().flex().justify_end().child(caption(
                    if row.stale {
                        "Not checked"
                    } else {
                        "No allowance"
                    },
                    theme,
                )),
            };
            columns(
                account.into_any_element(),
                session.into_any_element(),
                runway.into_any_element(),
                left.into_any_element(),
            )
            .py(px(14.))
            .border_b_1()
            .border_color(rgb(theme.line))
        });
        let swatch = |fill: Rgba, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().w(px(14.)).h(px(6.)).rounded(px(3.)).bg(fill))
                .child(text)
        };
        div().flex().flex_col().child(header).children(body).child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(SPACE_L))
                .pt(px(SPACE_S))
                .text_size(px(TYPE_CAPTION))
                .text_color(rgb(theme.muted))
                .child(swatch(rgb(theme.muted), "Lasts at the current pace"))
                .child(swatch(alpha(theme.danger, 0.3), "Out until reset"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().w(px(2.)).h(px(12.)).bg(rgb(theme.ink)))
                        .child("Reset"),
                ),
        )
    }

    /// Allowance left over the next week: solid while it lasts, faint red from
    /// the moment it runs out until it resets, and a tick at the reset.
    fn runway_bar(
        &self,
        row: &LimitRow,
        now: DateTime<Utc>,
        at: impl Fn(DateTime<Utc>) -> f32,
    ) -> Div {
        let theme = self.theme();
        let track = div()
            .absolute()
            .left_0()
            .top(px(5.))
            .h(px(6.))
            .w_full()
            .rounded(px(3.))
            .bg(rgb(theme.track));
        let bar = div().relative().h(px(16.)).w_full().child(track);
        let Some(limit) = row.main.as_ref().filter(|_| !self.config.privacy) else {
            return bar;
        };
        let reset = limit.resets_at.filter(|at| *at > now);
        let (end, color) = match (row.out_at, reset) {
            (Some(out), _) => (at(out), theme.danger),
            (None, Some(reset)) => (at(reset), color(row.provider, self.config.dark)),
            // No reset to measure against: show what is left.
            (None, None) => (
                (limit.remaining() / 100.) as f32,
                color(row.provider, self.config.dark),
            ),
        };
        bar.child(
            div()
                .absolute()
                .left_0()
                .top(px(5.))
                .h(px(6.))
                .w(relative(end.max(0.006)))
                .rounded(px(3.))
                .bg(rgb(color)),
        )
        .when_some(row.out_at.zip(reset), |bar, (out, reset)| {
            let (from, to) = (at(out), at(reset));
            bar.when(to > from, |bar| {
                bar.child(
                    div()
                        .absolute()
                        .top(px(5.))
                        .h(px(6.))
                        .left(relative(from))
                        .w(relative(to - from))
                        .bg(alpha(theme.danger, 0.3)),
                )
            })
        })
        .when_some(reset.filter(|reset| at(*reset) < 1.), |bar, reset| {
            bar.child(
                div()
                    .absolute()
                    .top_0()
                    .h(px(16.))
                    .w(px(2.))
                    .left(relative(at(reset)))
                    .bg(rgb(theme.ink)),
            )
        })
    }

    // ----- Cost and Tokens ----------------------------------------------------

    fn flow_body(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let cost = self.mode == Mode::Cost;
        let analysis = self.current();
        let all = self.analysis_or_empty(self.derived.overview.value(), self.period, None);
        let stacked = width < 1000.;
        let accounts = self.account_list(&all, cost, cx);
        let chart = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(SPACE_M))
            .child(section_title(
                format!(
                    "{} per {}",
                    if cost { "Spend" } else { "Tokens" },
                    if self.period.bucket_seconds() < 86400 {
                        "hour"
                    } else {
                        "day"
                    }
                ),
                theme,
            ))
            .child(self.area_chart(&analysis, cost, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(40.))
            .child(
                div()
                    .flex()
                    .when(stacked, |row| row.flex_col().gap(px(SPACE_XL)))
                    .when(!stacked, |row| row.gap(px(56.)))
                    .child(
                        div()
                            .when(!stacked, |list| list.w(px(320.)).flex_shrink_0())
                            .child(accounts),
                    )
                    .child(chart),
            )
            .child(self.totals_row(&analysis.totals, cost, width))
            .child(self.mix(&analysis.totals))
            .child(self.breakdown(&analysis, cost, width, cx))
    }

    fn account_list(&self, all: &Analysis, cost: bool, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        let value = |totals: &Totals| -> f64 {
            if cost {
                totals.spend().unwrap_or(0.)
            } else {
                totals.tokens.total() as f64
            }
        };
        let sum: f64 = all.providers.iter().map(value).sum();
        let mut rows = self
            .visible_accounts()
            .into_iter()
            .map(|status| (status.provider, &all.providers[status.provider.index()]))
            .filter(|(_, totals)| totals.events > 0)
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| value(b.1).total_cmp(&value(a.1)));
        let top = rows
            .first()
            .map(|row| value(row.1))
            .unwrap_or(0.)
            .max(f64::MIN_POSITIVE);
        let selected = self.provider;
        div()
            .flex()
            .flex_col()
            .child(section_title(
                if cost {
                    "Spend by account"
                } else {
                    "Tokens by account"
                },
                theme,
            ))
            .child(div().h(px(10.)))
            .when(rows.is_empty(), |list| {
                list.child(caption(
                    if self.loading {
                        "Loading history"
                    } else {
                        "No usage in this range"
                    },
                    theme,
                ))
            })
            .children(rows.into_iter().map(|(provider, totals)| {
                let on = selected == Some(provider);
                let share = if sum > 0. {
                    value(totals) / sum * 100.
                } else {
                    0.
                };
                let shown = if cost {
                    totals
                        .spend()
                        .map(|v| self.money(v))
                        .unwrap_or_else(|| "Not priced".into())
                } else {
                    self.number(totals.tokens.total())
                };
                let detail = if cost && totals.spend().is_none() {
                    "No price reported".to_string()
                } else {
                    format!("{share:.1}%")
                };
                div()
                    .id(SharedString::from(format!("account-{}", provider.key())))
                    .mx(px(-10.))
                    .px(px(10.))
                    .py(px(SPACE_XS))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(on, |row| row.bg(rgb(theme.wash)))
                    .hover(|s| s.bg(rgb(theme.wash)))
                    .when(selected.is_some() && !on, |row| row.opacity(0.5))
                    .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                        let next = hovered.then_some(provider);
                        if (*hovered || view.spotlight == Some(provider)) && view.spotlight != next
                        {
                            view.spotlight = next;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let next = if view.provider == Some(provider) {
                            None
                        } else {
                            Some(provider)
                        };
                        view.perform(UiAction::Provider(next), window, cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(SPACE_XS))
                            .text_size(px(TYPE_BODY))
                            .child(logo(provider, dark))
                            .child(div().truncate().child(provider.account_name()))
                            .child(
                                tabular(div())
                                    .text_size(px(TYPE_CAPTION))
                                    .text_color(rgb(theme.muted))
                                    .child(format!(
                                        "{} {}",
                                        totals.sessions,
                                        if totals.sessions == 1 {
                                            "session"
                                        } else {
                                            "sessions"
                                        }
                                    )),
                            )
                            .child(div().flex_1())
                            .child(
                                tabular(div())
                                    .text_color(rgb(if cost && totals.spend().is_none() {
                                        theme.faint
                                    } else {
                                        theme.ink
                                    }))
                                    .child(shown),
                            ),
                    )
                    .child(
                        div()
                            .pl(px(LOGO + SPACE_XS))
                            .pt(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().flex_1().child(meter(
                                (value(totals) / top) as f32,
                                color(provider, dark),
                                theme.track,
                                3.,
                            )))
                            .child(
                                tabular(div())
                                    .text_size(px(TYPE_CAPTION))
                                    .text_color(rgb(theme.muted))
                                    .child(detail),
                            ),
                    )
            }))
    }

    fn area_chart(&self, analysis: &Analysis, cost: bool, cx: &Context<Self>) -> Stateful<Div> {
        let theme = self.theme();
        let dark = self.config.dark;
        let value = |bucket: &token_usage::analytics::Bucket, provider: Provider| {
            if cost {
                bucket.cost[provider.index()]
            } else {
                bucket.tokens[provider.index()] as f64
            }
        };
        // Largest account at the bottom, so the biggest band sits on the axis.
        let mut series = Provider::ALL
            .into_iter()
            .map(|provider| {
                let total: f64 = analysis.buckets.iter().map(|b| value(b, provider)).sum();
                (provider, total)
            })
            .filter(|(_, total)| *total > 0.)
            .collect::<Vec<_>>();
        series.sort_by(|a, b| b.1.total_cmp(&a.1));
        let count = analysis.buckets.len();
        let totals = analysis
            .buckets
            .iter()
            .map(|bucket| series.iter().map(|(p, _)| value(bucket, *p)).sum::<f64>())
            .collect::<Vec<_>>();
        let max = totals.iter().copied().fold(0., f64::max);
        let (step, ticks) = charts::nice_scale(max);
        let top = step * ticks as f64;
        let axis = |value: f64| {
            if self.config.privacy {
                String::new()
            } else if cost {
                charts::short_money(value, step)
            } else {
                charts::short_number(value)
            }
        };
        let hovered = self
            .hovered
            .filter(|(chart, index)| *chart == "area" && *index < count)
            .map(|(_, index)| index);
        let spotlight = self.spotlight;
        // Cumulative tops per layer: layers[k][i] is the top of layer k at bucket i.
        let mut running = vec![0f64; count];
        let layers = series
            .iter()
            .map(|(provider, _)| {
                for (i, bucket) in analysis.buckets.iter().enumerate() {
                    running[i] += value(bucket, *provider);
                }
                let dim = spotlight.is_some_and(|p| p != *provider);
                (color(*provider, dark), running.clone(), dim)
            })
            .collect::<Vec<_>>();
        // A dot on each account's line at the hovered day.
        let dots = hovered
            .map(|index| {
                let x = slot_x(index, count);
                let mut below = 0f64;
                layers
                    .iter()
                    .filter_map(|(shade, line, _)| {
                        let own = line[index] - below;
                        below = line[index];
                        (own > 0. && top > 0.).then(|| {
                            div()
                                .absolute()
                                .left(relative(x))
                                .top(relative(1. - (line[index] / top) as f32))
                                .ml(px(-4.5))
                                .mt(px(-4.5))
                                .size(px(9.))
                                .rounded_full()
                                .border_2()
                                .border_color(rgb(theme.panel))
                                .bg(rgb(*shade))
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        // Dark backgrounds need a stronger fill, or warm colors turn brown.
        let fill_alpha = if dark { (0.78, 0.22) } else { (0.4, 0.1) };
        let painted = self.plot_bounds.clone();
        let plot = canvas(
            move |_, _, _| {},
            move |bounds, _, window, _| {
                painted.set(Some(bounds));
                if count == 0 || top <= 0. {
                    return;
                }
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let x = |i: usize| bounds.origin.x + px(slot_x(i, count) * w);
                let y = |v: f64| bounds.origin.y + px(h - (v / top) as f32 * h);
                // Monotone curves (Fritsch-Carlson): smooth, but never above or
                // below the values on either side, so no false peaks.
                let tangents = |line: &[f64]| -> Vec<f64> {
                    let d = (0..count.saturating_sub(1))
                        .map(|i| line[i + 1] - line[i])
                        .collect::<Vec<_>>();
                    (0..count)
                        .map(|i| {
                            if i == 0 {
                                d.first().copied().unwrap_or(0.)
                            } else if i == count - 1 {
                                d[i - 1]
                            } else if d[i - 1] * d[i] <= 0. {
                                0.
                            } else {
                                2. / (1. / d[i - 1] + 1. / d[i])
                            }
                        })
                        .collect()
                };
                let segment =
                    |builder: &mut PathBuilder, line: &[f64], m: &[f64], a: usize, b: usize| {
                        let third = (b as f64 - a as f64) / 3.;
                        builder.cubic_bezier_to(
                            point(x(b), y(line[b])),
                            point(x(a) + (x(b) - x(a)) / 3., y(line[a] + m[a] * third)),
                            point(x(b) - (x(b) - x(a)) / 3., y(line[b] - m[b] * third)),
                        );
                    };
                let trace = |builder: &mut PathBuilder, line: &[f64], forward: bool| {
                    let m = tangents(line);
                    if forward {
                        for i in 1..count {
                            segment(builder, line, &m, i - 1, i);
                        }
                    } else {
                        for i in (0..count - 1).rev() {
                            segment(builder, line, &m, i + 1, i);
                        }
                    }
                };
                let zero = vec![0f64; count];
                let mut below: &[f64] = &zero;
                for (shade, line, dim) in &layers {
                    let mut fill = PathBuilder::fill();
                    fill.move_to(point(x(0), y(below[0])));
                    fill.line_to(point(x(0), y(line[0])));
                    trace(&mut fill, line, true);
                    fill.line_to(point(x(count - 1), y(below[count - 1])));
                    trace(&mut fill, below, false);
                    fill.close();
                    if let Ok(path) = fill.build() {
                        // Strong at the line, fading toward the axis, so warm
                        // colors stay bright on dark backgrounds.
                        let (top_alpha, bottom_alpha) =
                            if *dim { (0.08, 0.04) } else { fill_alpha };
                        window.paint_path(
                            path,
                            linear_gradient(
                                180.,
                                linear_color_stop(alpha(*shade, top_alpha), 0.),
                                linear_color_stop(alpha(*shade, bottom_alpha), 1.),
                            ),
                        );
                    }
                    // Outline only where this account used something, so an idle
                    // account does not draw a line over the one below it.
                    let m = tangents(line);
                    let own = |i: usize| line[i] - below[i] > 0.;
                    let mut stroke = PathBuilder::stroke(px(if *dim { 1. } else { 1.75 }));
                    let mut open = false;
                    for i in 1..count {
                        if own(i - 1) || own(i) {
                            if !open {
                                stroke.move_to(point(x(i - 1), y(line[i - 1])));
                                open = true;
                            }
                            segment(&mut stroke, line, &m, i - 1, i);
                        } else {
                            open = false;
                        }
                    }
                    if count == 1 && own(0) {
                        stroke.move_to(point(x(0) - px(4.), y(line[0])));
                        stroke.line_to(point(x(0) + px(4.), y(line[0])));
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, alpha(*shade, if *dim { 0.25 } else { 1. }));
                    }
                    below = line;
                }
            },
        )
        .size_full();
        let labels = if count == 0 {
            vec![]
        } else {
            let mut picks = vec![0, count / 2, count - 1];
            picks.dedup();
            picks
                .into_iter()
                .map(|index| self.bucket_name(analysis.buckets[index].start, false))
                .collect::<Vec<_>>()
        };
        let shown = |v: f64| {
            if cost {
                self.money(v)
            } else {
                self.number(v as u64)
            }
        };
        // Hover card: the bucket, each account in it, and the total.
        let card = hovered.map(|index| {
            let bucket = &analysis.buckets[index];
            let x = slot_x(index, count);
            let rows = series
                .iter()
                .map(|(provider, _)| (*provider, value(bucket, *provider)))
                .filter(|(_, v)| *v > 0.)
                .collect::<Vec<_>>();
            let body = div()
                .w(px(210.))
                .p(px(10.))
                .rounded(px(10.))
                .bg(rgb(theme.panel))
                .border_1()
                .border_color(rgb(theme.line))
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., if dark { 0.4 } else { 0.12 }),
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(18.),
                    spread_radius: px(0.),
                }])
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_size(px(TYPE_CAPTION))
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(self.bucket_name(bucket.start, true)),
                )
                .children(rows.into_iter().map(|(provider, v)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .size(px(8.))
                                .rounded(px(2.))
                                .bg(rgb(color(provider, dark))),
                        )
                        .child(div().flex_1().truncate().child(provider.account_name()))
                        .child(tabular(div()).child(shown(v)))
                }))
                .child(
                    div()
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(rgb(theme.line))
                        .flex()
                        .justify_between()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Total")
                        .child(tabular(div()).child(shown(totals[index]))),
                );
            let anchored = div().absolute().top(px(SPACE_XS));
            let anchored = if x < 0.55 {
                anchored.left(relative(x)).ml(px(12.))
            } else {
                anchored.right(relative(1. - x)).mr(px(12.))
            };
            (x, anchored.child(body))
        });
        let gridline = |fraction: f32| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(relative(fraction))
                .h(px(1.))
                .bg(rgb(theme.grid))
        };
        div()
            .id("area-chart")
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if !hovered && view.hovered.is_some_and(|h| h.0 == "area") {
                    view.hovered = None;
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            // Hover is read on the whole chart block, not the plot alone, and
            // mapped onto the painted plot, so nothing drawn over the plot can
            // swallow it.
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                let Some(bounds) = view.plot_bounds.get() else {
                    return;
                };
                let inside = count > 0 && bounds.contains(&event.position);
                let hovered = inside.then(|| {
                    let fraction = f32::from(event.position.x - bounds.origin.x)
                        / f32::from(bounds.size.width).max(1.);
                    ("area", nearest_slot(fraction, count))
                });
                if timing::enabled() {
                    eprintln!(
                        "chart hover: at {:?} plot {:?} -> {:?}",
                        event.position, bounds, hovered
                    );
                }
                if view.hovered != hovered
                    && (hovered.is_some() || view.hovered.is_some_and(|h| h.0 == "area"))
                {
                    view.hovered = hovered;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .h(px(CHART_HEIGHT))
                    .flex()
                    .gap(px(10.))
                    .child(
                        tabular(div())
                            .w(px(AXIS_WIDTH))
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .items_end()
                            .text_size(px(TYPE_CAPTION - 1.))
                            .text_color(rgb(theme.faint))
                            .child(axis(top))
                            .child(axis(top / 2.))
                            .child(axis(0.)),
                    )
                    .child(
                        div()
                            .id("area-plot")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .relative()
                            .border_b_1()
                            .border_color(rgb(theme.line))
                            .child(gridline(0.))
                            .child(gridline(0.5))
                            .child(plot)
                            .when(count == 0 || max <= 0., |plot| {
                                plot.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(caption("No usage in this range", theme)),
                                )
                            })
                            .when_some(card.as_ref().map(|(x, _)| *x), |plot, x| {
                                plot.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(x))
                                        .w(px(1.))
                                        .bg(alpha(theme.ink, 0.3)),
                                )
                            })
                            .children(dots)
                            .when_some(card.map(|(_, card)| card), |plot, card| plot.child(card)),
                    ),
            )
            .child(
                tabular(div())
                    .ml(px(AXIS_WIDTH + 10.))
                    .flex()
                    .justify_between()
                    .text_size(px(TYPE_CAPTION - 1.))
                    .text_color(rgb(theme.faint))
                    .children(labels),
            )
    }

    /// "Nov 24" or "14:00"; long adds the weekday.
    fn bucket_name(&self, start: DateTime<Utc>, long: bool) -> String {
        let local = start.with_timezone(&Local);
        if self.period.bucket_seconds() < 86400 {
            format!("{:02}:00", local.hour())
        } else if long {
            let today = Local::now().date_naive();
            match (today - local.date_naive()).num_days() {
                0 => local.format("Today, %b %-d").to_string(),
                1 => local.format("Yesterday, %b %-d").to_string(),
                _ => local.format("%a, %b %-d").to_string(),
            }
        } else {
            local.format("%b %-d").to_string()
        }
    }

    fn totals_row(&self, totals: &Totals, cost: bool, width: f32) -> Div {
        let theme = self.theme();
        let tokens = totals.tokens.total();
        let per = |value: f64, count: usize| (count > 0).then(|| value / count as f64);
        let stats: Vec<(&str, String, Option<u32>)> = if cost {
            let spend = totals.spend().unwrap_or(0.);
            // Only split reported from estimated when both are there.
            let split = totals.reported_rows > 0 && totals.estimated_rows > 0;
            let mut stats = vec![];
            if split {
                stats.push(("Reported by providers", self.money(totals.reported), None));
                stats.push(("Estimated at API rates", self.money(totals.estimated), None));
            }
            stats.extend([
                ("Sessions", self.count(totals.sessions), None),
                (
                    "Per session",
                    per(spend, totals.sessions)
                        .map(|v| self.money(v))
                        .unwrap_or_else(|| analytics::empty_value().into()),
                    None,
                ),
                (
                    "Per million tokens",
                    if tokens > 0 {
                        self.money(spend / tokens as f64 * 1e6)
                    } else {
                        analytics::empty_value().into()
                    },
                    None,
                ),
            ]);
            stats
        } else {
            let input_side =
                totals.tokens.input + totals.tokens.cache_read + totals.tokens.cache_write;
            vec![
                ("Sessions", self.count(totals.sessions), None),
                ("Requests", self.count(totals.events), None),
                (
                    "Per session",
                    per(tokens as f64, totals.sessions)
                        .map(|v| self.number(v as u64))
                        .unwrap_or_else(|| analytics::empty_value().into()),
                    None,
                ),
                (
                    "Input read from cache",
                    if input_side > 0 && !self.config.privacy {
                        format!(
                            "{:.0}%",
                            totals.tokens.cache_read as f64 / input_side as f64 * 100.
                        )
                    } else {
                        analytics::empty_value().into()
                    },
                    Some(theme.good),
                ),
                ("Output", self.number(totals.tokens.output), None),
            ]
        };
        let columns = if width < 720. { 2 } else { 5 };
        div()
            .grid()
            .grid_cols(columns)
            .gap(px(SPACE_L))
            .children(stats.into_iter().map(|(name, value, tone)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_2XS))
                    .child(label(name, theme).text_size(px(TYPE_BODY - 1.)))
                    .child(
                        tabular(div())
                            .text_size(px(17.))
                            .text_color(rgb(tone.unwrap_or(theme.ink)))
                            .child(value),
                    )
            }))
    }

    fn count(&self, value: usize) -> String {
        if self.config.privacy {
            analytics::hidden_value().into()
        } else {
            views::grouped(value)
        }
    }

    /// Tokens by type as one bar.
    fn mix(&self, totals: &Totals) -> Div {
        let theme = self.theme();
        let t = &totals.tokens;
        let dark = self.config.dark;
        let shades = token_shades(dark);
        let parts = [
            ("Input", t.input, shades[0]),
            ("Cache read", t.cache_read, shades[1]),
            ("Cache write", t.cache_write, shades[2]),
            ("Output", t.output, shades[3]),
        ];
        let sum = t.total().max(1) as f32;
        div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(section_title("Tokens by type", theme))
            .child(
                div()
                    .max_w(px(620.))
                    .h(px(8.))
                    .flex()
                    .gap(px(2.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(rgb(theme.track))
                    .children(parts.iter().filter(|p| p.1 > 0).map(|(_, value, shade)| {
                        div()
                            .h_full()
                            .flex_basis(relative(*value as f32 / sum))
                            .flex_shrink_0()
                            .bg(rgb(*shade))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(SPACE_L))
                    .text_size(px(TYPE_CAPTION))
                    .text_color(rgb(theme.muted))
                    .children(parts.into_iter().map(|(name, value, shade)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(8.)).rounded(px(2.)).bg(rgb(shade)))
                            .child(name)
                            .child(
                                tabular(div())
                                    .text_color(rgb(theme.ink))
                                    .child(self.number(value)),
                            )
                    })),
            )
    }

    fn breakdown(&self, analysis: &Analysis, cost: bool, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        let day_name = if self.period.bucket_seconds() < 86400 {
            "Hour"
        } else {
            "Day"
        };
        // (name, provider, tokens, cost)
        let mut rows: Vec<(String, Option<Provider>, u64, Option<f64>)> = match self.group {
            Group::Model => analysis
                .models
                .iter()
                .map(|row| {
                    (
                        row.model.clone(),
                        Some(row.provider),
                        row.totals.tokens.total(),
                        row.totals.spend(),
                    )
                })
                .collect(),
            Group::Project => self
                .derived
                .insights
                .value()
                .map(|insights| {
                    insights
                        .projects
                        .iter()
                        .enumerate()
                        .map(|(index, row)| {
                            let name = if self.config.privacy {
                                format!("Project {}", index + 1)
                            } else if row.project.is_empty() {
                                "No project".to_string()
                            } else {
                                row.project.clone()
                            };
                            (name, None, row.totals.tokens.total(), row.totals.spend())
                        })
                        .collect()
                })
                .unwrap_or_default(),
            Group::Day => analysis
                .buckets
                .iter()
                .rev()
                .map(|bucket| {
                    let name = self.bucket_name(bucket.start, true);
                    let rows: usize = bucket.cost_rows.iter().sum();
                    (
                        name,
                        None,
                        bucket.tokens.iter().sum::<u64>(),
                        (rows > 0).then(|| bucket.cost.iter().sum::<f64>()),
                    )
                })
                .filter(|row| row.2 > 0)
                .collect(),
        };
        let key = |row: &(String, Option<Provider>, u64, Option<f64>)| {
            if cost {
                row.3.unwrap_or(0.)
            } else {
                row.2 as f64
            }
        };
        if self.group != Group::Day {
            rows.sort_by(|a, b| key(b).total_cmp(&key(a)));
        }
        let total = rows.len();
        rows.truncate(BREAKDOWN_ROWS);
        let top = rows
            .iter()
            .map(key)
            .fold(0., f64::max)
            .max(f64::MIN_POSITIVE);
        // Bar segments for a row: one per account on a day, else one.
        let parts = |row: &(String, Option<Provider>, u64, Option<f64>)| -> Vec<(u32, f64)> {
            match (self.group, row.1) {
                (_, Some(provider)) => vec![(color(provider, dark), key(row))],
                (Group::Day, None) => analysis
                    .buckets
                    .iter()
                    .find(|bucket| self.bucket_name(bucket.start, true) == row.0)
                    .map(|bucket| {
                        Provider::ALL
                            .into_iter()
                            .map(|provider| {
                                let value = if cost {
                                    bucket.cost[provider.index()]
                                } else {
                                    bucket.tokens[provider.index()] as f64
                                };
                                (color(provider, dark), value)
                            })
                            .filter(|(_, value)| *value > 0.)
                            .collect()
                    })
                    .unwrap_or_default(),
                (_, None) => vec![(theme.focus, key(row))],
            }
        };
        let sum: f64 = match self.group {
            Group::Day | Group::Model | Group::Project => {
                if cost {
                    analysis.totals.spend().unwrap_or(0.)
                } else {
                    analysis.totals.tokens.total() as f64
                }
            }
        };
        let narrow = width < 720.;
        let name_head = match self.group {
            Group::Model => "Model",
            Group::Project => "Project",
            Group::Day => day_name,
        };
        let (first, third) = if cost {
            ("Cost", "Tokens")
        } else {
            ("Tokens", "Cost")
        };
        let row_of = |index: Option<usize>,
                      name: AnyElement,
                      a: AnyElement,
                      share: AnyElement,
                      b: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(SPACE_M))
                .min_h(px(40.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(
                    tabular(div())
                        .w(px(22.))
                        .flex_shrink_0()
                        .text_color(rgb(theme.faint))
                        .text_size(px(TYPE_CAPTION))
                        .child(
                            index
                                .map(|i| (i + 1).to_string())
                                .unwrap_or_else(|| "#".into()),
                        ),
                )
                .child(div().flex_1().min_w_0().child(name))
                .child(
                    div()
                        .w(px(if narrow { 80. } else { 110. }))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .child(a),
                )
                .when(!narrow, |row| {
                    row.child(
                        div()
                            .w(px(80.))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child(share),
                    )
                })
                .child(
                    div()
                        .w(px(if narrow { 70. } else { 100. }))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .child(b),
                )
        };
        let head = |text: &'static str| {
            label(text, theme)
                .text_size(px(TYPE_BODY - 1.))
                .into_any_element()
        };
        let shown = |row: &(String, Option<Provider>, u64, Option<f64>), money: bool| {
            if money {
                row.3
                    .map(|v| self.money(v))
                    .unwrap_or_else(|| "Not priced".into())
            } else {
                self.number(row.2)
            }
        };
        let groups = vec![
            (Group::Model, "Model"),
            (Group::Project, "Project"),
            (Group::Day, day_name),
        ];
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb(px(SPACE_S))
                    .child(section_title("Breakdown", theme))
                    .child(self.pills("group", groups, self.group, UiAction::Group, true, cx)),
            )
            .child(
                row_of(
                    None,
                    head(name_head),
                    head(first),
                    head("Share"),
                    head(third),
                )
                .min_h(px(32.)),
            )
            .when(rows.is_empty(), |table| {
                table.child(div().py(px(SPACE_M)).child(caption(
                    if self.group == Group::Project && self.derived.insights.value().is_none() {
                        "Loading projects"
                    } else {
                        "No usage in this range"
                    },
                    theme,
                )))
            })
            .children(rows.iter().enumerate().map(|(index, row)| {
                let share = if sum > 0. { key(row) / sum * 100. } else { 0. };
                let name = div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .py(px(SPACE_XS))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(SPACE_XS))
                            .min_w_0()
                            .when_some(row.1, |line, provider| line.child(logo(provider, dark)))
                            .child(div().truncate().child(row.0.clone()))
                            .when_some(row.1, |line, provider| {
                                line.child(
                                    caption(provider.name(), theme).text_color(rgb(theme.muted)),
                                )
                            }),
                    )
                    .child(
                        // A short meter on its own track, split by account
                        // for days, so it reads as a bar and not a link.
                        div()
                            .w(relative(0.6))
                            .h(px(4.))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .bg(rgb(theme.track))
                            .flex()
                            .children(parts(row).into_iter().map(|(shade, value)| {
                                div()
                                    .h_full()
                                    .w(relative((value / top).clamp(0., 1.) as f32))
                                    .bg(rgb(shade))
                            })),
                    );
                row_of(
                    Some(index),
                    name.into_any_element(),
                    tabular(div())
                        .text_color(rgb(if cost && row.3.is_none() {
                            theme.faint
                        } else {
                            theme.ink
                        }))
                        .child(shown(row, cost))
                        .into_any_element(),
                    tabular(div())
                        .text_color(rgb(theme.muted))
                        .child(if self.config.privacy {
                            analytics::hidden_value().to_string()
                        } else {
                            format!("{share:.1}%")
                        })
                        .into_any_element(),
                    tabular(div())
                        .text_color(rgb(theme.muted))
                        .child(shown(row, !cost))
                        .into_any_element(),
                )
            }))
            .when(total > BREAKDOWN_ROWS, |table| {
                table.child(div().pt(px(SPACE_S)).child(caption(
                    format!("Top {BREAKDOWN_ROWS} of {total}. Activity lists every request."),
                    theme,
                )))
            })
    }
}

/// Input, cache read, cache write, output: blues for what goes in, warm for what comes out.
pub(super) fn token_shades(dark: bool) -> [u32; 4] {
    if dark {
        [0x5b8def, 0x3a5a8c, 0x9b7bea, 0xf0965f]
    } else {
        [0x3b78f2, 0xa9c4fa, 0x8758e8, 0xe07a3f]
    }
}

fn section_title(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_size(px(TYPE_BODY - 1.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.ink))
        .child(text.into())
}

/// A provider's logo in its color.
pub(super) fn logo(provider: Provider, dark: bool) -> Svg {
    gpui::svg()
        .path(provider.key())
        .size(px(LOGO))
        .flex_shrink_0()
        .text_color(rgb(color(provider, dark)))
}

/// A thin rounded bar filled to `fraction`.
pub(super) fn meter(fraction: f32, fill: u32, track: u32, height: f32) -> Div {
    div()
        .w_full()
        .h(px(height))
        .rounded(px(height / 2.))
        .bg(rgb(track))
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0., 1.)))
                .rounded(px(height / 2.))
                .bg(rgb(fill)),
        )
}

/// Where point `i` of `count` sits across the chart, 0 at the left edge and 1
/// at the right, so the first and last points line up with the axis labels.
fn slot_x(i: usize, count: usize) -> f32 {
    if count <= 1 {
        0.5
    } else {
        i as f32 / (count - 1) as f32
    }
}

/// The point nearest a position across the chart, the inverse of [`slot_x`].
fn nearest_slot(fraction: f32, count: usize) -> usize {
    if count <= 1 {
        return 0;
    }
    ((fraction.clamp(0., 1.) * (count - 1) as f32).round() as usize).min(count - 1)
}

/// "Resets Thu 18:00" to "resets Thu 18:00": only the first letter changes,
/// so day names keep their capital.
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "987 credits" for an allowance counted in credits rather than percent.
pub(super) fn credits_left(credits: &token_usage::model::CreditBalance) -> String {
    let left = (credits.limit - credits.used).max(0.);
    if left >= 10. {
        format!("{left:.0} credits")
    } else {
        format!("{left:.1} credits")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chart_points_span_the_axis_and_map_back() {
        use super::{nearest_slot, slot_x};
        assert_eq!(slot_x(0, 7), 0.);
        assert_eq!(slot_x(6, 7), 1.);
        for i in 0..7 {
            assert_eq!(nearest_slot(slot_x(i, 7), 7), i);
        }
        assert_eq!(nearest_slot(0.999, 7), 6);
        assert_eq!(nearest_slot(1.5, 7), 6);
    }
    // Not a glob: the UI prelude brings in gpui's own `test` attribute.
    use super::{RANGES, Span, range_label, scope_of, span};
    use chrono::Utc;
    use token_usage::analytics;

    #[test]
    fn spans_read_short() {
        let now = Utc::now();
        assert_eq!(span(now, now + Span::minutes(181)), "3h 1m");
        assert_eq!(span(now, now + Span::minutes(12)), "12m");
        assert_eq!(span(now, now + Span::hours(52)), "2d 4h");
        assert_eq!(span(now, now - Span::hours(1)), "0m");
    }

    #[test]
    fn model_scoped_windows_name_their_scope() {
        let label = format!("Weekly{}Opus", analytics::separator());
        assert_eq!(scope_of(&label), Some("Opus"));
        assert_eq!(scope_of("Weekly"), None);
    }

    #[test]
    fn ranges_are_today_through_ninety_days() {
        assert_eq!(
            RANGES.map(|p| range_label(p, false)),
            ["Today", "7 days", "30 days", "90 days"]
        );
        assert_eq!(
            RANGES.map(|p| range_label(p, true)),
            ["Today", "7d", "30d", "90d"]
        );
    }
}
