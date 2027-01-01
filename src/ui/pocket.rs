//! The quick view: the same bands as the window, sized for a glance.
use super::outlook::{self, LimitRow};
use super::usage::{MODES, Mode, measure, sessions, small};
use super::*;

/// The quick view's window size.
pub const POCKET_SIZE: (f32, f32) = (380., 580.);

/// One tool in the quick view.
struct Glance {
    provider: Provider,
    note: String,
    alarm: bool,
    value: String,
    /// 0 to 1.
    share: f32,
}

impl Dashboard {
    pub(super) fn compact_view(&self, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let first_run = self.first_run();
        let body = if first_run {
            let (title, note) = self.welcome_words();
            div()
                .flex_1()
                .px(px(20.))
                .flex()
                .flex_col()
                .justify_center()
                .items_start()
                .gap(px(14.))
                .child(headline(title, note, theme))
                .child(self.main_button("pocket-check", "Check again", UiAction::Refresh, cx))
        } else {
            self.glance(cx)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.bg))
            .child(body)
            .child(
                div()
                    .h(px(52.))
                    .flex_shrink_0()
                    .pl(px(18.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        tabular(caption(self.updated(), theme))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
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
                        self.focusable(div().id("pocket-open"))
                            .h(px(32.))
                            .px(px(SPACE_S))
                            .flex()
                            .items_center()
                            .rounded(px(RADIUS))
                            .bg(rgb(theme.well))
                            .hover(|s| s.bg(usage::alpha(theme.ink, 0.1)))
                            .cursor_pointer()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .on_click(cx.listener(|view, _, _, cx| view.open_main(cx)))
                            .child("Open window"),
                    ),
            )
    }

    fn glance(&self, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let mode = self.pocket_mode;
        let (title, note, rows) = if mode == Mode::Limits {
            let rows = self.limit_rows();
            let (title, note) = self.limits_words(&rows);
            // The rows below already say when; the note keeps what they do not.
            let note = note.rsplit(". ").next().unwrap_or_default().to_string();
            let rows = rows.iter().map(|row| self.limit_glance(row)).collect();
            (title, note, rows)
        } else {
            self.flow_glance(mode == Mode::Cost)
        };
        let empty = rows.is_empty();
        div()
            .flex_1()
            .min_h_0()
            .px(px(SPACE_S))
            .pt(px(14.))
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .child(self.pills(
                "pocket-mode",
                MODES.to_vec(),
                mode,
                UiAction::PocketMode,
                30.,
                cx,
            ))
            .child(headline(title, note, theme).px(px(6.)))
            .child(
                div()
                    .id("pocket-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(6.))
                    .when(empty, |list| {
                        list.child(small(
                            if self.loading {
                                "Loading history"
                            } else {
                                "Nothing used yet today"
                            },
                            theme,
                        ))
                    })
                    .children(rows.into_iter().map(|row| self.glance_row(row))),
            )
    }

    fn limit_glance(&self, row: &LimitRow) -> Glance {
        let now = self.now;
        let hidden = self.config.privacy;
        let left = row.left(now).filter(|_| !hidden);
        Glance {
            provider: row.provider,
            note: if hidden {
                "Hidden".into()
            } else {
                row.says(now, true)
            },
            alarm: !hidden && row.alarm(now),
            value: match left {
                Some(left) => outlook::percent(left),
                None if hidden => analytics::hidden_value().into(),
                None => analytics::empty_value().into(),
            },
            share: left.unwrap_or(0.) as f32 / 100.,
        }
    }

    /// Today's cost or tokens: the title, a note, and a row per tool.
    fn flow_glance(&self, cost: bool) -> (String, String, Vec<Glance>) {
        let today = self.analysis_or_empty(self.derived.today.value(), Period::Today, None);
        let title = if cost {
            format!("{} today", self.spend(&today.totals))
        } else {
            format!("{} tokens today", self.number(today.totals.tokens.total()))
        };
        let sum = measure(&today.totals, cost).max(f64::MIN_POSITIVE);
        let mut list = self
            .visible_accounts()
            .into_iter()
            .map(|status| (status.provider, &today.providers[status.provider.index()]))
            .filter(|(_, totals)| totals.events > 0)
            .collect::<Vec<_>>();
        list.sort_by(|a, b| measure(b.1, cost).total_cmp(&measure(a.1, cost)));
        let rows = list
            .into_iter()
            .map(|(provider, totals)| Glance {
                provider,
                note: sessions(self, totals),
                alarm: false,
                value: if cost {
                    totals
                        .spend()
                        .map(|value| self.money(value))
                        .unwrap_or_else(|| "Not priced".into())
                } else {
                    self.number(totals.tokens.total())
                },
                share: if self.config.privacy {
                    0.
                } else {
                    (measure(totals, cost) / sum) as f32
                },
            })
            .collect();
        (
            title,
            format!("{} so far", sessions(self, &today.totals)),
            rows,
        )
    }

    fn glance_row(&self, row: Glance) -> Div {
        let theme = self.theme();
        let paint = band(row.provider, self.config.dark);
        let share = row.share.clamp(0., 1.);
        div()
            .h(px(60.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_XS))
                    .line_height(relative(1.3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.provider.account_name()),
                    )
                    .child(
                        tabular(div())
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(TYPE_CAPTION))
                            .text_color(rgb(if row.alarm { theme.danger } else { theme.muted }))
                            .when(row.alarm, |note| note.font_weight(FontWeight::SEMIBOLD))
                            .child(row.note),
                    )
                    .child(
                        tabular(div())
                            .min_w(px(42.))
                            .flex()
                            .justify_end()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.value),
                    ),
            )
            .child(
                div()
                    .relative()
                    .h(px(18.))
                    .rounded(px(6.))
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
                                .min_w(px(4.))
                                .rounded_l(px(6.))
                                .when(share > 0.985, |fill| fill.rounded_r(px(6.)))
                                .bg(rgb(paint.fill))
                                .when(share <= 0.985, |fill| {
                                    fill.child(
                                        div()
                                            .absolute()
                                            .right_0()
                                            .top_0()
                                            .h_full()
                                            .w(px(3.))
                                            .bg(rgb(paint.edge)),
                                    )
                                }),
                        )
                    }),
            )
    }
}

fn headline(title: String, note: String, theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            tabular(div())
                .text_size(px(20.))
                .line_height(relative(1.25))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(small(note, theme))
}

/// How long after the popover closes itself a tray click still counts as the
/// click that closed it.
const REOPEN_GRACE: Duration = Duration::from_millis(400);

impl Dashboard {
    /// Opens the quick view beside the tray icon, or closes it if it is open.
    pub(super) fn toggle_pocket(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.pocket.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            return;
        }
        if self
            .pocket_closed
            .is_some_and(|at| at.elapsed() < REOPEN_GRACE)
        {
            return;
        }
        let scale = self
            .tray_rect
            .and_then(|rect| window::scale_at(&rect))
            .unwrap_or(window.scale_factor());
        let bounds = pocket_bounds(self.tray_rect, scale, cx);
        #[cfg(target_os = "macos")]
        let bounds = self
            .tray
            .as_ref()
            .and_then(|tray| tray.place())
            .map_or(bounds, |(icon, screen)| place(Some(icon), screen));
        #[cfg(target_os = "macos")]
        let main = self.main_window;
        let dashboard = cx.entity().downgrade();
        // Open after this update, since the popover renders from the dashboard.
        cx.defer(move |cx| {
            // On macOS the quick view takes the keyboard without making the app
            // active, which would also bring its window to the front.
            #[cfg(target_os = "macos")]
            let _ = main.update(cx, |_, window, _| window::unhide_without(window));
            #[cfg(not(target_os = "macos"))]
            cx.activate(true);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                focus: true,
                show: true,
                ..Default::default()
            };
            let opened = cx.open_window(options, {
                let dashboard = dashboard.clone();
                move |window, cx| {
                    let view = cx.new(|cx| Pocket::new(dashboard, window, cx));
                    cx.new(|cx| gpui_component::Root::new(view, window, cx))
                }
            });
            cx.spawn(async move |cx| {
                let Ok(handle) = opened.await else {
                    return;
                };
                let handle: AnyWindowHandle = handle.into();
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                    let older = dashboard.update(cx, |view, cx| {
                        cx.notify();
                        view.pocket.replace(handle)
                    });
                    // Two clicks before the first quick view was up.
                    if let Ok(Some(older)) = older {
                        let _ = older.update(cx, |_, window, _| window.remove_window());
                    }
                });
            })
            .detach();
        });
    }

    /// Closes the quick view and brings the main window forward.
    pub(super) fn open_main(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.pocket.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        self.page = Page::Usage;
        self.waiting = false;
        let main = self.main_window;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| window::show(window, cx));
        });
        cx.notify();
    }
}

/// Where the popover goes: above or below the tray icon, kept on its screen.
/// Without the icon's position it sits in the corner where the tray usually is.
fn pocket_bounds(rect: Option<tray_icon::Rect>, scale: f32, cx: &App) -> Bounds<Pixels> {
    let scale = if scale > 0. { scale } else { 1. };
    let icon = rect.map(|rect| {
        Bounds::new(
            point(
                px(rect.position.x as f32 / scale),
                px(rect.position.y as f32 / scale),
            ),
            size(
                px(rect.size.width as f32 / scale),
                px(rect.size.height as f32 / scale),
            ),
        )
    });
    let screen = icon
        .and_then(|icon| {
            cx.displays()
                .into_iter()
                .map(|display| display.bounds())
                .find(|screen| screen.contains(&icon.center()))
        })
        .or_else(|| cx.primary_display().map(|display| display.bounds()))
        .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1440.), px(900.))));
    place(icon, screen)
}

fn place(icon: Option<Bounds<Pixels>>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let (w, h) = POCKET_SIZE;
    let gap = 8.;
    let (left, top) = (f32::from(screen.origin.x), f32::from(screen.origin.y));
    let (right, bottom) = (
        left + f32::from(screen.size.width),
        top + f32::from(screen.size.height),
    );
    let (x, y) = match icon {
        Some(icon) => {
            let center = f32::from(icon.center().x);
            let (icon_top, icon_bottom) = (
                f32::from(icon.origin.y),
                f32::from(icon.origin.y + icon.size.height),
            );
            let below = icon_top < top + (bottom - top) / 2.;
            (
                center - w / 2.,
                if below {
                    icon_bottom + gap
                } else {
                    icon_top - h - gap
                },
            )
        }
        // The menu bar is at the top on macOS; taskbars are usually at the bottom.
        None if cfg!(target_os = "macos") => (right - w - 12., top + 32.),
        None => (right - w - 12., bottom - h - 60.),
    };
    let x = x.clamp(left + gap, (right - w - gap).max(left + gap));
    let y = y.clamp(top + gap, (bottom - h - gap).max(top + gap));
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

/// The quick view's own window. It draws the dashboard's quick view, closes
/// when it loses focus, and follows the dashboard's changes.
pub struct Pocket {
    dashboard: WeakEntity<Dashboard>,
    _subscriptions: Vec<Subscription>,
}
impl Pocket {
    fn new(dashboard: WeakEntity<Dashboard>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![];
        if let Some(entity) = dashboard.upgrade() {
            subscriptions.push(cx.observe(&entity, |_, _, cx| cx.notify()));
        }
        let owner = dashboard.clone();
        subscriptions.push(cx.observe_window_activation(window, move |_, window, cx| {
            if window.is_window_active() {
                return;
            }
            window.remove_window();
            let _ = owner.update(cx, |view, cx| {
                view.pocket = None;
                view.pocket_closed = Some(Instant::now());
                cx.notify();
            });
        }));
        Self {
            dashboard,
            _subscriptions: subscriptions,
        }
    }
}
impl Render for Pocket {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(dashboard) = self.dashboard.upgrade() else {
            return div().into_any_element();
        };
        let (content, line) = dashboard.update(cx, |view, cx| {
            view.ensure_derived(cx);
            (view.compact_view(cx), view.theme().line)
        });
        div()
            .size_full()
            .border_1()
            .border_color(rgb(line))
            .font_family(body_font())
            .text_size(px(TYPE_BODY))
            .line_height(relative(1.4))
            .child(content)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{POCKET_SIZE, place};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn the_popover_sits_by_the_icon_and_on_screen() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        // Taskbar icon near the bottom-right corner: above it, pulled on screen.
        let icon = Bounds::new(point(px(1880.), px(1050.)), size(px(24.), px(24.)));
        let at = place(Some(icon), screen);
        assert_eq!(f32::from(at.origin.y), 1050. - POCKET_SIZE.1 - 8.);
        assert_eq!(f32::from(at.origin.x), 1920. - POCKET_SIZE.0 - 8.);
        // Menu bar icon at the top: below it, centered on it.
        let icon = Bounds::new(point(px(900.), px(0.)), size(px(24.), px(24.)));
        let at = place(Some(icon), screen);
        assert_eq!(f32::from(at.origin.y), 32.);
        assert_eq!(f32::from(at.origin.x), 912. - POCKET_SIZE.0 / 2.);
    }
}
