//! Read-only Memory section view: configurations, grouped timing grids, GB20x board profile,
//! monospace raw bytes dump, and per-section comparison against another ROM.

use std::path::Path;

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Font, Length};
use serde_json::Value;

use crate::app::state::{EditorApp, MemoryUiState, Message};
use crate::app::theme;
use crate::i18n::{Language, Messages};
use crate::presentation::{memory_columns, memory_comparison, memory_configuration, memory_raw_text, MEMORY_TIMINGS};

/// Renders the collapsible **Memory (read-only)** section below Read-only fields.
pub fn memory_section<'a>(app: &'a EditorApp) -> Element<'a, Message> {
    let messages = app.messages();
    let expanded = app.memory.as_ref().is_some_and(|m| m.expanded);
    let arrow = if expanded { "▾" } else { "▸" };

    let header = button(
        row![text(arrow).size(13), text(messages.text("memory.title")).size(14),]
            .spacing(6)
            .align_y(Alignment::Center),
    )
    .style(theme::menu_item_button_style)
    .padding([6, 8])
    .width(Length::Fill)
    .on_press(Message::ToggleMemorySection);

    let mut col = column![header].spacing(6);
    if let Some(mem) = &app.memory {
        if mem.expanded {
            col = col.push(memory_body(mem, app.language, messages));
        }
    }
    col.into()
}

fn memory_card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding([12, 14])
        .width(Length::Fill)
        .style(theme::card_style)
        .into()
}

fn memory_body<'a>(mem: &'a MemoryUiState, language: Language, messages: Messages) -> Element<'a, Message> {
    let Some(report) = &mem.report else {
        return memory_card(text(messages.text("memory.loading")).size(12).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }));
    };

    if report.get("status").and_then(Value::as_str) != Some("recognized") {
        let reason = report.get("reason").and_then(Value::as_str).unwrap_or("unknown");
        return memory_card(
            column![
                text(messages.text("memory.note")).size(12).style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
                text(messages.format("memory.unrecognized", &[("reason", reason)])).size(13),
            ]
            .spacing(8)
            .width(Length::Fill),
        );
    }

    let mut sections = column![].spacing(6).width(Length::Fill);

    // Overview & Configurations (compact card)
    let mut cfg_col = column![
        text(messages.text("memory.note")).size(12).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }),
        text(messages.text("memory.configurations")).size(13),
    ]
    .spacing(6)
    .width(Length::Fill);
    if report
        .get("configurations")
        .and_then(|c| c.get("status"))
        .and_then(Value::as_str)
        == Some("recognized")
    {
        if let Some(items) = report
            .get("configurations")
            .and_then(|c| c.get("items"))
            .and_then(Value::as_array)
        {
            for item in items {
                cfg_col = cfg_col.push(text(memory_configuration(item, language)).size(12));
            }
        }
    } else {
        cfg_col = cfg_col.push(section_unrecognized(report, "configurations", messages));
    }
    sections = sections.push(memory_card(cfg_col));

    // Timings & bands: compact header card + one compact card per timing column group so tall
    // tables never produce a single oversized quad.
    let mut timings_head = column![text(messages.text("memory.timings")).size(13)]
        .spacing(6)
        .width(Length::Fill);
    let bands_recognized = report
        .get("bands")
        .and_then(|b| b.get("status"))
        .and_then(Value::as_str)
        == Some("recognized");
    if bands_recognized {
        let has_stock = report
            .get("bands")
            .and_then(|b| b.get("stock_points"))
            .is_some_and(|v| match v {
                Value::Bool(b) => *b,
                Value::Array(a) => !a.is_empty(),
                Value::Null => false,
                _ => true,
            });
        let band_note_key = if has_stock {
            "memory.stock_bands"
        } else {
            "memory.all_bands"
        };
        timings_head = timings_head.push(text(messages.text(band_note_key)).size(12).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }));
        timings_head = timings_head.push(timing_grid_header(report, messages));
    }
    for name in ["bands", "timings"] {
        if report.get(name).and_then(|s| s.get("status")).and_then(Value::as_str) != Some("recognized") {
            timings_head = timings_head.push(section_unrecognized(report, name, messages));
        }
    }
    sections = sections.push(memory_card(timings_head));

    if bands_recognized {
        let mut group_cards = column![].spacing(4).width(Length::Fill);
        for group in memory_columns(report, language) {
            group_cards = group_cards.push(timing_group_card(group));
        }
        sections = sections.push(group_cards);
    }

    // GB20x Board memory-training profile (object 0x89)
    if let Some(profile) = report.get("board_profile") {
        let status = profile.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "recognized" {
            let tag = profile
                .get("tag")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let fp = profile.get("fingerprint").and_then(Value::as_str).unwrap_or("");
            sections = sections.push(memory_card(
                column![
                    text(messages.format("memory.profile", &[("tag", &tag), ("fingerprint", fp)])).size(12),
                    text(messages.text("memory.profile_note"))
                        .size(12)
                        .style(|t| text::Style {
                            color: Some(theme::note_color(t)),
                        }),
                ]
                .spacing(6)
                .width(Length::Fill),
            ));
        } else if status == "unrecognized" {
            let reason = profile.get("reason").and_then(Value::as_str).unwrap_or("");
            sections = sections.push(memory_card(
                text(messages.format("memory.profile_unrecognized", &[("reason", reason)]))
                    .size(12)
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            ));
        }
    }

    // Raw bytes collapsible view + copy button (compact card; inner scrollable capped at 180px)
    let raw_arrow = if mem.raw_expanded { "▾" } else { "▸" };
    let raw_text = if mem.raw_expanded {
        Some(memory_raw_text(report, language))
    } else {
        None
    };
    let mut raw_header = row![button(
        row![text(raw_arrow).size(12), text(messages.text("memory.raw")).size(12),]
            .spacing(6)
            .align_y(Alignment::Center),
    )
    .style(theme::menu_item_button_style)
    .padding([4, 6])
    .on_press(Message::ToggleMemoryRaw),]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(ref raw) = raw_text {
        let copy_label = match language {
            Language::En => "Copy raw bytes",
            Language::Es => "Copiar bytes crudos",
        };
        raw_header = raw_header.push(
            button(text(copy_label).size(11))
                .style(theme::secondary_button_style)
                .padding([3, 8])
                .on_press(Message::CopyToClipboard(raw.clone())),
        );
    }
    let mut raw_col = column![raw_header].spacing(6).width(Length::Fill);
    if let Some(raw) = raw_text {
        raw_col = raw_col.push(
            container(
                scrollable(text(raw).size(11).font(Font::MONOSPACE))
                    .height(Length::Fixed(180.0))
                    .style(theme::scrollable_style),
            )
            .padding(8)
            .width(Length::Fill)
            .style(theme::code_box_style),
        );
    }
    sections = sections.push(memory_card(raw_col));

    // Compare with another ROM (compact controls card + per-row compact comparison cards)
    let mut compare_btn = button(text(messages.text("memory.compare")).size(12))
        .style(theme::secondary_button_style)
        .padding([6, 12]);
    if !mem.comparing {
        compare_btn = compare_btn.on_press(Message::ChooseMemoryCompare);
    }
    let mut cmp_head = column![compare_btn].spacing(6).width(Length::Fill);

    if mem.comparing {
        cmp_head = cmp_head.push(text(messages.text("memory.comparing")).size(12).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }));
        sections = sections.push(memory_card(cmp_head));
    } else if let Some(err) = &mem.compare_error {
        cmp_head = cmp_head.push(
            text(messages.format("memory.compare_failed", &[("message", err)]))
                .size(12)
                .style(|t| text::Style {
                    color: Some(theme::danger_color(t)),
                }),
        );
        sections = sections.push(memory_card(cmp_head));
    } else if let Some(cmp) = &mem.comparison {
        let other_file = cmp
            .get("b")
            .and_then(|b| b.get("file"))
            .and_then(Value::as_str)
            .map(|p| EditorApp::display_basename(Path::new(p)))
            .unwrap_or_default();
        cmp_head = cmp_head.push(
            text(messages.format("memory.compared", &[("file", &other_file)]))
                .size(12)
                .style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
        );
        sections = sections.push(memory_card(cmp_head));
        let mut cmp_rows = column![].spacing(4).width(Length::Fill);
        for (line, differs) in memory_comparison(cmp, language) {
            let line_el = container(text(line).size(12))
                .padding([6, 12])
                .width(Length::Fill)
                .style(if differs {
                    theme::row_changed_style
                } else {
                    theme::row_normal_style
                });
            cmp_rows = cmp_rows.push(line_el);
        }
        sections = sections.push(cmp_rows);
    } else {
        sections = sections.push(memory_card(cmp_head));
    }

    sections.into()
}

fn section_unrecognized<'a>(report: &'a Value, name: &str, messages: Messages) -> Element<'a, Message> {
    let section_title = messages.text(&format!("memory.section.{name}"));
    let reason = report
        .get(name)
        .and_then(|s| s.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    text(messages.format(
        "memory.section_unrecognized",
        &[("section", section_title), ("reason", reason)],
    ))
    .size(12)
    .style(|t| text::Style {
        color: Some(theme::note_color(t)),
    })
    .into()
}

fn timing_grid_header<'a>(report: &'a Value, messages: Messages) -> Element<'a, Message> {
    let confidence = report
        .get("timings")
        .and_then(|t| t.get("confidence"))
        .and_then(Value::as_object);

    let mut header_row = row![
        container(text(messages.text("memory.band")).size(12)).width(Length::FillPortion(3)),
        container(text(messages.text("memory.entry")).size(12)).width(Length::FillPortion(2)),
    ]
    .spacing(8);

    let mut conf_row = row![
        container(text("")).width(Length::FillPortion(3)),
        container(text("")).width(Length::FillPortion(2)),
    ]
    .spacing(8);

    for &timing_name in MEMORY_TIMINGS {
        header_row = header_row.push(container(text(timing_name).size(12)).width(Length::FillPortion(2)));
        let conf_el: Element<'_, Message> =
            if let Some(level) = confidence.and_then(|m| m.get(timing_name)).and_then(Value::as_str) {
                let key = format!("memory.confidence.{level}");
                let label_text = messages.get(&key).unwrap_or(level);
                container(text(label_text).size(10))
                    .padding([1, 6])
                    .style(theme::chip_style)
                    .into()
            } else {
                text("").into()
            };
        conf_row = conf_row.push(container(conf_el).width(Length::FillPortion(2)));
    }

    column![header_row, conf_row].spacing(4).into()
}

fn timing_group_card<'a>(group: crate::presentation::MemoryColumnGroup) -> Element<'a, Message> {
    let mut group_col = column![text(group.heading).size(12).font(theme::FONT_SEMIBOLD)]
        .spacing(4)
        .width(Length::Fill);
    if let Some(note) = group.note {
        group_col = group_col.push(text(note).size(11).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }));
    }
    for mrow in group.rows {
        let mut band_col = column![text(mrow.band).size(12)].spacing(1);
        if !mrow.stock.is_empty() {
            band_col = band_col.push(text(mrow.stock).size(10).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }));
        }
        let mut data_row = row![
            container(band_col).width(Length::FillPortion(3)),
            container(text(mrow.entry).size(12).font(Font::MONOSPACE)).width(Length::FillPortion(2)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        for &timing_name in MEMORY_TIMINGS {
            let cell_text = mrow
                .decoded
                .as_ref()
                .and_then(|d| d.get(timing_name))
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            data_row =
                data_row.push(container(text(cell_text).size(12).font(Font::MONOSPACE)).width(Length::FillPortion(2)));
        }
        group_col = group_col.push(data_row);
    }

    container(group_col)
        .padding([10, 14])
        .width(Length::Fill)
        .style(theme::row_normal_style)
        .into()
}
