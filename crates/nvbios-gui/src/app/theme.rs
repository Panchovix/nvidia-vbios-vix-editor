//! Light and dark visual themes, platform theme detection, and consistent widget styles.

use iced::widget::{button, container, scrollable, text_input};
use iced::{font, Background, Border, Color, Font, Shadow, Theme};

use crate::arguments::{resolve_theme_with, ThemeMode};

/// Probes the Windows `AppsUseLightTheme` registry value without external network or COM deps.
#[cfg(windows)]
pub fn detect_windows_dark_mode() -> bool {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    const SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0";
    const VALUE: &str = "AppsUseLightTheme\0";

    let subkey: Vec<u16> = SUBKEY.encode_utf16().collect();
    let value_name: Vec<u16> = VALUE.encode_utf16().collect();
    let mut data: u32 = 1;
    let mut data_size: u32 = std::mem::size_of::<u32>() as u32;

    // SAFETY: valid NUL-terminated UTF-16 buffers and properly sized output DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast::<c_void>(),
            &mut data_size,
        )
    };
    status == ERROR_SUCCESS && data == 0
}

#[cfg(not(windows))]
pub fn detect_windows_dark_mode() -> bool {
    false
}

/// Lightweight desktop dark hint on Unix from `GTK_THEME` (zero extra crates, zero D-Bus/portal).
fn unix_env_prefers_dark() -> bool {
    std::env::var("GTK_THEME")
        .ok()
        .is_some_and(|t| t.to_ascii_lowercase().contains("dark"))
}

/// Returns `true` when `mode` resolves to dark mode on the current platform.
pub fn is_dark_mode(mode: ThemeMode) -> bool {
    match resolve_theme_with(mode.as_str(), None, detect_windows_dark_mode) {
        Ok(Some("dark")) => true,
        Ok(Some("light")) => false,
        Ok(None) | Ok(Some(_)) | Err(_) => unix_env_prefers_dark(),
    }
}

/// Builds the custom `iced::Theme` for the requested [`ThemeMode`].
pub fn resolve_iced_theme(mode: ThemeMode) -> Theme {
    if is_dark_mode(mode) {
        dark_theme()
    } else {
        light_theme()
    }
}

pub fn light_theme() -> Theme {
    Theme::custom(
        "Vbios Light".to_string(),
        iced::theme::Palette {
            background: Color::from_rgb8(0xF6, 0xF6, 0xF7),
            text: Color::from_rgb8(0x1E, 0x1E, 0x22),
            primary: Color::from_rgb8(0x35, 0x84, 0xE4),
            success: Color::from_rgb8(0x26, 0xA2, 0x69),
            warning: Color::from_rgb8(0xB5, 0x83, 0x5A),
            danger: Color::from_rgb8(0xE5, 0x48, 0x4D),
        },
    )
}

pub fn dark_theme() -> Theme {
    Theme::custom(
        "Vbios Dark".to_string(),
        iced::theme::Palette {
            background: Color::from_rgb8(0x1E, 0x1E, 0x21),
            text: Color::from_rgb8(0xEE, 0xEE, 0xF2),
            primary: Color::from_rgb8(0x35, 0x84, 0xE4),
            success: Color::from_rgb8(0x2E, 0xC2, 0x7E),
            warning: Color::from_rgb8(0xE5, 0xA5, 0x0A),
            danger: Color::from_rgb8(0xF0, 0x5D, 0x62),
        },
    )
}

pub const FONT_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};

pub const FONT_SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};

pub fn is_theme_dark(theme: &Theme) -> bool {
    theme.extended_palette().is_dark
}

pub fn note_color(theme: &Theme) -> Color {
    let base = theme.palette().text;
    Color { a: 0.68, ..base }
}

pub fn ok_color(theme: &Theme) -> Color {
    theme.palette().success
}

pub fn danger_color(theme: &Theme) -> Color {
    theme.palette().danger
}

pub fn delta_color(theme: &Theme) -> Color {
    theme.palette().primary
}

pub fn badge_text_color(theme: &Theme) -> Color {
    if is_theme_dark(theme) {
        Color::from_rgb8(0xF5, 0xC2, 0x11)
    } else {
        Color::from_rgb8(0x9A, 0x67, 0x00)
    }
}

pub fn header_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x26, 0x26, 0x2A)
        } else {
            Color::from_rgb8(0xFF, 0xFF, 0xFF)
        })),
        border: Border {
            color: if dark {
                Color::from_rgba(1.0, 1.0, 1.0, 0.10)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.10)
            },
            width: 1.0,
            radius: 0.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn card_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x28, 0x28, 0x2C)
        } else {
            Color::from_rgb8(0xFF, 0xFF, 0xFF)
        })),
        border: Border {
            color: if dark {
                Color::from_rgba(1.0, 1.0, 1.0, 0.11)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.11)
            },
            width: 1.0,
            radius: 10.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn bottom_bar_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x24, 0x24, 0x28)
        } else {
            Color::from_rgb8(0xEE, 0xEF, 0xF2)
        })),
        border: Border {
            color: if dark {
                Color::from_rgba(1.0, 1.0, 1.0, 0.12)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.12)
            },
            width: 1.0,
            radius: 0.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn chip_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgba(1.0, 1.0, 1.0, 0.09)
        } else {
            Color::from_rgba(0.0, 0.0, 0.0, 0.07)
        })),
        border: Border {
            radius: 999.0.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..container::Style::default()
    }
}

pub fn badge_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba8(0xE5, 0xA5, 0x0A, 0.18))),
        border: Border {
            radius: 999.0.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..container::Style::default()
    }
}

pub fn row_normal_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x28, 0x28, 0x2C)
        } else {
            Color::from_rgb8(0xFF, 0xFF, 0xFF)
        })),
        border: Border {
            color: if dark {
                Color::from_rgba(1.0, 1.0, 1.0, 0.11)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.11)
            },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn row_changed_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x29, 0x32, 0x40)
        } else {
            Color::from_rgb8(0xED, 0xF4, 0xFD)
        })),
        border: Border {
            color: Color::from_rgba8(0x35, 0x84, 0xE4, 0.45),
            width: 1.0,
            radius: 8.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn row_invalid_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x3F, 0x2C, 0x30)
        } else {
            Color::from_rgb8(0xFC, 0xED, 0xED)
        })),
        border: Border {
            color: Color::from_rgba8(0xE5, 0x48, 0x4D, 0.55),
            width: 1.0,
            radius: 8.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn accent_stripe_style(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: 2.0.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..container::Style::default()
    }
}

pub fn modal_backdrop_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.50))),
        ..container::Style::default()
    }
}

pub fn modal_card_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x2A, 0x2A, 0x2F)
        } else {
            Color::from_rgb8(0xFF, 0xFF, 0xFF)
        })),
        border: Border {
            color: if dark {
                Color::from_rgb8(0x50, 0x50, 0x5A)
            } else {
                Color::from_rgb8(0xB6, 0xBA, 0xC4)
            },
            width: 1.5,
            radius: 12.0.into(),
        },
        // Keep shadow zero/transparent: iced_tiny_skia 0.14.1 draws quad shadows without
        // clip_mask, so softbuffer partial-damage hover repaints alpha-blend them unclipped
        // over the whole card and progressively darken modals and floating menus.
        shadow: Shadow::default(),
        ..container::Style::default()
    }
}

pub fn scrollable_style(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    // iced_widget::scrollable::default sets a non-zero auto_scroll shadow; clear it for
    // the same iced_tiny_skia 0.14.1 unclipped-shadow partial-damage bug.
    style.auto_scroll.shadow = Shadow::default();
    style
}

pub fn code_box_style(theme: &Theme) -> container::Style {
    let dark = is_theme_dark(theme);
    container::Style {
        background: Some(Background::Color(if dark {
            Color::from_rgb8(0x18, 0x18, 0x1B)
        } else {
            Color::from_rgb8(0xF1, 0xF2, 0xF5)
        })),
        border: Border {
            color: if dark {
                Color::from_rgba(1.0, 1.0, 1.0, 0.10)
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, 0.10)
            },
            width: 1.0,
            radius: 6.0.into(),
        },
        ..container::Style::default()
    }
}

pub fn error_text_input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.border.color = theme.palette().danger;
    style.border.width = 1.5;
    style
}

pub fn primary_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let base = theme.palette().primary;
    let hover = Color::from_rgb8(0x28, 0x74, 0xD4);
    let pressed = Color::from_rgb8(0x1C, 0x62, 0xBF);
    match status {
        button::Status::Active => button::Style {
            background: Some(Background::Color(base)),
            text_color: Color::WHITE,
            border: Border {
                radius: 7.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..button::Style::default()
        },
        button::Status::Hovered => button::Style {
            background: Some(Background::Color(hover)),
            text_color: Color::WHITE,
            border: Border {
                radius: 7.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..button::Style::default()
        },
        button::Status::Pressed => button::Style {
            background: Some(Background::Color(pressed)),
            text_color: Color::WHITE,
            border: Border {
                radius: 7.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..button::Style::default()
        },
        button::Status::Disabled => button::Style {
            background: Some(Background::Color(Color { a: 0.35, ..base })),
            text_color: Color::from_rgba(1.0, 1.0, 1.0, 0.60),
            border: Border {
                radius: 7.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..button::Style::default()
        },
    }
}

pub fn secondary_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let dark = is_theme_dark(theme);
    let text_color = theme.palette().text;
    let (bg, bg_hover, bg_press, border_col) = if dark {
        (
            Color::from_rgb8(0x36, 0x36, 0x3C),
            Color::from_rgb8(0x42, 0x42, 0x49),
            Color::from_rgb8(0x2E, 0x2E, 0x34),
            Color::from_rgba(1.0, 1.0, 1.0, 0.14),
        )
    } else {
        (
            Color::from_rgb8(0xFF, 0xFF, 0xFF),
            Color::from_rgb8(0xF0, 0xF1, 0xF4),
            Color::from_rgb8(0xE4, 0xE6, 0xEB),
            Color::from_rgba(0.0, 0.0, 0.0, 0.16),
        )
    };
    match status {
        button::Status::Active => button::Style {
            background: Some(Background::Color(bg)),
            text_color,
            border: Border {
                radius: 7.0.into(),
                width: 1.0,
                color: border_col,
            },
            ..button::Style::default()
        },
        button::Status::Hovered => button::Style {
            background: Some(Background::Color(bg_hover)),
            text_color,
            border: Border {
                radius: 7.0.into(),
                width: 1.0,
                color: border_col,
            },
            ..button::Style::default()
        },
        button::Status::Pressed => button::Style {
            background: Some(Background::Color(bg_press)),
            text_color,
            border: Border {
                radius: 7.0.into(),
                width: 1.0,
                color: border_col,
            },
            ..button::Style::default()
        },
        button::Status::Disabled => button::Style {
            background: Some(Background::Color(Color { a: 0.45, ..bg })),
            text_color: Color { a: 0.42, ..text_color },
            border: Border {
                radius: 7.0.into(),
                width: 1.0,
                color: Color { a: 0.08, ..border_col },
            },
            ..button::Style::default()
        },
    }
}

pub fn menu_item_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let dark = is_theme_dark(theme);
    let text_color = theme.palette().text;
    let hover_bg = if dark {
        Color::from_rgba(1.0, 1.0, 1.0, 0.10)
    } else {
        Color::from_rgba(0.0, 0.0, 0.0, 0.07)
    };
    let disabled_text = Color { a: 0.40, ..text_color };
    match status {
        button::Status::Active => button::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            text_color,
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        },
        button::Status::Hovered | button::Status::Pressed => button::Style {
            background: Some(Background::Color(hover_bg)),
            text_color,
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        },
        button::Status::Disabled => button::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            text_color: disabled_text,
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        },
    }
}

pub fn browser_row_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let mut style = menu_item_button_style(theme, status);
        if selected {
            style.background = Some(Background::Color(Color::from_rgba8(0x35, 0x84, 0xE4, 0.22)));
            style.border.color = Color::from_rgba8(0x35, 0x84, 0xE4, 0.65);
            style.border.width = 1.0;
        }
        style
    }
}
