use super::*;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use token_usage::model::Provider;

/// Every table row has the same height so tables line up across pages.
pub(super) const ROW_HEIGHT: f32 = 40.;
pub(super) const TABLE_HEADER: f32 = 36.;
pub(super) const TABLE_FOOTER: f32 = 44.;
pub(super) const FILTER_GAP: f32 = SPACE_S;
pub(super) const ACTIVITY_TITLE: f32 = 58.;
/// Inset and gap shared by a table header and every row under it.
pub(super) const TABLE_PAD: f32 = SPACE_M;
pub(super) const COLUMN_GAP: f32 = SPACE_S;
/// Panel border on each side. Header and body both sit inside it.
pub(super) const TABLE_BORDER: f32 = 1.;

/// Below this the filters and the export button need a line each.
const FILTER_WRAP: f32 = 490.;

pub(super) fn filters_height(content_width: f32) -> f32 {
    if content_width < FILTER_WRAP {
        CONTROL_HEIGHT * 3. + SPACE_XS * 2.
    } else if content_width < 650. {
        CONTROL_HEIGHT * 2. + SPACE_XS
    } else {
        CONTROL_HEIGHT
    }
}

impl Dashboard {
    // ----- Shared pieces --------------------------------------------------

    /// Centered empty copy. Callers add an action with `.child` when one exists.
    pub(super) fn empty_block(&self, heading: &str, detail: Option<&str>) -> Div {
        let theme = self.theme();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(SPACE_XS))
            .child(title(heading.to_owned(), theme))
            .when_some(detail, |column, detail| {
                column.child(caption(detail.to_owned(), theme))
            })
    }
    pub(super) fn table_cell(
        &self,
        text: &str,
        width: Option<f32>,
        numeric: bool,
        muted: bool,
    ) -> Div {
        let theme = self.theme();
        // Numeric headers pack their label to the column's right edge. The
        // value has to do the same: text_align on a shrink-wrapped text node
        // stays on the left, so the number never sits under the heading.
        // Tabular figures stay on the numbers, not on the names beside them.
        let cell = div()
            .when_some(width, |cell, width| {
                cell.w(px(width))
                    .min_w(px(0.))
                    .flex_shrink_0()
                    .overflow_hidden()
            })
            .flex()
            .items_center()
            .min_w(px(0.))
            .when(numeric, |cell| cell.justify_end())
            .text_size(px(TYPE_BODY))
            .truncate()
            .text_color(rgb(if muted { theme.muted } else { theme.ink }))
            .child(text.to_owned());
        if numeric { tabular(cell) } else { cell }
    }
    pub(super) fn account_cell(&self, provider: Provider, width: f32) -> Div {
        div()
            .w(px(width))
            .min_w(px(0.))
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(MARK_GAP))
            .child(dot(provider, self.config.dark))
            .child(
                self.table_cell(provider.name(), None, false, false)
                    .flex_1()
                    .min_w(px(0.)),
            )
    }
    /// Model name, with the account dot inline when the account column is hidden.
    pub(super) fn model_cell(&self, model: &str, provider: Option<Provider>, width: f32) -> Div {
        div()
            .w(px(width))
            .min_w(px(0.))
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(MARK_GAP))
            .when_some(provider, |cell, provider| {
                cell.child(dot(provider, self.config.dark))
            })
            .child(
                self.table_cell(model, None, false, false)
                    .flex_1()
                    .min_w(px(0.)),
            )
    }
    pub(super) fn table_header(&self) -> Div {
        let theme = self.theme();
        div()
            .w_full()
            .h(px(TABLE_HEADER))
            .flex_shrink_0()
            .px(px(TABLE_PAD))
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .bg(rgb(theme.bg))
            .border_b_1()
            .border_color(rgb(theme.line))
    }
    pub(super) fn table_row(&self, index: usize) -> Div {
        let theme = self.theme();
        div()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(TABLE_PAD))
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .when(index > 0, |row| {
                row.border_t_1().border_color(rgb(theme.grid))
            })
    }
    /// Count on the left, then "Reset sort" when the order was changed.
    pub(super) fn table_footer(
        &self,
        table: Table,
        count: String,
        estimates: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme();
        div()
            .h(px(TABLE_FOOTER))
            .flex_shrink_0()
            .px(px(TABLE_PAD))
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(tabular(caption(count, theme)))
            .when(!self.sort_of(table).is_default(), |row| {
                row.child(self.text_action(
                    format!("reset-sort-{table:?}"),
                    "Reset sort",
                    Some("reset"),
                    UiAction::ResetSort(table),
                    cx,
                ))
            })
            .when(estimates, |row| {
                row.child(caption("~ estimated at API rates", theme))
            })
    }
    pub(super) fn account_select(&self, id: &str, cx: &Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let provider = self.provider;
        let options = std::iter::once(None)
            .chain(self.visible_accounts().iter().map(|s| Some(s.provider)))
            .collect::<Vec<_>>();
        self.select(
            format!("account-filter-{id}"),
            provider.map(Provider::name).unwrap_or("All tools"),
            136.,
            provider.is_some(),
            cx,
        )
        .dropdown_menu(move |mut menu, _, _| {
            for option in &options {
                let option = *option;
                let view = weak.clone();
                menu = menu.item(
                    PopupMenuItem::new(option.map(Provider::name).unwrap_or("All tools"))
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
    pub(super) fn table_filters(
        &self,
        table: Table,
        width: f32,
        extras: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> Div {
        use gpui_component::{Sizable, input::Input};
        let query = match table {
            Table::Activity => &self.activity_query,
        };
        let cost_filter = match table {
            Table::Activity => self.activity_cost,
        };
        let weak = cx.weak_entity();
        let costs = self
            .select(
                format!("cost-filter-{table:?}"),
                cost_filter.label(),
                116.,
                cost_filter != CostFilter::All,
                cx,
            )
            .dropdown_menu(move |mut menu, _, _| {
                for option in CostFilter::ALL {
                    let view = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(option.label())
                            .checked(cost_filter == option)
                            .on_click(move |_, window, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.perform(UiAction::CostFilter(table, option), window, cx)
                                });
                            }),
                    );
                }
                menu
            });
        let active = self.provider.is_some()
            || cost_filter != CostFilter::All
            || !query.read(cx).value().is_empty();
        let clear = {
            use gpui_component::Disableable;
            self.button(
                format!("clear-filters-{table:?}"),
                "Clear",
                None,
                false,
                UiAction::ClearFilters(table),
                cx,
            )
            .w(px(60.))
            .disabled(!active)
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .child(self.account_select(&format!("{table:?}"), cx))
            .child(costs)
            .child(clear);
        let search: gpui::AnyElement = if table == Table::Activity {
            self.activity_search().into_any_element()
        } else {
            Input::new(query)
                .small()
                .h(px(CONTROL_HEIGHT))
                .cleanable(true)
                .prefix(gpui_component::IconName::Search)
                .flex_1()
                .min_w(px(160.))
                .into_any_element()
        };
        let body = div().flex_shrink_0().flex().flex_col().gap(px(SPACE_XS));
        if width >= 650. {
            body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_XS))
                    .child(search)
                    .child(controls)
                    .children(extras),
            )
        } else if width < FILTER_WRAP {
            body.child(div().flex().child(search))
                .child(controls)
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(SPACE_XS))
                        .children(extras),
                )
        } else {
            body.child(div().flex().child(search))
                .child(controls.child(div().flex_1()).children(extras))
        }
    }
    /// Activity search, sized and colored like the filters beside it.
    /// Placeholder and clear stay on the existing input state.
    pub(super) fn activity_search(&self) -> gpui_component::input::Input {
        use gpui_component::{Sizable, input::Input};
        let theme = self.theme();
        Input::new(&self.activity_query)
            .with_size(gpui_component::Size::Medium)
            .py(px(0.))
            .pl(px(SPACE_S))
            .pr(px(SPACE_XS))
            .bg(rgb(theme.panel))
            .text_size(px(TYPE_CAPTION))
            .text_color(rgb(theme.ink))
            .rounded(px(RADIUS))
            .cleanable(true)
            .prefix(
                icon("search", theme)
                    .size(px(ICON_BODY))
                    .text_color(rgb(theme.muted)),
            )
            .flex_1()
            .min_w(px(180.))
    }
}

/// Right-aligned columns. Time stays with the text columns.
pub(super) fn column_align_end(column: Column) -> bool {
    matches!(column, Column::Tokens | Column::Cost)
}
/// A tool always draws a provider dot. Narrow tables fold that dot into Model.
pub(super) fn column_has_mark(column: Column, narrow: bool) -> bool {
    column == Column::Account || (column == Column::Model && narrow)
}
/// Width inside the table padding. Header and rows both spend this on columns.
pub(super) fn table_track(content_width: f32, columns: usize) -> f32 {
    let chrome = TABLE_BORDER * 2. + TABLE_PAD * 2. + COLUMN_GAP * columns.saturating_sub(1) as f32;
    (content_width - chrome).max(0.)
}
/// One width per column. `None` in `specs` shares whatever the fixed columns
/// leave, so the header and the body cannot pick different x positions.
pub(super) fn resolve_columns(
    content_width: f32,
    specs: &[(Column, Option<f32>)],
) -> Vec<(Column, f32)> {
    let track = table_track(content_width, specs.len());
    let fixed: f32 = specs.iter().filter_map(|(_, width)| *width).sum();
    let flexes = specs.iter().filter(|(_, width)| width.is_none()).count();
    let share = if flexes == 0 {
        0.
    } else {
        ((track - fixed) / flexes as f32).max(48.)
    };
    specs
        .iter()
        .map(|(column, width)| (*column, width.unwrap_or(share)))
        .collect()
}
/// Every Activity column, in header and row order.
pub(super) fn activity_column_widths(width: f32) -> Vec<(Column, f32)> {
    let specs = if width < 650. {
        vec![
            (Column::Time, Some(80.)),
            (Column::Model, None),
            (Column::Tokens, Some(64.)),
            (Column::Cost, Some(72.)),
        ]
    } else if width < 900. {
        vec![
            (Column::Time, Some(112.)),
            (Column::Account, Some(100.)),
            (Column::Model, None),
            (Column::Tokens, Some(84.)),
            (Column::Cost, Some(88.)),
        ]
    } else {
        vec![
            (Column::Time, Some(112.)),
            (Column::Account, Some(100.)),
            (Column::Model, Some((width * 0.26).clamp(180., 320.))),
            (Column::Project, None),
            (Column::Tokens, Some(84.)),
            (Column::Cost, Some(88.)),
        ]
    };
    resolve_columns(width, &specs)
}
pub(super) fn plan_name(plan: &str) -> String {
    plan.split(['_', '-'])
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| format!("{}{}", first.to_uppercase(), chars.as_str()))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}
pub(super) fn activity_chrome(width: f32, height: f32) -> f32 {
    let padding = layout::page_padding(width, height);
    usage::HEADER_HEIGHT
        + padding * 2.
        + ACTIVITY_TITLE
        + FILTER_GAP
        + filters_height(layout::content_width(width, height))
        + FILTER_GAP
        + TABLE_HEADER
        + TABLE_FOOTER
        + TABLE_BORDER * 2.
}
pub(super) fn activity_detail_height(width: f32, height: f32) -> f32 {
    // Leave room for at least three rows beneath the detail panel.
    (height - activity_chrome(width, height) - FILTER_GAP - ROW_HEIGHT * 3.)
        .clamp(80., if width < 720. { 240. } else { 190. })
}
/// How many activity rows fit under the filters, table header, and pager.
pub(super) fn rows_that_fit(width: f32, height: f32, detail_open: bool) -> usize {
    let mut chrome = activity_chrome(width, height);
    if detail_open {
        chrome += FILTER_GAP + activity_detail_height(width, height);
    }
    ((height - chrome) / ROW_HEIGHT).floor().max(1.) as usize
}
pub(super) fn activity_pages(current: usize, total: usize) -> Vec<Option<usize>> {
    if total <= 7 {
        return (0..total).map(Some).collect();
    }
    let mut pages = vec![Some(0)];
    let from = current.saturating_sub(2).max(1);
    let to = (current + 2).min(total - 2);
    if from > 1 {
        pages.push(None);
    }
    for page in from..=to {
        pages.push(Some(page));
    }
    if to + 1 < total - 1 {
        pages.push(None);
    }
    pages.push(Some(total - 1));
    pages
}
/// "$2,116.12".
pub(super) fn dollars(value: f64) -> String {
    let cents = (value.abs() * 100.).round() as usize;
    format!(
        "{}${}.{:02}",
        if value < 0. && cents > 0 { "-" } else { "" },
        grouped(cents / 100),
        cents % 100
    )
}
pub(super) fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::{activity_column_widths, column_align_end, dollars, table_track};
    use crate::ui::table::Column;

    #[test]
    fn dollars_group_thousands_and_round_to_cents() {
        assert_eq!(dollars(0.), "$0.00");
        assert_eq!(dollars(43.476), "$43.48");
        assert_eq!(dollars(2116.119), "$2,116.12");
        assert_eq!(dollars(999.996), "$1,000.00");
    }

    #[test]
    fn header_and_rows_share_one_column_width() {
        for width in [420., 649., 650., 899., 900., 1000., 1400., 1920.] {
            {
                let columns = activity_column_widths(width);
                assert!(columns.len() >= 3, "{width}");
                let mut names: Vec<_> = columns.iter().map(|(column, _)| *column).collect();
                let count = names.len();
                names.sort_by_key(|column| format!("{column:?}"));
                names.dedup();
                assert_eq!(names.len(), count, "duplicate column at {width}");
                let sum: f32 = columns.iter().map(|(_, column_width)| *column_width).sum();
                let track = table_track(width, columns.len());
                assert!(
                    sum + 0.01 >= track,
                    "widths {sum} fell short of track {track} at {width}: {columns:?}"
                );
                assert!(
                    columns.iter().all(|(_, column_width)| *column_width >= 48.),
                    "{width}: {columns:?}"
                );
            }
        }
        let wide = activity_column_widths(1200.);
        let model = wide
            .iter()
            .find(|(column, _)| *column == Column::Model)
            .unwrap()
            .1;
        assert!((model - (1200_f32 * 0.26).clamp(180., 320.)).abs() < 0.01);
        let project = wide
            .iter()
            .find(|(column, _)| *column == Column::Project)
            .unwrap()
            .1;
        assert!(project >= 48.);
        assert_eq!(activity_column_widths(500.)[0].0, Column::Time);
        assert!(
            !activity_column_widths(500.)
                .iter()
                .any(|(column, _)| *column == Column::Project)
        );
        assert!(column_align_end(Column::Cost));
        assert!(!column_align_end(Column::Time));
        assert!(!column_align_end(Column::Model));
    }
}
