use gpui::{Div, FontWeight, SharedString, Svg, div, prelude::*, px, relative, rgb};
use token_usage::model::Provider;

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub panel: u32,
    pub ink: u32,
    pub muted: u32,
    /// Axis ticks and other tertiary text.
    pub faint: u32,
    pub line: u32,
    /// Chart gridlines; quieter than `line`.
    pub grid: u32,
    pub wash: u32,
    /// Background of a segmented control; `chip` is its selected segment.
    pub well: u32,
    pub chip: u32,
    /// Behind a band that is open.
    pub open: u32,
    /// Empty part of a bar.
    pub track: u32,
    /// A switch that is off, and the mark of a tool that was not found.
    pub off: u32,
    pub focus: u32,
    pub warn: u32,
    pub danger: u32,
    pub good: u32,
}
impl Theme {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: 0x18191c,
                panel: 0x212327,
                ink: 0xf1f1f3,
                muted: 0xb0b3bb,
                faint: 0x9a9ea7,
                line: 0x303237,
                grid: 0x26282c,
                wash: 0x24262a,
                well: 0x26282d,
                chip: 0x42454c,
                open: 0x212327,
                track: 0x2f3136,
                off: 0x4a4d54,
                focus: 0x4b82f0,
                warn: 0xe0a940,
                danger: 0xffa48c,
                good: 0x4cc38a,
            }
        } else {
            Self {
                bg: 0xffffff,
                panel: 0xffffff,
                ink: 0x17181b,
                muted: 0x585b63,
                faint: 0x6a6d76,
                line: 0xe4e4e7,
                grid: 0xf0f0f2,
                wash: 0xf4f4f6,
                well: 0xf1f1f3,
                chip: 0xffffff,
                open: 0xf7f7f9,
                track: 0xe9e9ec,
                off: 0xcfd0d5,
                focus: 0x2f6be4,
                warn: 0xb97a00,
                danger: 0xa92a10,
                good: 0x0f8a5f,
            }
        }
    }
}
/// One type scale. Each step is about 1.15 to 1.25 times the last, then two
/// figure sizes for the summary band. A component uses a step and does not
/// invent a size between them.
pub const TYPE_CAPTION: f32 = 13.;
pub const TYPE_BODY: f32 = 15.;
pub const TYPE_TITLE: f32 = 17.;
/// Space on a 4px grid. A parent sets the gap; a child does not carry a margin
/// of its own. Related items use a smaller step than the groups around them.
pub const SPACE_2XS: f32 = 4.;
pub const SPACE_XS: f32 = 8.;
pub const SPACE_S: f32 = 12.;
pub const SPACE_M: f32 = 16.;
pub const SPACE_L: f32 = 24.;
pub const SPACE_XL: f32 = 32.;
/// Icon beside caption-sized chrome. Controls and body rows use the title step
/// so a 16px glyph stays clear next to 14px text, and the icon does not shrink.
pub const ICON_CAPTION: f32 = TYPE_CAPTION;
pub const ICON_BODY: f32 = TYPE_TITLE;
/// Secondary text button. The Accounts heading row is this tall, so the
/// control matches it instead of spilling out of the reserved band.
pub const TEXT_ACTION_HEIGHT: f32 = 20.;
/// Spacing, radius and control sizes shared by every page.
pub const RADIUS: f32 = 9.;
pub const PANEL_RADIUS: f32 = 12.;
pub const CONTROL_HEIGHT: f32 = SPACE_XL;
/// Provider dot, and the gap before the name beside it. Column headers that
/// sit over a dotted cell reserve the same space.
pub const MARK_SIZE: f32 = 7.;
pub const MARK_GAP: f32 = 6.;

/// One hue per tool, for its band, its chart columns and its logo. The set was
/// checked for color blindness: neighbors in a stacked column stay apart.
pub fn color(provider: Provider, dark: bool) -> u32 {
    match (provider, dark) {
        (Provider::Codex, false) => 0x4a8ff7,
        (Provider::Claude, false) => 0xe8743b,
        (Provider::Cursor, false) => 0x6d3fd0,
        (Provider::Kiro, false) => 0xe0559a,
        (Provider::Antigravity, false) => 0x12a37a,
        (Provider::OpenCode, false) => 0xb88200,
        (Provider::Codex, true) => 0x659aff,
        (Provider::Claude, true) => 0xec7a42,
        (Provider::Cursor, true) => 0x8a57e0,
        (Provider::Kiro, true) => 0xe0609f,
        (Provider::Antigravity, true) => 0x22ac84,
        (Provider::OpenCode, true) => 0xc99412,
    }
}
pub fn tint(provider: Provider, dark: bool) -> u32 {
    mix(color(provider, dark), Theme::new(dark).bg, 0.16)
}

/// A tool's band: the empty track, the fill, and the firm edge that says where
/// the fill ends.
#[derive(Clone, Copy)]
pub struct Band {
    pub track: u32,
    pub fill: u32,
    pub edge: u32,
}
pub fn band(provider: Provider, dark: bool) -> Band {
    let hue = color(provider, dark);
    let bg = Theme::new(dark).bg;
    // A pale mustard reads as brown on white, so its fill starts from a clear yellow.
    let paint = if provider == Provider::OpenCode && !dark {
        0xe6ab00
    } else {
        hue
    };
    let fill = mix(paint, bg, if dark { 0.5 } else { 0.46 });
    Band {
        track: mix(hue, bg, if dark { 0.15 } else { 0.1 }),
        fill,
        edge: firm(hue, fill, 3., dark),
    }
}

/// `share` of `a` over `b`.
pub fn mix(a: u32, b: u32, share: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |out, shift| {
        let (x, y) = ((a >> shift & 0xff) as f32, (b >> shift & 0xff) as f32);
        out | ((x * share + y * (1. - share)).round() as u32) << shift
    })
}
/// WCAG contrast between two colors, 1 to 21.
pub fn contrast(a: u32, b: u32) -> f32 {
    let luminance = |color: u32| {
        let part = |shift: u32| {
            let value = (color >> shift & 0xff) as f32 / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// The same hue moved away from `on` until it stands out by `want`.
fn firm(hue: u32, on: u32, want: f32, dark: bool) -> u32 {
    let end = if dark { 0xffffff } else { 0x000000 };
    let mut share = 1.;
    while share > 0.3 && contrast(mix(hue, end, share), on) < want {
        share -= 0.04;
    }
    mix(hue, end, share)
}

/// Figtree, under the SIL Open Font License (docs/licenses/Figtree-OFL.txt).
/// It ships with the app so the window looks the same on every system.
pub const FONT: &str = "Figtree";
pub fn fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    [
        &include_bytes!("../../assets/fonts/Figtree-Regular.ttf")[..],
        &include_bytes!("../../assets/fonts/Figtree-Medium.ttf")[..],
        &include_bytes!("../../assets/fonts/Figtree-SemiBold.ttf")[..],
    ]
    .into_iter()
    .map(std::borrow::Cow::Borrowed)
    .collect()
}
pub fn body_font() -> &'static str {
    FONT
}
pub fn mono_font() -> &'static str {
    if cfg!(target_os = "windows") {
        "Cascadia Mono"
    } else {
        "Menlo"
    }
}
/// Linux keeps the system title bar, so it reads neither color.
#[cfg_attr(target_os = "linux", allow(dead_code))]
#[derive(Clone, Copy)]
pub struct TitleBarColors {
    pub background: u32,
    pub text: u32,
}
/// Native title bar colors for the app theme. Light mode stays light.
pub fn title_bar_colors(dark: bool) -> TitleBarColors {
    let theme = Theme::new(dark);
    TitleBarColors {
        background: theme.bg,
        text: theme.ink,
    }
}
pub fn sync_components(dark: bool, window: &mut gpui::Window, cx: &mut gpui::App) {
    gpui_component::Theme::change(
        if dark {
            gpui_component::ThemeMode::Dark
        } else {
            gpui_component::ThemeMode::Light
        },
        Some(window),
        cx,
    );
    let theme = gpui_component::Theme::global_mut(cx);
    theme.font_family = body_font().into();
    theme.font_size = px(TYPE_BODY);
    theme.mono_font_family = mono_font().into();
    theme.radius = px(RADIUS);
    theme.radius_lg = px(PANEL_RADIUS);
    theme.shadow = false;
    // Search fields use the component input chrome. Match the app border and focus.
    let app = Theme::new(dark);
    theme.colors.input = rgb(app.line).into();
    theme.colors.ring = rgb(app.focus).into();
    super::window::apply_theme(window, dark);
}
/// Tabular figures keep columns of numbers aligned without a monospace font.
pub fn tabular<E: Styled>(mut element: E) -> E {
    element
        .text_style()
        .get_or_insert_with(Default::default)
        .font_features = Some(gpui::FontFeatures(std::sync::Arc::new(vec![(
        "tnum".into(),
        1,
    )])));
    element
}
pub fn label(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_size(px(TYPE_CAPTION))
        .line_height(relative(1.25))
        .text_color(rgb(theme.muted))
        .child(text.into())
}
pub fn caption(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_size(px(TYPE_CAPTION))
        .line_height(relative(1.25))
        .text_color(rgb(theme.faint))
        .child(text.into())
}
pub fn title(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .text_size(px(TYPE_TITLE))
        .line_height(relative(1.25))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.ink))
        .child(text.into())
}
pub fn panel(theme: Theme) -> Div {
    div()
        .bg(rgb(theme.panel))
        .border_1()
        .border_color(rgb(theme.line))
        .rounded(px(PANEL_RADIUS))
        .p(px(SPACE_M))
}
pub fn dot(provider: Provider, dark: bool) -> Div {
    div()
        .size(px(7.))
        .rounded_full()
        .bg(rgb(color(provider, dark)))
        .flex_shrink_0()
}
pub fn icon(name: &'static str, theme: Theme) -> Svg {
    gpui::svg()
        .path(name)
        .size(px(ICON_BODY))
        .flex_shrink_0()
        .text_color(rgb(theme.muted))
}
pub fn provider_mark(provider: Provider, dark: bool) -> Div {
    div()
        .size(px(SPACE_XL))
        .flex_shrink_0()
        .rounded(px(RADIUS))
        .bg(rgb(tint(provider, dark)))
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::svg()
                .path(provider.key())
                .size(px(22.))
                .text_color(rgb(color(provider, dark))),
        )
}

pub struct Assets;
impl gpui::AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        let provider_logo: Option<&'static [u8]> = match path {
            "brand" => Some(include_bytes!("../../assets/BrandGauge.svg")),
            "brand-needle" => Some(include_bytes!("../../assets/BrandNeedle.svg")),
            "codex" => Some(include_bytes!("../../assets/providers/codex.svg")),
            "claude" => Some(include_bytes!("../../assets/providers/claude.svg")),
            "cursor" => Some(include_bytes!("../../assets/providers/cursor.svg")),
            "kiro" => Some(include_bytes!("../../assets/providers/kiro.svg")),
            "antigravity" => Some(include_bytes!("../../assets/providers/antigravity.svg")),
            "opencode" => Some(include_bytes!("../../assets/providers/opencode.svg")),
            _ => None,
        };
        if let Some(logo) = provider_logo {
            return Ok(Some(std::borrow::Cow::Borrowed(logo)));
        }
        let shape = match path {
            "overview" => {
                "<rect x='3' y='3' width='7' height='7' rx='1.5'/><rect x='14' y='3' width='7' height='7' rx='1.5'/><rect x='3' y='14' width='7' height='7' rx='1.5'/><rect x='14' y='14' width='7' height='7' rx='1.5'/>"
            }
            "activity" => "<path d='M4 6h16M4 12h16M4 18h10'/>",
            "models" => "<path d='m12 3 9 5-9 5-9-5zM3 12l9 5 9-5M3 16l9 5 9-5'/>",
            "limits" => "<circle cx='12' cy='12' r='9'/><path d='M12 7v5l4 2'/>",
            "cost" => {
                "<path d='M12 2v20M17 6.5c-1-1.5-2.8-2.3-5-2.3-2.8 0-4.7 1.4-4.7 3.4 0 4.9 10.2 2.6 10.2 7.8 0 2.1-2.1 3.6-5.2 3.6-2.4 0-4.4-1-5.3-2.6'/>"
            }
            "tokens" => "<path d='M4 7h16M4 12h16M4 17h10'/>",
            "privacy" => {
                "<path d='M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z'/><circle cx='12' cy='12' r='3'/><path d='M4 20 20 4'/>"
            }
            "network" => {
                "<circle cx='12' cy='12' r='9'/><path d='M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18'/>"
            }
            "tray" => {
                "<rect x='3' y='4' width='18' height='12' rx='2'/><path d='M8 20h8M12 16v4'/>"
            }
            "update" => "<path d='M12 3v12m-5-5 5 5 5-5M5 21h14'/>",
            "connections" => "<path d='M8 3v5m8-5v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4'/>",
            "settings" => {
                "<path d='M4 7h16M4 17h16'/><circle cx='9' cy='7' r='3' fill='white'/><circle cx='15' cy='17' r='3' fill='white'/>"
            }
            "refresh" => "<path d='M20 8a8 8 0 1 0 0 8M20 3v5h-5'/>",
            "export" => "<path d='M12 3v12m-4-4 4 4 4-4M4 15v5h16v-5'/>",
            "theme" => "<path d='M20 15A9 9 0 0 1 9 4a9 9 0 1 0 11 11z'/>",
            "theme-light" => {
                "<circle cx='12' cy='12' r='4'/><path d='M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4'/>"
            }
            "arrow" => "<path d='m9 5 7 7-7 7'/>",
            "insights" => "<path d='M4 20V10M10 20V4M16 20v-7M22 20H2'/>",
            "sort-down" => "<path d='M12 5v14m-5-5 5 5 5-5'/>",
            "sort-up" => "<path d='M12 19V5m-5 5 5-5 5 5'/>",
            "chevron" => "<path d='m6 9 6 6 6-6'/>",
            "chevron-up" => "<path d='m6 15 6-6 6 6'/>",
            "back" => "<path d='m15 6-6 6 6 6'/>",
            "alert" => "<path d='M12 4 2.8 20h18.4zM12 10v4.5M12 17.4v.1'/>",
            "search" => "<circle cx='11' cy='11' r='6.5'/><path d='m16.2 16.2 4 4'/>",
            "close" => "<path d='M6 6l12 12M18 6 6 18'/>",
            "reset" => "<path d='M4 12a8 8 0 1 0 2.3-5.6M4 4v5h5'/>",
            _ => return Ok(None),
        };
        Ok(Some(std::borrow::Cow::Owned(format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='white' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'>{shape}</svg>").into_bytes())))
    }
    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_steps_climb_without_a_jump() {
        let steps = [TYPE_CAPTION, TYPE_BODY, TYPE_TITLE];
        for pair in steps.windows(2) {
            let ratio = pair[1] / pair[0];
            assert!(
                (1.1..=1.35).contains(&ratio),
                "{:?} ratio {ratio}",
                (pair[0], pair[1])
            );
        }
    }

    #[test]
    fn space_steps_share_a_four_pixel_grid() {
        let steps = [SPACE_2XS, SPACE_XS, SPACE_S, SPACE_M, SPACE_L, SPACE_XL];
        for pair in steps.windows(2) {
            assert!(pair[1] > pair[0]);
            assert_eq!(pair[0] % 4., 0.);
            assert_eq!(pair[1] % 4., 0.);
        }
        assert_eq!(CONTROL_HEIGHT, SPACE_XL);
    }

    #[test]
    fn bands_stay_readable_in_both_themes() {
        for dark in [false, true] {
            let theme = Theme::new(dark);
            for provider in Provider::ALL {
                let band = band(provider, dark);
                // Words sit on the fill and on the track.
                assert!(contrast(theme.ink, band.fill) >= 4.5, "{provider:?} {dark}");
                assert!(
                    contrast(theme.danger, band.track) >= 4.5,
                    "{provider:?} {dark}"
                );
                assert!(
                    contrast(theme.muted, band.track) >= 4.5,
                    "{provider:?} {dark}"
                );
                // The edge shows where the fill ends without relying on its hue.
                assert!(contrast(band.edge, band.fill) >= 2.9, "{provider:?} {dark}");
            }
            for text in [theme.ink, theme.muted, theme.faint, theme.danger] {
                assert!(contrast(text, theme.bg) >= 4.5, "{text:06x} {dark}");
                assert!(contrast(text, theme.wash) >= 4.5, "{text:06x} {dark}");
            }
        }
    }

    fn luma(rgb: u32) -> u32 {
        let red = (rgb >> 16) & 0xff;
        let green = (rgb >> 8) & 0xff;
        let blue = rgb & 0xff;
        red * 3 + green * 6 + blue
    }

    #[test]
    fn title_bar_follows_the_app_theme() {
        let dark = title_bar_colors(true);
        let light = title_bar_colors(false);
        assert!(luma(dark.background) < luma(dark.text));
        assert!(luma(light.text) < luma(light.background));
        // Weighted luma tops out at 2550. Dark stays dark and light stays light.
        assert!(luma(dark.background) < 500);
        assert!(luma(dark.text) > 2000);
        assert!(luma(light.background) > 2000);
        assert!(luma(light.text) < 500);
        assert_ne!(dark.background, light.background);
    }
}
