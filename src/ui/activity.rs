use super::views::*;
use super::*;
use chrono::Local;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use token_usage::model::UsageRecord;

impl Dashboard {
    // ----- Activity -------------------------------------------------------

    pub(super) fn activity(&self, width: f32, viewport_height: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let content_width = layout::content_width(width, viewport_height);
        let result = self.derived.activity.value();
        let total = result.as_ref().map_or(0, |r| r.total);
        let matched = result.as_ref().map_or(0, |r| r.indices.len());
        let detail = self.detail.as_ref().and_then(|id| {
            result
                .as_ref()
                .and_then(|r| r.records().find(|record| record.id == *id))
        });
        let fitted = rows_that_fit(width, viewport_height, detail.is_some());
        let page_size = self.activity_rows.unwrap_or(fitted).max(1);
        let page_count = matched.div_ceil(page_size);
        let page = self.activity_page.min(page_count.saturating_sub(1));
        let start = page * page_size;
        let visible = result
            .as_ref()
            .map(|r| r.records().skip(start).take(page_size).collect::<Vec<_>>())
            .unwrap_or_default();
        let estimates = visible
            .iter()
            .any(|record| matches!(analytics::record_cost(record), Some((_, true))));
        let columns = activity_column_widths(content_width);
        let narrow = content_width < 650.;
        // How many there are is a figure too.
        let hidden = self.config.privacy;
        let count = if hidden {
            format!("{} events", analytics::hidden_value())
        } else if matched == 0 {
            if total == 0 {
                "0 events".to_string()
            } else {
                format!("0 of {} events", grouped(total))
            }
        } else {
            format!(
                "{}-{} of {}",
                start + 1,
                (start + page_size).min(matched),
                grouped(matched)
            )
        };
        let records_empty = matched == 0;
        let extras = vec![
            self.activity_row_options(cx).into_any_element(),
            self.icon_button(
                "activity-export",
                "export",
                "Export CSV",
                UiAction::Export,
                cx,
            )
            .into_any_element(),
        ];
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(FILTER_GAP))
            .child(self.activity_title(content_width, cx))
            .child(self.table_filters(Table::Activity, content_width, extras, cx))
            .when_some(detail, |body, record| {
                body.child(
                    div()
                        .id("activity-detail")
                        .h(px(activity_detail_height(width, viewport_height)))
                        .flex_shrink_0()
                        .overflow_y_scroll()
                        .child(self.usage_detail(record, content_width, cx)),
                )
            })
            .child(
                panel(theme)
                    .p(px(0.))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        self.table_header()
                            .children(columns.iter().map(|(column, width)| {
                                self.sort_header(
                                    Table::Activity,
                                    *column,
                                    Some(*width),
                                    column_align_end(*column),
                                    column_has_mark(*column, narrow),
                                    cx,
                                )
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "activity-rows-{page}-{page_size}"
                            )))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(records_empty, |rows| {
                                rows.child(
                                    div()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .p(px(SPACE_L))
                                        .child(self.empty_block(
                                            if total == 0 {
                                                "No usage events in this period"
                                            } else {
                                                "No events match these filters"
                                            },
                                            None,
                                        )),
                                )
                            })
                            .children(visible.iter().enumerate().map(|(index, record)| {
                                let id = record.id.clone();
                                let selected = self.detail.as_deref() == Some(id.as_str());
                                self.table_row(index)
                                    .id(SharedString::from(format!("record-{id}")))
                                    .cursor_pointer()
                                    .when(selected, |row| row.bg(rgb(theme.wash)))
                                    .hover(move |style| style.bg(rgb(theme.wash)))
                                    .children(columns.iter().map(|(column, width)| {
                                        self.activity_cell(record, *column, *width, narrow)
                                    }))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.perform(UiAction::Detail(id.clone()), window, cx)
                                    }))
                            })),
                    )
                    .child(
                        self.table_footer(Table::Activity, count, estimates, cx)
                            .child(div().flex_1())
                            .when(page_count > 1, |row| {
                                row.child(self.activity_pager(
                                    page,
                                    page_count,
                                    narrow || hidden,
                                    cx,
                                ))
                            }),
                    ),
            )
    }
    /// "Activity", what it adds up to, and the range it covers.
    fn activity_title(&self, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let sum = self.derived.activity.value().map(|result| {
            let count = result.indices.len();
            format!(
                "{} {} {}, {}",
                self.count(count),
                if count == 1 { "request" } else { "requests" },
                match self.period {
                    Period::Today => "today".to_string(),
                    period => format!("in the {}", usage::range_words(period)),
                },
                self.money(result.cost)
            )
        });
        div()
            .h(px(ACTIVITY_TITLE))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(SPACE_M))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(28.))
                            .line_height(relative(1.2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Activity"),
                    )
                    .child(
                        tabular(usage::small(
                            sum.unwrap_or_else(|| "Loading history".into()),
                            theme,
                        ))
                        .truncate(),
                    ),
            )
            .child(self.range_control(width < 900., cx))
    }
    pub(super) fn activity_cell(
        &self,
        record: &UsageRecord,
        column: Column,
        width: f32,
        narrow: bool,
    ) -> AnyElement {
        let time = |format: &str| {
            record
                .timestamp
                .with_timezone(&Local)
                .format(format)
                .to_string()
        };
        match column {
            Column::Account => self.account_cell(record.provider, width).into_any_element(),
            Column::Model => self
                .model_cell(&record.model, narrow.then_some(record.provider), width)
                .into_any_element(),
            Column::Time => self
                .table_cell(
                    &time(if narrow {
                        "%-m/%-d %H:%M"
                    } else {
                        "%b %-d, %H:%M"
                    }),
                    Some(width),
                    false,
                    true,
                )
                .into_any_element(),
            Column::Project => {
                let project = if self.config.privacy {
                    "Hidden"
                } else if record.project.is_empty() {
                    analytics::empty_value()
                } else {
                    &record.project
                };
                self.table_cell(project, Some(width), false, true)
                    .into_any_element()
            }
            Column::Tokens => self
                .table_cell(
                    &self.number(record.tokens.total()),
                    Some(width),
                    true,
                    false,
                )
                .into_any_element(),
            _ => {
                let text = match analytics::record_cost(record) {
                    Some((cost, true)) if !self.config.privacy => format!("~{}", self.money(cost)),
                    Some((cost, _)) => self.money(cost),
                    None => analytics::empty_value().into(),
                };
                self.table_cell(&text, Some(width), true, false)
                    .into_any_element()
            }
        }
    }
    pub(super) fn activity_row_options(&self, cx: &Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let selected = self.activity_rows;
        self.select(
            "activity-row-count",
            selected
                .map(|n| format!("{n} rows"))
                .unwrap_or_else(|| "Fit rows".into()),
            100.,
            false,
            cx,
        )
        .dropdown_menu(move |mut menu, _, _| {
            for (limit, name) in [
                (None, "Fit window"),
                (Some(25), "25 rows"),
                (Some(50), "50 rows"),
                (Some(100), "100 rows"),
            ] {
                let view = weak.clone();
                menu = menu.item(
                    PopupMenuItem::new(name)
                        .checked(selected == limit)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.perform(UiAction::ActivityRows(limit), window, cx)
                            });
                        }),
                );
            }
            menu
        })
    }
    pub(super) fn activity_pager(
        &self,
        page: usize,
        page_count: usize,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme();
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_2XS))
            .child(self.page_step(
                "activity-prev",
                "Prev",
                page > 0,
                false,
                page.saturating_sub(1),
                cx,
            ))
            .children(
                (if narrow {
                    Vec::new()
                } else {
                    activity_pages(page, page_count)
                })
                .into_iter()
                .enumerate()
                .map(|(index, item)| match item {
                    Some(number) => self.page_step(
                        format!("activity-page-{number}"),
                        (number + 1).to_string(),
                        true,
                        number == page,
                        number,
                        cx,
                    ),
                    None => div()
                        .id(SharedString::from(format!("activity-gap-{index}")))
                        .w(px(TEXT_ACTION_HEIGHT))
                        .text_center()
                        .text_size(px(TYPE_CAPTION))
                        .text_color(rgb(theme.faint))
                        .child("..."),
                }),
            )
            .child(self.page_step(
                "activity-next",
                "Next",
                page + 1 < page_count,
                false,
                page + 1,
                cx,
            ))
    }
    pub(super) fn page_step(
        &self,
        id: impl Into<String>,
        text: impl Into<String>,
        enabled: bool,
        current: bool,
        page: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        let text = text.into();
        let wide = text.len() > 3;
        tabular(div())
            .id(SharedString::from(id.into()))
            .h(px(CONTROL_HEIGHT))
            .w(px(if wide { 48. } else { CONTROL_HEIGHT }))
            .rounded(px(RADIUS))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(TYPE_CAPTION))
            .text_color(rgb(if current || enabled {
                theme.ink
            } else {
                theme.faint
            }))
            .when(current, |chip| {
                chip.bg(rgb(theme.wash)).font_weight(FontWeight::MEDIUM)
            })
            .when(enabled && !current, |chip| {
                chip.cursor_pointer()
                    .hover(move |style| style.bg(rgb(theme.wash)))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.perform(UiAction::ActivityPage(page), window, cx)
                    }))
            })
            .child(text)
    }
    pub(super) fn usage_detail(&self, record: &UsageRecord, width: f32, cx: &Context<Self>) -> Div {
        let theme = self.theme();
        let dense = width < 650.;
        let (amount, note) = self.event_cost(record);
        let value = |name: &str, value: String| {
            div()
                .flex_1()
                .min_w_0()
                .child(caption(name.to_owned(), theme))
                .child(
                    tabular(div())
                        .text_size(px(TYPE_TITLE))
                        .line_height(relative(1.15))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(value),
                )
        };
        let figures = [
            ("Input", self.number(record.tokens.input)),
            ("Output", self.number(record.tokens.output)),
            ("Cache read", self.number(record.tokens.cache_read)),
            ("Cache write", self.number(record.tokens.cache_write)),
            ("Cost", amount),
        ];
        panel(theme)
            .flex()
            .flex_col()
            .gap(px(SPACE_M))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(provider_mark(record.provider, self.config.dark).size(px(28.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(title(record.model.clone(), theme).truncate())
                            .child(
                                caption(
                                    [
                                        record.provider.name().to_string(),
                                        record
                                            .timestamp
                                            .with_timezone(&Local)
                                            .format("%b %-d, %H:%M:%S")
                                            .to_string(),
                                        note,
                                    ]
                                    .join(analytics::separator()),
                                    theme,
                                )
                                .truncate(),
                            ),
                    )
                    .child(self.icon_button(
                        "detail-close",
                        "close",
                        "Close",
                        UiAction::CloseDetail,
                        cx,
                    )),
            )
            .child(
                div().flex().flex_col().gap(px(SPACE_S)).children(
                    figures
                        .chunks(if dense { 3 } else { 5 })
                        .map(|row| {
                            div().flex().gap(px(SPACE_M)).children(
                                row.iter().map(|(name, figure)| value(name, figure.clone())),
                            )
                        })
                        .collect::<Vec<_>>(),
                ),
            )
            .when(!self.config.privacy, |detail| {
                detail.child(
                    div()
                        .pt(px(SPACE_S))
                        .border_t_1()
                        .border_color(rgb(theme.grid))
                        .flex()
                        .flex_col()
                        .gap(px(SPACE_2XS))
                        .child(label(
                            if record.project.is_empty() {
                                "Project not reported".to_string()
                            } else {
                                record.project.clone()
                            },
                            theme,
                        ))
                        .child(caption(record.source.clone(), theme).truncate()),
                )
            })
    }
}
