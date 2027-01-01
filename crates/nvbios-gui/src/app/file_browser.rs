//! Pure-Rust in-process file browser modal view (no GTK, no desktop portal; works locally and
//! over SSH / MobaXterm X11 forwarding).

use iced::alignment::Horizontal;
use iced::widget::{button, checkbox, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Alignment, Element, Font, Length, Padding};

use crate::app::state::Message;
use crate::app::theme;
use crate::file_pickers::{format_modified_local, BrowserSortColumn, BrowserSortDirection, FileBrowserState};
use crate::i18n::{Language, Messages};

const COL_MODIFIED_WIDTH: f32 = 130.0;
const COL_SIZE_WIDTH: f32 = 82.0;
const SCROLLBAR_GUTTER: f32 = 16.0;

pub fn file_browser_modal<'a>(
    browser: &'a FileBrowserState,
    language: Language,
    messages: Messages,
) -> Element<'a, Message> {
    let title = messages.text(browser.mode.title_key());
    let accept_label = messages.text(browser.mode.accept_key());
    let cancel_label = messages.text("cancel");

    let (
        up_label,
        go_label,
        rom_filter_label,
        hidden_label,
        name_label,
        empty_label,
        col_name_label,
        col_modified_label,
        col_size_label,
    ) = match language {
        Language::En => (
            "Up (..)",
            "Go",
            "ROM / BIN only (*.rom, *.bin)",
            "Show hidden files",
            "File name",
            "No matching files in this directory.",
            "Name",
            "Modified",
            "Size",
        ),
        Language::Es => (
            "Subir (..)",
            "Ir",
            "Solo ROM / BIN (*.rom, *.bin)",
            "Mostrar archivos ocultos",
            "Nombre de archivo",
            "No hay archivos coincidentes en esta carpeta.",
            "Nombre",
            "Modificado",
            "Tamaño",
        ),
    };

    let nav_row = row![
        button(text(up_label).size(12))
            .style(theme::secondary_button_style)
            .padding([5, 10])
            .on_press(Message::BrowserGoUp),
        text_input("", &browser.path_bar)
            .on_input(Message::BrowserPathBarChanged)
            .on_submit(Message::BrowserPathBarSubmit)
            .size(12)
            .width(Length::Fill),
        button(text(go_label).size(12))
            .style(theme::secondary_button_style)
            .padding([5, 10])
            .on_press(Message::BrowserPathBarSubmit),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let filter_row = row![
        checkbox(browser.rom_filter_only)
            .label(rom_filter_label)
            .size(16)
            .text_size(12)
            .on_toggle(Message::BrowserToggleRomFilter),
        space().width(Length::Fill),
        checkbox(browser.show_hidden)
            .label(hidden_label)
            .size(16)
            .text_size(12)
            .on_toggle(Message::BrowserToggleHidden),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let header_label = |base: &str, col: BrowserSortColumn| -> String {
        if browser.sort_column == col {
            let arrow = match browser.sort_direction {
                BrowserSortDirection::Asc => "▲",
                BrowserSortDirection::Desc => "▼",
            };
            format!("{base} {arrow}")
        } else {
            base.to_string()
        }
    };

    let col_header_row = row![
        button(
            text(header_label(col_name_label, BrowserSortColumn::Name))
                .size(11)
                .font(theme::FONT_SEMIBOLD)
                .width(Length::Fill),
        )
        .style(theme::menu_item_button_style)
        .padding([4, 4])
        .width(Length::Fill)
        .on_press(Message::BrowserSortBy(BrowserSortColumn::Name)),
        button(
            text(header_label(col_modified_label, BrowserSortColumn::Modified))
                .size(11)
                .font(theme::FONT_SEMIBOLD)
                .width(Length::Fill),
        )
        .style(theme::menu_item_button_style)
        .padding([4, 2])
        .width(Length::Fixed(COL_MODIFIED_WIDTH))
        .on_press(Message::BrowserSortBy(BrowserSortColumn::Modified)),
        button(
            text(header_label(col_size_label, BrowserSortColumn::Size))
                .size(11)
                .font(theme::FONT_SEMIBOLD)
                .align_x(Horizontal::Right)
                .width(Length::Fill),
        )
        .style(theme::menu_item_button_style)
        .padding([4, 2])
        .width(Length::Fixed(COL_SIZE_WIDTH))
        .on_press(Message::BrowserSortBy(BrowserSortColumn::Size)),
        space().width(SCROLLBAR_GUTTER),
    ]
    .spacing(8)
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 8.0,
    })
    .align_y(Alignment::Center);

    let mut list_col = column![].spacing(2).width(Length::Fill).padding(Padding {
        top: 0.0,
        right: SCROLLBAR_GUTTER,
        bottom: 0.0,
        left: 0.0,
    });
    if browser.entries.is_empty() {
        list_col = list_col.push(
            container(text(empty_label).size(12).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }))
            .padding(12),
        );
    } else {
        for (idx, entry) in browser.entries.iter().enumerate() {
            let selected = browser.selected_index == Some(idx);
            let name_el: Element<'a, Message> = if entry.is_dir {
                row![
                    text("[DIR]").size(11).font(Font::MONOSPACE).style(|t| text::Style {
                        color: Some(theme::delta_color(t)),
                    }),
                    container(text(&entry.name).size(12).wrapping(text::Wrapping::None))
                        .width(Length::Fill)
                        .clip(true),
                ]
                .spacing(6)
                .width(Length::Fill)
                .align_y(Alignment::Center)
                .into()
            } else {
                container(text(&entry.name).size(12).wrapping(text::Wrapping::None))
                    .width(Length::Fill)
                    .clip(true)
                    .into()
            };

            let modified_label = entry
                .modified
                .map(format_modified_local)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "—".to_string());
            let size_label = if entry.is_dir {
                "—".to_string()
            } else {
                entry.size.map(format_file_size).unwrap_or_else(|| "—".to_string())
            };

            let entry_row = row![
                name_el,
                text(modified_label)
                    .size(11)
                    .font(Font::MONOSPACE)
                    .width(Length::Fixed(COL_MODIFIED_WIDTH))
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
                text(size_label)
                    .size(11)
                    .font(Font::MONOSPACE)
                    .align_x(Horizontal::Right)
                    .width(Length::Fixed(COL_SIZE_WIDTH))
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            list_col = list_col.push(
                button(entry_row)
                    .style(theme::browser_row_style(selected))
                    .padding([5, 8])
                    .width(Length::Fill)
                    .on_press(Message::BrowserSelectEntry(idx)),
            );
        }
    }

    let list_box = container(
        column![
            col_header_row,
            rule::horizontal(1),
            scrollable(list_col)
                .height(Length::Fixed(300.0))
                .style(theme::scrollable_style),
        ]
        .spacing(4)
        .width(Length::Fill),
    )
    .padding(4)
    .width(Length::Fill)
    .style(theme::code_box_style);

    let filename_row = row![
        text(name_label).size(12),
        text_input("", &browser.filename)
            .on_input(Message::BrowserFilenameChanged)
            .on_submit(Message::BrowserAccept)
            .size(13)
            .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut content = column![
        text(title).size(16),
        rule::horizontal(1),
        nav_row,
        filter_row,
        list_box,
        filename_row,
    ]
    .spacing(10);

    if let Some(err) = &browser.error {
        content = content.push(text(err).size(12).style(|t| text::Style {
            color: Some(theme::danger_color(t)),
        }));
    }

    let actions = row![
        space().width(Length::Fill),
        button(text(cancel_label).size(13))
            .style(theme::secondary_button_style)
            .padding([6, 14])
            .on_press(Message::BrowserCancel),
        button(text(accept_label).size(13))
            .style(theme::primary_button_style)
            .padding([6, 14])
            .on_press(Message::BrowserAccept),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    content = content.push(actions);

    container(content)
        .padding(18)
        .max_width(760.0)
        .width(Length::Fill)
        .style(theme::modal_card_style)
        .into()
}

fn format_file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
