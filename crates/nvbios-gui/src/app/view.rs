//! Main window view: header bar, single-column scrollable editor cards, collapsible Advanced,
//! Read-only and Memory sections, persistent bottom change bar, and modal/menu overlays.

use std::path::Path;

use iced::alignment::Horizontal;
use iced::widget::{
    button, checkbox, column, container, mouse_area, row, scrollable, space, stack, text, text_input, toggler,
};
use iced::{Alignment, Color, Element, Font, Length};
use rust_decimal::Decimal;
use serde_json::Value;

use crate::app::file_browser::file_browser_modal;
use crate::app::memory_view::memory_section;
use crate::app::modals::{file_options_menu, import_modal, path_entry_modal};
use crate::app::scroll_coalesce::coalesce_scroll_damage;
use crate::app::state::{ActiveModal, EditorApp, Message, RowValidation, StatusTone};
use crate::app::theme;
use crate::controller::Document;
use crate::i18n::Language;
use crate::presentation::{
    advanced_group, display_units, field_notes, field_section, linux_value, per_chip, read_only_reason, row_title,
    to_display, unsupported_notes, value_text_decimal, windows_value, ADVANCED_SECTION, SECTION_NAMES,
};

impl EditorApp {
    /// Renders the complete GUI tree (used by both the real `iced` window and `iced_test`).
    pub fn view(&self) -> Element<'_, Message> {
        let main_layout = column![
            self.header_bar(),
            coalesce_scroll_damage(
                scrollable(self.scrollable_body())
                    .height(Length::Fill)
                    .style(theme::scrollable_style),
            ),
            self.bottom_bar(),
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        let mut layers: Vec<Element<'_, Message>> = vec![main_layout.into()];

        if self.file_menu_open {
            let dismiss = mouse_area(
                container(
                    row![
                        space().width(Length::Fill),
                        column![
                            space().height(54),
                            mouse_area(file_options_menu(self)).on_press(Message::Noop),
                        ]
                        .padding([0, 12]),
                    ]
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .on_press(Message::CloseFileMenu);
            layers.push(dismiss.into());
        }

        match &self.active_modal {
            ActiveModal::None => {}
            ActiveModal::FileBrowser(browser) => {
                layers.push(modal_overlay(
                    file_browser_modal(browser, self.language, self.messages()),
                    Message::BrowserCancel,
                ));
            }
            ActiveModal::PathEntry(modal) => {
                layers.push(modal_overlay(
                    path_entry_modal(modal, self.messages()),
                    Message::PathCancel,
                ));
            }
            ActiveModal::Import(modal) => {
                layers.push(modal_overlay(
                    import_modal(modal, self.messages()),
                    Message::ImportClose,
                ));
            }
        }

        stack(layers).width(Length::Fill).height(Length::Fill).into()
    }

    fn header_bar(&self) -> Element<'_, Message> {
        let messages = self.messages();
        let subtitle = self
            .document()
            .map(|doc| Self::display_basename(Path::new(doc.original.name())))
            .unwrap_or_else(|| messages.text("no_file").to_string());

        let mut open_btn = button(text(messages.text("open")).size(13))
            .style(theme::secondary_button_style)
            .padding([6, 12]);
        if !self.saving {
            open_btn = open_btn.on_press(Message::OpenRequested);
        }

        let heading = column![
            text(messages.text("app_title")).size(15).font(theme::FONT_BOLD),
            text(subtitle).size(11).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }),
        ]
        .align_x(Alignment::Center)
        .spacing(1)
        .width(Length::Fill);

        let theme_tag = messages.text(&format!("theme.{}", self.theme_mode.as_str()));
        let lang_tag = self.language.as_str().to_ascii_uppercase();
        let status_pill = container(
            text(format!("{lang_tag} · {theme_tag}"))
                .size(11)
                .style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
        )
        .padding([3, 8])
        .style(theme::chip_style);

        let options_btn = button(text(format!("{} ▾", messages.text("file_options"))).size(13))
            .style(theme::secondary_button_style)
            .padding([6, 10])
            .on_press(Message::ToggleFileMenu);

        let header = row![
            open_btn,
            heading,
            row![status_pill, options_btn].spacing(8).align_y(Alignment::Center),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([10, 16]);

        container(header).width(Length::Fill).style(theme::header_style).into()
    }

    fn scrollable_body(&self) -> Element<'_, Message> {
        let messages = self.messages();
        let mut content = column![self.device_card(), self.options_panel(),]
            .spacing(12)
            .padding([16, 18])
            .width(Length::Fill);

        if let Some(doc) = self.document() {
            content = content.push(self.fields_body(doc));
        } else {
            content = content.push(self.welcome_card());
        }

        let license = messages.format("license_note", &[("version", env!("CARGO_PKG_VERSION"))]);
        content = content.push(
            container(
                text(license)
                    .size(11)
                    .align_x(Horizontal::Center)
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            )
            .width(Length::Fill)
            .padding([6, 4]),
        );

        content.into()
    }

    fn welcome_card(&self) -> Element<'_, Message> {
        let messages = self.messages();
        let mut open_btn = button(text(messages.text("open")).size(14))
            .style(theme::primary_button_style)
            .padding([8, 18]);
        if !self.saving {
            open_btn = open_btn.on_press(Message::OpenRequested);
        }

        container(
            column![
                text(messages.text("welcome")).size(13).align_x(Horizontal::Center),
                open_btn,
            ]
            .spacing(14)
            .align_x(Alignment::Center)
            .width(Length::Fill),
        )
        .padding([28, 18])
        .width(Length::Fill)
        .style(theme::card_style)
        .into()
    }

    fn device_card(&self) -> Element<'_, Message> {
        let messages = self.messages();
        let mut col = column![].spacing(8).width(Length::Fill);

        if let Some(doc) = self.document() {
            let report = &doc.report;
            let arch = report.get("architecture");
            let file_name = Self::display_basename(Path::new(doc.original.name()));
            let product = arch
                .and_then(|a| a.get("product"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&file_name);

            col = col.push(text(product.to_string()).size(19).font(theme::FONT_BOLD));

            let size_bytes = report
                .get("size")
                .and_then(Value::as_u64)
                .unwrap_or(doc.original.len() as u64);
            let pci = report
                .get("pci_device")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| messages.text("unknown"));
            let versions = report
                .get("versions")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| messages.text("unknown_version").to_string());
            let family = arch
                .and_then(|a| a.get("family"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| messages.text("unknown"));

            let chip_values = [
                file_name,
                format!("{} bytes", Self::format_thousands(size_bytes)),
                format!("PCI {pci}"),
                format!("BIOS {versions}"),
                family.to_string(),
            ];
            let mut chips = row![].spacing(6);
            for c in chip_values {
                chips = chips.push(container(text(c).size(11)).padding([3, 9]).style(theme::chip_style));
            }
            col = col.push(chips.wrap());

            // Format & SHA-256 with copy button
            let format_str = report
                .get("format")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| messages.text("unrecognized"));
            col = col.push(
                text(messages.format("format", &[("format", format_str)]))
                    .size(12)
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            );

            let sha = doc.original.sha256();
            let copy_sha_label = match self.language {
                Language::En => "Copy SHA-256",
                Language::Es => "Copiar SHA-256",
            };
            col = col.push(
                row![
                    text(format!("SHA-256: {sha}"))
                        .size(11)
                        .font(Font::MONOSPACE)
                        .width(Length::Fill)
                        .style(|t| text::Style {
                            color: Some(theme::note_color(t)),
                        }),
                    button(text(copy_sha_label).size(11))
                        .style(theme::secondary_button_style)
                        .padding([3, 8])
                        .on_press(Message::CopyToClipboard(sha.to_string())),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );

            // Integrity line
            let valid = report
                .get("integrity")
                .and_then(|i| i.get("valid"))
                .and_then(Value::as_bool);
            let (mark, summary_key) = match valid {
                Some(true) => ("✓ ", "integrity_verified"),
                Some(false) => ("✗ ", "integrity_failed"),
                None => ("", "integrity_unknown"),
            };
            let integrity_line = format!(
                "{mark}{}",
                messages.format("integrity", &[("summary", messages.text(summary_key))])
            );
            let integrity_widget = match valid {
                Some(true) => text(integrity_line).size(13).style(|t| text::Style {
                    color: Some(theme::ok_color(t)),
                }),
                Some(false) => text(integrity_line).size(13).style(|t| text::Style {
                    color: Some(theme::danger_color(t)),
                }),
                None => text(integrity_line).size(13),
            };
            col = col.push(integrity_widget);
        } else {
            col = col.push(text(messages.text("no_file")).size(19).font(theme::FONT_BOLD));
            col = col.push(text(messages.text("open_prompt")).size(12).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }));
        }

        col = col.push(text(messages.text("copy_note")).size(12).style(|t| text::Style {
            color: Some(theme::note_color(t)),
        }));

        container(col)
            .padding([16, 18])
            .width(Length::Fill)
            .style(theme::card_style)
            .into()
    }

    fn options_panel(&self) -> Element<'_, Message> {
        let messages = self.messages();

        let advanced_row = row![checkbox(self.show_advanced)
            .label(messages.text("show_advanced"))
            .size(17)
            .text_size(13)
            .on_toggle(Message::ToggleShowAdvanced),]
        .padding([0, 4])
        .align_y(Alignment::Center);

        let mut shunt_input = text_input("1", &self.shunt_text)
            .on_input(Message::ShuntTextChanged)
            .align_x(Horizontal::Right)
            .size(13)
            .width(Length::Fixed(84.0));
        if self.shunt_invalid {
            shunt_input = shunt_input.style(theme::error_text_input_style);
        }

        let shunt_line = row![
            text(messages.text("shunt_multiplier")).size(13).width(Length::Fill),
            button(text("−").size(13))
                .style(theme::secondary_button_style)
                .padding([4, 9])
                .on_press(Message::ShuntStep(-1)),
            shunt_input,
            button(text("+").size(13))
                .style(theme::secondary_button_style)
                .padding([4, 9])
                .on_press(Message::ShuntStep(1)),
        ]
        .spacing(6)
        .padding([0, 4])
        .align_y(Alignment::Center);

        let mut col = column![advanced_row, shunt_line].spacing(6);
        if self.shunt_factor() > Decimal::ONE {
            col = col.push(
                container(text(messages.text("shunt_help")).size(12).style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }))
                .padding([0, 4]),
            );
        }
        col.into()
    }

    fn fields_body<'a>(&'a self, doc: &'a Document) -> Element<'a, Message> {
        let messages = self.messages();
        let mut col = column![].spacing(10).width(Length::Fill);

        if self.visible_fields.is_empty()
            && doc
                .report
                .get("fields")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
        {
            col = col.push(
                container(text(messages.text("no_fields")).size(13))
                    .padding([12, 16])
                    .width(Length::Fill)
                    .style(theme::card_style),
            );
            col = col.push(memory_section(self));
            return col.into();
        }

        let notes = unsupported_notes(&doc.report, self.language);
        for &section in SECTION_NAMES {
            let rows: Vec<&Value> = self
                .visible_fields
                .iter()
                .filter(|f| f.get("editable").and_then(Value::as_bool) == Some(true) && field_section(f) == section)
                .collect();
            let note = notes.get(section).map(String::as_str);
            if rows.is_empty() && note.is_none() {
                continue;
            }
            if section == ADVANCED_SECTION {
                col = col.push(self.advanced_section(doc, &rows, note));
            } else {
                col = col.push(self.standard_section(doc, section, &rows, note));
            }
        }

        // Collapsible Read-only fields section
        let readonly: Vec<&Value> = self
            .visible_fields
            .iter()
            .filter(|f| f.get("editable").and_then(Value::as_bool) != Some(true))
            .collect();
        if !readonly.is_empty() {
            col = col.push(self.readonly_section(&readonly));
        }

        // Collapsible Memory (read-only) section
        col = col.push(memory_section(self));

        col.into()
    }

    fn standard_section<'a>(
        &'a self,
        doc: &'a Document,
        section: &str,
        rows: &[&'a Value],
        note: Option<&str>,
    ) -> Element<'a, Message> {
        let messages = self.messages();
        let mut col = column![container(
            text(messages.text(&format!("section.{section}")))
                .size(14)
                .font(theme::FONT_BOLD)
        )
        .padding([4, 4]),]
        .spacing(6);

        if section == "voltage" && !rows.is_empty() {
            col = col.push(
                container(
                    text(messages.text("section.voltage_note"))
                        .size(12)
                        .style(|t| text::Style {
                            color: Some(theme::note_color(t)),
                        }),
                )
                .padding([0, 4]),
            );
        }
        if let Some(n) = note {
            col = col.push(
                container(text(n.to_string()).size(12).style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }))
                .padding([0, 4]),
            );
        }
        if !rows.is_empty() {
            col = col.push(self.editable_card(doc, rows));
        }
        col.into()
    }

    fn advanced_section<'a>(
        &'a self,
        doc: &'a Document,
        rows: &[&'a Value],
        note: Option<&str>,
    ) -> Element<'a, Message> {
        let messages = self.messages();
        let arrow = if self.advanced_expanded { "▾" } else { "▸" };
        let header = button(
            row![
                text(arrow).size(13),
                text(messages.text("section.advanced")).size(14).font(theme::FONT_BOLD),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .style(theme::menu_item_button_style)
        .padding([6, 8])
        .width(Length::Fill)
        .on_press(Message::ToggleAdvancedSection);

        let mut col = column![header].spacing(6);
        if self.advanced_expanded {
            let mut inner =
                column![container(
                    text(messages.text("section.advanced_note"))
                        .size(12)
                        .style(|t| text::Style {
                            color: Some(theme::note_color(t)),
                        }),
                )
                .padding([0, 4]),]
                .spacing(8);

            if let Some(n) = note {
                inner = inner.push(
                    container(text(n.to_string()).size(12).style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }))
                    .padding([0, 4]),
                );
            }

            // Group rows into advanced_perf and advanced_lpwr cards in presentation order.
            let mut current_group: Option<&'static str> = None;
            let mut bucket: Vec<&Value> = Vec::new();
            for &field in rows {
                let grp = advanced_group(field);
                if current_group.is_some() && current_group != Some(grp) {
                    if let Some(g) = current_group {
                        inner = inner
                            .push(container(text(messages.text(&format!("section.{g}"))).size(13)).padding([2, 4]));
                        inner = inner.push(self.editable_card(doc, &bucket));
                    }
                    bucket.clear();
                }
                current_group = Some(grp);
                bucket.push(field);
            }
            if let Some(g) = current_group {
                if !bucket.is_empty() {
                    inner =
                        inner.push(container(text(messages.text(&format!("section.{g}"))).size(13)).padding([2, 4]));
                    inner = inner.push(self.editable_card(doc, &bucket));
                }
            }
            col = col.push(inner);
        }
        col.into()
    }

    fn editable_card<'a>(&'a self, doc: &'a Document, rows: &[&'a Value]) -> Element<'a, Message> {
        let mut card_col = column![].spacing(4).width(Length::Fill);
        for field in rows {
            card_col = card_col.push(self.editable_row(doc, field));
        }
        card_col.into()
    }

    fn editable_row<'a>(&'a self, doc: &'a Document, field: &'a Value) -> Element<'a, Message> {
        let messages = self.messages();
        let key = field.get("key").and_then(Value::as_str).unwrap_or("");
        let (title, experimental) = row_title(field, self.language);
        let units = display_units(field);
        let row_state = self.row_states.get(key).cloned().unwrap_or_else(RowValidation::default);
        let value_str = self.entry_texts.get(key).map(String::as_str).unwrap_or("");

        // Left metadata column
        let mut title_line = row![text(title).size(13).font(theme::FONT_SEMIBOLD)]
            .spacing(8)
            .align_y(Alignment::Center);
        if experimental {
            title_line = title_line.push(
                container(
                    text(messages.text("badge.experimental"))
                        .size(10)
                        .style(|t| text::Style {
                            color: Some(theme::badge_text_color(t)),
                        }),
                )
                .padding([2, 7])
                .style(theme::badge_style),
            );
        }

        let mut sub_parts = Vec::new();
        if per_chip(field) {
            sub_parts.push(messages.text("original_per_chip").to_string());
        } else {
            let current_disp = field.get("current").and_then(|c| to_display(field, c));
            let val_text = value_text_decimal(field, current_disp, self.language).unwrap_or_default();
            sub_parts.push(
                messages
                    .format("original", &[("value", &val_text), ("units", &units)])
                    .trim_end()
                    .to_string(),
            );
        }
        if let Some(win) = windows_value(field, field.get("current")) {
            sub_parts.push(messages.format("windows_equivalent", &[("value", &win)]));
        }
        if let Some(lin) = linux_value(field, field.get("current")) {
            sub_parts.push(messages.format("linux_equivalent", &[("value", &lin)]));
        }

        let mut left = column![
            title_line,
            text(sub_parts.join(" · ")).size(11).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }),
        ]
        .spacing(3)
        .width(Length::Fill);

        let report_fields = doc
            .report
            .get("fields")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let family = doc
            .report
            .get("architecture")
            .and_then(|a| a.get("family"))
            .and_then(Value::as_str);

        for note in field_notes(field, report_fields, family, self.language) {
            left = left.push(text(note).size(11).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }));
        }

        // Right control widget: FlagSwitch (toggler + state label) or numeric text_input
        let is_flag = field.get("units").and_then(Value::as_str) == Some("flag");
        let key_owned = key.to_string();
        let control_widget: Element<'_, Message> = if is_flag {
            let active = value_str.trim() == "1";
            let is_stock_off = field.get("switch").and_then(Value::as_str) == Some("stock-off");
            let state_label = if active {
                messages.text(if is_stock_off { "flag_stock" } else { "flag_on" })
            } else {
                messages.text("flag_off")
            };
            let tgl = toggler(active).size(20);
            let tgl = if row_state.disabled {
                tgl
            } else {
                tgl.on_toggle(move |v| Message::FieldFlagToggled(key_owned.clone(), v))
            };
            row![
                tgl,
                text(state_label)
                    .size(12)
                    .width(Length::Fixed(72.0))
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            let mut input = text_input("", value_str)
                .align_x(Horizontal::Right)
                .size(13)
                .width(Length::Fixed(108.0));
            if !row_state.disabled {
                let k_in = key_owned.clone();
                input = input
                    .on_input(move |v| Message::FieldTextChanged(k_in.clone(), v))
                    .on_submit(Message::VerifyNowRequested);
            }
            if row_state.invalid {
                input = input.style(theme::error_text_input_style);
            }
            row![
                input,
                text(units).size(12).width(Length::Fixed(40.0)).style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        };

        let mut row_col = column![row![left, control_widget].spacing(12).align_y(Alignment::Center),]
            .spacing(4)
            .width(Length::Fill);

        if !row_state.delta_text.is_empty() {
            let delta_el = if row_state.is_error {
                text(row_state.delta_text)
                    .size(12)
                    .width(Length::Fill)
                    .align_x(Horizontal::Right)
                    .style(|t| text::Style {
                        color: Some(theme::danger_color(t)),
                    })
            } else {
                text(row_state.delta_text)
                    .size(12)
                    .width(Length::Fill)
                    .align_x(Horizontal::Right)
                    .style(|t| text::Style {
                        color: Some(theme::delta_color(t)),
                    })
            };
            row_col = row_col.push(delta_el);
        }

        if let Some(shunt_note) = row_state.shunt_note {
            row_col = row_col.push(
                text(shunt_note)
                    .size(11)
                    .width(Length::Fill)
                    .align_x(Horizontal::Right)
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            );
        }

        if let Some(dep_note) = row_state.dependency_note {
            row_col = row_col.push(text(dep_note).size(11).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }));
        }

        let stripe_color = if row_state.invalid {
            Color::from_rgb8(0xE5, 0x48, 0x4D)
        } else if row_state.changed {
            Color::from_rgb8(0x35, 0x84, 0xE4)
        } else {
            Color::TRANSPARENT
        };

        let styled_body = row![
            container(space().width(3).height(Length::Fill)).style(theme::accent_stripe_style(stripe_color)),
            container(row_col).padding([10, 14]).width(Length::Fill),
        ]
        .width(Length::Fill);

        container(styled_body)
            .width(Length::Fill)
            .style(if row_state.invalid {
                theme::row_invalid_style
            } else if row_state.changed {
                theme::row_changed_style
            } else {
                theme::row_normal_style
            })
            .into()
    }

    fn readonly_section<'a>(&'a self, readonly: &[&'a Value]) -> Element<'a, Message> {
        let messages = self.messages();
        let arrow = if self.readonly_expanded { "▾" } else { "▸" };
        let count_str = readonly.len().to_string();
        let heading = messages.format("section.readonly", &[("count", &count_str)]);

        let header = button(
            row![text(arrow).size(13), text(heading).size(14)]
                .spacing(6)
                .align_y(Alignment::Center),
        )
        .style(theme::menu_item_button_style)
        .padding([6, 8])
        .width(Length::Fill)
        .on_press(Message::ToggleReadonlySection);

        let mut col = column![header].spacing(6);
        if self.readonly_expanded {
            let mut box_col = column![].spacing(4).width(Length::Fill);
            for field in readonly {
                box_col = box_col.push(self.readonly_row(field));
            }
            col = col.push(box_col);
        }
        col.into()
    }

    fn readonly_row<'a>(&'a self, field: &'a Value) -> Element<'a, Message> {
        let messages = self.messages();
        let key = field.get("key").and_then(Value::as_str).unwrap_or("");
        let (title, _) = row_title(field, self.language);
        let disp = field.get("current").and_then(|c| to_display(field, c));
        let value = value_text_decimal(field, disp, self.language);
        let raw_units = field.get("units").and_then(Value::as_str).unwrap_or("");
        let units = if value.is_some() && !matches!(raw_units, "unknown" | "index") {
            display_units(field)
        } else {
            String::new()
        };
        let shown = match value {
            Some(v) => format!("{v} {units}").trim().to_string(),
            None => messages
                .text(if per_chip(field) { "per_chip_value" } else { "unknown" })
                .to_string(),
        };

        let mut col = column![
            row![
                text(title).size(13).width(Length::Fill),
                text(shown).size(12).style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            text(read_only_reason(field, self.language))
                .size(11)
                .style(|t| text::Style {
                    color: Some(theme::note_color(t)),
                }),
        ]
        .spacing(3);

        if let Some(shunt_note) = self.readonly_shunt_notes.get(key) {
            col = col.push(
                text(shunt_note)
                    .size(11)
                    .width(Length::Fill)
                    .align_x(Horizontal::Right)
                    .style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    }),
            );
        }

        container(col)
            .padding([10, 16])
            .width(Length::Fill)
            .style(theme::row_normal_style)
            .into()
    }

    fn bottom_bar(&self) -> Element<'_, Message> {
        let messages = self.messages();

        let status_prefix = if self.busy || self.verifying { "⟳ " } else { "" };
        let status_display = format!("{status_prefix}{}", self.status_text);
        let status_widget = match self.status_tone {
            StatusTone::Error => text(status_display).size(12).style(|t| text::Style {
                color: Some(theme::danger_color(t)),
            }),
            StatusTone::Ok => text(status_display).size(12).style(|t| text::Style {
                color: Some(theme::ok_color(t)),
            }),
            StatusTone::Normal => text(status_display).size(12),
        };

        let mut status_row = row![status_widget.width(Length::Fill)]
            .spacing(8)
            .align_y(Alignment::Center);

        if self.status_error_code.is_some() {
            let copy_label = match self.language {
                Language::En => "Copy error",
                Language::Es => "Copiar error",
            };
            status_row = status_row.push(
                button(text(copy_label).size(11))
                    .style(theme::secondary_button_style)
                    .padding([3, 8])
                    .on_press(Message::CopyToClipboard(self.status_text.clone())),
            );
        }

        let mut changes_col = column![].spacing(4).width(Length::Fill);
        if self.change_list.is_empty() {
            changes_col = changes_col.push(text(messages.text("live_none")).size(12).style(|t| text::Style {
                color: Some(theme::note_color(t)),
            }));
        } else {
            for item in &self.change_list {
                let before = Self::format_change_display(&item.before);
                let after = Self::format_change_display(&item.after);
                let val = format!("{before} → {after} {}", item.units).trim_end().to_string();
                let val_el = if self.change_list_checking {
                    text(val).size(12).style(|t| text::Style {
                        color: Some(theme::note_color(t)),
                    })
                } else {
                    text(val).size(12)
                };
                changes_col = changes_col.push(
                    row![text(&item.title).size(12).width(Length::Fill), val_el,]
                        .spacing(12)
                        .align_y(Alignment::Center),
                );
            }
        }

        let changes_box = container(scrollable(changes_col).style(theme::scrollable_style))
            .max_height(145.0)
            .width(Length::Fill);

        let mut reset_btn = button(text(messages.text("reset")).size(13))
            .style(theme::secondary_button_style)
            .padding([7, 14]);
        if self.can_reset() {
            reset_btn = reset_btn.on_press(Message::ResetRequested);
        }

        let mut import_btn = button(text(messages.text("import")).size(13))
            .style(theme::secondary_button_style)
            .padding([7, 14]);
        if self.can_import() {
            import_btn = import_btn.on_press(Message::ChooseImportRom);
        }

        let mut save_btn = button(text(messages.text("save")).size(13))
            .style(theme::primary_button_style)
            .padding([7, 16]);
        if self.can_save() {
            save_btn = save_btn.on_press(Message::SaveRequested);
        }

        let actions = row![reset_btn, import_btn, space().width(Length::Fill), save_btn,]
            .spacing(10)
            .align_y(Alignment::Center);

        container(column![status_row, changes_box, actions].spacing(8))
            .padding([10, 18])
            .width(Length::Fill)
            .style(theme::bottom_bar_style)
            .into()
    }
}

fn modal_overlay<'a>(card: Element<'a, Message>, on_backdrop_click: Message) -> Element<'a, Message> {
    mouse_area(
        container(mouse_area(card).on_press(Message::Noop))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .padding(24)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::modal_backdrop_style),
    )
    .on_press(on_backdrop_click)
    .into()
}
