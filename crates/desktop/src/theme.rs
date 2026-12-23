//! OpenATrading 暖灰极简主题（Claude 风）：低饱和中性底 + 单一暖杏强调 + 细描边分层。

use gpui::{px, rgb, App, Hsla};
use gpui_kit::component::{Theme, ThemeMode};

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn alpha(c: Hsla, a: f32) -> Hsla {
    Hsla { a, ..c }
}

/// 暖杏品牌色（浅色主题）
pub const BRAND: u32 = 0xC9_64_42;
/// 暖杏品牌色（深色主题，浅珊瑚）
pub const BRAND_DARK: u32 = 0xE0_8A_6E;

pub fn up_color(dark: bool) -> Hsla {
    if dark {
        color(0xFF_5C_5C)
    } else {
        color(0xBA_2B_24)
    }
}

pub fn down_color(dark: bool) -> Hsla {
    if dark {
        color(0x1D_9E_75)
    } else {
        color(0x16_6C_50)
    }
}

/// 把项目色板写入 gpui-kit 的全局主题。切换明暗之后必须重新调用一次。
pub fn apply_palette(cx: &mut App) {
    Theme::update(cx, |theme| {
        let dark = theme.mode.is_dark();
        let bg = if dark {
            color(0x26_26_24)
        } else {
            color(0xFA_F9_F5)
        };
        let surface = if dark {
            color(0x30_30_2E)
        } else {
            color(0xFF_FF_FF)
        };
        let elevated = if dark {
            color(0x3A_3A_37)
        } else {
            color(0xF7_F6_F2)
        };
        let fg = if dark {
            color(0xE8_E6_E1)
        } else {
            color(0x1F_1E_1D)
        };
        let muted_text = if dark {
            color(0xA5_A2_9A)
        } else {
            color(0x6E_6C_66)
        };
        let secondary_text = if dark {
            color(0xD1_CF_C8)
        } else {
            color(0x4A_48_43)
        };
        let border = if dark {
            alpha(color(0xE6_E4_DF), 0.12)
        } else {
            alpha(color(0x59_56_50), 0.14)
        };
        let hairline = if dark {
            alpha(color(0xE6_E4_DF), 0.07)
        } else {
            alpha(color(0x59_56_50), 0.08)
        };
        let hover = if dark {
            color(0x3A_3A_37)
        } else {
            color(0xEF_ED_E8)
        };
        let brand = if dark {
            color(BRAND_DARK)
        } else {
            color(BRAND)
        };
        let brand_hover = if dark {
            color(0xEA_9B_82)
        } else {
            color(0xB3_55_36)
        };
        let brand_fg = if dark {
            color(0x1F_1E_1D)
        } else {
            color(0xFA_F9_F5)
        };
        let up = up_color(dark);
        let down = down_color(dark);

        theme.background = bg;
        theme.foreground = fg;
        theme.border = border;
        theme.input = border;
        theme.popover = elevated;
        theme.popover_foreground = fg;

        theme.primary = brand;
        theme.primary_hover = brand_hover;
        theme.primary_active = brand_hover;
        theme.primary_foreground = brand_fg;
        theme.ring = brand;
        theme.link = brand;
        theme.link_hover = brand_hover;
        theme.link_active = brand_hover;

        theme.button_primary = brand;
        theme.button_primary_hover = brand_hover;
        theme.button_primary_active = brand_hover;
        theme.button_primary_foreground = brand_fg;

        theme.secondary = elevated;
        theme.secondary_hover = hover;
        theme.secondary_active = hover;
        theme.secondary_foreground = fg;

        theme.muted = hover;
        theme.muted_foreground = muted_text;
        theme.accent = brand;
        theme.accent_foreground = brand_fg;

        theme.sidebar = bg;
        theme.sidebar_foreground = fg;
        theme.sidebar_accent = hover;
        theme.sidebar_accent_foreground = fg;
        theme.sidebar_border = hairline;
        theme.sidebar_primary = brand;
        theme.sidebar_primary_foreground = brand_fg;

        theme.list_even = surface;
        theme.list_hover = hover;
        theme.list_active = hover;
        theme.list_active_border = brand;
        theme.list_head = surface;
        theme.list_highlight_foreground = fg;

        theme.table = surface;
        theme.table_even = surface;
        theme.table_hover = hover;
        theme.table_active = hover;
        theme.table_active_border = brand;
        theme.table_head = surface;
        theme.table_head_foreground = muted_text;
        theme.table_row_border = hairline;

        theme.tab = surface;
        theme.tab_active = brand;
        theme.tab_active_foreground = fg;
        theme.tab_bar = hairline;
        theme.tab_foreground = secondary_text;

        theme.status_bar = bg;
        theme.status_bar_border = hairline;
        theme.title_bar = bg;
        theme.title_bar_border = hairline;

        theme.chart_bullish = up;
        theme.chart_bearish = down;
        theme.chart_grid = hairline;

        theme.danger = if dark {
            color(0xE0_6A_5A)
        } else {
            color(0xC0_39_2B)
        };
        theme.danger_hover = if dark {
            color(0xEA_82_72)
        } else {
            color(0xA8_30_24)
        };
        theme.danger_active = theme.danger_hover;
        theme.danger_foreground = color(0xFF_FF_FF);
        theme.button_danger = theme.danger;
        theme.button_danger_hover = theme.danger_hover;
        theme.button_danger_active = theme.danger_hover;
        theme.button_danger_foreground = color(0xFF_FF_FF);

        theme.success = down;
        theme.warning = if dark {
            color(0xE0_B0_4A)
        } else {
            color(0xB5_7A_1F)
        };
        theme.info = if dark {
            color(0x7F_9C_D8)
        } else {
            color(0x3D_62_A8)
        };

        theme.skeleton = hover;
        theme.selection = alpha(brand, 0.22);
        theme.caret = fg;
        theme.scrollbar = alpha(fg, 0.18);
        theme.scrollbar_thumb = alpha(fg, 0.28);
        theme.scrollbar_thumb_hover = alpha(fg, 0.45);

        theme.radius = px(6.);
        theme.radius_lg = px(8.);
    });
}

pub fn set_theme(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    apply_palette(cx);
    cx.refresh_windows();
}

pub fn is_dark(cx: &App) -> bool {
    Theme::global(cx).is_dark()
}

/// 常用语义色的快照，避免渲染时长期借用 `cx`（否则无法再创建 `cx.listener`）。
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    pub surface: Hsla,
    pub elevated: Hsla,
    pub fg: Hsla,
    pub muted_fg: Hsla,
    pub secondary_fg: Hsla,
    pub border: Hsla,
    pub hairline: Hsla,
    pub hover: Hsla,
    pub primary: Hsla,
    pub primary_fg: Hsla,
    pub primary_hover: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub info: Hsla,
    pub up: Hsla,
    pub down: Hsla,
    pub muted: Hsla,
}

impl Palette {
    pub fn pct(&self, v: Option<f64>) -> Hsla {
        match v {
            Some(x) if x > 0.0 => self.up,
            Some(x) if x < 0.0 => self.down,
            _ => self.fg,
        }
    }
}

pub fn palette(cx: &App) -> Palette {
    use gpui_kit::component::ActiveTheme as _;
    let t = cx.theme();
    Palette {
        bg: t.background,
        surface: t.table,
        elevated: t.popover,
        fg: t.foreground,
        muted_fg: t.muted_foreground,
        secondary_fg: t.secondary_foreground,
        border: t.border,
        hairline: t.sidebar_border,
        hover: t.muted,
        primary: t.primary,
        primary_fg: t.primary_foreground,
        primary_hover: t.primary_hover,
        danger: t.danger,
        success: t.success,
        warning: t.warning,
        info: t.info,
        up: t.chart_bullish,
        down: t.chart_bearish,
        muted: t.muted,
    }
}
