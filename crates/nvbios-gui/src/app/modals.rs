//! Modals and overlays: Open/Save by path, Import from ROM, and Header File Options popup menu.

use iced::widget::{button, checkbox, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};

use vbios_core::editor::IMPORT_SECTIONS;

use crate::app::state::{EditorApp, ImportModalState, Message, IMPORT_SUMMARY_HEIGHT};
use crate::app::theme;
use crate::arguments::ThemeMode;
use crate::file_pickers::PathModalState;
use crate::i18n::{Language, Messages};
use crate::presentation::SummaryKind;

/// Renders the explicit Open/Save by local path modal (`Ctrl+Shift+O` / `Ctrl+Shift+S`).
pub fn path_entry_modal<'a>(modal: &'a PathModalState, messages: Messages) -> Element<'a, Message> {
    let title = messages.text(modal.mode.title_key());
    let accept_label = messages.text(modal.mode.accept_key());
    let cancel_label = messages.text("cancel");

    let mut entry = text_input("", &modal.input)
        .on_input(Message::PathInputChanged)
        .on_submit(Message::PathAccept)
        .size(13)
        .width(Length::Fill);
    if modal.error {
        entry = entry.style(theme::error_text_input_style);
    }

    let mut col = column![
        text(title).size(16),
        rule::horizontal(1),
        text(messages.text("path_label")).size(13),
        entry,
        text(messages.text("path_hint")).size(12).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }),
    ]
    .spacing(10);

    if modal.error {
        col = col.push(text(messages.text("path_error")).size(12).style(|t| text::Style {
            color: Some(theme::danger_color(t)),
        }));
    }

    col = col.push(
        row![
            space().width(Length::Fill),
            button(text(cancel_label).size(13))
                .style(theme::secondary_button_style)
                .padding([6, 14])
                .on_press(Message::PathCancel),
            button(text(accept_label).size(13))
                .style(theme::primary_button_style)
                .padding([6, 14])
                .on_press(Message::PathAccept),
        ]
        .spacing(8),
    );

    container(col)
        .padding(18)
        .max_width(560.0)
        .width(Length::Fill)
        .style(theme::modal_card_style)
        .into()
}

/// Renders the **Import from another ROM** modal with section checkboxes, opt-in toggle,
/// safety notice, and scrollable summary list.
pub fn import_modal<'a>(modal: &'a ImportModalState, messages: Messages) -> Element<'a, Message> {
    let donor_name = EditorApp::display_basename(&modal.source_path);
    let locked = modal.running || modal.done;

    let mut col = column![
        text(messages.text("import.title")).size(16),
        rule::horizontal(1),
        text(messages.format("import.from", &[("file", &donor_name)])).size(13),
    ]
    .spacing(8);

    for &sec in IMPORT_SECTIONS {
        let checked = modal.selected_sections.get(sec).copied().unwrap_or(false);
        let label = messages.text(&format!("section.{sec}"));
        let sec_owned = sec.to_string();
        let cb = checkbox(checked).label(label).size(16).text_size(13);
        let cb = if locked {
            cb
        } else {
            cb.on_toggle(move |v| Message::ImportSectionToggled(sec_owned.clone(), v))
        };
        col = col.push(cb);
    }

    let opt_in_cb = checkbox(modal.include_opt_in)
        .label(messages.text("import.opt_in"))
        .size(16)
        .text_size(13);
    let opt_in_cb = if locked {
        opt_in_cb
    } else {
        opt_in_cb.on_toggle(Message::ImportOptInToggled)
    };
    col = col.push(opt_in_cb);

    col = col.push(text(messages.text("import.note")).size(12).style(|t| text::Style {
        color: Some(theme::note_color(t)),
    }));

    if !modal.summary_lines.is_empty() {
        let mut summary_col = column![].spacing(4).width(Length::Fill);
        for (line, kind) in &modal.summary_lines {
            let el = match kind {
                SummaryKind::Warning => text(line).size(12).style(|t| text::Style {
                    color: Some(theme::danger_color(t)),
                }),
                SummaryKind::Detail => text(line).size(12).style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
                SummaryKind::Heading => text(line).size(13),
            };
            summary_col = summary_col.push(el);
        }
        col = col.push(
            container(scrollable(summary_col).style(theme::scrollable_style))
                .max_height(IMPORT_SUMMARY_HEIGHT)
                .padding(8)
                .width(Length::Fill)
                .style(theme::code_box_style),
        );
    }

    let close_label = if modal.done {
        messages.text("import.close")
    } else {
        messages.text("cancel")
    };
    let mut actions = row![space().width(Length::Fill)].spacing(8);
    actions = actions.push(
        button(text(close_label).size(13))
            .style(theme::secondary_button_style)
            .padding([6, 14])
            .on_press(Message::ImportClose),
    );
    if !modal.done {
        let mut accept_btn = button(text(messages.text("import.accept")).size(13))
            .style(theme::primary_button_style)
            .padding([6, 14]);
        if !modal.running && modal.any_section_selected() {
            accept_btn = accept_btn.on_press(Message::ImportConfirm);
        }
        actions = actions.push(accept_btn);
    }
    col = col.push(actions);

    container(col)
        .padding(18)
        .max_width(580.0)
        .width(Length::Fill)
        .style(theme::modal_card_style)
        .into()
}

/// Renders the header **File options** popup menu (built-in pickers, path dialogs, theme, language).
pub fn file_options_menu<'a>(app: &'a EditorApp) -> Element<'a, Message> {
    let messages = app.messages();
    let can_open = !app.saving;
    let can_save = app.can_save();

    let mut open_builtin = button(text(messages.text("open_builtin")).size(13))
        .style(theme::menu_item_button_style)
        .padding([6, 10])
        .width(Length::Fill);
    if can_open {
        open_builtin = open_builtin.on_press(Message::OpenBuiltinRequested);
    }

    let mut save_builtin = button(text(messages.text("save_builtin")).size(13))
        .style(theme::menu_item_button_style)
        .padding([6, 10])
        .width(Length::Fill);
    if can_save {
        save_builtin = save_builtin.on_press(Message::SaveBuiltinRequested);
    }

    let mut open_path = button(
        row![
            text(messages.text("open_path")).size(13).width(Length::Fill),
            text("Ctrl+Shift+O").size(11).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }),
        ]
        .align_y(Alignment::Center),
    )
    .style(theme::menu_item_button_style)
    .padding([6, 10])
    .width(Length::Fill);
    if can_open {
        open_path = open_path.on_press(Message::OpenPathRequested);
    }

    let mut save_path = button(
        row![
            text(messages.text("save_path")).size(13).width(Length::Fill),
            text("Ctrl+Shift+S").size(11).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }),
        ]
        .align_y(Alignment::Center),
    )
    .style(theme::menu_item_button_style)
    .padding([6, 10])
    .width(Length::Fill);
    if can_save {
        save_path = save_path.on_press(Message::SavePathRequested);
    }

    let mut col = column![
        open_builtin,
        save_builtin,
        open_path,
        save_path,
        rule::horizontal(1),
        container(text(messages.text("theme")).size(11).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }))
        .padding([2, 10]),
    ]
    .spacing(2);

    for mode in [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark] {
        let marker = if app.theme_mode == mode { "● " } else { "  " };
        let label = format!("{marker}{}", messages.text(&format!("theme.{}", mode.as_str())));
        col = col.push(
            button(text(label).size(13))
                .style(theme::menu_item_button_style)
                .padding([5, 10])
                .width(Length::Fill)
                .on_press(Message::ThemeSelected(mode)),
        );
    }

    let lang_heading = match app.language {
        Language::En => "Language",
        Language::Es => "Idioma",
    };
    col = col.push(rule::horizontal(1));
    col = col.push(
        container(text(lang_heading).size(11).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }))
        .padding([2, 10]),
    );

    for (lang, label_str) in [(Language::En, "English"), (Language::Es, "Español")] {
        let marker = if app.language == lang { "● " } else { "  " };
        col = col.push(
            button(text(format!("{marker}{label_str}")).size(13))
                .style(theme::menu_item_button_style)
                .padding([5, 10])
                .width(Length::Fill)
                .on_press(Message::LanguageSelected(lang)),
        );
    }

    container(col)
        .padding(6)
        .width(Length::Fixed(280.0))
        .style(theme::modal_card_style)
        .into()
}
