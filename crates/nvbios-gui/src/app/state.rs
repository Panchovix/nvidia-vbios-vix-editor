//! Application state, messages, keyboard routing, debounced live verification, and async tasks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iced::keyboard::key::Named;
use iced::keyboard::{Event as KeyEvent, Key};
use iced::{clipboard, event, system, theme as iced_theme, window, Event, Subscription, Task, Theme};
use rust_decimal::Decimal;
use serde_json::Value;

use vbios_core::editor::types::FieldRegistry;
use vbios_core::editor::IMPORT_SECTIONS;
use vbios_core::errors::VbiosError;

use crate::app::theme::{dark_theme, light_theme, resolve_iced_theme};
use crate::arguments::{resolve_file_dialog, GuiArgs, ThemeMode};
use crate::controller::{
    compare_memory, controls, fields_by_key, import_from_with_registry, loader_messages, memory_view,
    open_document_with_registry, save_document, stage_document_with_registry, Controller, Document,
};
use crate::file_pickers::{
    pick_open_system, pick_save_system, BrowserSortColumn, FileBrowserMode, FileBrowserState, PathModalMode,
    PathModalState, SystemDialogOutcome,
};
use crate::i18n::{Language, Messages};
use crate::presentation::{
    change_rows, change_value, classify_number, dependency_reason, display_units, fan_channel_reason, fan_curve_hint,
    import_summary, linux_value, number_decimal, opt_in_field_keys, parse_number, per_chip, row_title, section_order,
    shunt_real, shunt_scaled, technical_field_keys, to_display, to_stored, windows_value, zero_rpm_channels_hint,
    ChangeDisplayValue, ChangeRow, SummaryKind,
};

/// Typing pause (milliseconds) before rebuilding and verifying the staged copy.
pub const LIVE_DELAY_MS: u64 = 350;
/// Default window width matching the GTK4 editor layout.
pub const WINDOW_WIDTH: f32 = 760.0;
/// Default window height matching the GTK4 editor layout.
pub const WINDOW_HEIGHT: f32 = 920.0;
/// Maximum scroll height of the import summary dialog body.
pub const IMPORT_SUMMARY_HEIGHT: f32 = 280.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Normal,
    Ok,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogPurpose {
    OpenRom,
    SaveCopy,
    CompareMemory,
    ImportRom,
}

#[derive(Debug, Clone, Default)]
pub struct RowValidation {
    pub changed: bool,
    pub invalid: bool,
    pub delta_text: String,
    pub is_error: bool,
    pub dependency_note: Option<String>,
    pub shunt_note: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone)]
pub struct VerifyErrorState {
    pub invalid_keys: BTreeSet<String>,
    pub owner: Option<String>,
    pub bounds: Option<Value>,
    pub error_code: Option<String>,
    pub channels_hint: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct MemoryUiState {
    pub original_id: u64,
    pub expanded: bool,
    pub raw_expanded: bool,
    pub reading: bool,
    pub report: Option<Value>,
    pub comparing: bool,
    pub comparison: Option<Value>,
    pub compare_error: Option<String>,
}

impl MemoryUiState {
    pub fn new(original_id: u64) -> Self {
        Self {
            original_id,
            expanded: false,
            raw_expanded: false,
            reading: false,
            report: None,
            comparing: false,
            comparison: None,
            compare_error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportModalState {
    pub source_path: PathBuf,
    pub selected_sections: BTreeMap<String, bool>,
    pub include_opt_in: bool,
    pub running: bool,
    pub done: bool,
    pub job_id: Option<u64>,
    pub summary_lines: Vec<(String, SummaryKind)>,
}

impl ImportModalState {
    pub fn new(source_path: PathBuf) -> Self {
        let mut selected_sections = BTreeMap::new();
        for &sec in IMPORT_SECTIONS {
            selected_sections.insert(sec.to_string(), false);
        }
        Self {
            source_path,
            selected_sections,
            include_opt_in: false,
            running: false,
            done: false,
            job_id: None,
            summary_lines: Vec::new(),
        }
    }

    pub fn any_section_selected(&self) -> bool {
        self.selected_sections.values().any(|&v| v)
    }

    pub fn chosen_sections(&self) -> Vec<String> {
        IMPORT_SECTIONS
            .iter()
            .filter(|&&s| self.selected_sections.get(s).copied().unwrap_or(false))
            .map(|&s| s.to_string())
            .collect()
    }
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    None,
    FileBrowser(FileBrowserState),
    PathEntry(PathModalState),
    Import(ImportModalState),
}

#[derive(Debug, Clone)]
pub enum Message {
    // Header & file options
    OpenRequested,
    SaveRequested,
    OpenBuiltinRequested,
    SaveBuiltinRequested,
    OpenPathRequested,
    SavePathRequested,
    ToggleFileMenu,
    CloseFileMenu,
    ThemeSelected(ThemeMode),
    LanguageSelected(Language),
    QuitRequested,

    // System file dialog completion
    SystemDialogFinished {
        purpose: DialogPurpose,
        expected_doc_id: Option<u64>,
        outcome: SystemDialogOutcome,
    },

    // Built-in file browser modal
    BrowserGoUp,
    BrowserPathBarChanged(String),
    BrowserPathBarSubmit,
    BrowserSelectEntry(usize),
    BrowserSortBy(BrowserSortColumn),
    BrowserFilenameChanged(String),
    BrowserToggleRomFilter(bool),
    BrowserToggleHidden(bool),
    BrowserAccept,
    BrowserCancel,

    // Open/Save by path modal
    PathInputChanged(String),
    PathAccept,
    PathCancel,

    // Document I/O
    OpenRomPath(PathBuf),
    DocumentLoaded {
        generation: u64,
        result: Result<Document, VbiosError>,
    },
    SaveToPath {
        path: PathBuf,
        expected_doc_id: u64,
    },
    DocumentSaved {
        generation: u64,
        result: Result<Document, VbiosError>,
    },

    // Live editing & debounced verification
    FieldTextChanged(String, String),
    FieldFlagToggled(String, bool),
    VerifyNowRequested,
    DebounceElapsed {
        generation: u64,
        input_revision: u64,
    },
    VerificationFinished {
        generation: u64,
        input_revision: u64,
        result: Result<Document, VbiosError>,
    },
    ResetRequested,

    // Options & collapsible sections
    ToggleShowAdvanced(bool),
    ShuntTextChanged(String),
    ShuntStep(i32),
    ToggleAdvancedSection,
    ToggleReadonlySection,

    // Read-only memory view
    ToggleMemorySection,
    MemoryLoaded {
        original_id: u64,
        result: Result<Value, VbiosError>,
    },
    ToggleMemoryRaw,
    ChooseMemoryCompare,
    CompareMemoryPath(PathBuf),
    MemoryCompared {
        original_id: u64,
        result: Result<Value, VbiosError>,
    },

    // Import from ROM modal
    ChooseImportRom,
    OpenImportDialog(PathBuf),
    ImportSectionToggled(String, bool),
    ImportOptInToggled(bool),
    ImportConfirm,
    ImportFinished {
        job_id: u64,
        expected_original_id: u64,
        result: Result<Value, VbiosError>,
    },
    ImportClose,

    // Clipboard, keyboard & system theme
    CopyToClipboard(String),
    KeyboardEvent(KeyEvent),
    SystemThemeChanged(iced_theme::Mode),
    Noop,
}

/// Filters runtime events down to unhandled global keyboard shortcuts (`Escape` and `Ctrl`/Cmd +
/// `O`/`Shift+O`/`S`/`Shift+S`/`Enter`/`R`/`I`/`Q`). Ignoring `KeyReleased`, `ModifiersChanged`,
/// and plain typing avoids firing redundant `update()`/`view()`/`theme()` passes on every keystroke.
pub fn filter_shortcut_event(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    if status != event::Status::Ignored {
        return None;
    }
    let Event::Keyboard(key_event) = event else {
        return None;
    };
    let KeyEvent::KeyPressed { ref key, modifiers, .. } = key_event else {
        return None;
    };
    let is_shortcut = matches!(key, Key::Named(Named::Escape))
        || (modifiers.command()
            && match key {
                Key::Named(Named::Enter) => true,
                Key::Character(c) => matches!(c.as_str(), "o" | "O" | "s" | "S" | "r" | "R" | "i" | "I" | "q" | "Q"),
                _ => false,
            });
    is_shortcut.then_some(Message::KeyboardEvent(key_event))
}

/// Full offline NVIDIA VBIOS editor GUI application state.
pub struct EditorApp {
    pub language: Language,
    pub theme_mode: ThemeMode,
    resolved_theme: Theme,
    pub file_dialog_mode: &'static str,
    pub controller: Controller,
    cached_doc_original_id: Option<u64>,
    cached_controls: Vec<Value>,
    cached_fields_by_key: BTreeMap<String, Value>,
    cached_has_editable: bool,
    pub busy: bool,
    pub saving: bool,
    pub dirty: bool,
    pub verifying: bool,
    pub quiet_verify: bool,
    pub status_text: String,
    pub status_tone: StatusTone,
    pub status_error_code: Option<String>,
    pub show_advanced: bool,
    pub shunt_text: String,
    pub shunt_invalid: bool,
    pub advanced_expanded: bool,
    pub readonly_expanded: bool,
    pub file_menu_open: bool,
    pub entry_texts: BTreeMap<String, String>,
    pub hidden_texts: BTreeMap<String, String>,
    pub parked_texts: BTreeMap<String, String>,
    pub visible_fields: Vec<Value>,
    pub last_verify_error: Option<VerifyErrorState>,
    pub row_states: BTreeMap<String, RowValidation>,
    pub readonly_shunt_notes: BTreeMap<String, String>,
    pub change_list: Vec<ChangeRow>,
    pub change_list_checking: bool,
    pub memory: Option<MemoryUiState>,
    pub active_modal: ActiveModal,
    pub active_import_job: Option<u64>,
    import_job_seq: u64,
    pub last_import_lines: Vec<(String, SummaryKind)>,
    pub pending_system_dialog: bool,
    debounce_seq: u64,
    debounce_token: Arc<AtomicU64>,
}

impl EditorApp {
    /// Creates the GUI application from parsed CLI arguments and returns any startup load task.
    pub fn boot(args: GuiArgs) -> (Self, Task<Message>) {
        let initial_rom = args.rom.clone();
        let mut app = Self::new_internal(args, None);
        let task = match initial_rom {
            Some(path) => app.start_open_path(PathBuf::from(path)),
            None => Task::none(),
        };
        (app, task)
    }

    /// Creates the GUI application without triggering startup I/O (ideal for headless tests).
    pub fn new(args: GuiArgs) -> Self {
        Self::new_internal(args, None)
    }

    /// Creates the GUI application backed by an explicit [`FieldRegistry`] (for synthetic tests).
    pub fn with_registry(args: GuiArgs, registry: FieldRegistry) -> Self {
        Self::new_internal(args, Some(registry))
    }

    fn new_internal(args: GuiArgs, registry: Option<FieldRegistry>) -> Self {
        let file_dialog_mode = resolve_file_dialog(args.file_dialog.as_str(), None).unwrap_or("system");
        let messages = Messages::new(args.lang);
        let controller = match registry {
            Some(reg) => Controller::with_registry(reg),
            None => Controller::new(),
        };
        Self {
            language: args.lang,
            theme_mode: args.theme,
            resolved_theme: resolve_iced_theme(args.theme),
            file_dialog_mode,
            controller,
            cached_doc_original_id: None,
            cached_controls: Vec::new(),
            cached_fields_by_key: BTreeMap::new(),
            cached_has_editable: false,
            busy: false,
            saving: false,
            dirty: false,
            verifying: false,
            quiet_verify: false,
            status_text: messages.text("ready_help").to_string(),
            status_tone: StatusTone::Normal,
            status_error_code: None,
            show_advanced: false,
            shunt_text: "1".to_string(),
            shunt_invalid: false,
            advanced_expanded: false,
            readonly_expanded: false,
            file_menu_open: false,
            entry_texts: BTreeMap::new(),
            hidden_texts: BTreeMap::new(),
            parked_texts: BTreeMap::new(),
            visible_fields: Vec::new(),
            last_verify_error: None,
            row_states: BTreeMap::new(),
            readonly_shunt_notes: BTreeMap::new(),
            change_list: Vec::new(),
            change_list_checking: false,
            memory: None,
            active_modal: ActiveModal::None,
            active_import_job: None,
            import_job_seq: 0,
            last_import_lines: Vec::new(),
            pending_system_dialog: false,
            debounce_seq: 0,
            debounce_token: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn messages(&self) -> Messages {
        Messages::new(self.language)
    }

    pub fn title(&self) -> String {
        self.messages().text("window_title").to_string()
    }

    pub fn theme(&self) -> Theme {
        self.resolved_theme.clone()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let shortcuts = event::listen_with(filter_shortcut_event);
        if self.theme_mode == ThemeMode::Auto {
            Subscription::batch([shortcuts, system::theme_changes().map(Message::SystemThemeChanged)])
        } else {
            shortcuts
        }
    }

    pub fn document(&self) -> Option<&Document> {
        self.controller.document.as_ref()
    }

    fn refresh_document_cache(&mut self) {
        match &self.controller.document {
            Some(doc) if self.cached_doc_original_id == Some(doc.original_id) => {}
            Some(doc) => {
                let all = controls(&doc.report);
                let has_editable = all
                    .iter()
                    .any(|f| f.get("editable").and_then(Value::as_bool) == Some(true));
                let by_key = fields_by_key(all.clone());
                self.cached_controls = all;
                self.cached_fields_by_key = by_key;
                self.cached_has_editable = has_editable;
                self.cached_doc_original_id = Some(doc.original_id);
            }
            None => {
                self.cached_controls.clear();
                self.cached_fields_by_key.clear();
                self.cached_has_editable = false;
                self.cached_doc_original_id = None;
            }
        }
    }

    pub fn can_save(&self) -> bool {
        !self.busy
            && !self.verifying
            && !self.dirty
            && self
                .controller
                .document
                .as_ref()
                .is_some_and(|doc| doc.staged.is_some())
    }

    pub fn has_editable_fields(&self) -> bool {
        let Some(doc) = &self.controller.document else {
            return false;
        };
        if self.cached_doc_original_id == Some(doc.original_id) {
            return self.cached_has_editable;
        }
        controls(&doc.report)
            .iter()
            .any(|f| f.get("editable").and_then(Value::as_bool) == Some(true))
    }

    pub fn can_import(&self) -> bool {
        !self.busy && self.has_editable_fields() && self.active_import_job.is_none()
    }

    pub fn can_reset(&self) -> bool {
        self.controller.document.is_some() && !self.saving
    }

    /// Plain text of the bottom change list (matching `app.py::preview_text`).
    pub fn preview_text(&self) -> String {
        if self.change_list.is_empty() {
            return self.messages().text("live_none").to_string();
        }
        self.change_list
            .iter()
            .map(|row| {
                let before = row.before.as_number_text().unwrap_or_else(|| "None".to_string());
                let after = row.after.as_number_text().unwrap_or_else(|| "None".to_string());
                let value = format!("{before} → {after} {}", row.units).trim_end().to_string();
                format!("{}\n{value}", row.title)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Installs an already-constructed immutable [`Document`] directly (useful in tests and after
    /// `DocumentLoaded`).
    pub fn install_opened_document(&mut self, mut doc: Document) {
        self.cancel_verify();
        let gen = self.controller.next_generation();
        self.controller.input_revision = 0;
        doc.generation = gen;
        doc.input_revision = 0;
        let orig_id = doc.original_id;
        self.controller.document = Some(doc);
        self.refresh_document_cache();
        self.busy = false;
        self.saving = false;
        self.dirty = false;
        self.last_verify_error = None;
        self.hidden_texts.clear();
        self.parked_texts.clear();
        self.advanced_expanded = false;
        self.readonly_expanded = false;
        self.memory = Some(MemoryUiState::new(orig_id));
        self.rebuild_visible_fields(BTreeMap::new());
        self.status_tone = StatusTone::Normal;
        self.status_error_code = None;
        self.status_text = self.messages().text("loaded").to_string();
        self.refresh_ui(false);
    }

    /// Synchronous helper for verifying current pending inputs immediately (used in tests without an
    /// async runtime).
    pub fn verify_now_sync(&mut self) {
        let Some(doc) = self.controller.document.clone() else {
            return;
        };
        let gen = self.controller.generation;
        let rev = self.controller.input_revision;
        if self.has_unparseable_visible_inputs() {
            self.verifying = false;
            self.status_tone = StatusTone::Error;
            self.status_error_code = None;
            self.status_text = self.messages().text("fix_fields").to_string();
            return;
        }
        let values = self.collect_stored_values();
        let res = stage_document_with_registry(Some(&doc), &values, self.controller.registry());
        let _ = self.handle_verification_finished(gen, rev, res);
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenRequested => {
                self.file_menu_open = false;
                self.open_dialog_for(DialogPurpose::OpenRom)
            }
            Message::SaveRequested => {
                self.file_menu_open = false;
                self.open_dialog_for(DialogPurpose::SaveCopy)
            }
            Message::OpenBuiltinRequested => {
                self.file_menu_open = false;
                self.open_builtin_browser(FileBrowserMode::Open);
                Task::none()
            }
            Message::SaveBuiltinRequested => {
                self.file_menu_open = false;
                self.open_builtin_browser(FileBrowserMode::Save);
                Task::none()
            }
            Message::OpenPathRequested => {
                self.file_menu_open = false;
                self.open_path_modal(PathModalMode::Open);
                Task::none()
            }
            Message::SavePathRequested => {
                self.file_menu_open = false;
                self.open_path_modal(PathModalMode::Save);
                Task::none()
            }
            Message::ToggleFileMenu => {
                self.file_menu_open = !self.file_menu_open;
                Task::none()
            }
            Message::CloseFileMenu => {
                self.file_menu_open = false;
                Task::none()
            }
            Message::ThemeSelected(mode) => {
                self.theme_mode = mode;
                self.resolved_theme = resolve_iced_theme(mode);
                self.file_menu_open = false;
                Task::none()
            }
            Message::LanguageSelected(lang) => {
                self.language = lang;
                self.file_menu_open = false;
                if self.controller.document.is_none() && self.status_tone == StatusTone::Normal {
                    self.status_text = self.messages().text("ready_help").to_string();
                }
                self.refresh_ui(false);
                Task::none()
            }
            Message::QuitRequested => iced::exit(),

            Message::SystemDialogFinished {
                purpose,
                expected_doc_id,
                outcome,
            } => {
                self.pending_system_dialog = false;
                match outcome {
                    SystemDialogOutcome::Selected(path) => match purpose {
                        DialogPurpose::OpenRom => self.start_open_path(path),
                        DialogPurpose::SaveCopy => {
                            if let Some(doc_id) = expected_doc_id {
                                self.accept_save_path(path, doc_id)
                            } else {
                                Task::none()
                            }
                        }
                        DialogPurpose::CompareMemory => self.start_compare_memory(path),
                        DialogPurpose::ImportRom => {
                            self.open_import_modal(path);
                            Task::none()
                        }
                    },
                    SystemDialogOutcome::Cancelled => Task::none(),
                    SystemDialogOutcome::Unavailable(_) => {
                        let mode = match purpose {
                            DialogPurpose::OpenRom => FileBrowserMode::Open,
                            DialogPurpose::SaveCopy => FileBrowserMode::Save,
                            DialogPurpose::CompareMemory => FileBrowserMode::CompareMemory,
                            DialogPurpose::ImportRom => FileBrowserMode::ImportRom,
                        };
                        self.open_builtin_browser(mode);
                        Task::none()
                    }
                }
            }

            // Built-in file browser
            Message::BrowserGoUp => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.go_up();
                }
                Task::none()
            }
            Message::BrowserPathBarChanged(val) => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.path_bar = val;
                }
                Task::none()
            }
            Message::BrowserPathBarSubmit => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.submit_path_bar();
                }
                Task::none()
            }
            Message::BrowserSelectEntry(idx) => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.select_entry(idx);
                }
                Task::none()
            }
            Message::BrowserSortBy(col) => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.toggle_sort(col);
                }
                Task::none()
            }
            Message::BrowserFilenameChanged(val) => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.filename = val;
                    browser.error = None;
                }
                Task::none()
            }
            Message::BrowserToggleRomFilter(only_rom) => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.set_rom_filter(only_rom);
                }
                Task::none()
            }
            Message::BrowserToggleHidden(show) => {
                if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    browser.set_show_hidden(show);
                }
                Task::none()
            }
            Message::BrowserAccept => {
                let outcome = if let ActiveModal::FileBrowser(browser) = &mut self.active_modal {
                    let mode = browser.mode;
                    let expected_doc_id = browser.expected_doc_id;
                    browser.accept().ok().map(|p| (mode, expected_doc_id, p))
                } else {
                    None
                };
                if let Some((mode, expected_doc_id, path)) = outcome {
                    self.active_modal = ActiveModal::None;
                    match mode {
                        FileBrowserMode::Open => self.start_open_path(path),
                        FileBrowserMode::Save => {
                            if let Some(doc_id) = expected_doc_id {
                                self.accept_save_path(path, doc_id)
                            } else {
                                Task::none()
                            }
                        }
                        FileBrowserMode::CompareMemory => self.start_compare_memory(path),
                        FileBrowserMode::ImportRom => {
                            self.open_import_modal(path);
                            Task::none()
                        }
                    }
                } else {
                    Task::none()
                }
            }
            Message::BrowserCancel => {
                if matches!(self.active_modal, ActiveModal::FileBrowser(_)) {
                    self.active_modal = ActiveModal::None;
                }
                Task::none()
            }

            // Explicit path modal
            Message::PathInputChanged(val) => {
                if let ActiveModal::PathEntry(modal) = &mut self.active_modal {
                    modal.input = val;
                    modal.error = false;
                }
                Task::none()
            }
            Message::PathAccept => {
                let outcome = if let ActiveModal::PathEntry(modal) = &mut self.active_modal {
                    let mode = modal.mode;
                    let expected_doc_id = modal.expected_doc_id;
                    modal.validate().ok().map(|p| (mode, expected_doc_id, p))
                } else {
                    None
                };
                if let Some((mode, expected_doc_id, path)) = outcome {
                    self.active_modal = ActiveModal::None;
                    match mode {
                        PathModalMode::Open => self.start_open_path(path),
                        PathModalMode::Save => {
                            if let Some(doc_id) = expected_doc_id {
                                self.accept_save_path(path, doc_id)
                            } else {
                                Task::none()
                            }
                        }
                    }
                } else {
                    Task::none()
                }
            }
            Message::PathCancel => {
                if matches!(self.active_modal, ActiveModal::PathEntry(_)) {
                    self.active_modal = ActiveModal::None;
                }
                Task::none()
            }

            // Document I/O
            Message::OpenRomPath(path) => self.start_open_path(path),
            Message::DocumentLoaded { generation, result } => self.handle_document_loaded(generation, result),
            Message::SaveToPath { path, expected_doc_id } => self.accept_save_path(path, expected_doc_id),
            Message::DocumentSaved { generation, result } => self.handle_document_saved(generation, result),

            // Live editing
            Message::FieldTextChanged(key, value) => self.handle_input_changed(key, value),
            Message::FieldFlagToggled(key, active) => {
                self.handle_input_changed(key, if active { "1" } else { "0" }.to_string())
            }
            Message::VerifyNowRequested => {
                if self.controller.document.is_none() || self.busy {
                    return Task::none();
                }
                self.dirty = true;
                self.last_verify_error = None;
                self.controller.bump_input_revision();
                self.schedule_verify(0, false)
            }
            Message::DebounceElapsed {
                generation,
                input_revision,
            } => self.handle_debounce_elapsed(generation, input_revision),
            Message::VerificationFinished {
                generation,
                input_revision,
                result,
            } => self.handle_verification_finished(generation, input_revision, result),
            Message::ResetRequested => {
                self.handle_reset();
                Task::none()
            }

            // Options & collapsible sections
            Message::ToggleShowAdvanced(active) => {
                self.handle_advanced_toggled(active);
                Task::none()
            }
            Message::ShuntTextChanged(val) => {
                self.shunt_text = val;
                self.update_shunt_notes();
                Task::none()
            }
            Message::ShuntStep(delta) => {
                let current = parse_number(&self.shunt_text)
                    .and_then(|d| i32::try_from(d.round()).ok())
                    .unwrap_or(1);
                let next = (current + delta).clamp(1, 10);
                self.shunt_text = next.to_string();
                self.update_shunt_notes();
                Task::none()
            }
            Message::ToggleAdvancedSection => {
                self.advanced_expanded = !self.advanced_expanded;
                Task::none()
            }
            Message::ToggleReadonlySection => {
                self.readonly_expanded = !self.readonly_expanded;
                Task::none()
            }

            // Memory view
            Message::ToggleMemorySection => self.handle_toggle_memory(),
            Message::MemoryLoaded { original_id, result } => {
                if let Some(mem) = &mut self.memory {
                    if mem.original_id == original_id {
                        mem.reading = false;
                        mem.report = Some(match result {
                            Ok(report) => report,
                            Err(err) => serde_json::json!({
                                "status": "unrecognized",
                                "reason": err.message,
                            }),
                        });
                    }
                }
                Task::none()
            }
            Message::ToggleMemoryRaw => {
                if let Some(mem) = &mut self.memory {
                    mem.raw_expanded = !mem.raw_expanded;
                }
                Task::none()
            }
            Message::ChooseMemoryCompare => {
                if self.memory.as_ref().and_then(|m| m.report.as_ref()).is_some() {
                    self.open_dialog_for(DialogPurpose::CompareMemory)
                } else {
                    Task::none()
                }
            }
            Message::CompareMemoryPath(path) => self.start_compare_memory(path),
            Message::MemoryCompared { original_id, result } => {
                let err_msg = result.as_ref().err().map(|e| self.format_error_text(e).1);
                if let Some(mem) = &mut self.memory {
                    if mem.original_id == original_id {
                        mem.comparing = false;
                        match result {
                            Ok(cmp) => {
                                mem.comparison = Some(cmp);
                                mem.compare_error = None;
                            }
                            Err(_) => {
                                mem.comparison = None;
                                mem.compare_error = err_msg;
                            }
                        }
                    }
                }
                Task::none()
            }

            // Import from ROM
            Message::ChooseImportRom => {
                if self.can_import() {
                    self.open_dialog_for(DialogPurpose::ImportRom)
                } else {
                    Task::none()
                }
            }
            Message::OpenImportDialog(path) => {
                self.open_import_modal(path);
                Task::none()
            }
            Message::ImportSectionToggled(section, checked) => {
                if let ActiveModal::Import(modal) = &mut self.active_modal {
                    if !modal.running && !modal.done {
                        modal.selected_sections.insert(section, checked);
                    }
                }
                Task::none()
            }
            Message::ImportOptInToggled(checked) => {
                if let ActiveModal::Import(modal) = &mut self.active_modal {
                    if !modal.running && !modal.done {
                        modal.include_opt_in = checked;
                    }
                }
                Task::none()
            }
            Message::ImportConfirm => self.start_import_job(),
            Message::ImportFinished {
                job_id,
                expected_original_id,
                result,
            } => self.handle_import_finished(job_id, expected_original_id, result),
            Message::ImportClose => {
                if let ActiveModal::Import(modal) = &self.active_modal {
                    if modal.job_id.is_some() && modal.job_id == self.active_import_job {
                        self.active_import_job = None;
                    }
                }
                self.active_modal = ActiveModal::None;
                Task::none()
            }

            Message::CopyToClipboard(content) => clipboard::write(content),
            Message::KeyboardEvent(event) => self.handle_keyboard_event(event),
            Message::SystemThemeChanged(mode) => {
                if self.theme_mode == ThemeMode::Auto {
                    self.resolved_theme = match mode {
                        iced_theme::Mode::Dark => dark_theme(),
                        iced_theme::Mode::Light => light_theme(),
                        iced_theme::Mode::None => resolve_iced_theme(self.theme_mode),
                    };
                }
                Task::none()
            }
            Message::Noop => Task::none(),
        }
    }

    fn handle_keyboard_event(&mut self, event: KeyEvent) -> Task<Message> {
        let KeyEvent::KeyPressed { key, modifiers, .. } = event else {
            return Task::none();
        };

        if matches!(key, Key::Named(Named::Escape)) {
            if self.file_menu_open {
                self.file_menu_open = false;
                return Task::none();
            }
            return match &self.active_modal {
                ActiveModal::None => Task::none(),
                ActiveModal::FileBrowser(_) => self.update(Message::BrowserCancel),
                ActiveModal::PathEntry(_) => self.update(Message::PathCancel),
                ActiveModal::Import(_) => self.update(Message::ImportClose),
            };
        }

        if !matches!(self.active_modal, ActiveModal::None) {
            return Task::none();
        }

        if !modifiers.command() {
            return Task::none();
        }

        match key {
            Key::Character(ref c) if c.eq_ignore_ascii_case("o") => {
                if modifiers.shift() {
                    self.update(Message::OpenPathRequested)
                } else if !self.saving {
                    self.update(Message::OpenRequested)
                } else {
                    Task::none()
                }
            }
            Key::Character(ref c) if c.eq_ignore_ascii_case("s") => {
                if modifiers.shift() {
                    self.update(Message::SavePathRequested)
                } else if self.can_save() {
                    self.update(Message::SaveRequested)
                } else {
                    Task::none()
                }
            }
            Key::Named(Named::Enter) => self.update(Message::VerifyNowRequested),
            Key::Character(ref c) if c.eq_ignore_ascii_case("r") => {
                if self.can_reset() {
                    self.update(Message::ResetRequested)
                } else {
                    Task::none()
                }
            }
            Key::Character(ref c) if c.eq_ignore_ascii_case("i") => {
                if self.can_import() {
                    self.update(Message::ChooseImportRom)
                } else {
                    Task::none()
                }
            }
            Key::Character(ref c) if c.eq_ignore_ascii_case("q") => self.update(Message::QuitRequested),
            _ => Task::none(),
        }
    }

    // --- Dialog helpers ----------------------------------------------------

    fn initial_picker_path(&self, saving: bool) -> Option<PathBuf> {
        let doc = self.controller.document.as_ref()?;
        let base = doc.original.source_path().unwrap_or_else(|| doc.original.name());
        let path = PathBuf::from(base);
        if !saving {
            return Some(path);
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("vbios");
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_else(|| ".rom".to_string());
        Some(path.with_file_name(format!("{stem}-edited{ext}")))
    }

    fn picker_ready(&mut self, saving: bool) -> bool {
        if self.saving || self.pending_system_dialog {
            return false;
        }
        if saving && !self.can_save() {
            self.status_tone = StatusTone::Normal;
            self.status_error_code = None;
            self.status_text = self.messages().text("preview_first").to_string();
            return false;
        }
        matches!(self.active_modal, ActiveModal::None)
    }

    fn open_dialog_for(&mut self, purpose: DialogPurpose) -> Task<Message> {
        let saving = matches!(purpose, DialogPurpose::SaveCopy);
        if !self.picker_ready(saving) {
            return Task::none();
        }
        if self.file_dialog_mode == "builtin" {
            let mode = match purpose {
                DialogPurpose::OpenRom => FileBrowserMode::Open,
                DialogPurpose::SaveCopy => FileBrowserMode::Save,
                DialogPurpose::CompareMemory => FileBrowserMode::CompareMemory,
                DialogPurpose::ImportRom => FileBrowserMode::ImportRom,
            };
            self.open_builtin_browser(mode);
            return Task::none();
        }

        let messages = self.messages();
        let title_key = match purpose {
            DialogPurpose::OpenRom => "open_dialog",
            DialogPurpose::SaveCopy => "save_dialog",
            DialogPurpose::CompareMemory => "memory.compare_dialog",
            DialogPurpose::ImportRom => "import.dialog",
        };
        let title = messages.text(title_key).to_string();
        let all_files = messages.text("all_files").to_string();
        let initial = self.initial_picker_path(saving);
        let expected_doc_id = self.controller.document.as_ref().map(|d| d.instance_id);
        self.pending_system_dialog = true;

        Task::perform(
            async move {
                if saving {
                    pick_save_system(&title, &all_files, initial.as_deref())
                } else {
                    pick_open_system(&title, &all_files, initial.as_deref())
                }
            },
            move |outcome| Message::SystemDialogFinished {
                purpose,
                expected_doc_id,
                outcome,
            },
        )
    }

    fn open_builtin_browser(&mut self, mode: FileBrowserMode) {
        if !self.picker_ready(mode.is_save()) {
            return;
        }
        let initial = self.initial_picker_path(mode.is_save());
        let expected_doc_id = self.controller.document.as_ref().map(|d| d.instance_id);
        self.active_modal = ActiveModal::FileBrowser(FileBrowserState::new(mode, initial.as_deref(), expected_doc_id));
    }

    fn open_path_modal(&mut self, mode: PathModalMode) {
        if !self.picker_ready(mode.is_save()) {
            return;
        }
        let initial = self.initial_picker_path(mode.is_save());
        let expected_doc_id = self.controller.document.as_ref().map(|d| d.instance_id);
        self.active_modal = ActiveModal::PathEntry(PathModalState::new(mode, initial.as_deref(), expected_doc_id));
    }

    fn open_import_modal(&mut self, path: PathBuf) {
        if self.controller.document.is_none() {
            return;
        }
        self.active_modal = ActiveModal::Import(ImportModalState::new(path));
    }

    // --- Document open / save ----------------------------------------------

    fn start_open_path(&mut self, path: PathBuf) -> Task<Message> {
        if self.saving {
            return Task::none();
        }
        self.cancel_verify();
        let gen = self.controller.next_generation();
        self.busy = true;
        self.saving = false;
        self.status_tone = StatusTone::Normal;
        self.status_error_code = None;
        self.status_text = self.messages().text("loading").to_string();
        let registry = self.controller.registry().cloned();

        Task::perform(
            async move { open_document_with_registry(&path, registry.as_ref()) },
            move |result| Message::DocumentLoaded {
                generation: gen,
                result,
            },
        )
    }

    fn handle_document_loaded(&mut self, generation: u64, result: Result<Document, VbiosError>) -> Task<Message> {
        if generation != self.controller.generation {
            return Task::none();
        }
        self.busy = false;
        match result {
            Err(err) => {
                let (code, message) = self.format_error_text(&err);
                self.status_tone = StatusTone::Error;
                self.status_error_code = Some(code);
                self.status_text = message;
                if self.dirty && self.controller.document.is_some() {
                    return self.schedule_verify(LIVE_DELAY_MS, true);
                }
                Task::none()
            }
            Ok(doc) => {
                let opened = self
                    .controller
                    .document
                    .as_ref()
                    .is_none_or(|cur| !cur.same_original(&doc));
                let orig_id = doc.original_id;
                let has_proposal = doc.staged.is_some();
                self.controller.input_revision = 0;
                self.controller.accept_document_result(generation, doc);
                self.refresh_document_cache();
                self.dirty = false;
                self.last_verify_error = None;
                if opened {
                    self.hidden_texts.clear();
                    self.parked_texts.clear();
                    self.advanced_expanded = false;
                    self.readonly_expanded = false;
                    self.memory = Some(MemoryUiState::new(orig_id));
                    self.rebuild_visible_fields(BTreeMap::new());
                }
                self.status_tone = StatusTone::Normal;
                self.status_error_code = None;
                self.status_text = self
                    .messages()
                    .text(if has_proposal { "verified" } else { "loaded" })
                    .to_string();
                self.refresh_ui(false);
                Task::none()
            }
        }
    }

    fn accept_save_path(&mut self, path: PathBuf, expected_doc_id: u64) -> Task<Message> {
        let messages = self.messages();
        let current_id = self.controller.document.as_ref().map(|d| d.instance_id);
        if current_id != Some(expected_doc_id) {
            self.status_tone = StatusTone::Error;
            self.status_error_code = None;
            self.status_text = messages.text("stale_dialog").to_string();
            return Task::none();
        }
        if !self.can_save() {
            self.status_tone = StatusTone::Error;
            self.status_error_code = None;
            self.status_text = messages.text("preview_first").to_string();
            return Task::none();
        }
        if path.as_os_str().is_empty() {
            self.status_tone = StatusTone::Error;
            self.status_error_code = None;
            self.status_text = messages.text("new_destination").to_string();
            return Task::none();
        }
        let Some(doc) = self.controller.document.clone() else {
            return Task::none();
        };
        self.cancel_verify();
        let gen = self.controller.next_generation();
        self.busy = true;
        self.saving = true;
        self.status_tone = StatusTone::Normal;
        self.status_error_code = None;
        self.status_text = messages.text("saving").to_string();

        Task::perform(async move { save_document(Some(&doc), &path) }, move |result| {
            Message::DocumentSaved {
                generation: gen,
                result,
            }
        })
    }

    fn handle_document_saved(&mut self, generation: u64, result: Result<Document, VbiosError>) -> Task<Message> {
        if generation != self.controller.generation {
            return Task::none();
        }
        self.busy = false;
        self.saving = false;
        match result {
            Err(err) => {
                let (code, message) = self.format_error_text(&err);
                self.status_tone = StatusTone::Error;
                self.status_error_code = Some(code);
                self.status_text = message;
                Task::none()
            }
            Ok(doc) => {
                let messages = self.messages();
                let mut text = if let Some(saved) = &doc.last_saved {
                    let manifest = saved.manifest.as_deref().unwrap_or("");
                    let mut out =
                        messages.format("saved", &[("output", saved.output.as_str()), ("manifest", manifest)]);
                    for (key, args) in loader_messages(saved) {
                        let pairs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
                        out.push('\n');
                        out.push_str(&messages.format(key, &pairs));
                    }
                    out
                } else {
                    messages.text("verified").to_string()
                };
                if text.is_empty() {
                    text = messages.text("verified").to_string();
                }
                self.controller.accept_document_result(generation, doc);
                self.refresh_document_cache();
                self.dirty = false;
                self.status_tone = StatusTone::Ok;
                self.status_error_code = None;
                self.status_text = text;
                self.refresh_ui(false);
                Task::none()
            }
        }
    }

    // --- Live editing & 350ms debounced verification -----------------------

    fn cancel_verify(&mut self) {
        self.debounce_seq += 1;
        self.debounce_token.store(self.debounce_seq, Ordering::Relaxed);
        self.verifying = false;
    }

    fn handle_input_changed(&mut self, key: String, value: String) -> Task<Message> {
        self.entry_texts.insert(key, value);
        self.trigger_input_changed()
    }

    fn trigger_input_changed(&mut self) -> Task<Message> {
        self.dirty = true;
        self.last_verify_error = None;
        self.controller.bump_input_revision();
        if self.controller.document.is_some() {
            self.mark_rows();
            self.change_list = self.typed_changes();
            self.change_list_checking = true;
            return self.schedule_verify(LIVE_DELAY_MS, false);
        }
        Task::none()
    }

    fn schedule_verify(&mut self, delay_ms: u64, quiet: bool) -> Task<Message> {
        self.debounce_seq += 1;
        let my_seq = self.debounce_seq;
        self.debounce_token.store(my_seq, Ordering::Relaxed);
        self.verifying = true;
        self.quiet_verify = quiet;
        if !quiet {
            self.status_tone = StatusTone::Normal;
            self.status_error_code = None;
            self.status_text = self.messages().text("live_checking").to_string();
        }
        let gen = self.controller.generation;
        let rev = self.controller.input_revision;
        if delay_ms == 0 {
            return self.handle_debounce_elapsed(gen, rev);
        }
        let token = Arc::clone(&self.debounce_token);
        Task::perform(
            async move {
                // Step sleep in 25ms chunks so superseded keystrokes exit immediately without
                // tying up iced's thread-pool workers.
                const STEP_MS: u64 = 25;
                let mut remaining = delay_ms;
                while remaining > 0 {
                    if token.load(Ordering::Relaxed) != my_seq {
                        return;
                    }
                    let slice = remaining.min(STEP_MS);
                    std::thread::sleep(Duration::from_millis(slice));
                    remaining -= slice;
                }
            },
            move |()| Message::DebounceElapsed {
                generation: gen,
                input_revision: rev,
            },
        )
    }

    fn handle_debounce_elapsed(&mut self, generation: u64, input_revision: u64) -> Task<Message> {
        if generation != self.controller.generation
            || input_revision != self.controller.input_revision
            || self.busy
            || self.controller.document.is_none()
        {
            return Task::none();
        }
        if self.has_unparseable_visible_inputs() {
            self.verifying = false;
            self.change_list_checking = false;
            if !self.quiet_verify {
                self.status_tone = StatusTone::Error;
                self.status_error_code = None;
                self.status_text = self.messages().text("fix_fields").to_string();
            }
            return Task::none();
        }
        let Some(doc) = self.controller.document.clone() else {
            self.verifying = false;
            return Task::none();
        };
        let values = self.collect_stored_values();
        let registry = self.controller.registry().cloned();
        Task::perform(
            async move { stage_document_with_registry(Some(&doc), &values, registry.as_ref()) },
            move |result| Message::VerificationFinished {
                generation,
                input_revision,
                result,
            },
        )
    }

    fn handle_verification_finished(
        &mut self,
        generation: u64,
        input_revision: u64,
        result: Result<Document, VbiosError>,
    ) -> Task<Message> {
        if generation != self.controller.generation || input_revision != self.controller.input_revision {
            return Task::none();
        }
        self.verifying = false;
        self.change_list_checking = false;
        let quiet = std::mem::take(&mut self.quiet_verify);

        match result {
            Err(err) => {
                let messages = self.messages();
                let details = &err.details;
                let channels_hint = if err.code == "ZERO_RPM_ABOVE_CURVE" {
                    zero_rpm_channels_hint(details.get("channel_count").and_then(Value::as_str))
                } else {
                    None
                };
                if !quiet {
                    self.status_tone = StatusTone::Error;
                    self.status_error_code = Some(err.code.clone());
                    let err_key = format!("error.{}", err.code);
                    let msg_body = if let Some(ch_key) = channels_hint {
                        messages.text(ch_key).to_string()
                    } else if messages.contains_key(&err_key) {
                        messages.text(&err_key).to_string()
                    } else {
                        err.message.clone()
                    };
                    self.status_text = messages.format("live_failure", &[("message", &msg_body), ("code", &err.code)]);
                }

                let owner = details.get("field").and_then(Value::as_str).map(ToString::to_string);
                let mut invalid_keys = BTreeSet::new();
                if let Some(ref o) = owner {
                    invalid_keys.insert(o.clone());
                }
                let visible_map = self.visible_editable_map();
                let owner_group = owner
                    .as_deref()
                    .and_then(|o| visible_map.get(o))
                    .and_then(|f| f.get("ordering_group"))
                    .and_then(Value::as_str)
                    .filter(|g| !g.is_empty());

                if let Some(joint) = details.get("joint_fields").and_then(Value::as_array) {
                    for key in joint.iter().filter_map(Value::as_str) {
                        if let Some(field) = visible_map.get(key) {
                            let same_group = owner_group
                                .is_some_and(|g| field.get("ordering_group").and_then(Value::as_str) == Some(g));
                            if same_group || err.code == "ZERO_RPM_ABOVE_CURVE" {
                                invalid_keys.insert(key.to_string());
                            }
                        }
                    }
                }

                self.last_verify_error = Some(VerifyErrorState {
                    invalid_keys,
                    owner,
                    bounds: details.get("bounds").cloned(),
                    error_code: Some(err.code),
                    channels_hint,
                });
                self.mark_rows();
                self.change_list = self.typed_changes();
            }
            Ok(doc) => {
                self.controller.accept_staged_result(generation, input_revision, doc);
                self.refresh_document_cache();
                self.dirty = false;
                self.last_verify_error = None;
                if !quiet {
                    self.status_tone = StatusTone::Ok;
                    self.status_error_code = None;
                }
                self.refresh_ui(!quiet);
            }
        }
        Task::none()
    }

    fn handle_reset(&mut self) {
        self.cancel_verify();
        self.busy = false;
        self.dirty = false;
        self.last_verify_error = None;
        self.controller.reset();
        self.refresh_document_cache();
        self.hidden_texts.clear();
        self.parked_texts.clear();
        self.rebuild_visible_fields(BTreeMap::new());
        self.status_tone = StatusTone::Normal;
        self.status_error_code = None;
        self.status_text = self.messages().text("reset_done").to_string();
        self.refresh_ui(false);
    }

    fn handle_advanced_toggled(&mut self, active: bool) {
        self.show_advanced = active;
        if self.controller.document.is_none() {
            return;
        }
        let mut pending = self.hidden_texts.clone();
        for (key, text) in &self.entry_texts {
            let effective = self.parked_texts.remove(key).unwrap_or_else(|| text.clone());
            pending.insert(key.clone(), effective);
        }
        self.parked_texts.clear();
        self.rebuild_visible_fields(pending);
        if self.dirty {
            self.mark_rows();
            self.change_list = self.typed_changes();
            self.change_list_checking = self.verifying;
        } else {
            self.refresh_ui(false);
        }
    }

    // --- Memory & Import handlers ------------------------------------------

    fn handle_toggle_memory(&mut self) -> Task<Message> {
        let Some(doc) = &self.controller.document else {
            return Task::none();
        };
        let original = doc.original.clone();
        let original_id = doc.original_id;
        let mem = self.memory.get_or_insert_with(|| MemoryUiState::new(original_id));
        if mem.original_id != original_id {
            *mem = MemoryUiState::new(original_id);
        }
        mem.expanded = !mem.expanded;
        if mem.expanded && mem.report.is_none() && !mem.reading {
            mem.reading = true;
            return Task::perform(async move { Ok(memory_view(&original)) }, move |result| {
                Message::MemoryLoaded { original_id, result }
            });
        }
        Task::none()
    }

    fn start_compare_memory(&mut self, path: PathBuf) -> Task<Message> {
        let Some(mem) = &mut self.memory else {
            return Task::none();
        };
        let Some(report) = mem.report.clone() else {
            return Task::none();
        };
        if mem.comparing || report.get("status").and_then(Value::as_str) != Some("recognized") {
            return Task::none();
        }
        let original_id = mem.original_id;
        mem.comparing = true;
        mem.comparison = None;
        mem.compare_error = None;
        Task::perform(async move { compare_memory(&report, &path) }, move |result| {
            Message::MemoryCompared { original_id, result }
        })
    }

    fn start_import_job(&mut self) -> Task<Message> {
        let Some(doc) = self.controller.document.clone() else {
            return Task::none();
        };
        if self.busy || self.active_import_job.is_some() {
            return Task::none();
        }
        let reading_line = self.messages().text("import.reading").to_string();
        let (path, sections, include_opt_in, job_id) = match &mut self.active_modal {
            ActiveModal::Import(modal) => {
                let secs = modal.chosen_sections();
                if secs.is_empty() || modal.running || modal.done {
                    return Task::none();
                }
                self.import_job_seq += 1;
                let jid = self.import_job_seq;
                modal.running = true;
                modal.job_id = Some(jid);
                modal.summary_lines = vec![(reading_line, SummaryKind::Detail)];
                (modal.source_path.clone(), secs, modal.include_opt_in, jid)
            }
            _ => return Task::none(),
        };
        self.active_import_job = Some(job_id);
        let expected_original_id = doc.original_id;
        let registry = self.controller.registry().cloned();

        Task::perform(
            async move {
                let sec_refs: Vec<&str> = sections.iter().map(String::as_str).collect();
                import_from_with_registry(Some(&doc), &path, &sec_refs, include_opt_in, registry.as_ref())
            },
            move |result| Message::ImportFinished {
                job_id,
                expected_original_id,
                result,
            },
        )
    }

    fn handle_import_finished(
        &mut self,
        job_id: u64,
        expected_original_id: u64,
        result: Result<Value, VbiosError>,
    ) -> Task<Message> {
        if self.active_import_job != Some(job_id) {
            return Task::none();
        }
        self.active_import_job = None;
        let messages = self.messages();
        let mut verify_task = Task::none();

        let lines = match result {
            Err(err) => {
                let (_, msg) = self.format_error_text(&err);
                vec![(
                    messages.format("import.failed", &[("message", &msg)]),
                    SummaryKind::Warning,
                )]
            }
            Ok(report) => {
                let same_doc = self
                    .controller
                    .document
                    .as_ref()
                    .is_some_and(|cur| cur.original_id == expected_original_id)
                    && !self.busy;
                if !same_doc {
                    vec![(messages.text("import.stale").to_string(), SummaryKind::Warning)]
                } else {
                    verify_task = self.apply_import(&report);
                    self.refresh_document_cache();
                    import_summary(&report, &self.cached_fields_by_key, self.language)
                }
            }
        };

        self.last_import_lines = lines.clone();
        if let ActiveModal::Import(modal) = &mut self.active_modal {
            modal.running = false;
            modal.done = true;
            modal.summary_lines = lines;
        }
        verify_task
    }

    /// Applies an import report into editable/hidden inputs as pending changes and schedules live
    /// verification.
    pub fn apply_import(&mut self, report: &Value) -> Task<Message> {
        if self.controller.document.is_none() {
            return Task::none();
        }
        self.refresh_document_cache();

        let mut changes: BTreeMap<String, Value> = report
            .get("changes")
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();

        if let Some(unchanged) = report.get("unchanged").and_then(Value::as_array) {
            let doc_changes = &self
                .controller
                .document
                .as_ref()
                .expect("checked document is Some")
                .changes;
            for key in unchanged.iter().filter_map(Value::as_str) {
                let Some(field) = self.cached_fields_by_key.get(key) else {
                    continue;
                };
                let Some(current_val) = field.get("current").filter(|v| !v.is_null()) else {
                    continue;
                };
                let edited = if let Some(entry_text) = self.entry_texts.get(key) {
                    self.parked_texts.contains_key(key) || parse_number(entry_text) != to_display(field, current_val)
                } else {
                    doc_changes.contains_key(key) || self.hidden_texts.contains_key(key)
                };
                if edited {
                    changes.insert(key.to_string(), current_val.clone());
                }
            }
        }

        if changes.is_empty() {
            return Task::none();
        }

        let include_opt_in = report.get("include_opt_in").and_then(Value::as_bool).unwrap_or(false);
        if include_opt_in
            && !self.show_advanced
            && changes.keys().any(|k| {
                self.cached_fields_by_key
                    .get(k)
                    .and_then(|f| f.get("opt_in"))
                    .and_then(Value::as_bool)
                    == Some(true)
            })
        {
            self.handle_advanced_toggled(true);
        }

        for (key, value) in &changes {
            let Some(field) = self.cached_fields_by_key.get(key) else {
                continue;
            };
            let display_str = to_display(field, value).map(number_decimal).unwrap_or_default();
            if self.entry_texts.contains_key(key) {
                self.parked_texts.remove(key);
                self.entry_texts.insert(key.clone(), display_str);
            } else {
                self.hidden_texts.insert(key.clone(), display_str);
            }
        }

        self.trigger_input_changed()
    }

    // --- Row rendering model, dependencies, validation, shunt notes --------

    fn rebuild_visible_fields(&mut self, pending: BTreeMap<String, String>) {
        self.entry_texts.clear();
        self.visible_fields.clear();
        self.row_states.clear();
        self.readonly_shunt_notes.clear();
        self.refresh_document_cache();
        let Some(doc) = &self.controller.document else {
            return;
        };
        let mut hidden = technical_field_keys(&doc.report);
        if !self.show_advanced {
            hidden.extend(opt_in_field_keys(&doc.report));
        }
        let ordered: Vec<Value> = section_order(&self.cached_controls)
            .into_iter()
            .filter(|f| f.get("key").and_then(Value::as_str).is_none_or(|k| !hidden.contains(k)))
            .collect();

        for field in &ordered {
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            if field.get("editable").and_then(Value::as_bool) == Some(true) {
                let text = if let Some(p) = pending.get(key) {
                    p.clone()
                } else {
                    let staged_or_current = doc.changes.get(key).or_else(|| field.get("current"));
                    staged_or_current
                        .and_then(|v| to_display(field, v))
                        .map(number_decimal)
                        .unwrap_or_default()
                };
                self.entry_texts.insert(key.to_string(), text);
            }
        }

        self.hidden_texts = pending
            .into_iter()
            .filter(|(k, _)| !self.entry_texts.contains_key(k))
            .collect();
        self.visible_fields = ordered;
    }

    fn visible_editable_map(&self) -> BTreeMap<&str, &Value> {
        self.visible_fields
            .iter()
            .filter(|f| f.get("editable").and_then(Value::as_bool) == Some(true))
            .filter_map(|f| f.get("key").and_then(Value::as_str).map(|k| (k, f)))
            .collect()
    }

    fn is_unset(&self, field: &Value, text: &str) -> bool {
        per_chip(field) && text.trim().is_empty()
    }

    fn has_unparseable_visible_inputs(&self) -> bool {
        for field in &self.visible_fields {
            if field.get("editable").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            if let Some(text) = self.entry_texts.get(key) {
                if !self.is_unset(field, text) && parse_number(text).is_none() {
                    return true;
                }
            }
        }
        false
    }

    fn switch_value(&self, key: &str, fields: &BTreeMap<String, Value>) -> Option<Decimal> {
        if let Some(text) = self.entry_texts.get(key) {
            return parse_number(text);
        }
        if let Some(text) = self.hidden_texts.get(key) {
            return parse_number(text);
        }
        let doc = self.controller.document.as_ref()?;
        if let Some(val) = doc.changes.get(key) {
            return val
                .as_str()
                .and_then(parse_number)
                .or_else(|| parse_number(&val.to_string()));
        }
        let cur = fields.get(key)?.get("current")?;
        if cur.is_null() {
            return None;
        }
        parse_number(&cur.to_string())
    }

    fn blocked_fields_with(&self, fields: &BTreeMap<String, Value>) -> BTreeMap<String, String> {
        let channels = fields.get("fan_channels");
        let count = channels.and_then(|_| self.switch_value("fan_channels", fields));
        let mut blocked = BTreeMap::new();

        for field in fields.values() {
            if field.get("editable").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            if let Some(dep) = field.get("depends_on").filter(|v| v.is_object()) {
                let dep_field = dep.get("field").and_then(Value::as_str).unwrap_or("");
                let expected = dep.get("value").and_then(|v| parse_number(&v.to_string()));
                if self.switch_value(dep_field, fields) != expected {
                    if let Some(reason) = dependency_reason(field, fields, self.language) {
                        blocked.insert(key.to_string(), reason);
                        continue;
                    }
                }
            }
            if let Some(reason) = fan_channel_reason(field, channels, count, self.language) {
                blocked.insert(key.to_string(), reason);
            }
        }
        blocked
    }

    /// `{key: reason}` for editable fields whose switch (`depends_on`) or `fan_channels` leaves
    /// them off.
    pub fn blocked_fields(&self) -> BTreeMap<String, String> {
        let Some(doc) = &self.controller.document else {
            return BTreeMap::new();
        };
        if self.cached_doc_original_id == Some(doc.original_id) {
            self.blocked_fields_with(&self.cached_fields_by_key)
        } else {
            let fields = fields_by_key(controls(&doc.report));
            self.blocked_fields_with(&fields)
        }
    }

    fn sync_dependencies(&mut self) -> BTreeMap<String, String> {
        let blocked = self.blocked_fields();
        for field in &self.visible_fields {
            if field.get("editable").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let has_gate = field.get("depends_on").is_some_and(Value::is_object)
                || field.get("fan_channel").is_some_and(|v| !v.is_null());
            if !has_gate {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            let off = blocked.contains_key(key);
            let stored = field.get("current").and_then(|c| to_display(field, c));
            let current_text = self.entry_texts.get(key).map(String::as_str).unwrap_or("");
            if off {
                if let Some(stored_dec) = stored {
                    if parse_number(current_text) != Some(stored_dec) {
                        self.parked_texts.insert(key.to_string(), current_text.to_string());
                        self.entry_texts.insert(key.to_string(), number_decimal(stored_dec));
                    }
                }
            } else if let Some(restored) = self.parked_texts.remove(key) {
                self.entry_texts.insert(key.to_string(), restored);
            }
        }
        blocked
    }

    fn collect_stored_values(&self) -> BTreeMap<String, Value> {
        let Some(doc) = &self.controller.document else {
            return BTreeMap::new();
        };
        let fallback_fields;
        let fields = if self.cached_doc_original_id == Some(doc.original_id) {
            &self.cached_fields_by_key
        } else {
            fallback_fields = fields_by_key(controls(&doc.report));
            &fallback_fields
        };
        let blocked = self.blocked_fields_with(fields);
        let mut values = BTreeMap::new();

        for (key, val) in &doc.changes {
            if !self.entry_texts.contains_key(key) && !blocked.contains_key(key) {
                values.insert(key.clone(), val.clone());
            }
        }
        for (key, text) in &self.hidden_texts {
            if !blocked.contains_key(key) {
                let stored = fields
                    .get(key)
                    .map(|f| to_stored(f, text.trim()))
                    .unwrap_or_else(|| text.trim().to_string());
                values.insert(key.clone(), Value::String(stored));
            }
        }
        for field in &self.visible_fields {
            if field.get("editable").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            if blocked.contains_key(key) {
                continue;
            }
            if let Some(text) = self.entry_texts.get(key) {
                if !self.is_unset(field, text) {
                    values.insert(key.to_string(), Value::String(to_stored(field, text.trim())));
                }
            }
        }
        values
    }

    fn mark_rows(&mut self) {
        let blocked = self.sync_dependencies();
        self.row_states.clear();
        if self.controller.document.is_none() {
            return;
        }
        let messages = self.messages();
        let curve_errors = self
            .last_verify_error
            .as_ref()
            .is_some_and(|e| !e.invalid_keys.is_empty() && e.error_code.as_deref() == Some("OUT_OF_BOUNDS"));
        let stored_values = if curve_errors {
            self.collect_stored_values()
        } else {
            BTreeMap::new()
        };
        let doc = self.controller.document.as_ref().expect("checked document is Some");
        let verify_err = self.last_verify_error.as_ref();
        let report_fields = doc
            .report
            .get("fields")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let mut row_states = BTreeMap::new();
        for field in &self.visible_fields {
            if field.get("editable").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            let text = self.entry_texts.get(key).map(String::as_str).unwrap_or("");
            let current = field.get("current").and_then(|c| to_display(field, c));
            let units = display_units(field);
            let mut state = RowValidation {
                dependency_note: blocked.get(key).cloned(),
                disabled: self.busy || blocked.contains_key(key),
                ..RowValidation::default()
            };

            if self.is_unset(field, text) {
                // Unset per-chip row: no change, not invalid.
            } else {
                match classify_number(text) {
                    Err(err) => {
                        state.invalid = true;
                        state.is_error = true;
                        state.delta_text = messages.text(err.as_key()).to_string();
                    }
                    Ok(amount) => {
                        if current.is_none() && !per_chip(field) {
                            state.invalid = true;
                            state.is_error = true;
                            state.delta_text = messages.text("out_of_range").to_string();
                        } else if current.is_none() {
                            state.changed = true;
                            let before = change_value(field, None, self.language)
                                .as_number_text()
                                .unwrap_or_default();
                            state.delta_text = format!("{before} → {} {units}", number_decimal(amount));
                        } else if let Some(cur) = current {
                            if amount != cur {
                                state.changed = true;
                                let delta = amount - cur;
                                let sign = if delta > Decimal::ZERO { "+" } else { "" };
                                let mut msg = if field.get("units").and_then(Value::as_str) == Some("flag") {
                                    let b = change_value(field, Some(cur), self.language)
                                        .as_number_text()
                                        .unwrap_or_default();
                                    let a = change_value(field, Some(amount), self.language)
                                        .as_number_text()
                                        .unwrap_or_default();
                                    format!("{b} → {a}")
                                } else {
                                    format!(
                                        "{} → {} {units}  ({sign}{})",
                                        number_decimal(cur),
                                        number_decimal(amount),
                                        number_decimal(delta)
                                    )
                                };
                                let amt_val = Value::String(amount.to_string());
                                if let Some(win) = windows_value(field, Some(&amt_val)) {
                                    msg.push_str(" · ");
                                    msg.push_str(&messages.format("windows_short", &[("value", &win)]));
                                }
                                if let Some(lin) = linux_value(field, Some(&amt_val)) {
                                    msg.push_str(" · ");
                                    msg.push_str(&messages.format("linux_short", &[("value", &lin)]));
                                }
                                if field.get("stored_flag").and_then(Value::as_i64) == Some(0) && !amount.is_zero() {
                                    msg.push_str(" · ");
                                    msg.push_str(messages.text("factory_offset_on"));
                                }
                                state.delta_text = msg;
                            }
                        }
                    }
                }
            }

            if let Some(verr) = verify_err {
                if verr.invalid_keys.contains(key) {
                    state.invalid = true;
                    state.is_error = true;
                    let hint_key = if verr.error_code.as_deref() == Some("ZERO_RPM_ABOVE_CURVE") {
                        if key == "fan_channels" {
                            verr.channels_hint.unwrap_or("zero_rpm_hint")
                        } else if key.ends_with("_zero_rpm_low_temp_c") {
                            "zero_rpm_lower_hint"
                        } else {
                            "zero_rpm_hint"
                        }
                    } else if field.get("units").and_then(Value::as_str) == Some("mV") {
                        "order_hint_voltage"
                    } else if field
                        .get("ordering_group")
                        .and_then(Value::as_str)
                        .is_some_and(|g| g.starts_with("fan-"))
                    {
                        "order_hint_fan"
                    } else {
                        "order_hint"
                    };

                    let mut msg = messages.text(hint_key).to_string();
                    let is_owner_with_bounds =
                        verr.owner.as_deref() == Some(key) && verr.bounds.as_ref().is_some_and(Value::is_object);
                    if is_owner_with_bounds {
                        if let Some(bounds) = &verr.bounds {
                            let min_disp = bounds.get("minimum").and_then(|v| to_display(field, v));
                            let max_disp = bounds.get("maximum").and_then(|v| to_display(field, v));
                            let min_str = min_disp.map(number_decimal).unwrap_or_default();
                            let max_str = max_disp.map(number_decimal).unwrap_or_default();
                            let million = Decimal::from(1_000_000);
                            if max_disp.is_some_and(|m| m.abs() < million) {
                                msg = messages.format(
                                    "range_hint",
                                    &[("minimum", &min_str), ("maximum", &max_str), ("units", &units)],
                                );
                            } else {
                                msg = messages.format("range_min", &[("minimum", &min_str), ("units", &units)]);
                            }
                        }
                    }
                    if curve_errors {
                        let hint = fan_curve_hint(field, report_fields, &stored_values, self.language);
                        if !hint.is_empty() {
                            if is_owner_with_bounds {
                                msg.push('\n');
                                msg.push_str(&hint);
                            } else {
                                msg = hint;
                            }
                        }
                    }
                    state.delta_text = msg;
                }
            }

            row_states.insert(key.to_string(), state);
        }

        self.row_states = row_states;
        self.update_shunt_notes();
    }

    pub fn shunt_factor(&self) -> Decimal {
        match parse_number(&self.shunt_text) {
            Some(amount) if amount > Decimal::ONE => amount.min(Decimal::from(10)).round_dp(2),
            _ => Decimal::ONE,
        }
    }

    fn update_shunt_notes(&mut self) {
        let parsed = parse_number(&self.shunt_text);
        self.shunt_invalid = parsed.is_none();
        let factor = self.shunt_factor();
        let messages = self.messages();
        let factor_str = number_decimal(factor);
        self.readonly_shunt_notes.clear();

        for field in &self.visible_fields {
            if !shunt_scaled(field) {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            let editable = field.get("editable").and_then(Value::as_bool) == Some(true);
            let value_for_shunt: Option<Value> = if editable {
                self.entry_texts.get(key).map(|s| Value::String(s.clone()))
            } else {
                field
                    .get("current")
                    .and_then(|c| to_display(field, c))
                    .map(|d| Value::String(d.to_string()))
            };
            let note = shunt_real(field, value_for_shunt.as_ref(), factor).map(|real| {
                let units = display_units(field);
                messages.format(
                    "shunt_real",
                    &[("value", &real), ("units", &units), ("factor", &factor_str)],
                )
            });
            if editable {
                if let Some(st) = self.row_states.get_mut(key) {
                    st.shunt_note = note;
                }
            } else if let Some(n) = note {
                self.readonly_shunt_notes.insert(key.to_string(), n);
            }
        }
    }

    fn typed_changes(&self) -> Vec<ChangeRow> {
        let Some(doc) = &self.controller.document else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen_visible = BTreeSet::new();
        for field in &self.visible_fields {
            if field.get("editable").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            seen_visible.insert(key.to_string());
            let text = self.entry_texts.get(key).map(String::as_str).unwrap_or("");
            let amount = parse_number(text);
            let current = field.get("current").and_then(|c| to_display(field, c));
            if let Some(amt) = amount {
                if Some(amt) != current {
                    out.push(ChangeRow {
                        title: row_title(field, self.language).0,
                        before: change_value(field, current, self.language),
                        after: change_value(field, Some(amt), self.language),
                        units: display_units(field),
                    });
                }
            }
        }

        if doc.changes.is_empty() && self.hidden_texts.is_empty() {
            return out;
        }

        let fallback_fields;
        let all_fields = if self.cached_doc_original_id == Some(doc.original_id) {
            &self.cached_fields_by_key
        } else {
            fallback_fields = fields_by_key(controls(&doc.report));
            &fallback_fields
        };
        let mut hidden: BTreeMap<String, Option<Decimal>> = BTreeMap::new();
        for (key, val) in &doc.changes {
            if let Some(field) = all_fields.get(key) {
                hidden.insert(key.clone(), to_display(field, val));
            }
        }
        for (key, text) in &self.hidden_texts {
            if all_fields.contains_key(key) {
                hidden.insert(key.clone(), parse_number(text));
            }
        }
        if hidden.is_empty() {
            return out;
        }
        let blocked = self.blocked_fields_with(all_fields);
        for (key, value) in hidden {
            if seen_visible.contains(&key) || blocked.contains_key(&key) {
                continue;
            }
            let Some(amt) = value else { continue };
            let Some(field) = all_fields.get(&key) else {
                continue;
            };
            let current = field.get("current").and_then(|c| to_display(field, c));
            if Some(amt) != current {
                out.push(ChangeRow {
                    title: row_title(field, self.language).0,
                    before: change_value(field, current, self.language),
                    after: change_value(field, Some(amt), self.language),
                    units: display_units(field),
                });
            }
        }
        out
    }

    fn refresh_ui(&mut self, announce: bool) {
        self.mark_rows();
        let Some(doc) = &self.controller.document else {
            self.change_list.clear();
            self.change_list_checking = false;
            return;
        };
        if self.dirty {
            self.change_list = self.typed_changes();
            self.change_list_checking = self.verifying;
        } else if let Some(staged) = &doc.staged {
            let preview = doc.primary_preview();
            self.change_list = change_rows(&preview, self.language);
            self.change_list_checking = false;
            if announce && !self.verifying && !self.busy {
                let messages = self.messages();
                if preview.is_empty() {
                    self.status_text = messages.text("live_same").to_string();
                } else {
                    let count = preview.len().to_string();
                    let bytes = staged
                        .manifest
                        .get("changed_bytes")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .to_string();
                    self.status_text = messages.format("live_ok", &[("count", &count), ("bytes", &bytes)]);
                }
            }
        } else {
            self.change_list.clear();
            self.change_list_checking = false;
        }
    }

    fn format_error_text(&self, error: &VbiosError) -> (String, String) {
        let messages = self.messages();
        let code = error.code.clone();
        let key = format!("error.{code}");
        let body = if messages.contains_key(&key) {
            messages.text(&key).to_string()
        } else {
            format!("{}: {}", messages.text("failure_generic"), error.message)
        };
        let formatted = messages.format("failure", &[("message", &body), ("code", &code)]);
        (code, formatted)
    }

    /// Formats a `ChangeDisplayValue` into text for UI rendering.
    pub fn format_change_display(val: &ChangeDisplayValue) -> String {
        val.as_number_text().unwrap_or_else(|| "None".to_string())
    }

    /// Formats an integer with ASCII comma thousands separators (e.g. `1,048,576`).
    pub fn format_thousands(n: u64) -> String {
        let s = n.to_string();
        let bytes = s.as_bytes();
        let mut out = String::with_capacity(s.len() + s.len() / 3);
        for (idx, &b) in bytes.iter().enumerate() {
            if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
                out.push(',');
            }
            out.push(b as char);
        }
        out
    }

    /// Short display filename of `path`.
    pub fn display_basename(path: &Path) -> String {
        path.file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }
}
