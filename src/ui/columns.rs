//! Stacked columns, one per hour or day, and the small version under the limits.
use super::usage::alpha;
use super::*;
use token_usage::analytics::{Analysis, Bucket};

const HEIGHT: f32 = 226.;
const AXIS: f32 = 52.;

fn value(bucket: &Bucket, provider: Provider, cost: bool) -> f64 {
    if cost {
        bucket.cost[provider.index()]
    } else {
        bucket.tokens[provider.index()] as f64
    }
}
/// Tools with something in the range, the largest first, so it sits on the axis.
fn series(analysis: &Analysis, cost: bool) -> Vec<Provider> {
    let mut totals = Provider::ALL
        .into_iter()
        .map(|provider| {
            let sum: f64 = analysis
                .buckets
                .iter()
                .map(|bucket| value(bucket, provider, cost))
                .sum();
            (provider, sum)
        })
        .filter(|(_, sum)| *sum > 0.)
        .collect::<Vec<_>>();
    totals.sort_by(|a, b| b.1.total_cmp(&a.1));
    totals.into_iter().map(|(provider, _)| provider).collect()
}
/// Columns across the chart. Today keeps room for the hours still to come.
fn slots(period: Period, buckets: usize) -> usize {
    if period == Period::Today {
        buckets.max(24)
    } else {
        buckets.max(1)
    }
}
/// Which columns carry a date, counted back from the newest one.
fn labelled(index: usize, slots: usize, hourly: bool) -> bool {
    if hourly {
        return index.is_multiple_of(6);
    }
    let every = match slots {
        0..=10 => 1,
        11..=45 => 7,
        _ => 21,
    };
    (slots - 1 - index).is_multiple_of(every) && (slots <= 10 || index >= 2)
}

struct Stack {
    parts: Vec<(u32, f32, f32)>,
}
/// Draws the columns. `gap` is the space between two of them.
fn paint(
    stacks: Vec<Stack>,
    slots: usize,
    gap: f32,
    round: f32,
    seam: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let slot = w / slots.max(1) as f32;
    let width = (slot - gap).max(1.);
    for (index, stack) in stacks.into_iter().enumerate() {
        let left = bounds.origin.x + px(index as f32 * slot + (slot - width) / 2.);
        let count = stack.parts.len();
        let mut base = h;
        for (layer, (shade, part, opacity)) in stack.parts.into_iter().enumerate() {
            let tall = part * h;
            let draw = (tall - seam).max(1.);
            let top = layer + 1 == count;
            let radius = px(if top {
                round.min(width / 2.).min(draw)
            } else {
                0.
            });
            window.paint_quad(quad(
                Bounds::new(
                    point(left, bounds.origin.y + px(base - draw)),
                    size(px(width), px(draw)),
                ),
                Corners {
                    top_left: radius,
                    top_right: radius,
                    bottom_left: px(0.),
                    bottom_right: px(0.),
                },
                alpha(shade, opacity),
                px(0.),
                transparent_black(),
                BorderStyle::default(),
            ));
            base -= tall;
        }
    }
}

/// The last 30 days at a glance, without an axis.
pub(super) fn spark(analysis: &Analysis, dark: bool, grow: f32) -> impl IntoElement + use<> {
    let series = series(analysis, true);
    let cost = !series.is_empty();
    let series = if cost {
        series
    } else {
        self::series(analysis, false)
    };
    let max = analysis
        .buckets
        .iter()
        .map(|bucket| series.iter().map(|p| value(bucket, *p, cost)).sum::<f64>())
        .fold(f64::MIN_POSITIVE, f64::max);
    let stacks = analysis
        .buckets
        .iter()
        .map(|bucket| Stack {
            parts: series
                .iter()
                .map(|p| (color(*p, dark), (value(bucket, *p, cost) / max) as f32, 1.))
                .filter(|part| part.1 > 0.)
                .collect(),
        })
        .collect::<Vec<_>>();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let slots = stacks.len();
            paint(stacks, slots, 4., 1., 1., bounds, window);
        },
    )
    .w_full()
    .h(px(52. * grow))
}

impl Dashboard {
    pub(super) fn columns_chart(
        &self,
        analysis: &Analysis,
        cost: bool,
        width: f32,
        grow: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        let dark = self.config.dark;
        let hourly = self.period.bucket_seconds() < 86400;
        let series = series(analysis, cost);
        let count = analysis.buckets.len();
        let slots = slots(self.period, count);
        let totals = analysis
            .buckets
            .iter()
            .map(|bucket| series.iter().map(|p| value(bucket, *p, cost)).sum::<f64>())
            .collect::<Vec<_>>();
        let max = totals.iter().copied().fold(0., f64::max);
        let (step, ticks) = charts::nice_scale(max);
        let top = step * ticks as f64;
        let hovered = self
            .hovered
            .filter(|(chart, index)| *chart == "columns" && *index < count)
            .map(|(_, index)| index);
        let spotlight = self
            .spotlight
            .filter(|p| self.group == usage::Group::Tool && series.contains(p));
        let stacks = analysis
            .buckets
            .iter()
            .enumerate()
            .map(|(index, bucket)| Stack {
                parts: series
                    .iter()
                    .map(|p| {
                        let shown = if spotlight.is_some_and(|s| s != *p) {
                            0.14
                        } else if hovered.is_some_and(|h| h != index) {
                            0.3
                        } else {
                            1.
                        };
                        let part = (value(bucket, *p, cost) / top.max(f64::MIN_POSITIVE)) as f32;
                        (color(*p, dark), part, shown)
                    })
                    .filter(|part| part.1 > 0.)
                    .collect(),
            })
            .collect::<Vec<_>>();
        let gap: f32 = if slots > 60 {
            2.
        } else if slots > 20 {
            6.
        } else {
            10.
        };
        let painted = self.plot_bounds.clone();
        let plot = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                painted.set(Some(bounds));
                let seam = if slots > 60 { 1. } else { 2. };
                let gap = gap.min(f32::from(bounds.size.width) / slots as f32 * 0.4);
                paint(stacks, slots, gap, 5., seam, bounds, window);
            },
        )
        .size_full();
        let axis = |value: f64| {
            if self.config.privacy {
                String::new()
            } else if cost {
                charts::short_money(value, step)
            } else {
                charts::short_number(value)
            }
        };
        let shown = |v: f64| {
            if cost {
                self.money(v)
            } else {
                self.number(v as u64)
            }
        };
        // The hovered column in words: each tool in it, and the total.
        let card = hovered.map(|index| {
            let bucket = &analysis.buckets[index];
            let mut rows = series
                .iter()
                .map(|p| (*p, value(bucket, *p, cost)))
                .filter(|(_, v)| *v > 0.)
                .collect::<Vec<_>>();
            rows.sort_by(|a, b| b.1.total_cmp(&a.1));
            let body = div()
                .w(px(214.))
                .px(px(SPACE_S))
                .py(px(10.))
                .rounded(px(10.))
                .bg(rgb(if dark { 0x2a2c31 } else { 0xffffff }))
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., if dark { 0.45 } else { 0.18 }),
                    offset: point(px(0.), px(8.)),
                    blur_radius: px(28.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_size(px(TYPE_CAPTION))
                .line_height(relative(1.3))
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .child(self.bucket_name(bucket.start, true)),
                )
                .children(rows.into_iter().map(|(provider, v)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(SPACE_XS))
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
            let anchored = div().absolute().top_0();
            if (index as f32) < slots as f32 * 0.6 {
                anchored
                    .left(relative((index + 1) as f32 / slots as f32))
                    .ml(px(SPACE_XS))
            } else {
                anchored
                    .right(relative(1. - index as f32 / slots as f32))
                    .mr(px(SPACE_XS))
            }
            .child(body)
        });
        let slot = (width - AXIS).max(1.) / slots as f32;
        let labels = (0..slots)
            .filter(|index| labelled(*index, slots, hourly))
            // A narrow window has room for fewer dates.
            .filter(|index| {
                slot * 7. >= 60. || slots <= 10 || (slots - 1 - index).is_multiple_of(2)
            })
            .map(|index| {
                let text = match analysis.buckets.get(index) {
                    _ if hourly => format!("{index:02}:00"),
                    Some(bucket) => self.bucket_name(bucket.start, false),
                    None => String::new(),
                };
                let label = div().absolute().top_0().whitespace_nowrap();
                if index + 1 == slots && slots > 10 {
                    label.right_0().child(text)
                } else {
                    label
                        .left(relative((index as f32 + 0.5) / slots as f32))
                        .ml(px(-32.))
                        .w(px(64.))
                        .flex()
                        .justify_center()
                        .child(text)
                }
            })
            .collect::<Vec<_>>();
        div()
            .id("columns")
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if !hovered && view.hovered.is_some_and(|h| h.0 == "columns") {
                    view.hovered = None;
                    cx.notify();
                }
            }))
            // The pointer is read on the whole block and mapped onto the plot,
            // so nothing drawn over the plot can swallow it.
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                let Some(bounds) = view.plot_bounds.get() else {
                    return;
                };
                let across = f32::from(event.position.x - bounds.origin.x)
                    / f32::from(bounds.size.width).max(1.);
                let hovered = (count > 0 && bounds.contains(&event.position))
                    .then_some(("columns", (across * slots as f32) as usize))
                    .filter(|(_, index)| *index < count);
                if view.hovered != hovered
                    && (hovered.is_some() || view.hovered.is_some_and(|h| h.0 == "columns"))
                {
                    view.hovered = hovered;
                    cx.notify();
                }
            }))
            .pt(px(SPACE_XS))
            .flex()
            .flex_col()
            .gap(px(SPACE_XS))
            .child(
                div()
                    .h(px(HEIGHT * grow))
                    .flex()
                    .child(
                        tabular(div())
                            .relative()
                            .w(px(AXIS))
                            .flex_shrink_0()
                            .h_full()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(theme.faint))
                            .children((0..=ticks).map(|i| {
                                div()
                                    .absolute()
                                    .left_0()
                                    .top(relative(i as f32 / ticks as f32))
                                    .mt(px(-8.))
                                    .child(axis(top - step * i as f64))
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .relative()
                            .children((0..=ticks).map(|i| {
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(relative(i as f32 / ticks as f32))
                                    .h(px(1.))
                                    .bg(rgb(if i == ticks { theme.line } else { theme.grid }))
                            }))
                            .child(plot)
                            .when(max <= 0., |plot| {
                                plot.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(caption(
                                            if self.loading {
                                                "Loading history"
                                            } else {
                                                "No usage in this range"
                                            },
                                            theme,
                                        )),
                                )
                            })
                            .children(card),
                    ),
            )
            .child(
                tabular(div())
                    .ml(px(AXIS))
                    .relative()
                    .h(px(16.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(theme.faint))
                    .children(labels),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{labelled, slots};
    use token_usage::analytics::Period;

    #[test]
    fn today_keeps_room_for_the_whole_day() {
        assert_eq!(slots(Period::Today, 13), 24);
        assert_eq!(slots(Period::Month, 30), 30);
        assert_eq!(slots(Period::Month, 0), 1);
    }
    #[test]
    fn the_newest_day_always_carries_its_date() {
        for count in [7, 30, 90] {
            assert!(labelled(count - 1, count, false));
        }
        let named = |count| (0..count).filter(|i| labelled(*i, count, false)).count();
        assert_eq!((named(7), named(30), named(90)), (7, 4, 5));
    }
}
