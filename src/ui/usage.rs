//! The main window. One list of bands, one band per tool, measured three ways:
//! what is left of its limit, what it cost, and the tokens it used. A band
//! opens in place, so nothing here leaves the page.
use super::outlook::{self, Fact, Gap, LimitRow};
use super::*;
use chrono::{DateTime, Local, Timelike};
use token_usage::{
    analytics::{Analysis, ProjectRow, Totals},
    runway,
};

pub(super) const HEADER_HEIGHT: f32 = 48.;
/// The window width up to which everything keeps its usual size.
const USUAL_WIDTH: f32 = 1440.;
/// The width at which it has grown to `MOST_GROWTH`. Past it only margins grow.
const MAX_WIDTH: f32 = 2560.;
const MOST_GROWTH: f32 = 1.4;
/// Rows listed before "Show all", and the most that are ever listed.
const FIRST_ROWS: usize = 6;
const MOST_ROWS: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Limits,
    Cost,
    Tokens,
}
pub const MODES: [(Mode, &str); 3] = [
    (Mode::Limits, "Limits"),
    (Mode::Cost, "Cost"),
    (Mode::Tokens, "Tokens"),
];

/// What the bands under the chart stand for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Tool,
    Model,
    Project,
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

/// "last 30 days", for the middle of a sentence.
pub(super) fn range_words(period: Period) -> String {
    match period {
        Period::Today => "today".into(),
        period => format!("last {}", range_label(period, false).to_lowercase()),
    }
}

pub(super) fn alpha(color: u32, alpha: f32) -> Rgba {
    let mut color = rgb(color);
    color.a = alpha;
    color
}

/// Column widths of a band row, by window width.
#[derive(Clone, Copy)]
struct Columns {
    /// The whole page, with its padding.
    page: f32,
    /// How much larger than usual to draw, from 1, so a big window is used
    /// for bigger bands and words and not only for longer ones.
    grow: f32,
    pad: f32,
    gap: f32,
    name: f32,
    figure: f32,
    side: f32,
    /// The bar's own width, to decide where its words fit.
    bar: f32,
    /// Too narrow for columns: the bar goes under the name.
    stacked: bool,
}
const ROW_PAD: f32 = 16.;
const CHEVRON: f32 = 18.;
impl Columns {
    fn new(width: f32) -> Self {
        let (pad, gap, name, figure, side) = if width >= 1040. {
            (40., 24., 172., 104., 150.)
        } else {
            (12., 16., 136., 92., 112.)
        };
        let page = width.min(MAX_WIDTH);
        let large = (page - USUAL_WIDTH).max(0.) / (MAX_WIDTH - USUAL_WIDTH);
        let grow = 1. + large * (MOST_GROWTH - 1.);
        let [pad, gap, name, figure, side] = [pad, gap, name, figure, side].map(|v| v * grow);
        let row = (page - pad * 2. - ROW_PAD * 2.).max(0.);
        let stacked = width < 780.;
        let bar = if stacked {
            row
        } else {
            row - name - figure - side - CHEVRON - gap * 4.
        };
        Self {
            page,
            grow,
            pad,
            gap,
            name,
            figure,
            side,
            bar,
            stacked,
        }
    }
}

/// A model or project: its name, value, figure, and value by tool.
type Split = (String, f64, String, Vec<(Provider, f64)>);

/// One thick bar: a fill with a firm edge, words on it, and a line over it.
struct Bar {
    provider: Provider,
    /// 0 to 1.
    share: f32,
    height: f32,
    width: f32,
    text: String,
    alarm: bool,
    /// Where the dotted line goes, 0 to 1.
    line: Option<f32>,
    stacked: bool,
    grow: f32,
}
/// A bar fills its column, or its own line in a narrow window.
fn bar_place(bar: Div, stacked: bool) -> Div {
    if stacked {
        bar.w_full().flex_shrink_0()
    } else {
        bar.flex_1().min_w_0()
    }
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

    /// "Updated 2 min ago", or what is happening instead.
    pub(super) fn updated(&self) -> String {
        if self.refreshing {
            return "Refreshing".into();
        }
        if self.loading {
            return "Loading history".into();
        }
        let Some(at) = self.data().refreshed_at else {
            return "Not checked yet".into();
        };
        let minutes = (self.now - at).num_minutes();
        if minutes < 1 {
            "Updated just now".into()
        } else if minutes < 60 {
            format!("Updated {minutes} min ago")
        } else {
            format!("Updated {}", at.with_timezone(&Local).format("%H:%M"))
        }
    }

    fn top_bar(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let on = self.page;
        let toggle = |page: Page| UiAction::Page(if on == page { Page::Usage } else { page });
        div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(SPACE_S))
            .flex()
            .items_center()
            .gap(px(SPACE_2XS))
            .when(on != Page::Usage, |bar| {
                bar.child(
                    self.focusable(div().id("back"))
                        .h(px(32.))
                        .pl(px(6.))
                        .pr(px(10.))
                        .rounded(px(RADIUS))
                        .flex()
                        .items_center()
                        .gap(px(SPACE_2XS))
                        .cursor_pointer()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(|s| s.bg(rgb(theme.wash)))
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.perform(UiAction::Page(Page::Usage), window, cx)
                        }))
                        .child(icon("back", theme).text_color(rgb(theme.ink)))
                        .child("Back to usage"),
                )
            })
            .child(div().flex_1())
            .when(width >= 480., |row| {
                row.child(
                    tabular(div())
                        .text_size(px(TYPE_CAPTION))
                        .text_color(rgb(theme.faint))
                        .mr(px(SPACE_XS))
                        .child(self.updated()),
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
                on == Page::Activity,
                toggle(Page::Activity),
                cx,
            ))
            .child(self.ghost_button(
                "top-settings",
                "settings",
                "Settings",
                on == Page::Settings,
                toggle(Page::Settings),
                cx,
            ))
    }

    /// Reachable with Tab, with a ring that shows only while the keyboard is in use.
    pub(super) fn focusable(&self, element: Stateful<Div>) -> Stateful<Div> {
        let ring = rgb(self.theme().focus);
        element
            .focusable()
            .tab_index(0)
            .border_2()
            .border_color(transparent_black())
            .when(self.keyboard, |element| {
                element.focus(move |style| style.border_color(ring))
            })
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
        self.focusable(div().id(id))
            .size(px(32.))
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
            .child(icon(glyph, theme).size(px(17.)).text_color(rgb(if active {
                theme.ink
            } else {
                theme.muted
            })))
    }

    /// One choice of several: a quiet well with the chosen item raised.
    pub(super) fn pills<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        items: Vec<(T, &'static str)>,
        current: T,
        action: fn(T) -> UiAction,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        div()
            .flex()
            .flex_shrink_0()
            .p(px(3.))
            .rounded(px(RADIUS + 3.))
            .bg(rgb(theme.well))
            .children(items.into_iter().enumerate().map(|(index, (value, text))| {
                let active = value == current;
                self.focusable(div().id(SharedString::from(format!("{id}-{index}"))))
                    .h(px(height))
                    .px(px(if height > 32. { 13. } else { 10. }))
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_size(px(if height > 32. { TYPE_BODY } else { 14. }))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { theme.ink } else { theme.muted }))
                    .when(active, |pill| {
                        pill.bg(rgb(theme.chip)).when(!dark, |pill| {
                            pill.shadow(vec![BoxShadow {
                                color: hsla(0., 0., 0., 0.14),
                                offset: point(px(0.), px(1.)),
                                blur_radius: px(2.),
                                spread_radius: px(0.),
                                inset: false,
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
            34.,
            cx,
        )
    }

    // ----- Usage page -------------------------------------------------------

    pub(super) fn limit_rows(&self) -> Vec<LimitRow> {
        let now = self.now;
        let checking = self.loading || self.refreshing;
        let mut rows = self
            .visible_accounts()
            .into_iter()
            .map(|status| {
                let plan = status
                    .plan
                    .as_deref()
                    .map(views::plan_name)
                    .unwrap_or_default();
                LimitRow::new(status, &self.config, plan, checking, now)
            })
            .collect::<Vec<_>>();
        // Hidden limits keep a fixed order, which would otherwise give them away.
        if !self.config.privacy {
            outlook::sort(&mut rows, now);
        }
        rows
    }

    /// Nothing has been read from any tool, so there is nothing to measure yet.
    pub(super) fn first_run(&self) -> bool {
        self.visible_accounts()
            .iter()
            .all(|status| status.limits.is_empty() && !self.has_records[status.provider.index()])
    }

    pub(super) fn usage_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let columns = Columns::new(width);
        let page = div()
            // Not a full width with a maximum: content was then laid out for the
            // full one, and ran off the right edge of a large window.
            .w(px(columns.page))
            .mx_auto()
            .px(px(columns.pad))
            .pt(px(SPACE_XS))
            .pb(px(SPACE_XL))
            .flex()
            .flex_col();
        if self.first_run() {
            return page.child(self.welcome(cx));
        }
        let limits = self.mode == Mode::Limits;
        let controls = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap(px(SPACE_S))
            .when(!limits, |row| {
                row.child(self.range_control(width < 1040., cx))
            })
            .child(self.pills("mode", MODES.to_vec(), self.mode, UiAction::Mode, 34., cx));
        let (title, note) = if limits {
            self.limits_words(&self.limit_rows())
        } else {
            self.flow_words()
        };
        let words = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(if limits { SPACE_XS } else { SPACE_2XS }))
            .child(
                tabular(div())
                    .text_size(px(columns.grow
                        * match (limits, columns.stacked) {
                            (true, false) => 32.,
                            (true, true) => 24.,
                            (false, false) => 44.,
                            (false, true) => 34.,
                        }))
                    .line_height(relative(1.15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                tabular(div())
                    .text_size(px(16. * columns.grow))
                    .text_color(rgb(theme_muted(self)))
                    .child(note),
            );
        page.gap(px(18.))
            .child(
                div()
                    .px(px(ROW_PAD + 2.))
                    .flex()
                    .gap(px(SPACE_M))
                    .when(columns.stacked, |head| head.flex_col())
                    .when(!columns.stacked, |head| head.items_start())
                    .child(words.when(!columns.stacked, |words| words.flex_1()))
                    .child(controls),
            )
            .child(if limits {
                self.limits_body(columns, cx)
            } else {
                self.flow_body(columns, cx)
            })
    }

    // ----- Limits -----------------------------------------------------------

    pub(super) fn limits_words(&self, rows: &[LimitRow]) -> (String, String) {
        if self.config.privacy {
            (
                "Limits are hidden".into(),
                "Turn privacy mode off in Settings to see them.".into(),
            )
        } else {
            outlook::headline(rows, self.now)
        }
    }

    fn limits_body(&self, columns: Columns, cx: &Context<Self>) -> Div {
        let rows = self.limit_rows();
        let bands = div()
            .flex()
            .flex_col()
            .children(rows.iter().map(|row| self.limit_band(row, columns, cx)));
        let body = div().flex().flex_col().gap(px(18.)).child(bands);
        body.children(self.spend_strip(columns, cx))
    }

    fn limit_band(&self, row: &LimitRow, columns: Columns, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let now = self.now;
        let provider = row.provider;
        let open = self.open == Some(provider);
        let hidden = self.config.privacy;
        let left = row.left(now).filter(|_| !hidden);
        // The pointer wins over the keyboard, so only one band shows its details.
        let pointed = self.spotlight.or(self.band_focused) == Some(provider) && !hidden;
        let height = if columns.stacked {
            40.
        } else {
            54. * columns.grow
        };
        let bar = self.bar(Bar {
            provider,
            share: left.unwrap_or(0.) as f32 / 100.,
            height,
            width: columns.bar,
            text: if hidden {
                "Hidden".into()
            } else {
                row.says(now, false)
            },
            alarm: !hidden && row.alarm(now),
            line: row
                .time_left(now)
                .filter(|_| pointed || open && !hidden)
                .map(|left| left as f32 / 100.),
            stacked: columns.stacked,
            grow: columns.grow,
        });
        // An open band already shows these.
        let details = if pointed && !open {
            row.details(now)
        } else {
            vec![]
        };
        let bar = bar.when(!details.is_empty(), |bar| {
            bar.child(self.detail_card(details, height))
        });
        let figure = tabular(div())
            .flex()
            .items_end()
            .justify_end()
            .gap(px(5.))
            .map(|cell| match left {
                Some(left) => cell
                    .child(
                        div()
                            .text_size(px(if columns.stacked {
                                22.
                            } else {
                                28. * columns.grow
                            }))
                            .line_height(relative(1.1))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(outlook::percent(left)),
                    )
                    .child(small("left", theme).pb(px(if columns.stacked { 1.5 } else { 3. }))),
                None => cell.child(small(
                    if hidden {
                        analytics::hidden_value()
                    } else if matches!(row.gap, Some(Gap::NoLimit | Gap::NoKey)) {
                        ""
                    } else {
                        "No reading"
                    },
                    theme,
                )),
            });
        let terms = self.terms(row);
        let name = div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(18. * columns.grow))
                    .line_height(relative(1.3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(row.name()),
            )
            .when(!terms.is_empty(), |name| {
                name.child(
                    small(terms, theme)
                        .text_size(px(14. * columns.grow))
                        .truncate(),
                )
            });
        let chevron = icon(if open { "chevron-up" } else { "chevron" }, theme).size(px(CHEVRON));
        let line = self
            .focusable(div().id(SharedString::from(format!("band-{}", provider.key()))))
            .w_full()
            .px(px(ROW_PAD))
            .rounded(px(16.))
            .cursor_pointer()
            .track_focus(&self.band_focus[provider.index()])
            .when(pointed, |line| line.bg(rgb(theme.wash)))
            .hover(|s| s.bg(rgb(theme.wash)))
            .on_hover(self.spot(provider, cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.perform(UiAction::Open(provider), window, cx)
            }))
            .flex();
        let line = if columns.stacked {
            line.flex_col()
                .py(px(SPACE_XS))
                .gap(px(SPACE_XS))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SPACE_S))
                        .child(name.flex_1())
                        .child(figure)
                        .child(chevron),
                )
                .child(bar)
                .children(self.session_line(row, true, columns.grow))
        } else {
            line.h(px(72. * columns.grow))
                .items_center()
                .gap(px(columns.gap))
                .child(name.w(px(columns.name)).flex_shrink_0())
                .child(bar)
                .child(figure.w(px(columns.figure)).flex_shrink_0())
                .child(
                    div()
                        .w(px(columns.side))
                        .flex_shrink_0()
                        .children(self.session_line(row, false, columns.grow)),
                )
                .child(chevron)
        };
        div()
            .flex()
            .flex_col()
            .rounded(px(16.))
            .when(open, |band| band.bg(rgb(theme.open)))
            .child(line)
            .when(open, |band| band.child(self.limit_facts(row, columns)))
    }

    /// Notes which tool the pointer is on.
    fn spot(
        &self,
        provider: Provider,
        cx: &Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        cx.listener(move |view, hovered: &bool, _, cx| {
            let next = hovered.then_some(provider);
            if (*hovered || view.spotlight == Some(provider)) && view.spotlight != next {
                view.spotlight = next;
                cx.notify();
            }
        })
    }

    /// The numbers behind a band's phrase. It hangs under the bar, or stands on
    /// it when the window ends there, and the pointer goes through it.
    fn detail_card(&self, details: Vec<Fact>, bar: f32) -> Div {
        let theme = self.theme();
        let card = div()
            .w(px(332.))
            .px(px(SPACE_M))
            .py(px(SPACE_S))
            .flex()
            .flex_col()
            .gap(px(SPACE_2XS))
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(px(14.))
            .children(details.into_iter().map(|fact| {
                div()
                    .flex()
                    .justify_between()
                    .gap(px(SPACE_M))
                    .whitespace_nowrap()
                    .child(div().text_color(rgb(theme.muted)).child(fact.name))
                    .child(
                        tabular(div())
                            .font_weight(FontWeight::MEDIUM)
                            .child(fact.value),
                    )
            }));
        div().absolute().top_0().left_0().child(deferred(
            anchored()
                .offset(point(px(0.), px(bar)))
                .child(div().py(px(SPACE_2XS)).child(card)),
        ))
    }

    /// "Max 5x, weekly", or when an older reading was taken.
    fn terms(&self, row: &LimitRow) -> String {
        match row.old {
            Some(at) => format!("Read {}", past(at, self.now)),
            None => row.terms(),
        }
    }

    /// The short window beside the long one.
    fn session_line(&self, row: &LimitRow, wide: bool, grow: f32) -> Option<Div> {
        let theme = self.theme();
        let now = self.now;
        if self.config.privacy {
            return None;
        }
        let Some(limit) = &row.session else {
            return (!wide && row.main.is_some())
                .then(|| caption("No 5-hour limit", theme).text_size(px(TYPE_CAPTION * grow)));
        };
        // A window past its reset is full again; the next refresh confirms it.
        let left = if limit.expired(now) {
            100.
        } else {
            limit.remaining()
        };
        let low = left <= 10.;
        let resets = match limit.resets_at {
            Some(at) if at > now => {
                format!("Resets {}", outlook::when(at, now).replace("today ", ""))
            }
            Some(_) => "Just reset".into(),
            None => "Starts when you use it".into(),
        };
        let amount = tabular(div())
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if low { theme.danger } else { theme.ink }))
            .child(format!("{} left", outlook::percent(left)));
        let line = div()
            .flex()
            .justify_between()
            .text_size(px(TYPE_CAPTION * grow))
            .line_height(relative(1.25))
            .child(div().text_color(rgb(theme.muted)).child("5-hour"));
        Some(if wide {
            line.justify_start()
                .gap(px(SPACE_XS))
                .child(amount)
                .child(div().text_color(rgb(theme.muted)).child(resets))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(line.child(amount))
                .child(meter(
                    left as f32 / 100.,
                    if low {
                        theme.danger
                    } else {
                        color(row.provider, self.config.dark)
                    },
                    theme.track,
                    5. * grow,
                ))
                .child(
                    tabular(caption(resets, theme))
                        .text_size(px(12. * grow))
                        .text_color(rgb(theme.muted))
                        .truncate(),
                )
        })
    }

    /// Everything else the tool reports, under its open band.
    fn limit_facts(&self, row: &LimitRow, columns: Columns) -> Div {
        let theme = self.theme();
        let mut facts = if self.config.privacy {
            vec![]
        } else {
            row.facts(self.now)
        };
        if let Some(month) = self.derived.month.value() {
            let totals = &month.providers[row.provider.index()];
            if totals.events > 0 {
                facts.push(Fact {
                    name: "Last 30 days".into(),
                    value: self.spend(totals),
                    note: format!("{} tokens", self.number(totals.tokens.total())),
                });
            }
        }
        // Why a reading is missing or old, in the words of the check itself.
        let why = self
            .data()
            .providers
            .get(row.provider.index())
            .filter(|_| row.main.is_none() || row.old.is_some())
            .map(|status| status.detail.clone());
        div()
            .pr(px(ROW_PAD))
            .pl(px(if columns.stacked {
                ROW_PAD
            } else {
                ROW_PAD + 2. + columns.name + columns.gap
            }))
            .pt(px(SPACE_2XS))
            .pb(px(22.))
            .flex()
            .flex_col()
            .gap(px(SPACE_M))
            .when(!facts.is_empty(), |body| {
                body.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(SPACE_M))
                        .gap_y(px(SPACE_M))
                        .children(facts.into_iter().map(|fact| {
                            div()
                                .w(px(176. * columns.grow))
                                .flex()
                                .flex_col()
                                .gap(px(SPACE_2XS))
                                .child(label(fact.name, theme))
                                .child(
                                    tabular(div())
                                        .text_size(px(18.))
                                        .line_height(relative(1.2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(fact.value),
                                )
                                .when(!fact.note.is_empty(), |cell| {
                                    cell.child(label(fact.note, theme))
                                })
                        })),
                )
            })
            .when_some(why, |body, why| body.child(label(why, theme)))
    }

    /// A bar with words on it. The words go after the fill when they fit there.
    fn bar(&self, bar: Bar) -> Div {
        let theme = self.theme();
        let paint = band(bar.provider, self.config.dark);
        let share = bar.share.clamp(0., 1.);
        let radius = px(if bar.height > 30. { 12. } else { 6. });
        let filled = share * bar.width;
        // About how wide the words are, with the space before them.
        let words = bar.text.len() as f32 * if bar.alarm { 7.4 } else { 6.6 } * bar.grow + 16.;
        let need = words + 14.;
        let room = bar.width - filled;
        let after = share < 0.55 && room >= need || room > filled.max(need);
        div()
            .relative()
            .map(|track| bar_place(track, bar.stacked))
            .h(px(bar.height))
            .rounded(radius)
            .overflow_hidden()
            .bg(rgb(paint.track))
            .when(share > 0., |track| {
                track.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(relative(share))
                        .min_w(px(6.))
                        .rounded_l(radius)
                        .when(share > 0.985, |fill| fill.rounded_r(radius))
                        .bg(rgb(paint.fill))
                        .when(share <= 0.985, |fill| {
                            fill.child(
                                div()
                                    .absolute()
                                    .right_0()
                                    .top_0()
                                    .h_full()
                                    .w(px(4.))
                                    .bg(rgb(paint.edge)),
                            )
                        }),
                )
            })
            .when_some(bar.line, |track, at| {
                let at = at.clamp(0., 1.);
                // Words are never struck through: the line parts around them.
                let start = if after && share > 0. { filled } else { 0. };
                let behind = (start..start + words).contains(&(at * bar.width));
                let line = || {
                    div()
                        .absolute()
                        .left(relative(at))
                        .border_l_2()
                        .border_dashed()
                        .border_color(alpha(theme.ink, 0.72))
                };
                if behind {
                    let part = px(bar.height * 0.22);
                    track
                        .child(line().top_0().h(part))
                        .child(line().bottom_0().h(part))
                } else {
                    track.child(line().top_0().h_full())
                }
            })
            .child(
                tabular(div())
                    .absolute()
                    .top_0()
                    .h_full()
                    .map(|text| {
                        if after && share > 0. {
                            text.left(relative(share)).ml(px(14.))
                        } else {
                            text.left(px(16.))
                        }
                    })
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .text_size(px(TYPE_BODY * bar.grow))
                    .text_color(rgb(if bar.alarm { theme.danger } else { theme.ink }))
                    .when(bar.alarm, |text| text.font_weight(FontWeight::SEMIBOLD))
                    .child(bar.text),
            )
    }

    /// Cost and tokens in one quiet line under the limits, and the way to them.
    fn spend_strip(&self, columns: Columns, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let theme = self.theme();
        let month = self
            .derived
            .month
            .value()
            .filter(|month| month.totals.events > 0)?;
        let today = self.derived.today.value();
        let figures = [
            ("Cost, last 30 days", self.spend(&month.totals)),
            (
                "Tokens, last 30 days",
                self.number(month.totals.tokens.total()),
            ),
            (
                "Cost today",
                today
                    .as_ref()
                    .map(|today| self.spend(&today.totals))
                    .unwrap_or_else(|| analytics::empty_value().into()),
            ),
        ];
        let first = month.buckets.first().map(|bucket| bucket.start);
        let ends = first.map(|first| {
            div()
                .flex()
                .justify_between()
                .text_size(px(12.))
                .line_height(relative(1.2))
                .text_color(rgb(theme.muted))
                .child(short_day(first))
                .child(short_day(self.now))
        });
        Some(
            self.focusable(div().id("to-cost"))
                .mx(px(ROW_PAD))
                .pt(px(ROW_PAD))
                .cursor_pointer()
                .on_click(cx.listener(|view, _, window, cx| {
                    view.period = Period::Month;
                    view.perform(UiAction::Mode(Mode::Cost), window, cx)
                }))
                .child(
                    div()
                        .pt(px(ROW_PAD))
                        .border_t_1()
                        .border_color(rgb(theme.line))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(if columns.stacked { SPACE_L } else { 44. }))
                        .gap_y(px(SPACE_S))
                        .children(figures.into_iter().map(|(name, value)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .flex_shrink_0()
                                .child(label(name, theme))
                                .child(
                                    tabular(div())
                                        .text_size(px(20. * columns.grow))
                                        .line_height(relative(1.25))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(value),
                                )
                        }))
                        .when(!columns.stacked, |strip| {
                            strip.child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .child(columns::spark(&month, self.config.dark, columns.grow))
                                    .children(ends),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .flex_shrink_0()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("See cost")
                                .child(
                                    icon("arrow", theme)
                                        .size(px(15.))
                                        .text_color(rgb(theme.ink)),
                                ),
                        ),
                ),
        )
    }

    // ----- Cost and Tokens --------------------------------------------------

    /// The analysis behind the chart and its bands: every tool, in the range.
    pub(super) fn current(&self) -> Arc<Analysis> {
        self.analysis_or_empty(self.derived.overview.value(), self.period, None)
    }

    fn flow_words(&self) -> (String, String) {
        let analysis = self.current();
        let totals = &analysis.totals;
        let cost = self.mode == Mode::Cost;
        let title = if cost {
            self.spend(totals)
        } else {
            format!("{} tokens", self.number(totals.tokens.total()))
        };
        let mut range = range_words(self.period);
        if let Some(first) = range.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        let mut note = format!(
            "{range}, {} {}.",
            self.count(totals.sessions),
            if totals.sessions == 1 {
                "session"
            } else {
                "sessions"
            }
        );
        if cost {
            note.push_str(&cost_words(totals, |tokens| self.number(tokens)));
        }
        (title, note)
    }

    fn flow_body(&self, columns: Columns, cx: &Context<Self>) -> Div {
        let cost = self.mode == Mode::Cost;
        let analysis = self.current();
        let width = columns.bar
            + if columns.stacked {
                0.
            } else {
                columns.name + columns.figure + columns.side + CHEVRON + columns.gap * 4.
            };
        let rows = match self.group {
            Group::Tool => self.tool_bands(&analysis, cost, columns, cx),
            Group::Model | Group::Project => self.split_bands(&analysis, cost, columns, cx),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().px(px(ROW_PAD + 2.)).child(self.columns_chart(
                &analysis,
                cost,
                width,
                columns.grow,
                cx,
            )))
            // Why these figures may be missing something.
            .children(
                self.data()
                    .notices
                    .iter()
                    .map(|notice| small(notice.clone(), self.theme()).px(px(ROW_PAD + 2.))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .px(px(ROW_PAD + 2.))
                            .min_h(px(44.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(14.))
                            .child(heading("Where it went"))
                            .child(self.pills(
                                "group",
                                vec![
                                    (Group::Tool, "Tools"),
                                    (Group::Model, "Models"),
                                    (Group::Project, "Projects"),
                                ],
                                self.group,
                                UiAction::Group,
                                28.,
                                cx,
                            )),
                    )
                    .children(rows),
            )
            .when(analysis.totals.events > 0, |body| {
                body.child(
                    div()
                        .mx(px(ROW_PAD + 2.))
                        .pt(px(SPACE_L))
                        .border_t_1()
                        .border_color(rgb(self.theme().line))
                        .flex()
                        .flex_col()
                        .gap(px(SPACE_XL))
                        .child(self.totals_row(&analysis.totals, cost, width))
                        .child(self.mix(&analysis.totals)),
                )
            })
    }

    fn tool_bands(
        &self,
        analysis: &Analysis,
        cost: bool,
        columns: Columns,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = self.theme();
        let mut list = self
            .visible_accounts()
            .into_iter()
            .map(|status| (status, &analysis.providers[status.provider.index()]))
            .collect::<Vec<_>>();
        list.sort_by(|a, b| measure(b.1, cost).total_cmp(&measure(a.1, cost)));
        let sum = measure(&analysis.totals, cost).max(f64::MIN_POSITIVE);
        let mut rows = vec![];
        for (status, totals) in list {
            let provider = status.provider;
            if totals.events == 0 {
                // A tool that counts credits says so instead of going missing.
                let credits = runway::binding(status, self.now).and_then(|l| l.credits.as_ref());
                if let Some(credits) = credits {
                    let left = (credits.limit - credits.used).max(0.);
                    let note = format!(
                        "Reports credits, not {}. {} credits left.",
                        if cost { "dollars" } else { "tokens" },
                        self.count(left.round() as usize)
                    );
                    rows.push(
                        div()
                            .px(px(ROW_PAD + 2.))
                            .min_h(px(48. * columns.grow))
                            .flex()
                            .items_center()
                            .gap(px(columns.gap))
                            .child(tool_name(provider.account_name(), columns))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(theme.muted))
                                    .child(note),
                            )
                            .into_any_element(),
                    );
                }
                continue;
            }
            let open = self.open == Some(provider);
            let share = measure(totals, cost) / sum;
            let bar = self.bar(Bar {
                provider,
                share: if self.config.privacy {
                    0.
                } else {
                    share as f32
                },
                height: if columns.stacked {
                    28.
                } else {
                    36. * columns.grow
                },
                width: columns.bar,
                text: self.share_words(totals, cost, share),
                alarm: false,
                line: None,
                stacked: columns.stacked,
                grow: columns.grow,
            });
            let line = self.flow_line(
                provider.account_name().into(),
                columns,
                bar,
                self.figure(totals, cost),
                sessions(self, totals),
                Some(open),
            );
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(16.))
                    .when(open, |band| band.bg(rgb(theme.open)))
                    .child(
                        self.focusable(
                            div().id(SharedString::from(format!("flow-{}", provider.key()))),
                        )
                        .rounded(px(16.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme.wash)))
                        .on_hover(self.spot(provider, cx))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.perform(UiAction::Open(provider), window, cx)
                        }))
                        .child(line),
                    )
                    .when(open, |band| {
                        band.child(self.tool_split(provider, analysis, cost, columns))
                    })
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(self.no_usage());
        }
        rows
    }

    /// Which models and projects one tool's usage went to.
    fn tool_split(
        &self,
        provider: Provider,
        analysis: &Analysis,
        cost: bool,
        columns: Columns,
    ) -> Div {
        let theme = self.theme();
        let models = analysis
            .models
            .iter()
            .filter(|row| row.provider == provider)
            .map(|row| (row.model.clone(), &row.totals))
            .collect::<Vec<_>>();
        let insights = self.derived.insights.value();
        let projects = insights.as_ref().map(|insights| {
            insights
                .projects
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    (
                        self.project_name(index, row),
                        &row.providers[provider.index()],
                    )
                })
                .filter(|(_, totals)| totals.events > 0)
                .collect::<Vec<_>>()
        });
        let list = |name: &'static str, mut rows: Vec<(String, &Totals)>| {
            rows.sort_by(|a, b| measure(b.1, cost).total_cmp(&measure(a.1, cost)));
            let more = rows.len().saturating_sub(5);
            div()
                .flex_1()
                .min_w(px(220.))
                .flex()
                .flex_col()
                .gap(px(SPACE_XS))
                .child(label(name, theme))
                .children(rows.into_iter().take(5).map(|(name, totals)| {
                    div()
                        .flex()
                        .gap(px(SPACE_M))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .child(
                            tabular(div())
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(self.figure(totals, cost)),
                        )
                }))
                .when(more > 0, |list| {
                    list.child(label(format!("And {more} more"), theme))
                })
        };
        div()
            .pl(px(if columns.stacked {
                ROW_PAD
            } else {
                ROW_PAD + 2. + columns.name + columns.gap
            }))
            .pr(px(ROW_PAD + 2.))
            .pt(px(SPACE_2XS))
            .pb(px(20.))
            .flex()
            .flex_wrap()
            .gap_x(px(56.))
            .gap_y(px(SPACE_M))
            .child(list("Models", models))
            .child(match projects {
                Some(projects) => list("Projects", projects),
                None => label("Loading projects", theme),
            })
    }

    /// Models or projects, each one bar split by the tools that used it.
    fn split_bands(
        &self,
        analysis: &Analysis,
        cost: bool,
        columns: Columns,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = self.theme();
        let dark = self.config.dark;
        let insights = self.derived.insights.value();
        let mut rows: Vec<Split> = match self.group {
            Group::Project => {
                let Some(insights) = &insights else {
                    return vec![
                        div()
                            .px(px(ROW_PAD))
                            .py(px(SPACE_S))
                            .child(small("Loading projects", theme))
                            .into_any_element(),
                    ];
                };
                insights
                    .projects
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        let parts = Provider::ALL
                            .into_iter()
                            .map(|p| (p, measure(&row.providers[p.index()], cost)))
                            .filter(|(_, value)| *value > 0.)
                            .collect();
                        (
                            self.project_name(index, row),
                            measure(&row.totals, cost),
                            self.figure(&row.totals, cost),
                            parts,
                        )
                    })
                    .collect()
            }
            _ => analysis
                .models
                .iter()
                .map(|row| {
                    let value = measure(&row.totals, cost);
                    (
                        row.model.clone(),
                        value,
                        self.figure(&row.totals, cost),
                        vec![(row.provider, value)],
                    )
                })
                .collect(),
        };
        rows.sort_by(|a, b| b.1.total_cmp(&a.1));
        for row in &mut rows {
            row.3.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        if rows.is_empty() {
            return vec![self.no_usage()];
        }
        let total = rows.len();
        let sum = measure(&analysis.totals, cost).max(f64::MIN_POSITIVE);
        rows.truncate(if self.all_rows { MOST_ROWS } else { FIRST_ROWS });
        let shown = rows.len();
        let mut out = rows
            .into_iter()
            .map(|(name, value, figure, parts)| {
                let share = (value / sum) as f32;
                let hidden = self.config.privacy;
                let height = if columns.stacked {
                    28.
                } else {
                    36. * columns.grow
                };
                let bar = div()
                    .h(px(height))
                    .flex_1()
                    .min_w_0()
                    .when(columns.stacked, |bar| bar.flex_none().w_full())
                    .rounded(px(12.))
                    .overflow_hidden()
                    .bg(rgb(theme.well))
                    .flex()
                    .items_center()
                    .when(!hidden && share > 0., |bar| {
                        let last = parts.len().saturating_sub(1);
                        bar.child(
                            div()
                                .h_full()
                                .w(relative(share))
                                .min_w(px(4.))
                                .flex_shrink_0()
                                .flex()
                                .gap(px(2.))
                                .children(parts.iter().enumerate().map(
                                    |(index, (provider, part))| {
                                        let paint = band(*provider, dark);
                                        div()
                                            .relative()
                                            .h_full()
                                            .flex_basis(relative((part / value) as f32))
                                            .min_w(px(3.))
                                            .when(index == 0, |s| s.rounded_l(px(12.)))
                                            .when(index == last && share > 0.985, |s| {
                                                s.rounded_r(px(12.))
                                            })
                                            .bg(rgb(paint.fill))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .right_0()
                                                    .top_0()
                                                    .h_full()
                                                    .w(px(3.))
                                                    .bg(rgb(paint.edge)),
                                            )
                                    },
                                )),
                        )
                    })
                    .child(
                        tabular(div())
                            .px(px(14.))
                            .text_size(px(TYPE_BODY * columns.grow))
                            .whitespace_nowrap()
                            .child(if hidden {
                                analytics::hidden_value().into()
                            } else if value > 0. {
                                outlook::percent(share as f64 * 100.)
                            } else {
                                "No price".into()
                            }),
                    );
                let tools = match parts.as_slice() {
                    [] => String::new(),
                    [(provider, _)] => provider.account_name().into(),
                    parts => format!("{} tools", parts.len()),
                };
                self.flow_line(name, columns, bar, figure, tools, None)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        if total > FIRST_ROWS {
            let listed = total.min(MOST_ROWS);
            out.push(
                div()
                    .px(px(ROW_PAD - 8.))
                    .pt(px(SPACE_XS))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(
                        self.focusable(div().id("all-rows"))
                            .h(px(32.))
                            .px(px(8.))
                            .rounded(px(RADIUS))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|s| s.bg(rgb(theme.wash)))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.all_rows = !view.all_rows;
                                cx.notify();
                            }))
                            .child(if self.all_rows {
                                "Show fewer".to_string()
                            } else {
                                format!("Show all {listed}")
                            }),
                    )
                    .when(self.all_rows && total > shown, |row| {
                        row.child(small(
                            format!("Top {shown} of {total}. Activity lists every request."),
                            theme,
                        ))
                    })
                    .into_any_element(),
            );
        }
        out
    }

    /// Name, bar, figure and a note, in the columns every band shares.
    fn flow_line(
        &self,
        name: String,
        columns: Columns,
        bar: Div,
        figure: String,
        note: String,
        open: Option<bool>,
    ) -> Div {
        let theme = self.theme();
        let figure = tabular(div())
            .flex()
            .justify_end()
            .text_size(px(if columns.stacked {
                18.
            } else {
                21. * columns.grow
            }))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .child(figure);
        let note = tabular(small(note, theme))
            .text_size(px(14. * columns.grow))
            .truncate();
        let chevron = open
            .map(|open| icon(if open { "chevron-up" } else { "chevron" }, theme).size(px(CHEVRON)));
        if columns.stacked {
            return div()
                .px(px(ROW_PAD))
                .py(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SPACE_S))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        )
                        .child(figure)
                        .children(chevron),
                )
                .child(bar);
        }
        // Rows without a button around them line up with rows that have its ring.
        div()
            .h(px(48. * columns.grow))
            .px(px(ROW_PAD + if open.is_some() { 0. } else { 2. }))
            .flex()
            .items_center()
            .gap(px(columns.gap))
            .child(tool_name(name, columns))
            .child(bar)
            .child(figure.w(px(columns.figure + 8.)).flex_shrink_0())
            .child(
                div()
                    .w(px(columns.side - 8.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child(note),
            )
            .child(div().w(px(CHEVRON)).flex_shrink_0().children(chevron))
    }

    fn figure(&self, totals: &Totals, cost: bool) -> String {
        if !cost {
            self.number(totals.tokens.total())
        } else {
            totals
                .spend()
                .map(|value| self.money(value))
                .unwrap_or_else(|| "Not priced".into())
        }
    }
    fn share_words(&self, totals: &Totals, cost: bool, share: f64) -> String {
        if self.config.privacy {
            analytics::hidden_value().into()
        } else if cost && totals.spend().is_none() {
            "No price reported".into()
        } else {
            outlook::percent(share * 100.)
        }
    }
    fn project_name(&self, index: usize, row: &ProjectRow) -> String {
        if self.config.privacy {
            format!("Project {}", index + 1)
        } else if row.project.is_empty() {
            "No project".into()
        } else {
            row.project.clone()
        }
    }
    fn no_usage(&self) -> AnyElement {
        div()
            .px(px(ROW_PAD))
            .py(px(SPACE_S))
            .child(small(
                if self.loading {
                    "Loading history"
                } else {
                    "No usage in this range"
                },
                self.theme(),
            ))
            .into_any_element()
    }

    /// "Nov 24" or "14:00"; long adds the weekday.
    pub(super) fn bucket_name(&self, start: DateTime<Utc>, long: bool) -> String {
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
        let stats: Vec<(&str, String, Option<u32>)> = if cost {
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
                    totals
                        .cost_per_session()
                        .map(|v| self.money(v))
                        .unwrap_or_else(|| analytics::empty_value().into()),
                    None,
                ),
                (
                    "Per million tokens",
                    totals
                        .cost_per_million()
                        .map(|v| self.money(v))
                        .unwrap_or_else(|| analytics::empty_value().into()),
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
                    totals
                        .tokens_per_session()
                        .map(|v| self.number(v))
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
                    .child(label(name, theme).text_size(px(TYPE_CAPTION)))
                    .child(
                        tabular(div())
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(tone.unwrap_or(theme.ink)))
                            .child(value),
                    )
            }))
    }

    pub(super) fn count(&self, value: usize) -> String {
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
            .child(heading("Tokens by type"))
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

    // ----- First run --------------------------------------------------------

    /// Title and help for a window that has nothing to measure yet.
    pub(super) fn welcome_words(&self) -> (String, String) {
        let found = self
            .data()
            .providers
            .iter()
            .filter(|status| status.detected && self.config.enabled[status.provider.index()])
            .map(|status| status.provider.account_name())
            .collect::<Vec<_>>();
        if self.config.enabled.iter().all(|on| !on) {
            (
                "Every tool is turned off".into(),
                "Turn one on in Settings to see its limits and usage.".into(),
            )
        } else if self.loading || (self.refreshing && found.is_empty()) {
            (
                "Looking for your tools".into(),
                "This takes a few seconds the first time.".into(),
            )
        } else if !self.config.online && !found.is_empty() {
            (
                "Online checks are off".into(),
                "Turn them on in Settings to see live limits. Your history stays on this computer."
                    .into(),
            )
        } else {
            match found.as_slice() {
                [] => (
                    "No AI tools found yet".into(),
                    "Sign in to one of these, or add the folder that holds its history. Then check again."
                        .into(),
                ),
                [one] => (
                    "Sign in to see your limits".into(),
                    format!("{one} is on this computer. Sign in with its own app, then check again. Your history stays here."),
                ),
                [rest @ .., last] => (
                    "Sign in to see your limits".into(),
                    format!(
                        "{} and {last} are on this computer. Sign in with their own apps, then check again. Your history stays here.",
                        rest.join(", ")
                    ),
                ),
            }
        }
    }

    fn welcome(&self, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let dark = self.config.dark;
        let (title, note) = self.welcome_words();
        let mut tools = self.data().providers.iter().collect::<Vec<_>>();
        tools.sort_by_key(|status| !status.detected);
        div()
            .w_full()
            .max_w(px(680.))
            .mx_auto()
            .px(px(SPACE_XS))
            .pt(px(SPACE_XL))
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_XS))
                    .child(
                        div()
                            .text_size(px(32.))
                            .line_height(relative(1.2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(theme.muted))
                            .child(note),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(tools.into_iter().enumerate().map(|(index, status)| {
                        let provider = status.provider;
                        let found = status.detected;
                        div()
                            .min_h(px(60.))
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .when(index > 0, |row| {
                                row.border_t_1().border_color(rgb(theme.grid))
                            })
                            .child(div().size(px(14.)).flex_shrink_0().rounded(px(4.)).bg(rgb(
                                if found {
                                    color(provider, dark)
                                } else {
                                    theme.off
                                },
                            )))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(if found {
                                                theme.ink
                                            } else {
                                                theme.muted
                                            }))
                                            .child(provider.account_name()),
                                    )
                                    .child(label(
                                        if found {
                                            "Found. Needs a sign-in."
                                        } else {
                                            "Not found on this computer"
                                        },
                                        theme,
                                    )),
                            )
                            .when(!found, |row| {
                                row.child(self.button(
                                    format!("welcome-{}", provider.key()),
                                    if provider == Provider::Cursor {
                                        "Import CSV"
                                    } else {
                                        "Add folder"
                                    },
                                    None,
                                    false,
                                    UiAction::ConnectionHint(provider),
                                    cx,
                                ))
                            })
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(self.main_button("welcome-check", "Check again", UiAction::Refresh, cx))
                    .child(self.button(
                        "welcome-settings",
                        "Settings",
                        None,
                        false,
                        UiAction::Page(Page::Settings),
                        cx,
                    )),
            )
    }

    /// The one thing to do on a page that has a single next step.
    pub(super) fn main_button(
        &self,
        id: &'static str,
        text: &'static str,
        action: UiAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        self.focusable(div().id(id))
            .h(px(CONTROL_HEIGHT))
            .px(px(14.))
            .rounded(px(RADIUS))
            .flex()
            .items_center()
            .cursor_pointer()
            .bg(rgb(theme.ink))
            .text_color(rgb(theme.bg))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.opacity(0.88))
            .on_click(
                cx.listener(move |view, _, window, cx| view.perform(action.clone(), window, cx)),
            )
            .child(text)
    }
}

/// Where a cost comes from, and how much usage it says nothing about.
fn cost_words(totals: &Totals, number: impl Fn(u64) -> String) -> String {
    let source = match (totals.reported_rows > 0, totals.estimated_rows > 0) {
        _ if totals.events == 0 => return String::new(),
        (false, false) => return " No price is known for this usage.".into(),
        (_, false) => " Reported by your tools, not your bill.",
        (false, true) => " Estimated at API rates, not your bill.",
        (true, true) => " Partly estimated at API rates, not your bill.",
    };
    match totals.unpriced_tokens() {
        0 => source.into(),
        tokens => format!(
            "{source} Leaves out {} tokens without a known price.",
            number(tokens)
        ),
    }
}
fn theme_muted(view: &Dashboard) -> u32 {
    view.theme().muted
}
/// The number a band measures.
pub(super) fn measure(totals: &Totals, cost: bool) -> f64 {
    if cost {
        totals.spend().unwrap_or(0.)
    } else {
        totals.tokens.total() as f64
    }
}
pub(super) fn sessions(view: &Dashboard, totals: &Totals) -> String {
    format!(
        "{} {}",
        view.count(totals.sessions),
        if totals.sessions == 1 {
            "session"
        } else {
            "sessions"
        }
    )
}
fn tool_name(name: impl Into<SharedString>, columns: Columns) -> Div {
    div()
        .w(px(columns.name))
        .flex_shrink_0()
        .truncate()
        .text_size(px(17. * columns.grow))
        .font_weight(FontWeight::SEMIBOLD)
        .child(name.into())
}
/// 14px in the quiet ink.
pub(super) fn small(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_size(px(14.))
        .line_height(relative(1.3))
        .text_color(rgb(theme.muted))
        .child(text.into())
}
fn heading(text: &'static str) -> Div {
    div()
        .text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}
fn short_day(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%b %-d").to_string()
}
/// "14:20", "Fri 14:20" or "Dec 3", for a time that has passed.
fn past(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    let format = if local.date_naive() == now.with_timezone(&Local).date_naive() {
        "%H:%M"
    } else if now - at < chrono::Duration::days(6) {
        "%a %H:%M"
    } else {
        "%b %-d"
    };
    local.format(format).to_string()
}

/// Input, cache read, cache write, output. Grays, because every hue stands for a tool.
pub(super) fn token_shades(dark: bool) -> [u32; 4] {
    if dark {
        [0xa9b1c0, 0x474d5b, 0x7b8394, 0xf1f1f3]
    } else {
        [0x5b6475, 0xc9cdd6, 0x99a1b0, 0x23262d]
    }
}

/// A provider's logo in its color.
pub(super) fn logo(provider: Provider, dark: bool) -> Svg {
    gpui::svg()
        .path(provider.key())
        .size(px(14.))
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

#[cfg(test)]
mod tests {
    // Not a glob: the UI prelude brings in gpui's own `test` attribute.
    use super::{Columns, RANGES, cost_words, range_label, range_words};
    use token_usage::analytics::{Period, Totals, compact};

    #[test]
    fn a_cost_says_what_it_leaves_out() {
        let mut totals = Totals {
            events: 3,
            estimated_rows: 2,
            estimated: 4.,
            priced_tokens: 1_000,
            ..Default::default()
        };
        totals.tokens.input = 1_000;
        assert_eq!(
            cost_words(&totals, compact),
            " Estimated at API rates, not your bill."
        );
        totals.tokens.input = 2_001_000;
        assert_eq!(
            cost_words(&totals, compact),
            " Estimated at API rates, not your bill. Leaves out 2.00M tokens without a known price."
        );
        totals.estimated_rows = 0;
        assert_eq!(
            cost_words(&totals, compact),
            " No price is known for this usage."
        );
        assert_eq!(cost_words(&Totals::default(), compact), "");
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
        assert_eq!(range_words(Period::Month), "last 30 days");
    }

    #[test]
    fn bands_keep_a_useful_length_at_every_width() {
        for width in [420., 600., 779., 780., 1039., 1040., 1280., 1920., 3840.] {
            let columns = Columns::new(width);
            assert!(columns.bar >= 250., "{width}: {}", columns.bar);
            assert!(columns.bar <= width, "{width}");
        }
    }

    #[test]
    fn a_large_window_is_used_and_a_usual_one_is_left_alone() {
        for width in [420., 1040., 1280., 1440.] {
            let columns = Columns::new(width);
            assert_eq!((columns.page, columns.grow), (width, 1.), "{width}");
        }
        let (full_hd, large, wall) = (
            Columns::new(1920.),
            Columns::new(2560.),
            Columns::new(3840.),
        );
        assert_eq!((full_hd.page, large.page, wall.page), (1920., 2560., 2560.));
        assert!(full_hd.grow > 1. && large.grow > full_hd.grow);
        assert_eq!(wall.grow, large.grow);
        // The columns of a row still add up to the page.
        for c in [full_hd, large, wall] {
            let row = c.bar + c.name + c.figure + c.side + super::CHEVRON + c.gap * 4.;
            let page = row + (c.pad + super::ROW_PAD) * 2.;
            assert!((page - c.page).abs() < 0.1, "{page} {}", c.page);
        }
    }
}
