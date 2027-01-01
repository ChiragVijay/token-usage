//! Shared controls. Every control has a fixed height, and controls whose label
//! changes (filters, segments) also have a fixed width, so nothing reflows when
//! a selection changes.
use super::*;
use gpui_component::{
    Sizable,
    button::{Button, ButtonCustomVariant, ButtonVariants},
};

impl Dashboard {
    /// The fill at rest is set on the button itself: a variant's own color is
    /// its border, and only a faint tint of it behind the label.
    fn bordered(&self, button: Button, active: bool, cx: &Context<Self>) -> Button {
        let theme = self.theme();
        button
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(rgb(theme.line).into())
                    .foreground(rgb(theme.ink).into())
                    .hover(rgb(theme.wash).into())
                    .active(rgb(theme.wash).into()),
            )
            .border_1()
            .bg(rgb(if active { theme.wash } else { theme.panel }))
    }
    /// A bordered button. Labels and icons carry their own color so hover never
    /// recolors them.
    pub(super) fn button(
        &self,
        id: impl Into<String>,
        text: impl Into<String>,
        glyph: Option<&'static str>,
        active: bool,
        action: UiAction,
        cx: &Context<Self>,
    ) -> Button {
        let theme = self.theme();
        let text = text.into();
        Button::new(SharedString::from(id.into()))
            .small()
            .h(px(CONTROL_HEIGHT))
            .rounded(px(RADIUS))
            .map(|button| {
                if text.is_empty() {
                    button.w(px(CONTROL_HEIGHT)).px(px(0.))
                } else {
                    button.px_3()
                }
            })
            .map(|button| self.bordered(button, active, cx))
            .when_some(glyph, |button, glyph| {
                button.child(
                    icon(glyph, theme)
                        .size(px(ICON_BODY))
                        .text_color(rgb(theme.ink)),
                )
            })
            .when(!text.is_empty(), |button| {
                button.child(
                    div()
                        .text_size(px(TYPE_CAPTION))
                        .line_height(relative(1.))
                        .text_color(rgb(theme.ink))
                        .when(active, |text| text.font_weight(FontWeight::MEDIUM))
                        .child(text),
                )
            })
            .on_click(
                cx.listener(move |view, _, window, cx| view.perform(action.clone(), window, cx)),
            )
    }
    pub(super) fn icon_button(
        &self,
        id: impl Into<String>,
        glyph: &'static str,
        tooltip: &'static str,
        action: UiAction,
        cx: &Context<Self>,
    ) -> Button {
        self.button(id, "", Some(glyph), false, action, cx)
            .tooltip(tooltip)
    }
    /// A fixed-width dropdown trigger. Pair with `DropdownMenu::dropdown_menu`.
    pub(super) fn select(
        &self,
        id: impl Into<String>,
        text: impl Into<SharedString>,
        width: f32,
        active: bool,
        cx: &Context<Self>,
    ) -> Button {
        let theme = self.theme();
        Button::new(SharedString::from(id.into()))
            .small()
            .h(px(CONTROL_HEIGHT))
            .w(px(width))
            .px_3()
            .rounded(px(RADIUS))
            .map(|button| self.bordered(button, active, cx))
            .child(
                div()
                    .w(px(width - 42.))
                    .truncate()
                    .text_size(px(TYPE_CAPTION))
                    .line_height(relative(1.))
                    .text_color(rgb(if active { theme.ink } else { theme.muted }))
                    .when(active, |text| text.font_weight(FontWeight::MEDIUM))
                    .child(text.into()),
            )
            .child(
                icon("chevron", theme)
                    .size(px(ICON_CAPTION))
                    .text_color(rgb(theme.muted)),
            )
    }
    /// Small muted text action, used for secondary links such as "Reset sort".
    pub(super) fn text_action(
        &self,
        id: impl Into<String>,
        text: &'static str,
        glyph: Option<&'static str>,
        action: UiAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        div()
            .id(SharedString::from(id.into()))
            .h(px(TEXT_ACTION_HEIGHT))
            .px(px(SPACE_XS))
            .rounded(px(RADIUS - 2.))
            .flex()
            .items_center()
            .gap(px(SPACE_2XS))
            .cursor_pointer()
            .text_size(px(TYPE_CAPTION))
            .text_color(rgb(theme.muted))
            .hover(move |style| style.bg(rgb(theme.wash)).text_color(rgb(theme.ink)))
            .when_some(glyph, |row, glyph| {
                row.child(
                    icon(glyph, theme)
                        .size(px(ICON_CAPTION))
                        .text_color(rgb(theme.muted)),
                )
            })
            .child(text)
            .on_click(
                cx.listener(move |view, _, window, cx| view.perform(action.clone(), window, cx)),
            )
    }
    pub(super) fn sort_of(&self, table: Table) -> Sort {
        match table {
            Table::Activity => self.activity_sort,
        }
    }
    /// A clickable column heading. The arrow slot is always reserved, so the
    /// heading never shifts when the sort changes. `leading_mark` reserves the
    /// same dot slot the account and narrow model cells draw, so the label
    /// starts on the value.
    pub(super) fn sort_header(
        &self,
        table: Table,
        column: Column,
        width: Option<f32>,
        numeric: bool,
        leading_mark: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme();
        let arrow = self.sort_of(table).arrow(column);
        let color = if arrow.is_some() {
            theme.ink
        } else {
            theme.muted
        };
        let glyph =
            div()
                .w(px(ICON_CAPTION))
                .flex_shrink_0()
                .when_some(arrow, |slot, descending| {
                    slot.child(
                        icon(if descending { "sort-down" } else { "sort-up" }, theme)
                            .size(px(ICON_CAPTION))
                            .text_color(rgb(theme.ink)),
                    )
                });
        let cell = div()
            .id(SharedString::from(format!("sort-{table:?}-{column:?}")))
            .h_full()
            .flex()
            .items_center()
            .gap(px(3.))
            .cursor_pointer()
            .text_size(px(TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(color))
            .hover(move |style| style.text_color(rgb(theme.ink)))
            .when_some(width, |cell, width| {
                cell.w(px(width))
                    .min_w(px(0.))
                    .flex_shrink_0()
                    .overflow_hidden()
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                view.perform(UiAction::Sort(table, column), window, cx)
            }));
        let text = div().min_w(px(0.)).truncate().child(column.label());
        if numeric {
            cell.justify_end().child(glyph).child(text)
        } else if leading_mark {
            // The row gap already contributes 3px; the rest of MARK_GAP matches the cell.
            cell.child(
                div()
                    .size(px(MARK_SIZE))
                    .mr(px(MARK_GAP - 3.))
                    .flex_shrink_0(),
            )
            .child(text)
            .child(glyph)
        } else {
            cell.child(text).child(glyph)
        }
    }
}
