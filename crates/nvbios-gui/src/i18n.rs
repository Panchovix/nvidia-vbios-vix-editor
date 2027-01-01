//! Immutable per-window localization catalogs; never consult or mutate process locale.

use std::collections::HashMap;
use std::env;
use std::fmt;
use std::str::FromStr;
use std::sync::OnceLock;

pub use crate::presentation::{field_label, read_only_reason, reason_text, REASON_KEYS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    #[default]
    En,
    Es,
}

impl Language {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
        }
    }

    pub fn parse(code: &str) -> Result<Self, String> {
        match code {
            "en" => Ok(Self::En),
            "es" => Ok(Self::Es),
            _ => Err("GUI language must be en or es".to_string()),
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Language {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// `'es'` when the first non-empty variable among `LC_ALL`, `LC_MESSAGES`, and `LANG` starts with
/// `"es"` (ASCII case-insensitive), else `'en'`.
pub fn language_from_env_with<F>(get_env: F) -> Language
where
    F: Fn(&str) -> Option<String>,
{
    for name in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(value) = get_env(name) {
            if !value.is_empty() {
                return if value.to_ascii_lowercase().starts_with("es") {
                    Language::Es
                } else {
                    Language::En
                };
            }
        }
    }
    Language::En
}

/// Detect language from the process environment (`LC_ALL`, `LC_MESSAGES`, `LANG`).
///
/// Note: the main editor GUI defaults to English independent of host locale; this helper matches
/// the loader GUI environment probe.
pub fn language_from_env() -> Language {
    language_from_env_with(|name| env::var(name).ok())
}

pub const MESSAGES_EN: &[(&str, &str)] = &[
    ("window_title", "NVIDIA VBIOS — File editor"),
    ("open", "Open ROM…"),
    ("app_title", "NVIDIA VBIOS Editor"),
    ("no_file", "No ROM open"),
    ("welcome", "Open a ROM to start. Saving always creates a new copy; the original file is never modified."),
    ("section.power", "Power"),
    ("section.voltage", "Voltage"),
    ("section.clocks", "Clock offsets"),
    ("section.current", "Current and protection"),
    ("section.other", "Other"),
    ("section.fans", "Fans"),
    ("field.fan_pwm_frequency_hz", "Fan PWM frequency (experimental)"),
    ("field.fan_channels", "Fan channels (experimental)"),
    ("field.fan_zero_rpm", "Fan zero RPM (advanced)"),
    ("field.fan_closed_loop", "Fan RPM control (advanced, experimental)"),
    ("reason.fan_layout", "This table stores no other fan channel layout, or a stored channel's maximums sit below the extra fan curves."),
    ("field.fan_min_rpm", "Fan {fan} minimum speed"),
    ("field.fan_max_rpm", "Fan {fan} maximum speed"),
    ("field.fan_min_pct", "Fan {fan} minimum level (advanced)"),
    ("field.fan_max_pct", "Fan {fan} maximum level (advanced, experimental)"),
    ("field.fan_curve_temp_c", "Fan {fan} curve point {point} temperature (experimental)"),
    ("field.fan_curve_rpm", "Fan {fan} curve point {point} speed"),
    ("field.fan_curve_pct", "Fan {fan} curve point {point} level (advanced)"),
    ("field.fan_extra_curve_temp_c", "Extra fan curve {curve} point {point} temperature (experimental)"),
    ("field.fan_extra_curve_rpm", "Extra fan curve {curve} point {point} speed (experimental)"),
    ("field.fan_extra_curve_pct", "Extra fan curve {curve} point {point} level (advanced, experimental)"),
    ("field.fan_zero_rpm_low_temp_c", "Fan {fan} zero RPM lower threshold (advanced, experimental)"),
    ("field.fan_zero_rpm_high_temp_c", "Fan {fan} zero RPM upper threshold (advanced)"),
    ("field.fan_extra_zero_rpm_low_temp_c", "Extra fan curve {curve} zero RPM lower threshold (advanced, experimental)"),
    ("field.fan_extra_zero_rpm_high_temp_c", "Extra fan curve {curve} zero RPM upper threshold (advanced, experimental)"),
    ("field.fan_zero_rpm_low_power_w", "Fan {fan} zero RPM lower power (advanced, experimental)"),
    ("field.fan_zero_rpm_high_power_w", "Fan {fan} zero RPM upper power (advanced, experimental)"),
    ("field.fan_extra_zero_rpm_low_power_w", "Extra fan curve {curve} zero RPM lower power (advanced, experimental)"),
    ("field.fan_extra_zero_rpm_high_power_w", "Extra fan curve {curve} zero RPM upper power (advanced, experimental)"),
    ("field.memory_point_follows_offset", "Memory clock {mhz} MHz follows the memory offset (advanced, experimental)"),
    ("field.gpc_curve_offset_mhz", "GPC curve offset (advanced, experimental)"),
    ("field.factory_gpc_offset_mhz", "Factory GPC offset (vendor overclock, experimental)"),
    ("field.factory_memory_offset_mhz", "Factory memory offset (vendor overclock, experimental)"),
    ("field.factory_rated_boost_mhz", "Factory rated boost clock"),
    ("field.max_operating_temp_c", "Max operating temperature (experimental)"),
    ("section.advanced", "Advanced: performance controllers and idle power"),
    ("section.advanced_note", "Blackwell, Ada, Ampere and Turing. Experimental and not tested on hardware. The utilization policy and its controllers decide how the driver raises and lowers the GPC, memory (DRAM) and video (VID) clocks with load. It is not proven that the driver uses this table on any of these cards. A lower target raises the clocks sooner, with more power and heat. The idle power switches leave a power-saving feature as shipped (Stock) or turn it off (Off), and they are expected to act only at idle or light load. Idle power saving lists only the features the ROM ships turned on. Off uses a little more power at idle, and very short idle times can cause stutter or, rarely, a black screen at idle. A value that depends on a switch is greyed out while that switch is off. This section is shown with or without Show advanced XOC-style fields, and Import from ROM… never copies it."),
    ("section.advanced_perf", "Clock controllers"),
    ("section.advanced_lpwr", "Idle power saving"),
    ("field.perf_cf_util_policy", "Utilization clock policy (experimental)"),
    ("field.perf_cf_target_pct", "{domain} utilization target (experimental)"),
    ("field.perf_cf_jump_pct", "{domain} jump threshold (experimental)"),
    ("field.perf_cf_hysteresis_down", "{domain} clock-down hysteresis (samples, experimental)"),
    ("field.perf_cf_hysteresis_up", "{domain} clock-up hysteresis (samples, experimental)"),
    ("field.lpwr_gr_power_gating", "GR power gating (experimental)"),
    ("field.lpwr_mscg", "Memory system clock gating, MSCG (experimental)"),
    ("field.lpwr_nvdec_gating", "NVDEC power gating (experimental)"),
    ("field.lpwr_nvenc_gating", "NVENC power gating (experimental)"),
    ("field.lpwr_ofa_gating", "OFA power gating (experimental)"),
    ("field.lpwr_nvjpg_gating", "NVJPG power gating (experimental)"),
    ("field.lpwr_difr", "DIFR idle display power saving (experimental)"),
    ("field.lpwr_difr_dfpr_idle_ms", "DIFR DFPR idle time (experimental)"),
    ("field.lpwr_difr_sw_asr_idle_us", "DIFR SW-ASR idle time (experimental)"),
    ("field.lpwr_difr_cg_idle_us", "DIFR clock gating idle time (experimental)"),
    ("field.lpwr_gr_rail_gating", "GR rail gating (experimental)"),
    ("field.lpwr_gr_rail_gating_idle_us", "GR rail gating idle time (10 µs steps, experimental)"),
    ("section.readonly", "Read-only fields ({count})"),
    ("section.voltage_note", "REL and OV are equation ceilings; a fixed REL or ALT voltage sets the value of a constant equation, and a fixed REL stays at or below ALT: to raise it further, raise ALT in the same edit. VMIN edits a stored value; chained equations may change the effective minimum."),
    ("section.unsupported", "Some fields in this section are not shown: this VBIOS uses a layout the editor does not support yet."),
    ("badge.experimental", "experimental"),
    ("memory.title", "Memory (read-only)"),
    ("memory.note", "Decoded from the ROM's tables. 'Inferred' names come from byte patterns, not NVIDIA documentation. Which configuration your card uses is set by the board."),
    ("memory.loading", "Reading the memory tables…"),
    ("memory.unrecognized", "Memory tables not recognized: {reason}"),
    ("memory.section_unrecognized", "{section}: not recognized ({reason})"),
    ("memory.configurations", "Memory configurations"),
    ("memory.configuration", "Strap {strap} → column {column} · {vendor} · type {type}"),
    ("memory.type_guess", "{code} (probably {name})"),
    ("memory.vendor_code", "vendor {code}"),
    ("memory.timings", "Timing entries, in controller cycles"),
    ("memory.stock_bands", "Bands holding the stock memory clocks; Raw bytes lists every band."),
    ("memory.all_bands", "The stock memory clocks are not read for this ROM; every band is shown."),
    ("memory.column", "Strap {straps} → column {column} · {vendor}"),
    ("memory.no_entries", "No timing entry in these bands."),
    ("memory.outside_table", "Not in the memory clock table (columns 0–{last})."),
    ("memory.band", "Band (MHz)"),
    ("memory.entry", "Entry"),
    ("memory.stock", "stock {points}"),
    ("memory.confidence.inferred", "inferred"),
    ("memory.confidence.probable", "probable"),
    ("memory.confidence.tentative", "tentative"),
    ("memory.profile", "Board memory-training profile (object 0x89): tag {tag} · fingerprint {fingerprint}"),
    ("memory.profile_note", "Undecoded per-board boot data, probably memory-interface training. A difference does not mean one BIOS is faster. It only takes effect by flashing the whole ROM; the override cannot apply it."),
    ("memory.profile_unrecognized", "Board memory-training profile not recognized: {reason}"),
    ("memory.raw", "Raw bytes"),
    ("memory.compare", "Compare with another ROM…"),
    ("memory.compare_dialog", "Choose a ROM to compare"),
    ("memory.comparing", "Comparing the memory tables…"),
    ("memory.compared", "Compared with {file}: identical or different only, never better or worse."),
    ("memory.compare_failed", "Comparison failed: {message}"),
    ("memory.section.configurations", "Memory configurations"),
    ("memory.section.bands", "Memory clock bands"),
    ("memory.section.timings", "Timing entries"),
    ("memory.section.tables", "Memory tables (SHA-256)"),
    ("memory.section.board_profile", "Board memory-training profile"),
    ("memory.identical", "{section}: identical"),
    ("memory.differs", "{section}: differs"),
    ("memory.differs_entries", "{section}: differs (entries: {count})"),
    ("memory.differs_tables", "{section}: differs ({tables})"),
    ("memory.differs_fields", "{section}: differs, meaning unknown (fields: {count})"),
    ("memory.differs_unknown", "{section}: differs, meaning unknown"),
    ("memory.unavailable", "{section}: not recognized in one or both ROMs"),
    ("memory.table.memory_configurations", "memory configurations"),
    ("memory.table.memory_clock_bands", "memory clock bands"),
    ("memory.table.timings", "timings"),
    ("memory.table.training", "training"),
    ("memory.table.training_patterns", "training patterns"),
    ("memory.table.memory_data", "memory data"),
    ("import", "Import from ROM…"),
    ("import.dialog", "Choose a ROM to import values from"),
    ("import.title", "Import from another ROM"),
    ("import.from", "Copy values from {file} into the open ROM. Sections:"),
    ("import.opt_in", "Also import the advanced XOC-style fields"),
    ("import.note", "Values are copied as stored numbers, not adapted to this board: fan speeds, power and current limits and voltage limits from another board can exceed what this board's fans, power connectors, power stages or GPU are rated for, and a clock offset from another board may not be stable on this one. They become pending changes: check them in the change list before saving."),
    ("import.accept", "Import"),
    ("import.close", "Close"),
    ("import.reading", "Reading the other ROM…"),
    ("import.applied", "Imported from {file} as pending changes: {count}."),
    ("import.nothing", "Nothing imported from {file}."),
    ("import.different_device", "The other ROM is for another product of this family (PCI {donor}; this ROM: PCI {target}). Its values were set for that product."),
    ("import.unchanged", "Already equal in both ROMs: {count}."),
    ("import.skipped", "Not imported: {count}."),
    ("import.opt_in_hint", "Some fields go with advanced fields that differ; import again with the advanced fields to take them."),
    ("import.stale", "The open ROM changed; nothing was imported."),
    ("import.failed", "Import failed: {message}"),
    ("import.reason.absent_in_donor", "not in the other ROM"),
    ("import.reason.absent_in_target", "not in this ROM"),
    ("import.reason.read_only_in_donor", "read-only in the other ROM"),
    ("import.reason.per_chip_in_donor", "set per chip in the other ROM, not stored as a number"),
    ("import.reason.read_only_in_target", "read-only in this ROM"),
    ("import.reason.read_only", "read-only in both ROMs"),
    ("import.reason.opt_in", "advanced field, not included"),
    ("import.reason.board_specific", "this board's fan count; never copied"),
    ("import.reason.product_specific", "this product's own temperature limit; never copied"),
    ("import.reason.different_meaning", "another quantity in the other ROM (other units, memory level, power layout or voltage equation)"),
    ("import.reason.held_back", "goes with related fields that are not imported: {fields}"),
    ("import.reason.held_back_many", "go with related fields that are not imported: {fields}"),
    ("import.more", "{fields} and {count} more"),
    ("import.reason.out_of_bounds", "outside this ROM's range ({minimum} to {maximum} {units})"),
    ("import.reason.refused", "refused by the editor: {message} [{code}]"),
    ("changes_heading", "Changes"),
    ("live_none", "No changes yet. Edit a value and the preview updates here."),
    ("live_checking", "Checking changes…"),
    ("live_ok", "Changes verified: {count} · copy integrity OK · {bytes} bytes"),
    ("live_same", "No differences from the original."),
    ("change.not_used", "not used"),
    ("unexpected", "Unexpected error in the editor window, please report it: {message} [{code}]"),
    ("not_a_number", "Enter a number"),
    ("order_hint", "Breaks the floor ≤ rated ≤ ceiling order of its group"),
    ("order_hint_voltage", "Breaks the VMIN < REL floor ≤ REL ≤ ALT order; change these values together"),
    ("order_hint_fan", "Fan limits and curve points must stay within their allowed ranges; change related values together"),
    ("zero_rpm_hint", "With zero RPM on, the upper threshold may not be above point 1 of the same fan curve; change them together"),
    ("zero_rpm_lower_hint", "This lower threshold is at or above point 1 of its fan curve; set it below the upper threshold in the same edit"),
    ("zero_rpm_channels_hint", "A larger count turns on a stored fan whose zero RPM upper threshold is above point 1 of its curve. Turn zero RPM off and save; on that copy change the count and save; then turn zero RPM on with that threshold lowered"),
    ("zero_rpm_channels_locked_hint", "A larger count turns on a stored fan whose zero RPM upper threshold is above point 1 of its curve, and zero RPM is read-only in this ROM, so the count cannot be raised"),
    ("fan_curve_min_hint", "This fan's curve has points below this minimum (down to {value} {units}). Raise those points in the same edit: {points}."),
    ("fan_curve_max_hint", "Fan curves have points above this maximum (up to {value} {units}). Lower those points in the same edit: {points}."),
    ("fan_curve_readonly_hint", "Some blocking curve points are read-only in this image: {points}. Keep the fan limit within their range."),
    ("out_of_range", "Value out of range"),
    ("range_min", "Minimum: {minimum} {units}"),
    ("fix_fields", "Fix the fields marked in red."),
    ("live_failure", "{message} [{code}]"),
    ("windows_short", "Afterburner: {value} MHz"),
    ("range_hint", "Allowed: {minimum} to {maximum} {units}"),
    ("windows_equivalent", "Windows (MSI Afterburner): {value} MHz"),
    ("linux_short", "nvidia-settings: {value} MHz"),
    ("linux_equivalent", "As in MSI Afterburner · Linux (nvidia-settings): {value} MHz"),
    ("factory_offset_on", "turns on a factory offset that is off in this ROM (not tested on such ROMs)"),
    ("copy_note", "Saving creates a new ROM + JSON manifest. Not validated on hardware."),
    ("license_note", "NVIDIA VBIOS Vix Editor {version} · Copyright (C) 2026-2027 panchovix · Free software under the GNU GPL v3 or later, with NO WARRANTY. License and source code: https://github.com/Panchovix/nvidia-vbios-vix-editor"),
    ("save", "Save Copy…"),
    ("heading", "File editor · Saving creates a copy"),
    ("open_prompt", "Open a ROM to inspect its identity and format."),
    ("rel_notice", "REL: equation ceiling, not effective voltage."),
    ("fields_heading", "Fields · values and units"),
    ("preview_heading", "Preview · original → copy"),
    ("no_changes", "No staged changes."),
    ("stage", "Stage and verify"),
    ("reset", "Reset changes"),
    ("ready_help", "Ready. Ctrl+O open · Ctrl+S save copy · Ctrl+R reset · the preview updates as you type"),
    ("saved", "Copy saved: {output}\nManifest: {manifest}"),
    ("saved_loader", "For the VBIOS loaders, load this file instead of the copy: {output}"),
    ("saved_loader_failed", "No file for the VBIOS loaders: {reason}"),
    ("saved_loader_other_failed", "The other file for the VBIOS loaders was not saved: {reason}"),
    ("saved_loader_alternative", "If the loaded file does not apply the edit, try this one instead (experimental): {output}"),
    ("verified", "Preview verified. Save Copy creates ROM + JSON manifest without overwriting files."),
    ("loaded", "ROM loaded. Offline editing; this copy has not been validated on hardware."),
    ("loading", "Reading and inspecting ROM…"),
    ("all_files", "All files"),
    ("open_dialog", "Open ROM for offline editing"),
    ("open_accept", "Open"),
    ("save_accept", "Save Copy"),
    ("cancel", "Cancel"),
    ("file_options", "File options"),
    ("theme", "Theme"),
    ("theme.auto", "System"),
    ("theme.light", "Light"),
    ("theme.dark", "Dark"),
    ("open_builtin", "Open with built-in picker…"),
    ("save_builtin", "Save with built-in picker…"),
    ("open_path", "Open by path…"),
    ("save_path", "Save copy by path…"),
    ("path_label", "File path"),
    ("path_hint", "Type a path on the computer running the editor, also over SSH. Absolute paths and ~/ are supported."),
    ("path_error", "Enter a local filesystem path, not a URL."),
    ("cli_theme", "Theme: auto follows the Windows app mode (elsewhere, the desktop); light or dark"),
    ("cli_file_dialog", "File picker: auto uses the built-in picker over SSH; system uses the desktop dialog"),
    ("local_file", "Choose a local file."),
    ("save_dialog", "Save new copy + JSON manifest"),
    ("stale_dialog", "The ROM or preview changed. Choose the destination again."),
    ("preview_first", "Stage the current preview before saving."),
    ("new_destination", "Choose a new local destination."),
    ("saving", "Saving copy and manifest without overwriting…"),
    ("dirty", "Values changed: Stage and verify to update the preview."),
    ("staging", "Building and verifying preview…"),
    ("reset_done", "Changes reset to the immutable original."),
    ("unknown", "Unknown"),
    ("flag_on", "On"),
    ("flag_off", "Off"),
    ("flag_mixed", "Mixed (on for some fan entries)"),
    ("flag_stock", "Stock"),
    ("unknown_version", "unknown"),
    ("unrecognized", "unrecognized"),
    ("format", "Format: {format}"),
    ("integrity", "Integrity: {summary}"),
    ("integrity_verified", "Verified"),
    ("integrity_failed", "FAILED"),
    ("integrity_unknown", "Unknown (partial inspection only)"),
    ("no_fields", "This format exposes no validated editable fields."),
    ("readonly", "Read-only"),
    ("original", "Original: {value} {units}"),
    ("factory", "Rated default in this ROM: {value} {units}."),
    ("static_ceiling", "Static ceiling; it does not represent effective voltage."),
    ("copy_integrity", "Copy integrity: verified"),
    ("not_hardware_tested", "New copy validated on hardware: no"),
    ("unchanged_preview", "No staged changes. Stage and verify also allows an exact copy of an editable format."),
    ("table_alias", "Same field in table units (the scale Windows tools show); read-only."),
    ("field_alias", "Alias of the main control; read-only."),
    ("failure", "{message} [{code}]"),
    ("failure_generic", "Operation failed"),
    ("cli_description", "Offline NVIDIA VBIOS graphical editor"),
    ("cli_rom", "Optional local ROM"),
    ("cli_language", "Interface language (default: en; independent of host locale)"),
    ("missing_gtk", "GUI requires GTK4 and Python PyGObject (gi): {error}"),
    ("field.power_min_w", "Board power floor"),
    ("field.power_max_w", "Board power ceiling"),
    ("field.nvvdd_rel_max_mv", "NVVDD REL ceiling"),
    ("field.msvdd_rel_max_mv", "MSVDD REL ceiling"),
    ("field.dram_max_table_mhz", "Memory offset ceiling (table)"),
    ("field.memory_offset_max_mhz", "Memory offset ceiling"),
    ("field.current_limit_a", "Input current limit"),
    ("field.ocp_limit_a", "Overcurrent protection (OCP)"),
    ("field.output_ocp", "{rail} output OCP current ceiling"),
    ("field.output_ocp_rated", "{rail} output OCP current limit, rated (experimental)"),
    ("field.output_ocp_advanced", "{rail} output current limit ceiling (advanced, experimental)"),
    ("field.output_ocp_rated_advanced", "{rail} output current limit, rated (advanced, experimental)"),
    ("field.slot_power_rated_w", "PCIe slot power limit, rated"),
    ("field.slot_power_max_w", "PCIe slot power ceiling"),
    ("field.notebook_base_tgp_w", "Notebook base TGP"),
    ("field.runtime_power_limit_unlock", "Expose runtime power limit (nvidia-smi -pl, Afterburner)"),
    ("field.power_battery_w", "Battery power limit (advanced, experimental)"),
    ("field.power_dnotifier_d2_w", "D-notifier D2 power limit (advanced, experimental)"),
    ("field.power_dnotifier_d3_w", "D-notifier D3 power limit (advanced, experimental)"),
    ("field.power_dnotifier_d4_w", "D-notifier D4 power limit (advanced, experimental)"),
    ("field.power_dnotifier_d5_w", "D-notifier D5 power limit (advanced, experimental)"),
    ("field.slot_current_threshold_rated_ma", "PCIe slot current threshold, rated (advanced, experimental)"),
    ("field.slot_current_threshold_max_ma", "PCIe slot current threshold ceiling (advanced, experimental)"),
    ("field.nvvdd_power_threshold_rated_w", "NVVDD output power threshold, rated (advanced, experimental)"),
    ("field.nvvdd_power_threshold_max_w", "NVVDD output power threshold ceiling (advanced, experimental)"),
    ("field.connector_power_max", "Connector power channel {connector} ceiling"),
    ("field.connector_power_rated", "Connector power channel {connector} limit, rated"),
    ("field.connector_power_max_advanced", "Connector power channel {connector} ceiling (advanced)"),
    ("field.connector_power_rated_advanced", "Connector power channel {connector} limit, rated (advanced)"),
    ("connector_input.rating", "This limit caps the power drawn through the auxiliary power connector. The ROM does not store the connector type: a PCIe 8-pin connector is rated for 150 W, a 12V-2x6 (16-pin) cable for the level its sense pins report. Going past what the connector and its cable are rated for puts the cable, the connector and the power supply at risk. That is your call."),
    ("connector_input.limits", "The board power limit and, where the board stores them, the PCIe slot limit and the 12 V input current limit or threshold still apply and may limit next, so raise them together where needed. Not tested on hardware."),
    ("connector_input.threshold", "Row {row} also holds a {amps} A current threshold on this connector input (about {watts} W at 12 V). It cannot be edited here and may hold the connector first."),
    ("connector_input.current_limit", "Row {row} also holds a {amps} A current limit on this connector input (about {watts} W at 12 V; enforcement unknown). It cannot be edited here and may limit next."),
    ("field.connector_sum_power_max_w", "Connector power sum ceiling (experimental)"),
    ("field.connector_sum_power_rated_w", "Connector power sum limit, rated (experimental)"),
    ("summed_cap.connectors", "Row {row} also caps the sum of connector power channels {channels} at {rated} {units} rated / {maximum} {units} maximum and may bind first: raising this limit alone may have no effect."),
    ("summed_cap.channels", "Row {row} also caps the sum of power channels {channels} at {rated} {units} rated / {maximum} {units} maximum and may bind first: raising this limit alone may have no effect."),
    ("summed_cap.raise", "Raise the connector power sum limits too."),
    ("sense_profiles.levels", "This ROM sets its power limits from the 16-pin cable sense pins. This value applies at the top level, most likely a {watts} W cable (inferred, not tested). Lower levels keep their own limits."),
    ("sense_profiles.past_top", "Going past {watts} W is more than that cable is rated for. That is your call."),
    ("fixed_rated.ceiling", "This copy was saved with the ceiling raised alone: the fixed board policies 2/7 still hold {watts} W, not {ceiling} W, so the card can stay limited to {watts} W. Set the ceiling in the original ROM, or change it here to another value, and they follow it."),
    ("notebook.ceiling", "On a laptop, Dynamic Boost requests the running power limit at runtime and this ceiling only caps it. Monitoring tools show this stored ceiling, so raising it alone usually does not raise the running limit. On one RTX 5090 Laptop GPU the running limit went from 175 to about 185 W with the ceiling, the boot default and Notebook base TGP (under Show advanced XOC-style fields, where the ROM has it) raised together to 190, 110 and 165 W. The ceiling alone, or with only one of the other two, left it at 175 W. To raise the running limit, raise the three together. Other laptops are not tested, and the laptop's VRM, cooling and power adapter were sized for the stock limit."),
    ("notebook.default", "To raise the running limit on a laptop, raise this boot default together with the ceiling and Notebook base TGP (under Show advanced XOC-style fields, where the ROM has it), by as many watts as you raise the base TGP. On one RTX 5090 Laptop GPU, 110 W here (from 95 W) with the base TGP raised from 150 to 165 W and a 190 W ceiling took the running limit from 175 to about 185 W. A raised boot default and ceiling without the base TGP left it at 175 W."),
    ("notebook.ada_base_tgp", "Inferred base power before Dynamic Boost. Its effect on Ada has not been tested. Keep it between the boot default and the ceiling. The laptop may enforce a lower limit."),
    ("notebook.base_tgp", "Tested on one RTX 5090 Laptop GPU, where it behaved like the base TGP that Dynamic Boost adds its boost to and raised the running limit only together with the ceiling and the boot default. With 165 W here (from 150 W), a 190 W ceiling and a 110 W boot default (from 95 W) the running limit went from 175 to about 185 W, while the same base TGP and ceiling with the stock boot default left it at 175 W. To raise the running limit, raise the three together, the boot default by as many watts as you raise this value. The ceiling still caps the result. When you change it, it has to stay between the boot default and the ceiling. To go above the ceiling, raise the ceiling with it in the same edit. A copy saved with the ceiling below it or the boot default above it does not show this field but keeps its stored value, and the field comes back once they are moved back. Other laptops are not tested. The laptop's VRM, cooling and power adapter were sized for the stock limit, and a battery that drains while plugged in under full CPU and GPU load means the adapter falls short."),
    ("runtime_limit.note", "Laptop ROMs leave the TGP entry of the power table header empty (0xff), and current drivers then refuse runtime power limit changes (nvidia-smi -pl, MSI Afterburner). On writes the TGP row there, so the driver accepts limits between Board power floor and Board power ceiling; Off writes the empty entry back. For a higher limit from the slider or nvidia-smi -pl, raise only Board power ceiling: Boot default board power, which is 100 % on MSI Afterburner's slider, can stay at stock, and the slider then goes up to the ceiling (113 % for a 130 W ceiling over 115 W). A limit you set lasts until the driver loads again. Dynamic Boost and the laptop's configurable TGP (the NVIDIA platform framework, NVPCF, on Windows; nvidia-powerd on Linux, Ampere and newer) keep their own request on the same row, and the lowest request wins: while they hold one, a higher value has no effect and their next update drops yours. Their request is capped by the ceiling too, so with a raised ceiling they may go above the stock limit by themselves. On battery the lower battery limits still apply. The laptop's VRM, cooling and power adapter were sized for the stock limit."),
    ("runtime_limit.turing", "Tested on one RTX 2070 Laptop GPU on Windows (driver 621.01), with the power limits at stock: with the switch on, MSI Afterburner's power limit slider, refused before, became available, and at 64 % (73.6 W) the GPU drew 71.1 W under load. Nothing above the stock limit was tried, and other Turing laptops are not tested."),
    ("runtime_limit.untested", "Not tested on hardware."),
    ("runtime_limit.r525", "NVIDIA drivers up to R525 (Windows 528.49, Linux 525.89.02) did this by themselves on these ROMs."),
    ("runtime_limit.gb20x", "No NVIDIA driver did this on an RTX 50 laptop: R525, which did it on older laptops, came before these GPUs."),
    ("lpwr.enabled_entries", "This product is not among the reviewed ones, so this switch covers the entries this ROM enables. A copy saved with Off no longer shows the switch, since an entry shipped disabled looks the same as one turned off: keep the original ROM to go back to Stock."),
    ("output_ocp.ampere", "Not tested on hardware. A power cap below the board power ceiling may come from this current limit, though it is not known whether the GPU enforces it. It likely protects the core VRM, which was sized for the stock value. Raising it is your call, and small steps are safer."),
    ("sense_profiles.input_current", "The 12 V input current threshold (rated {amps} A, about {watts} W at 12 V) may also limit, though whether it does is not known. If the power stops short, raise it too, under Show advanced XOC-style fields."),
    ("vmin_clone.memory", "On this ROM the memory clock voltage floor keeps its stock value. A lower VMIN shows only while the memory runs at its lowest clock ({mhz} MHz, single-monitor idle). A higher VMIN shows at every memory clock only above {floor} mV (stock VMIN + {constant} mV). Up to that it also shows only at that lowest clock."),
    ("vmin_tree.tree", "The stock VMIN of this ROM is set per chip from fused values and changes with temperature, so the ROM stores no single value. A value here fixes VMIN at that value for every chip and temperature."),
    ("vmin_tree.step", "Blackwell drivers round VMIN up to a 5 mV step."),
    ("vmin_tree.per_chip", "The stock base value of this VMIN is set per chip from a fused value ({low} to {high} mV), so the ROM stores no single value. A value here fixes that base value. The terms chained after it still add their part for each chip and temperature."),
    ("vmin_tree.risk", "Not tested on hardware. A value below the stock VMIN of this chip can make idle and light-load states unstable, and a higher one raises the idle voltage and power. The driver might also keep the stock VMIN. Removing the override brings the card back, and turning \"Fixed VMIN\" off on a saved copy writes the stock bytes back."),
    ("vmin_tree.switch", "On while the value above fixes VMIN. Off writes the stock bytes back, so VMIN follows the chip again. Save this change and a new VMIN value in separate copies."),
    ("reason.vmin_fixed_stock", "Off: VMIN is the stock value of each chip. Type a value in the minimum voltage row to fix it."),
    ("original_per_chip", "Original: per chip (not stored in the ROM)"),
    ("per_chip_value", "per chip"),
    ("vmin_clone.risk", "Not tested on hardware. A VMIN other than the stock value adds a VFE equation to the ROM, and no Ada card has run an equation added by the editor yet. The override might not load or the driver might fail to start. Removing the override brings the card back."),
    ("fan_stop.template", "This blower board stores no fan-stop values. On also writes the values NVIDIA stores on the {donor} ROM (zero RPM thresholds {pairs} °C); Off on such a copy writes the stock bytes back."),
    ("fan_stop.blower", "No blower card ships with fan stop on. A stopped blower most likely moves no air through the card, memory and power stages included, until the card passes the upper threshold. Restarting a blower from 0 RPM is untested, and dense multi-GPU builds can see heat soak and stop/start cycling. Not tested on hardware on this board."),
    ("fan_stop.off", "This ROM ships with zero RPM off. If the card has a blower fan, a stopped fan most likely moves no air through the card, memory and power stages included, until it passes the upper threshold. Restarting a blower from 0 RPM is untested, and dense multi-GPU builds can see heat soak and stop/start cycling."),
    ("fan_stop.bit4", "With zero RPM on, the fan channel entries of this ROM hold bits 1 and 2 with bit 4 clear, a flag form no shipped ROM runs zero RPM with; whether the fans stop is untested."),
    ("fan_stop.flat", "\"{field}\" equals the upper threshold ({value} °C): with zero RPM on there is no hysteresis, so the fans may stop and start often around that temperature. Set it a few degrees lower."),
    ("fan_stop.copy", "This ROM also keeps a copy of the fan {fan} settings, most likely unused; the editor changes both the same way."),
    ("fan_stop.untested", "Not tested on hardware on Ada or Ampere cards."),
    ("fan_stop.manual", "A fan tool that holds manual control keeps the fans running."),
    ("fan_control.open_loop", "This ROM stores Off. On the one card tested with Off, the fans followed the level points of the fan curves, not the speed points (not verified in the firmware)."),
    ("fan_control.risk", "Off makes a fan percent set the PWM instead of an RPM target, on every fan channel at once: the same percent can give another speed, and 100 % may run a fan past its speed maximum. Tested on one card only, whose fan speed sensor read 0 RPM on one channel."),
    ("fan_level.low", "Every Blackwell ROM ships a maximum fan level of 100 %, and no curve tops out below 81 %. On one RTX 5090 whose fan speed sensor read 0 RPM on that channel, a copy with the maximum level at 45 % and the top curve points at 40 and 45 % loaded, and about two minutes after boot Windows removed the GPU as failing. The cause is unknown, so lower these values far below stock with care."),
    ("field.connector_current_threshold_rated", "Connector channel {connector} current threshold, rated (advanced, experimental)"),
    ("field.connector_current_threshold_max", "Connector channel {connector} current threshold ceiling (advanced, experimental)"),
    ("fan_minimum.lower_only", "Stored above the speed-table value of the ROM, so it can only go down, to {maximum} RPM or less. Lower the minimum fan level with it."),
    ("show_advanced", "Show advanced XOC-style fields"),
    ("shunt_multiplier", "Shunt multiplier (x)"),
    ("shunt_help", "Display only: the VBIOS keeps the values in the fields. Assumes the same multiplier on every 12\u{00a0}V input shunt (connector and PCIe slot). NVVDD/MSVDD output limits are measured by the VRM, not by the shunts, and are not scaled."),
    ("shunt_real", "About {value} {units} real with a x{factor} shunt"),
    ("field.equation", "{rail} {role} equation ceiling"),
    ("field.rel_floor", "{rail} REL floor"),
    ("field.vmin", "{rail} minimum voltage (VMIN)"),
    ("field.vmin_fixed", "{rail} fixed VMIN (experimental)"),
    ("field.vmin_slot", "{rail} rail INFO VMIN-slot equation ceiling (not the evaluated VMIN)"),
    ("field.fixed", "{rail} {role} fixed voltage (experimental)"),
    ("field.fixed_advanced", "{rail} {role} fixed voltage (advanced, experimental)"),
    ("field.nvvdd_rel_alt_follow_ov", "NVVDD REL and ALT follow OV (XOC-style flat voltage limit; advanced, experimental)"),
    ("field.nvvdd_rel_alt_follow_ov_mv", "NVVDD flat voltage (REL = ALT = OV)"),
    ("field.runtime_voltage_offsets", "Runtime voltage offsets (mVolt+-compatible hooks; advanced)"),
    ("runtime_offsets.note", "Adds runtime voltage-offset hooks (mVolt+-compatible) to the REL, ALT, OV and VMIN limits of each rail, for tools that write the VFE variable at runtime: the value they write, in µV and clamped to ±1.25 V, is added to each limit. With no such tool it stays 0 and nothing changes, and the voltages set in this window still apply. Off removes the hooks. Open and edit a copy with hooks only with this editor version or newer: older ones show the hook clamp (1250 mV) as the REL and OV ceilings, and editing it breaks the hooks. Tested on hardware on one RTX PRO 4000 SFF."),
    ("runtime_offsets.dirty", "On this ROM the unused entries the hooks take ({entries}) hold leftover bytes: off writes clean unused bytes there, so a copy switched on and then off differs from the original at those bytes."),
    ("field.power_default_w", "Boot default board power"),
    ("field.input_current_rated_ma", "12 V input current limit, rated"),
    ("field.input_current_max_ma", "12 V input current ceiling"),
    ("field.input_threshold_rated_ma", "12 V input current threshold, rated (advanced)"),
    ("field.input_threshold_max_ma", "12 V input current threshold ceiling (advanced)"),
    ("field.gpc_offset_max_mhz", "Core (GPC) offset ceiling"),
    ("field.gpc_offset_min_mhz", "Core (GPC) offset floor (experimental)"),
    ("field.memory_offset_min_mhz", "Memory offset floor"),
    ("field.dram_min_table_mhz", "Memory offset floor (table)"),
    ("field.input_current_policy7_limit_ma", "Policy 7 limit linked to 12 V input (experimental)"),
    ("field.clock_domain_max", "{domain} offset ceiling (experimental)"),
    ("field.clock_domain_min", "{domain} offset floor (experimental)"),
    ("reason.generic_ocp", "Generic OCP policy is unvalidated; known ceilings are shown per output rail."),
    ("reason.linked_input", "Policy 7 stores a limit linked to the 12 V input policy; it may cap the input current. Not tested on hardware; not a hardware-safe current rating."),
    ("reason.generic_input", "Generic input-current placeholder; the reviewed 12 V input policy is shown as separate mA fields."),
    ("reason.policy", "The units and meaning of this policy are unvalidated."),
    ("reason.ocp", "The OCP field location is unvalidated."),
    ("reason.memory_conversion", "The memory domain and its MHz conversion are unvalidated."),
    ("reason.memory", "Memory units and this editing variant are unvalidated."),
    ("reason.single_rail", "This single-rail format exposes only NVVDD."),
    ("reason.rail", "Rail identity and its editing variant are unvalidated."),
    ("reason.clock", "The clock domain and its MHz conversion are unvalidated."),
    ("reason.max_temp_disabled", "The thermal policy holding this limit is disabled in this ROM (as on XOC-style ROMs), so the value is not applied. The editor does not enable it."),
    ("reason.max_temp_unequal", "The three stored temperatures of this limit differ in this ROM; the editor only writes them together."),
    ("reason.max_temp_unrecognized", "This thermal policy entry does not have the layout of the reviewed ROMs."),
    ("reason.max_temp_no_policy", "This ROM names no max operating temperature policy (as on XOC-style ROMs), so none is applied. The editor does not add one."),
    ("reason.max_temp_lower_limit", "This ROM also stores a lower temperature limit of the same kind, as Ampere and Ada laptop ROMs do, and it is not known which one limits the GPU first. The editor keeps both as stored."),
    ("reason.factory_offset_fraction", "The stored factory offset is not a whole number of MHz, unlike every reviewed ROM. The driver uses it truncated to whole MHz; the editor keeps it as stored."),
    ("reason.factory_unreviewed", "The factory overclock record or the clock table of this ROM does not have the layout of the reviewed ROMs, so the editor keeps it as stored."),
    ("reason.factory_boost", "Rated boost clock of the factory overclock. The driver writes it into a performance state at boot; the editor keeps it as stored."),
    ("reason.depends_on", "Turn on \"{switch}\" to change this value. While it is off, the stored value is kept."),
    ("reason.depends_on_stock", "Set \"{switch}\" to Stock to change this value. While it is Off, the stored value is kept."),
    ("reason.fan_channel_off", "Not used while the fan channel count is {count}: the copy keeps fan {fan} stored but off, and a count of {fan} or more turns it on again."),
    ("reason.perf_cf_policy", "The utilization policy entry of this ROM does not have the layout of the reviewed ROMs, so neither it nor its controllers are editable."),
    ("reason.perf_cf_controller", "This controller does not have the layout of the reviewed ROMs."),
    ("reason.lpwr_mixed", "Some entries of this feature are enabled and others are not in this ROM, unlike the reviewed ROMs."),
    ("reason.lpwr_gr_rg_unrecognized", "A GR rail gating entry of this ROM does not store the reviewed value."),
    ("reason.lpwr_stock_unrecognized", "An entry of this feature in this ROM does not store a reviewed value."),
    ("reason.lpwr_table_unreviewed", "This feature is enabled in this ROM, but none of the reviewed ROMs of this GPU family have this table."),
    ("reason.lpwr_time_switch", "The switch of this idle time is read-only in this ROM."),
    ("reason.fan_zero_rpm_mixed", "Zero RPM is on for some fan entries of this ROM and off for others (bit 2 of their flag byte differs), so neither On nor Off describes it, and the editor changes neither."),
    ("reason.fan_zero_rpm_no_block", "A fan entry of this ROM stores no fan-stop values the driver accepts (the third entry of the RTX A2000 stores zeros) and no reviewed template applies, so zero RPM cannot be turned on."),
    ("reason.fan_zero_rpm_temps_off", "Zero RPM is read-only in this ROM, so its thresholds stay as stored."),
    ("reason.fan_zero_rpm_power_off", "Zero RPM is read-only in this ROM, so its power thresholds stay as stored."),
    ("reason.fan_closed_loop_cooler", "This ROM stores its fan cooler rows the way the ASUS XOC and MSI Lightning RTX 5090 ROMs do, which ship with RPM control off; no ROM with that cooler value ships it on, so the editor leaves it as stored. With it off, a fan percent sets the PWM; on the one card tested that way, the fans followed the level points of the fan curves (not verified in the firmware)."),
    ("reason.fan_policy_copy", "A disabled fan channel of this ROM keeps a copy of another fan's settings, most likely unused, which the editor changes together with them; setting the channel count would switch that copy off or turn its channel on, so the count stays as stored."),
    ("reason.fan_low_extra", "This ROM stores an extra fan curve, used for every fan, in the entry of a second fan channel that it disables; setting the channel count would switch that curve off or turn its channel on, so the count stays as stored."),
    ("reason.follow_ov_clamp", "REL and ALT follow OV in this ROM, so REL, ALT and OV share one voltage: set it in \"NVVDD flat voltage (REL = ALT = OV)\", shown with the advanced fields."),
    ("reason.follow_ov_rel_clamp", "REL follows OV in this ROM, so REL and OV share one voltage: set it in \"NVVDD flat voltage (REL = ALT = OV)\", shown with the advanced fields."),
    ("reason.follow_ov_switch_off", "Turn on \"NVVDD REL and ALT follow OV\", save the copy and open it to set this value."),
    ("reason.follow_ov_hooks", "Runtime voltage-offset hooks hold the NVVDD selectors this setting moves: turn off \"Runtime voltage offsets\" and save the copy first."),
    ("reason.runtime_offsets_remove_waits", "An edit saved after the hooks (the GPC curve offset or the copy of the NVVDD flat voltage) took the next unused VFE entries, so removing the hooks now would leave a gap before them: set it back first (the GPC curve offset to 0), save the copy and open it."),
    ("reason.runtime_offsets_partial", "This ROM holds an incomplete or foreign set of runtime voltage-offset hooks, so the switch and the voltages of the hooked limits are read-only: edit the original ROM instead."),
    ("reason.runtime_offsets_blocked", "The runtime voltage-offset hooks cannot be added to or removed from this ROM."),
    ("reason.generic", "Editing unavailable for this field."),
    ("error.INVALID_IMAGE", "Open a ROM first"),
    ("error.INVALID_CHANGES", "Stage a verified preview before saving"),
    ("error.FIELD_READ_ONLY", "This field is read-only"),
    ("error.CONFLICTING_FIELDS", "Choose one representation of the field"),
    ("error.UNKNOWN_FIELD", "This field is unknown or unvalidated"),
    ("error.INVALID_VALUE", "Enter a valid finite number"),
    ("error.OUT_OF_BOUNDS", "The value is outside the allowed range or breaks the minimum/default/maximum order"),
    ("error.UNREPRESENTABLE_VALUE", "The value cannot be stored exactly in this format"),
    ("error.INTEGRITY_FAILED", "ROM integrity checks failed"),
    ("error.SOURCE_OVERWRITE", "Choose a destination different from the source"),
    ("error.SOURCE_CHANGED", "The source changed since it was opened"),
    ("error.OUTPUT_EXISTS", "The output or manifest already exists"),
    ("error.LOADER_OUTPUT_EXISTS", "A -loader file for this name already exists, maybe from an earlier copy: delete it or choose another name"),
    ("error.IO_ERROR", "Unable to read or write the file"),
    ("error.INVALID_PATH", "Choose a valid local path"),
    ("error.UNSUPPORTED_ARCHITECTURE", "This architecture supports inspection only"),
    ("error.UNSUPPORTED_FORMAT", "This format supports inspection only"),
    ("error.FAMILY_MISMATCH", "The other ROM is of another GPU family or format; import needs one of the same family"),
    ("error.DEPENDENT_FIELD_DISABLED", "This value depends on a switch that is off; turn the switch on to change it"),
    ("error.ZERO_RPM_ABOVE_CURVE", "With zero RPM on, a zero RPM upper threshold may not be above point 1 of its fan curve; lower the threshold, with the lower threshold below it where needed, or keep the point above it, in the same edit"),
    ("error.SEPARATE_EDIT_REQUIRED", "Save these changes in separate copies. The fan channel count goes before the fan limits, curves, zero RPM or RPM control, and the REL/ALT follow OV setting before the voltages. Zero RPM and fan RPM control are saved apart too. On some RTX 4090 ROMs VMIN and the GPC curve offset also need separate saves, as do the NVVDD flat voltage and the GPC curve offset on some Blackwell ROMs, and so do zero RPM off and its thresholds on a copy where zero RPM wrote fan-stop values. On Blackwell ROMs the runtime voltage offsets switch is saved apart from the GPC curve offset and the REL/ALT follow OV setting, and with hooks installed after a GPC curve offset, turn the switch off before setting that offset back to 0. Save one, then open the copy to change the rest"),
    ("cli_usage", "usage: "),
    ("cli_positionals", "positional arguments"),
    ("cli_options", "options"),
    ("cli_help", "Show this help message and exit"),
];

pub const MESSAGES_ES: &[(&str, &str)] = &[
    ("window_title", "NVIDIA VBIOS — Editor de archivos"),
    ("open", "Abrir ROM…"),
    ("app_title", "Editor de VBIOS NVIDIA"),
    ("no_file", "Ninguna ROM abierta"),
    ("welcome", "Abre una ROM para empezar. Guardar siempre crea una copia nueva; el archivo original nunca se modifica."),
    ("section.power", "Potencia"),
    ("section.voltage", "Voltaje"),
    ("section.clocks", "Offsets de reloj"),
    ("section.current", "Corriente y protección"),
    ("section.other", "Otros"),
    ("section.fans", "Ventiladores"),
    ("field.fan_pwm_frequency_hz", "Frecuencia PWM de los ventiladores (experimental)"),
    ("field.fan_channels", "Canales de ventilador (experimental)"),
    ("field.fan_zero_rpm", "Parada de ventiladores en reposo (avanzado)"),
    ("field.fan_closed_loop", "Control de ventiladores por RPM (avanzado, experimental)"),
    ("reason.fan_layout", "Esta tabla no guarda otra disposición de canales de ventilador, o los máximos de un canal guardado quedan por debajo de las curvas adicionales."),
    ("field.fan_min_rpm", "Velocidad mínima del ventilador {fan}"),
    ("field.fan_max_rpm", "Velocidad máxima del ventilador {fan}"),
    ("field.fan_min_pct", "Nivel mínimo del ventilador {fan} (avanzado)"),
    ("field.fan_max_pct", "Nivel máximo del ventilador {fan} (avanzado, experimental)"),
    ("field.fan_curve_temp_c", "Curva del ventilador {fan}, punto {point}: temperatura (experimental)"),
    ("field.fan_curve_rpm", "Curva del ventilador {fan}, punto {point}: velocidad"),
    ("field.fan_curve_pct", "Curva del ventilador {fan}, punto {point}: nivel (avanzado)"),
    ("field.fan_extra_curve_temp_c", "Curva adicional {curve}, punto {point}: temperatura (experimental)"),
    ("field.fan_extra_curve_rpm", "Curva adicional {curve}, punto {point}: velocidad (experimental)"),
    ("field.fan_extra_curve_pct", "Curva adicional {curve}, punto {point}: nivel (avanzado, experimental)"),
    ("field.fan_zero_rpm_low_temp_c", "Ventilador {fan}, parada en reposo: umbral inferior (avanzado, experimental)"),
    ("field.fan_zero_rpm_high_temp_c", "Ventilador {fan}, parada en reposo: umbral superior (avanzado)"),
    ("field.fan_extra_zero_rpm_low_temp_c", "Curva adicional {curve}, parada en reposo: umbral inferior (avanzado, experimental)"),
    ("field.fan_extra_zero_rpm_high_temp_c", "Curva adicional {curve}, parada en reposo: umbral superior (avanzado, experimental)"),
    ("field.fan_zero_rpm_low_power_w", "Ventilador {fan}, parada en reposo: potencia inferior (avanzado, experimental)"),
    ("field.fan_zero_rpm_high_power_w", "Ventilador {fan}, parada en reposo: potencia superior (avanzado, experimental)"),
    ("field.fan_extra_zero_rpm_low_power_w", "Curva adicional {curve}, parada en reposo: potencia inferior (avanzado, experimental)"),
    ("field.fan_extra_zero_rpm_high_power_w", "Curva adicional {curve}, parada en reposo: potencia superior (avanzado, experimental)"),
    ("field.memory_point_follows_offset", "El clock de memoria de {mhz} MHz sigue el offset de memoria (avanzado, experimental)"),
    ("field.gpc_curve_offset_mhz", "Offset de la curva GPC (avanzado, experimental)"),
    ("field.factory_gpc_offset_mhz", "Offset GPC de fábrica (overclock del fabricante, experimental)"),
    ("field.factory_memory_offset_mhz", "Offset de memoria de fábrica (overclock del fabricante, experimental)"),
    ("field.factory_rated_boost_mhz", "Clock boost nominal de fábrica"),
    ("field.max_operating_temp_c", "Temperatura máxima de funcionamiento (experimental)"),
    ("section.advanced", "Avanzado: controladores de rendimiento y ahorro en reposo"),
    ("section.advanced_note", "Blackwell, Ada, Ampere y Turing. Experimental y sin probar en hardware. La política de utilización y sus controladores deciden cómo el driver sube y baja los clocks GPC, de memoria (DRAM) y de video (VID) según la carga. No está probado que el driver use esta tabla en ninguna de estas tarjetas. Un objetivo más bajo sube los clocks antes, con más consumo y calor. Los interruptores de ahorro en reposo dejan cada función como viene (De fábrica) o la apagan (Desactivado), y deberían actuar solo en reposo o con carga ligera. Ahorro en reposo muestra solo las funciones que la ROM trae activadas. Desactivado gasta un poco más en reposo, y tiempos de reposo muy cortos pueden causar tirones o, rara vez, pantalla negra en reposo. Un valor que depende de un interruptor queda en gris mientras ese interruptor está apagado. Esta sección se muestra con o sin Mostrar campos avanzados (estilo XOC), e Importar desde ROM… nunca la copia."),
    ("section.advanced_perf", "Controladores de clocks"),
    ("section.advanced_lpwr", "Ahorro en reposo"),
    ("field.perf_cf_util_policy", "Política de clocks por utilización (experimental)"),
    ("field.perf_cf_target_pct", "Objetivo de utilización {domain} (experimental)"),
    ("field.perf_cf_jump_pct", "Umbral de salto {domain} (experimental)"),
    ("field.perf_cf_hysteresis_down", "Histéresis de bajada {domain} (muestras, experimental)"),
    ("field.perf_cf_hysteresis_up", "Histéresis de subida {domain} (muestras, experimental)"),
    ("field.lpwr_gr_power_gating", "Power gating de GR (experimental)"),
    ("field.lpwr_mscg", "Clock gating del sistema de memoria, MSCG (experimental)"),
    ("field.lpwr_nvdec_gating", "Power gating de NVDEC (experimental)"),
    ("field.lpwr_nvenc_gating", "Power gating de NVENC (experimental)"),
    ("field.lpwr_ofa_gating", "Power gating de OFA (experimental)"),
    ("field.lpwr_nvjpg_gating", "Power gating de NVJPG (experimental)"),
    ("field.lpwr_difr", "Ahorro de energía con imagen fija, DIFR (experimental)"),
    ("field.lpwr_difr_dfpr_idle_ms", "Tiempo de reposo DFPR de DIFR (experimental)"),
    ("field.lpwr_difr_sw_asr_idle_us", "Tiempo de reposo SW-ASR de DIFR (experimental)"),
    ("field.lpwr_difr_cg_idle_us", "Tiempo de reposo del clock gating de DIFR (experimental)"),
    ("field.lpwr_gr_rail_gating", "Rail gating de GR (experimental)"),
    ("field.lpwr_gr_rail_gating_idle_us", "Tiempo de reposo del rail gating de GR (pasos de 10 µs, experimental)"),
    ("section.readonly", "Campos de solo lectura ({count})"),
    ("section.voltage_note", "REL y OV son techos de ecuación; un voltaje fijo REL o ALT fija el valor de una ecuación constante, y un REL fijo queda igual o por debajo de ALT: para subirlo más, sube ALT en la misma edición. VMIN cambia un valor guardado; las ecuaciones encadenadas pueden cambiar el mínimo efectivo."),
    ("section.unsupported", "Algunos campos de esta sección no se muestran: esta VBIOS usa una disposición que el editor aún no admite."),
    ("badge.experimental", "experimental"),
    ("memory.title", "Memoria (solo lectura)"),
    ("memory.note", "Decodificado de las tablas de la ROM. Los nombres \"inferidos\" salen de patrones de bytes, no de documentación de NVIDIA. La configuración que usa tu tarjeta la fija la placa."),
    ("memory.loading", "Leyendo las tablas de memoria…"),
    ("memory.unrecognized", "Tablas de memoria no reconocidas: {reason}"),
    ("memory.section_unrecognized", "{section}: no se reconoce ({reason})"),
    ("memory.configurations", "Configuraciones de memoria"),
    ("memory.configuration", "Strap {strap} → columna {column} · {vendor} · tipo {type}"),
    ("memory.type_guess", "{code} (probablemente {name})"),
    ("memory.vendor_code", "fabricante {code}"),
    ("memory.timings", "Entradas de timings, en ciclos del controlador"),
    ("memory.stock_bands", "Bandas que contienen los clocks de memoria de fábrica; Bytes en bruto lista todas las bandas."),
    ("memory.all_bands", "Los clocks de memoria de fábrica no se leen en esta ROM; se muestran todas las bandas."),
    ("memory.column", "Strap {straps} → columna {column} · {vendor}"),
    ("memory.no_entries", "Sin entrada de timings en estas bandas."),
    ("memory.outside_table", "Fuera de la tabla de clocks de memoria (columnas 0–{last})."),
    ("memory.band", "Banda (MHz)"),
    ("memory.entry", "Entrada"),
    ("memory.stock", "fábrica {points}"),
    ("memory.confidence.inferred", "inferido"),
    ("memory.confidence.probable", "probable"),
    ("memory.confidence.tentative", "tentativo"),
    ("memory.profile", "Perfil de entrenamiento de memoria de la placa (objeto 0x89): etiqueta {tag} · huella {fingerprint}"),
    ("memory.profile_note", "Datos de arranque por placa sin decodificar, probablemente entrenamiento de la interfaz de memoria. Una diferencia no significa que una BIOS sea más rápida. Solo tiene efecto al flashear la ROM completa; el override no puede aplicarlo."),
    ("memory.profile_unrecognized", "Perfil de entrenamiento de memoria de la placa no reconocido: {reason}"),
    ("memory.raw", "Bytes en bruto"),
    ("memory.compare", "Comparar con otra ROM…"),
    ("memory.compare_dialog", "Elige una ROM para comparar"),
    ("memory.comparing", "Comparando las tablas de memoria…"),
    ("memory.compared", "Comparado con {file}: solo indica si hay diferencias, nunca cuál es mejor o peor."),
    ("memory.compare_failed", "La comparación falló: {message}"),
    ("memory.section.configurations", "Configuraciones de memoria"),
    ("memory.section.bands", "Bandas de clock de memoria"),
    ("memory.section.timings", "Entradas de timings"),
    ("memory.section.tables", "Tablas de memoria (SHA-256)"),
    ("memory.section.board_profile", "Perfil de entrenamiento de memoria de la placa"),
    ("memory.identical", "{section}: sin diferencias"),
    ("memory.differs", "{section}: con diferencias"),
    ("memory.differs_entries", "{section}: con diferencias (entradas: {count})"),
    ("memory.differs_tables", "{section}: con diferencias ({tables})"),
    ("memory.differs_fields", "{section}: con diferencias de significado desconocido (campos: {count})"),
    ("memory.differs_unknown", "{section}: con diferencias de significado desconocido"),
    ("memory.unavailable", "{section}: no se reconoce en una o ambas ROM"),
    ("memory.table.memory_configurations", "configuraciones de memoria"),
    ("memory.table.memory_clock_bands", "bandas de clock de memoria"),
    ("memory.table.timings", "timings"),
    ("memory.table.training", "entrenamiento"),
    ("memory.table.training_patterns", "patrones de entrenamiento"),
    ("memory.table.memory_data", "datos de memoria"),
    ("import", "Importar desde ROM…"),
    ("import.dialog", "Elige una ROM de la que importar valores"),
    ("import.title", "Importar desde otra ROM"),
    ("import.from", "Copiar valores de {file} a la ROM abierta. Secciones:"),
    ("import.opt_in", "Importar también los campos avanzados (estilo XOC)"),
    ("import.note", "Los valores se copian como números almacenados, sin adaptarlos a esta placa: las velocidades de ventilador, los límites de potencia y corriente y los límites de voltaje de otra placa pueden superar lo que soportan los ventiladores, los conectores de alimentación, las etapas de potencia o la GPU de esta placa, y un offset de reloj de otra placa puede no ser estable en esta. Quedan como cambios pendientes: revísalos en la lista de cambios antes de guardar."),
    ("import.accept", "Importar"),
    ("import.close", "Cerrar"),
    ("import.reading", "Leyendo la otra ROM…"),
    ("import.applied", "Importados de {file} como cambios pendientes: {count}."),
    ("import.nothing", "No se importó nada de {file}."),
    ("import.different_device", "La otra ROM es de otro producto de esta familia (PCI {donor}; esta ROM: PCI {target}). Sus valores se fijaron para ese producto."),
    ("import.unchanged", "Ya iguales en ambas ROM: {count}."),
    ("import.skipped", "No importados: {count}."),
    ("import.opt_in_hint", "Algunos campos van junto con campos avanzados que difieren; importa de nuevo con los campos avanzados para traerlos."),
    ("import.stale", "La ROM abierta cambió; no se importó nada."),
    ("import.failed", "La importación falló: {message}"),
    ("import.reason.absent_in_donor", "no está en la otra ROM"),
    ("import.reason.absent_in_target", "no está en esta ROM"),
    ("import.reason.read_only_in_donor", "de solo lectura en la otra ROM"),
    ("import.reason.per_chip_in_donor", "en la otra ROM se fija por chip, no se guarda como número"),
    ("import.reason.read_only_in_target", "de solo lectura en esta ROM"),
    ("import.reason.read_only", "de solo lectura en ambas ROM"),
    ("import.reason.opt_in", "campo avanzado, no incluido"),
    ("import.reason.board_specific", "cantidad de ventiladores de esta placa; nunca se copia"),
    ("import.reason.product_specific", "límite de temperatura propio de este producto; nunca se copia"),
    ("import.reason.different_meaning", "en la otra ROM es otra magnitud (otras unidades, otro nivel de memoria, otro esquema de potencia u otra ecuación de voltaje)"),
    ("import.reason.held_back", "va junto con campos relacionados que no se importan: {fields}"),
    ("import.reason.held_back_many", "van junto con campos relacionados que no se importan: {fields}"),
    ("import.more", "{fields} y {count} más"),
    ("import.reason.out_of_bounds", "fuera del rango de esta ROM ({minimum} a {maximum} {units})"),
    ("import.reason.refused", "rechazado por el editor: {message} [{code}]"),
    ("changes_heading", "Cambios"),
    ("live_none", "Sin cambios. Edita un valor y la vista previa se actualiza aquí."),
    ("live_checking", "Verificando cambios…"),
    ("live_ok", "Cambios verificados: {count} · integridad de la copia OK · {bytes} bytes"),
    ("live_same", "Sin diferencias con el original."),
    ("change.not_used", "no se usa"),
    ("unexpected", "Error inesperado en la ventana del editor, por favor repórtalo: {message} [{code}]"),
    ("not_a_number", "Introduce un número"),
    ("order_hint", "Rompe el orden mínimo ≤ nominal ≤ máximo de su grupo"),
    ("order_hint_voltage", "Rompe el orden VMIN < piso REL ≤ REL ≤ ALT; cambia estos valores juntos"),
    ("order_hint_fan", "Los límites y puntos de las curvas deben quedar dentro de sus rangos permitidos; cambia los valores relacionados juntos"),
    ("zero_rpm_hint", "Con la parada en reposo activada, el umbral superior no puede quedar por encima del punto 1 de la misma curva; cámbialos juntos"),
    ("zero_rpm_lower_hint", "Este umbral inferior está en el punto 1 de su curva o por encima; bájalo por debajo del umbral superior en la misma edición"),
    ("zero_rpm_channels_hint", "Una cantidad mayor activa un ventilador guardado cuyo umbral superior de parada en reposo está por encima del punto 1 de su curva. Desactiva la parada en reposo y guarda; en esa copia cambia la cantidad y guarda; luego activa la parada en reposo con ese umbral más bajo"),
    ("zero_rpm_channels_locked_hint", "Una cantidad mayor activa un ventilador guardado cuyo umbral superior de parada en reposo está por encima del punto 1 de su curva, y la parada en reposo es de solo lectura en esta ROM, así que la cantidad no se puede subir"),
    ("fan_curve_min_hint", "La curva de este ventilador tiene puntos por debajo de este mínimo (bajan hasta {value} {units}). Sube esos puntos en la misma edición: {points}."),
    ("fan_curve_max_hint", "Las curvas tienen puntos por encima de este máximo (llegan hasta {value} {units}). Baja esos puntos en la misma edición: {points}."),
    ("fan_curve_readonly_hint", "Algunos puntos que bloquean el cambio son de solo lectura en esta imagen: {points}. Mantén el límite del ventilador dentro de su rango."),
    ("out_of_range", "Valor fuera de rango"),
    ("range_min", "Mínimo: {minimum} {units}"),
    ("fix_fields", "Corrige los campos marcados en rojo."),
    ("live_failure", "{message} [{code}]"),
    ("windows_short", "Afterburner: {value} MHz"),
    ("range_hint", "Permitido: {minimum} a {maximum} {units}"),
    ("windows_equivalent", "En Windows (MSI Afterburner): {value} MHz"),
    ("linux_short", "nvidia-settings: {value} MHz"),
    ("linux_equivalent", "Como en MSI Afterburner · En Linux (nvidia-settings): {value} MHz"),
    ("factory_offset_on", "activa un offset de fábrica que está apagado en esta ROM (sin probar en esas ROM)"),
    ("copy_note", "Guardar crea una ROM nueva + manifiesto JSON. Sin validación en hardware."),
    ("license_note", "NVIDIA VBIOS Vix Editor {version} · Copyright (C) 2026-2027 panchovix · Software libre bajo la GNU GPL v3 o posterior, SIN GARANTÍA. Licencia y código fuente: https://github.com/Panchovix/nvidia-vbios-vix-editor"),
    ("save", "Guardar copia…"),
    ("heading", "Editor de archivos · Guardar crea una copia"),
    ("open_prompt", "Abre una ROM para inspeccionar su identidad y formato."),
    ("rel_notice", "REL: techo de ecuación, no voltaje efectivo."),
    ("fields_heading", "Campos · valores y unidades"),
    ("preview_heading", "Vista previa · original → copia"),
    ("no_changes", "Sin cambios preparados."),
    ("stage", "Preparar y verificar"),
    ("reset", "Restablecer cambios"),
    ("ready_help", "Listo. Ctrl+O abrir · Ctrl+S guardar copia · Ctrl+R restablecer · la vista previa se actualiza mientras escribes"),
    ("saved", "Copia guardada: {output}\nManifiesto: {manifest}"),
    ("saved_loader", "Para los cargadores de VBIOS, carga este archivo en vez de la copia: {output}"),
    ("saved_loader_failed", "Sin archivo para los cargadores de VBIOS: {reason}"),
    ("saved_loader_other_failed", "El otro archivo para los cargadores de VBIOS no se guardó: {reason}"),
    ("saved_loader_alternative", "Si el archivo cargado no aplica el cambio, prueba este en su lugar (experimental): {output}"),
    ("verified", "Vista previa verificada. Guardar copia crea ROM + manifiesto JSON; no sobrescribe archivos."),
    ("loaded", "ROM cargada. Edición offline; sin validación de esta copia en hardware."),
    ("loading", "Leyendo e inspeccionando ROM…"),
    ("all_files", "Todos los archivos"),
    ("open_dialog", "Abrir ROM para edición offline"),
    ("open_accept", "Abrir"),
    ("save_accept", "Guardar copia"),
    ("cancel", "Cancelar"),
    ("file_options", "Opciones de archivo"),
    ("theme", "Tema"),
    ("theme.auto", "Sistema"),
    ("theme.light", "Claro"),
    ("theme.dark", "Oscuro"),
    ("open_builtin", "Abrir con selector integrado…"),
    ("save_builtin", "Guardar con selector integrado…"),
    ("open_path", "Abrir por ruta…"),
    ("save_path", "Guardar copia por ruta…"),
    ("path_label", "Ruta del archivo"),
    ("path_hint", "Escribe una ruta del equipo donde corre el editor, también al usar SSH. Se aceptan rutas absolutas y ~/."),
    ("path_error", "Introduce una ruta de archivo local, no una URL."),
    ("cli_theme", "Tema: auto sigue el modo de apps de Windows (en otros sistemas, el escritorio); light o dark"),
    ("cli_file_dialog", "Selector: auto usa el integrado por SSH; system usa el diálogo del escritorio"),
    ("local_file", "Selecciona un archivo local."),
    ("save_dialog", "Guardar copia nueva + manifiesto JSON"),
    ("stale_dialog", "La ROM o vista previa cambió. Elige el destino de nuevo."),
    ("preview_first", "Prepara la vista previa actual antes de guardar."),
    ("new_destination", "Selecciona un destino local nuevo."),
    ("saving", "Guardando copia y manifiesto sin sobrescribir…"),
    ("dirty", "Valores modificados: pulsa Preparar y verificar para actualizar la vista previa."),
    ("staging", "Construyendo y verificando vista previa…"),
    ("reset_done", "Cambios restablecidos al original inmutable."),
    ("unknown", "Desconocido"),
    ("flag_on", "Activado"),
    ("flag_off", "Desactivado"),
    ("flag_mixed", "Mixto (activado en algunas entradas de ventilador)"),
    ("flag_stock", "De fábrica"),
    ("unknown_version", "desconocida"),
    ("unrecognized", "no reconocido"),
    ("format", "Formato: {format}"),
    ("integrity", "Integridad: {summary}"),
    ("integrity_verified", "Verificada"),
    ("integrity_failed", "FALLÓ"),
    ("integrity_unknown", "Desconocida (solo inspección parcial)"),
    ("no_fields", "Este formato no expone campos validados para edición."),
    ("readonly", "Solo lectura"),
    ("original", "Original: {value} {units}"),
    ("factory", "Valor por defecto nominal de esta ROM: {value} {units}."),
    ("static_ceiling", "Techo estático; no representa el voltaje efectivo."),
    ("copy_integrity", "Integridad de copia: verificada"),
    ("not_hardware_tested", "Validación de nueva copia en hardware: no realizada"),
    ("unchanged_preview", "Sin cambios preparados. Preparar y verificar también permite guardar una copia exacta de un formato editable."),
    ("table_alias", "Mismo campo en unidades de tabla (la escala de las herramientas de Windows); solo lectura."),
    ("field_alias", "Alias del control principal; solo lectura."),
    ("failure", "{message} [{code}]"),
    ("failure_generic", "La operación falló"),
    ("cli_description", "Editor gráfico offline de NVIDIA VBIOS"),
    ("cli_rom", "ROM local opcional"),
    ("cli_language", "Idioma de la interfaz (predeterminado: en; independiente del idioma del sistema)"),
    ("missing_gtk", "La GUI requiere GTK4 y Python PyGObject (gi): {error}"),
    ("field.power_min_w", "Piso de potencia de la placa"),
    ("field.power_max_w", "Techo de potencia de la placa"),
    ("field.nvvdd_rel_max_mv", "Techo REL de NVVDD"),
    ("field.msvdd_rel_max_mv", "Techo REL de MSVDD"),
    ("field.dram_max_table_mhz", "Techo de offset de memoria (tabla)"),
    ("field.memory_offset_max_mhz", "Techo de offset de memoria"),
    ("field.current_limit_a", "Límite de corriente de entrada"),
    ("field.ocp_limit_a", "Protección contra sobrecorriente (OCP)"),
    ("field.output_ocp", "Techo de corriente OCP de salida de {rail}"),
    ("field.output_ocp_rated", "Límite de corriente OCP de salida de {rail}, nominal (experimental)"),
    ("field.output_ocp_advanced", "Techo del límite de corriente de salida de {rail} (avanzado, experimental)"),
    ("field.output_ocp_rated_advanced", "Límite de corriente de salida de {rail}, nominal (avanzado, experimental)"),
    ("field.slot_power_rated_w", "Límite de potencia del slot PCIe, nominal"),
    ("field.slot_power_max_w", "Techo de potencia del slot PCIe"),
    ("field.slot_current_threshold_rated_ma", "Umbral de corriente del slot PCIe, nominal (avanzado, experimental)"),
    ("field.slot_current_threshold_max_ma", "Techo del umbral de corriente del slot PCIe (avanzado, experimental)"),
    ("field.nvvdd_power_threshold_rated_w", "Umbral de potencia de salida NVVDD, nominal (avanzado, experimental)"),
    ("field.nvvdd_power_threshold_max_w", "Techo del umbral de potencia de salida NVVDD (avanzado, experimental)"),
    ("field.connector_power_max", "Techo del canal de potencia de conector {connector}"),
    ("field.connector_power_rated", "Límite del canal de potencia de conector {connector}, nominal"),
    ("field.connector_power_max_advanced", "Techo del canal de potencia de conector {connector} (avanzado)"),
    ("field.connector_power_rated_advanced", "Límite del canal de potencia de conector {connector}, nominal (avanzado)"),
    ("connector_input.rating", "Este límite acota la potencia que entra por el conector de alimentación auxiliar. La ROM no guarda el tipo de conector: un conector PCIe de 8 pines admite 150 W, y un cable 12V-2x6 (16 pines), el nivel que indican sus pines de detección. Pasar de lo que admiten el conector y su cable pone en riesgo el cable, el conector y la fuente. Es decisión tuya."),
    ("connector_input.limits", "El límite de potencia de la placa y, donde la placa los guarda, el límite del slot PCIe y el límite o umbral de corriente de entrada de 12 V siguen vigentes y pueden limitar después, así que súbelos juntos donde haga falta. Sin probar en hardware."),
    ("connector_input.threshold", "La fila {row} también guarda un umbral de corriente de {amps} A en esta entrada del conector (unos {watts} W a 12 V). No se puede editar aquí y puede frenar el conector antes."),
    ("connector_input.current_limit", "La fila {row} también guarda un límite de corriente de {amps} A en esta entrada del conector (unos {watts} W a 12 V; no se sabe si se aplica). No se puede editar aquí y puede limitar después."),
    ("field.connector_sum_power_max_w", "Techo de la suma de potencia de conectores (experimental)"),
    ("field.connector_sum_power_rated_w", "Límite de la suma de potencia de conectores, nominal (experimental)"),
    ("summed_cap.connectors", "La fila {row} también limita la suma de los canales de potencia de conector {channels} a {rated} {units} nominal / {maximum} {units} máximo y puede actuar primero: subir solo este límite puede no tener efecto."),
    ("summed_cap.channels", "La fila {row} también limita la suma de los canales de potencia {channels} a {rated} {units} nominal / {maximum} {units} máximo y puede actuar primero: subir solo este límite puede no tener efecto."),
    ("summed_cap.raise", "Sube también los límites de la suma de potencia de conectores."),
    ("sense_profiles.levels", "Esta ROM fija sus límites de potencia según los pines de detección del cable de 16 pines. Este valor se aplica en el nivel más alto, probablemente un cable de {watts} W (deducido, sin probar). Los niveles más bajos mantienen sus propios límites."),
    ("sense_profiles.past_top", "Pasar de {watts} W supera lo que admite ese cable. Es decisión tuya."),
    ("fixed_rated.ceiling", "Esta copia se guardó subiendo solo el techo: las políticas fijas 2/7 de la placa siguen en {watts} W, no en {ceiling} W, así que la tarjeta puede quedar limitada a {watts} W. Ajusta el techo en la ROM original, o cámbialo aquí a otro valor, y ellas lo siguen."),
    ("notebook.ceiling", "En un portátil, Dynamic Boost pide el límite de potencia en uso mientras funciona y este techo solo lo acota. Las herramientas de monitoreo muestran este techo guardado, así que subir solo el techo por lo general no sube el límite en uso. En una RTX 5090 Laptop GPU el límite en uso pasó de 175 a unos 185 W con el techo, la potencia por defecto al arrancar y el TGP base del portátil subidos juntos a 190, 110 y 165 W. Subir solo el techo, o el techo con uno solo de los otros dos, lo dejó en 175 W. Para subir el límite en uso, sube los tres juntos. El TGP base del portátil está en Mostrar campos avanzados (estilo XOC) cuando la ROM lo tiene. Otros portátiles no se probaron, y el VRM, la refrigeración y el cargador del portátil se dimensionaron para el límite de fábrica."),
    ("notebook.default", "Para subir el límite en uso en un portátil, sube esta potencia por defecto al arrancar junto con el techo y el TGP base del portátil, tantos vatios como subas el TGP base. El TGP base está en Mostrar campos avanzados (estilo XOC) cuando la ROM lo tiene. En una RTX 5090 Laptop GPU, con 110 W aquí (de 95 W), el TGP base subido de 150 a 165 W y un techo de 190 W, el límite en uso pasó de 175 a unos 185 W. Subir la potencia por defecto al arrancar y el techo sin el TGP base lo dejó en 175 W."),
    ("notebook.ada_base_tgp", "Posible potencia base antes de Dynamic Boost. Su efecto en Ada aún no se ha probado. Debe quedar entre la potencia por defecto al arrancar y el techo. El portátil puede imponer un límite menor."),
    ("notebook.base_tgp", "Probado en una RTX 5090 Laptop GPU, donde se comportó como el TGP base al que Dynamic Boost le suma su boost y subió el límite en uso solo junto con el techo y la potencia por defecto al arrancar. Con 165 W aquí (de 150 W), un techo de 190 W y 110 W por defecto al arrancar (de 95 W), el límite en uso pasó de 175 a unos 185 W, mientras que el mismo TGP base y el mismo techo con la potencia por defecto de fábrica lo dejaron en 175 W. Para subir el límite en uso, sube los tres juntos, la potencia por defecto al arrancar tantos vatios como subas este valor. El techo sigue siendo el tope. Si lo cambias, tiene que quedar entre la potencia por defecto al arrancar y el techo. Para pasar del techo, sube el techo junto con él en la misma edición. Una copia guardada con el techo por debajo de este valor o la potencia por defecto al arrancar por encima no muestra este campo pero conserva su valor guardado, y el campo vuelve al deshacer ese cambio. Otros portátiles no se probaron. El VRM, la refrigeración y el cargador del portátil se dimensionaron para el límite de fábrica, y si la batería se descarga enchufada con la CPU y la GPU a plena carga, el cargador no alcanza."),
    ("runtime_limit.note", "Las ROM de portátil dejan vacía (0xff) la entrada del TGP en el encabezado de la tabla de potencia, y con eso los drivers actuales rechazan los cambios del límite de potencia en uso (nvidia-smi -pl, MSI Afterburner). Activado escribe ahí la fila del TGP, y el driver acepta entonces límites entre el piso y el techo de potencia de la placa; Desactivado vuelve a dejar la entrada vacía. Para un límite más alto desde el deslizador o nvidia-smi -pl, sube solo el techo de potencia de la placa: la potencia por defecto al arrancar, que es el 100 % del deslizador de MSI Afterburner, puede quedar de fábrica, y el deslizador llega entonces hasta el techo (113 % con un techo de 130 W sobre 115 W). El límite que fijes dura hasta que el driver vuelva a cargar. Dynamic Boost y el TGP configurable del portátil (NVPCF, el framework de plataforma de NVIDIA, en Windows; nvidia-powerd en Linux, desde Ampere) mantienen su propio pedido sobre la misma fila, y gana el pedido más bajo: mientras tengan uno, un valor más alto no tiene efecto y su próxima actualización borra el tuyo. Ese pedido también queda limitado por el techo, así que con un techo más alto podrían pasar por sí solos del límite de fábrica. Con batería siguen rigiendo los límites de batería, que son más bajos. El VRM, la refrigeración y el cargador del portátil se dimensionaron para el límite de fábrica."),
    ("runtime_limit.turing", "Probado en una RTX 2070 Laptop GPU con Windows (driver 621.01), con los límites de potencia de fábrica: con el interruptor activado, el deslizador del límite de potencia de MSI Afterburner, que antes estaba bloqueado, quedó disponible, y al 64 % (73,6 W) la GPU consumió 71,1 W bajo carga. No se probó nada por encima del límite de fábrica, y otros portátiles Turing no se probaron."),
    ("runtime_limit.untested", "Sin probar en hardware."),
    ("runtime_limit.r525", "Los drivers de NVIDIA hasta R525 (Windows 528.49, Linux 525.89.02) hacían esto por sí solos en estas ROM."),
    ("runtime_limit.gb20x", "Ningún driver de NVIDIA hizo esto en un portátil RTX 50: R525, que lo hacía en portátiles anteriores, salió antes que estas GPU."),
    ("lpwr.enabled_entries", "Este producto no está entre los revisados, así que este interruptor cubre las entradas que esta ROM activa. Una copia guardada con Desactivado ya no muestra el interruptor, porque una entrada que viene desactivada se ve igual que una apagada: guarda la ROM original para volver a De fábrica."),
    ("output_ocp.ampere", "Sin probar en hardware. Un tope de potencia por debajo del techo de potencia de la placa puede venir de este límite de corriente, aunque no se sabe si la GPU lo aplica. Probablemente protege el VRM del núcleo, que se dimensionó para el valor de fábrica. Subirlo queda a tu criterio, y es más seguro hacerlo en pasos pequeños."),
    ("sense_profiles.input_current", "El umbral de corriente de entrada de 12 V (nominal {amps} A, unos {watts} W a 12 V) también puede limitar, aunque no se sabe si lo hace. Si la potencia se queda corta, súbelo también, en Mostrar campos avanzados (estilo XOC)."),
    ("vmin_clone.memory", "En esta ROM el piso de voltaje del reloj de memoria mantiene su valor de fábrica. Un VMIN más bajo solo se nota mientras la memoria va a su reloj más bajo ({mhz} MHz, reposo con un monitor). Un VMIN más alto se nota con cualquier reloj de memoria solo por encima de {floor} mV (VMIN de fábrica + {constant} mV). Hasta ahí también se nota solo en ese reloj más bajo."),
    ("vmin_tree.tree", "El VMIN de fábrica de esta ROM se fija por chip a partir de valores de fusibles y cambia con la temperatura, así que la ROM no guarda un valor único. Un valor aquí fija el VMIN en ese valor para todo chip y temperatura."),
    ("vmin_tree.step", "Los drivers de Blackwell redondean el VMIN hacia arriba a pasos de 5 mV."),
    ("vmin_tree.per_chip", "El valor base de fábrica de este VMIN se fija por chip a partir de un valor de fusibles ({low} a {high} mV), así que la ROM no guarda un valor único. Un valor aquí fija ese valor base. Los términos encadenados después siguen sumando su parte según el chip y la temperatura."),
    ("vmin_tree.risk", "Sin probar en hardware. Un valor por debajo del VMIN de fábrica de este chip puede volver inestables el reposo y las cargas ligeras, y uno más alto sube el voltaje y el consumo en reposo. También puede que el driver mantenga el VMIN de fábrica. Quitar el override devuelve la tarjeta a como estaba, y desactivar \"VMIN fijo\" en una copia guardada escribe de vuelta los bytes de fábrica."),
    ("vmin_tree.switch", "Activado mientras el valor de arriba fija el VMIN. Desactivado escribe de vuelta los bytes de fábrica, así el VMIN vuelve a seguir al chip. Guarda este cambio y un VMIN nuevo en copias separadas."),
    ("reason.vmin_fixed_stock", "Desactivado: el VMIN es el de fábrica de cada chip. Escribe un valor en la fila del voltaje mínimo para fijarlo."),
    ("original_per_chip", "Original: por chip (no está guardado en la ROM)"),
    ("per_chip_value", "por chip"),
    ("vmin_clone.risk", "Sin probar en hardware. Un VMIN distinto del de fábrica agrega una ecuación VFE a la ROM, y ninguna tarjeta Ada ha usado todavía una ecuación agregada por el editor. El override podría no cargar o el driver podría no iniciar. Quitar el override devuelve la tarjeta a como estaba."),
    ("fan_stop.template", "Esta tarjeta blower no guarda valores de parada. Activado escribe además los valores que NVIDIA guarda en la ROM {donor} (umbrales de parada {pairs} °C); Desactivado en esa copia escribe de vuelta los bytes de fábrica."),
    ("fan_stop.blower", "Ninguna tarjeta blower sale de fábrica con la parada activada. Lo más probable es que un blower parado no mueva aire por la tarjeta, incluidas la memoria y las etapas de potencia, hasta que la tarjeta pase el umbral superior. Rearrancar un blower desde 0 RPM no está probado, y en equipos con varias GPU juntas puede acumularse calor y el ventilador puede pararse y arrancar en ciclos. Sin probar en hardware en esta tarjeta."),
    ("fan_stop.off", "Esta ROM viene de fábrica con la parada en reposo desactivada. Si la tarjeta tiene un ventilador blower, lo más probable es que un ventilador parado no mueva aire por la tarjeta, incluidas la memoria y las etapas de potencia, hasta que pase el umbral superior. Rearrancar un blower desde 0 RPM no está probado, y en equipos con varias GPU juntas puede acumularse calor y el ventilador puede pararse y arrancar en ciclos."),
    ("fan_stop.bit4", "Con la parada en reposo activada, las entradas de los canales de ventilador de esta ROM quedan con los bits 1 y 2 activos y el bit 4 apagado, una forma de flags con la que ninguna ROM de fábrica usa la parada en reposo; no está probado si los ventiladores se detienen."),
    ("fan_stop.flat", "\"{field}\" es igual al umbral superior ({value} °C): con la parada en reposo activada no hay histéresis, así que los ventiladores pueden pararse y arrancar a menudo cerca de esa temperatura. Bájalo unos grados."),
    ("fan_stop.copy", "Esta ROM guarda además una copia de los ajustes del ventilador {fan}, probablemente sin uso; el editor cambia los dos de la misma forma."),
    ("fan_stop.untested", "Sin probar en hardware en tarjetas Ada ni Ampere."),
    ("fan_stop.manual", "Una herramienta de ventiladores que mantiene el control manual deja los ventiladores girando."),
    ("fan_control.open_loop", "Esta ROM guarda Desactivado. En la única tarjeta probada con Desactivado, los ventiladores siguieron los puntos de nivel de las curvas, no los de velocidad (sin verificar en el firmware)."),
    ("fan_control.risk", "Desactivado hace que un porcentaje de ventilador fije el PWM en vez de una velocidad objetivo en RPM, en todos los canales a la vez: el mismo porcentaje puede dar otra velocidad, y 100 % puede llevar un ventilador por encima de su velocidad máxima. Probado solo en una tarjeta, cuyo sensor de velocidad leía 0 RPM en un canal."),
    ("fan_level.low", "Toda ROM Blackwell trae un nivel máximo de ventilador de 100 %, y ninguna curva termina bajo 81 %. En una RTX 5090 cuyo sensor de velocidad leía 0 RPM en ese canal, una copia con el nivel máximo en 45 % y los puntos más altos de las curvas en 40 y 45 % cargó, y unos dos minutos después del arranque Windows quitó la GPU por falla. La causa no se conoce, así que baja estos valores muy por debajo de los de fábrica con cuidado."),
    ("field.connector_current_threshold_rated", "Umbral de corriente del canal de conector {connector}, nominal (avanzado, experimental)"),
    ("field.connector_current_threshold_max", "Techo del umbral de corriente del canal de conector {connector} (avanzado, experimental)"),
    ("field.notebook_base_tgp_w", "TGP base del portátil"),
    ("field.power_battery_w", "Límite de potencia con batería (avanzado, experimental)"),
    ("field.power_dnotifier_d2_w", "Límite de potencia D-notifier D2 (avanzado, experimental)"),
    ("field.power_dnotifier_d3_w", "Límite de potencia D-notifier D3 (avanzado, experimental)"),
    ("field.power_dnotifier_d4_w", "Límite de potencia D-notifier D4 (avanzado, experimental)"),
    ("field.power_dnotifier_d5_w", "Límite de potencia D-notifier D5 (avanzado, experimental)"),
    ("field.runtime_power_limit_unlock", "Permitir cambiar el límite de potencia en uso (nvidia-smi -pl, Afterburner)"),
    ("fan_minimum.lower_only", "Está guardado sobre el valor de la speed table de la ROM, así que solo puede bajar, a {maximum} RPM o menos. Baja también el nivel mínimo del ventilador."),
    ("show_advanced", "Mostrar campos avanzados (estilo XOC)"),
    ("shunt_multiplier", "Multiplicador de shunt (x)"),
    ("shunt_help", "Solo informativo: la VBIOS guarda los valores de los campos. Supone el mismo multiplicador en todos los shunts de entrada de 12\u{00a0}V (conector y slot PCIe). Los límites de salida NVVDD/MSVDD los mide el VRM, no los shunts, y no se escalan."),
    ("shunt_real", "Unos {value} {units} reales con un shunt x{factor}"),
    ("field.equation", "Techo de ecuación {role} de {rail}"),
    ("field.rel_floor", "Piso REL de {rail}"),
    ("field.vmin", "Voltaje mínimo (VMIN) de {rail}"),
    ("field.vmin_fixed", "VMIN fijo de {rail} (experimental)"),
    ("field.vmin_slot", "Techo de la ecuación del slot VMIN de la info del riel {rail} (no es el VMIN evaluado)"),
    ("field.fixed", "Voltaje fijo {role} de {rail} (experimental)"),
    ("field.fixed_advanced", "Voltaje fijo {role} de {rail} (avanzado, experimental)"),
    ("field.nvvdd_rel_alt_follow_ov", "REL y ALT de NVVDD siguen a OV (límite de voltaje plano estilo XOC; avanzado, experimental)"),
    ("field.nvvdd_rel_alt_follow_ov_mv", "Voltaje plano de NVVDD (REL = ALT = OV)"),
    ("field.runtime_voltage_offsets", "Offsets de voltaje en tiempo de ejecución (hooks compatibles con mVolt+; avanzado)"),
    ("runtime_offsets.note", "Agrega hooks de offset de voltaje en tiempo de ejecución (compatibles con mVolt+) a los límites REL, ALT, OV y VMIN de cada riel, para herramientas que escriben la variable VFE en tiempo de ejecución: el valor que escriben, en µV y limitado a ±1,25 V, se suma a cada límite. Sin esa herramienta queda en 0 y no cambia nada, y los voltajes fijados en esta ventana siguen aplicando. Off quita los hooks. Abre y edita una copia con hooks solo con esta versión del editor o una más nueva: las anteriores muestran el límite del hook (1250 mV) como techo de REL y OV, y editarlo rompe los hooks. Probado en hardware en una RTX PRO 4000 SFF."),
    ("runtime_offsets.dirty", "En esta ROM las entradas sin uso que toman los hooks ({entries}) tienen bytes sobrantes: al desactivar se escriben ahí bytes limpios sin uso, así que una copia activada y luego desactivada difiere del original en esos bytes."),
    ("field.power_default_w", "Potencia por defecto al arrancar"),
    ("field.input_current_rated_ma", "Límite de corriente de entrada de 12 V, nominal"),
    ("field.input_current_max_ma", "Techo de corriente de entrada de 12 V"),
    ("field.input_threshold_rated_ma", "Umbral de corriente de entrada de 12 V, nominal (avanzado)"),
    ("field.input_threshold_max_ma", "Techo del umbral de corriente de entrada de 12 V (avanzado)"),
    ("field.gpc_offset_max_mhz", "Techo de offset del núcleo (GPC)"),
    ("field.gpc_offset_min_mhz", "Piso de offset del núcleo (GPC) (experimental)"),
    ("field.memory_offset_min_mhz", "Piso de offset de memoria"),
    ("field.dram_min_table_mhz", "Piso de offset de memoria (tabla)"),
    ("field.input_current_policy7_limit_ma", "Límite de la política 7 ligado a la entrada de 12 V (experimental)"),
    ("field.clock_domain_max", "Techo de offset de {domain} (experimental)"),
    ("field.clock_domain_min", "Piso de offset de {domain} (experimental)"),
    ("reason.generic_ocp", "La política OCP genérica no está validada; los techos conocidos se muestran por riel de salida."),
    ("reason.linked_input", "La política 7 guarda un límite ligado a la política de entrada de 12 V; puede limitar la corriente de entrada. Sin prueba en hardware; no es una corriente segura garantizada."),
    ("reason.generic_input", "Marcador genérico de corriente de entrada; la política revisada de entrada de 12 V se muestra en campos separados en mA."),
    ("reason.policy", "Las unidades y el significado de esta política no están validados."),
    ("reason.ocp", "La ubicación del campo OCP no está validada."),
    ("reason.memory_conversion", "El dominio de memoria y su conversión a MHz no están validados."),
    ("reason.memory", "Las unidades de memoria y esta variante de edición no están validadas."),
    ("reason.single_rail", "Este formato de un solo riel expone únicamente NVVDD."),
    ("reason.rail", "La identidad del riel y su variante de edición no están validadas."),
    ("reason.clock", "El dominio de reloj y su conversión a MHz no están validados."),
    ("reason.max_temp_disabled", "La política térmica que guarda este límite está desactivada en esta ROM (como en las ROM estilo XOC), así que el valor no se aplica. El editor no la activa."),
    ("reason.max_temp_unequal", "Las tres temperaturas guardadas de este límite difieren en esta ROM; el editor solo las escribe juntas."),
    ("reason.max_temp_unrecognized", "Esta entrada de política térmica no tiene el formato de las ROM revisadas."),
    ("reason.max_temp_no_policy", "Esta ROM no indica ninguna política de temperatura máxima de funcionamiento (como las ROM estilo XOC), así que no se aplica ninguna. El editor no agrega una."),
    ("reason.max_temp_lower_limit", "Esta ROM también guarda un límite de temperatura más bajo del mismo tipo, como las ROM de portátil Ampere y Ada, y no se sabe cuál limita primero a la GPU. El editor deja los dos como están guardados."),
    ("reason.factory_offset_fraction", "El offset de fábrica guardado no es un número entero de MHz, a diferencia de todas las ROM revisadas. El driver lo usa truncado a MHz enteros; el editor lo deja como está guardado."),
    ("reason.factory_unreviewed", "El registro del overclock de fábrica o la tabla de clocks de esta ROM no tiene el formato de las ROM revisadas, así que el editor lo deja como está guardado."),
    ("reason.factory_boost", "Clock boost nominal del overclock de fábrica. El driver lo escribe en un estado de rendimiento al arrancar; el editor lo deja como está guardado."),
    ("reason.depends_on", "Para cambiar este valor, activa el interruptor \"{switch}\". Mientras está apagado, se mantiene el valor guardado."),
    ("reason.depends_on_stock", "Para cambiar este valor, deja el interruptor \"{switch}\" en De fábrica. Mientras está en Desactivado, se mantiene el valor guardado."),
    ("reason.fan_channel_off", "No se usa mientras la cantidad de canales de ventilador sea {count}: la copia guarda el ventilador {fan}, pero apagado, y con {fan} canales o más vuelve a encenderse."),
    ("reason.perf_cf_policy", "La entrada de la política de utilización de esta ROM no tiene el formato de las ROM revisadas, así que ni ella ni sus controladores son editables."),
    ("reason.perf_cf_controller", "Este controlador no tiene el formato de las ROM revisadas."),
    ("reason.lpwr_mixed", "En esta ROM algunas entradas de esta función están activadas y otras no, a diferencia de las ROM revisadas."),
    ("reason.lpwr_gr_rg_unrecognized", "Una entrada del rail gating de GR de esta ROM no guarda el valor revisado."),
    ("reason.lpwr_stock_unrecognized", "Una entrada de esta función en esta ROM no guarda un valor revisado."),
    ("reason.lpwr_table_unreviewed", "Esta función está activada en esta ROM, pero ninguna de las ROM revisadas de esta familia de GPU tiene esta tabla."),
    ("reason.lpwr_time_switch", "El interruptor de este tiempo de reposo es de solo lectura en esta ROM."),
    ("reason.fan_zero_rpm_mixed", "La parada en reposo está activada en algunas entradas de ventilador de esta ROM y desactivada en otras (el bit 2 de su byte de flags difiere), así que ni Activado ni Desactivado la describen, y el editor no cambia ninguno."),
    ("reason.fan_zero_rpm_no_block", "Una entrada de ventilador de esta ROM no guarda valores de parada que el driver acepte (la tercera entrada de la RTX A2000 guarda ceros) y no hay una plantilla revisada, así que la parada en reposo no se puede activar."),
    ("reason.fan_zero_rpm_temps_off", "La parada en reposo es de solo lectura en esta ROM, así que sus umbrales quedan como están guardados."),
    ("reason.fan_zero_rpm_power_off", "La parada en reposo es de solo lectura en esta ROM, así que sus umbrales de potencia quedan como están guardados."),
    ("reason.fan_closed_loop_cooler", "Esta ROM guarda sus filas de ventilador como las ROM ASUS XOC y MSI Lightning de la RTX 5090, que vienen con el control por RPM desactivado; ninguna ROM con ese valor lo trae activado, así que el editor lo deja como está. Desactivado, un porcentaje de ventilador fija el PWM; en la única tarjeta probada así, los ventiladores siguieron los puntos de nivel de las curvas (sin verificar en el firmware)."),
    ("reason.fan_policy_copy", "Un canal de ventilador desactivado de esta ROM guarda una copia de los ajustes de otro ventilador, probablemente sin uso, que el editor cambia junto con ellos; fijar la cantidad de canales desactivaría esa copia o activaría su canal, así que la cantidad queda como está guardada."),
    ("reason.fan_low_extra", "Esta ROM guarda una curva adicional de ventilador, usada para todos los ventiladores, en la entrada de un segundo canal de ventilador que desactiva; fijar la cantidad de canales desactivaría esa curva o activaría su canal, así que la cantidad queda como está guardada."),
    ("reason.follow_ov_clamp", "En esta ROM REL y ALT siguen a OV, así que REL, ALT y OV comparten un solo voltaje: fíjalo en \"Voltaje plano de NVVDD (REL = ALT = OV)\", que aparece con los campos avanzados."),
    ("reason.follow_ov_rel_clamp", "En esta ROM REL sigue a OV, así que REL y OV comparten un solo voltaje: fíjalo en \"Voltaje plano de NVVDD (REL = ALT = OV)\", que aparece con los campos avanzados."),
    ("reason.follow_ov_switch_off", "Activa \"REL y ALT de NVVDD siguen a OV\", guarda la copia y ábrela para fijar este valor."),
    ("reason.follow_ov_hooks", "Los hooks de offset de voltaje en tiempo de ejecución ocupan los selectores de NVVDD que este ajuste mueve: primero desactiva \"Offsets de voltaje en tiempo de ejecución\" y guarda la copia."),
    ("reason.runtime_offsets_remove_waits", "Una edición guardada después de los hooks (el offset de la curva GPC o la copia del voltaje plano de NVVDD) ocupó las siguientes entradas VFE sin uso, así que quitar los hooks ahora dejaría un hueco antes de ella: primero vuélvela atrás (el offset de la curva GPC a 0), guarda la copia y ábrela."),
    ("reason.runtime_offsets_partial", "Esta ROM tiene un conjunto incompleto o ajeno de hooks de offset de voltaje en tiempo de ejecución, así que el interruptor y los voltajes de los límites con hook son de solo lectura: edita la ROM original."),
    ("reason.runtime_offsets_blocked", "No se pueden agregar ni quitar los hooks de offset de voltaje en tiempo de ejecución en esta ROM; el motivo exacto (en inglés) está en el manifiesto JSON."),
    ("reason.generic", "Edición no disponible para este campo."),
    ("error.INVALID_IMAGE", "Abre una ROM primero"),
    ("error.INVALID_CHANGES", "Prepare una vista previa verificada antes de guardar"),
    ("error.FIELD_READ_ONLY", "Este campo es de solo lectura"),
    ("error.CONFLICTING_FIELDS", "Elige una sola representación del campo"),
    ("error.UNKNOWN_FIELD", "Este campo es desconocido o no está validado"),
    ("error.INVALID_VALUE", "Introduce un número finito válido"),
    ("error.OUT_OF_BOUNDS", "El valor está fuera del rango permitido o rompe el orden mínimo/por defecto/máximo"),
    ("error.UNREPRESENTABLE_VALUE", "El valor no se puede almacenar exactamente en este formato"),
    ("error.INTEGRITY_FAILED", "Fallaron los controles de integridad de la ROM"),
    ("error.SOURCE_OVERWRITE", "Elige un destino diferente del original"),
    ("error.SOURCE_CHANGED", "El original cambió desde que se abrió"),
    ("error.OUTPUT_EXISTS", "La copia o el manifiesto ya existe"),
    ("error.LOADER_OUTPUT_EXISTS", "Ya existe un archivo -loader con este nombre, quizás de una copia anterior: bórralo o elige otro nombre"),
    ("error.IO_ERROR", "No se pudo leer o escribir el archivo"),
    ("error.INVALID_PATH", "Elige una ruta local válida"),
    ("error.UNSUPPORTED_ARCHITECTURE", "Esta arquitectura sólo permite inspección"),
    ("error.UNSUPPORTED_FORMAT", "Este formato sólo permite inspección"),
    ("error.FAMILY_MISMATCH", "La otra ROM es de otra familia de GPU o de otro formato; importar requiere una de la misma familia"),
    ("error.DEPENDENT_FIELD_DISABLED", "Este valor depende de un interruptor que está apagado; activa el interruptor para cambiarlo"),
    ("error.ZERO_RPM_ABOVE_CURVE", "Con la parada en reposo activada, un umbral superior no puede quedar por encima del punto 1 de su curva de ventilador; baja el umbral, con el umbral inferior por debajo de él si hace falta, o mantén el punto por encima, en la misma edición"),
    ("error.SEPARATE_EDIT_REQUIRED", "Guarda estos cambios en copias separadas. La cantidad de canales de ventilador va antes que los límites, las curvas, la parada en reposo o el control por RPM de los ventiladores, y el ajuste REL/ALT siguen a OV antes que los voltajes. La parada en reposo y el control por RPM también se guardan por separado. En algunas ROM de RTX 4090 el VMIN y el offset de la curva GPC también se guardan por separado, al igual que el voltaje plano de NVVDD y el offset de la curva GPC en algunas ROM Blackwell, y lo mismo desactivar la parada en reposo y cambiar sus umbrales en una copia donde la parada escribió valores de parada. En las ROM Blackwell el interruptor de offsets de voltaje en tiempo de ejecución se guarda aparte del offset de la curva GPC y del ajuste REL/ALT siguen a OV, y con hooks instalados después de un offset de la curva GPC, desactiva el interruptor antes de volver ese offset a 0. Guarda uno y luego abre la copia para cambiar el resto"),
    ("cli_usage", "uso: "),
    ("cli_positionals", "argumentos posicionales"),
    ("cli_options", "opciones"),
    ("cli_help", "Mostrar esta ayuda y salir"),
];

fn en_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| MESSAGES_EN.iter().copied().collect())
}

fn es_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| MESSAGES_ES.iter().copied().collect())
}

/// Single-pass `{placeholder}` formatter matching Python `str.format(**kwargs)` for named fields.
pub fn format_template(template: &str, args: &[(&str, &str)]) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find(['{', '}']) {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push('{');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("}}") {
            out.push('}');
            rest = after;
        } else if let Some(after_open) = tail.strip_prefix('{') {
            let Some(close) = after_open.find('}') else {
                return Err(format!("unmatched '{{' in template: {template}"));
            };
            let name = &after_open[..close];
            let Some(&(_, val)) = args.iter().find(|&&(k, _)| k == name) else {
                return Err(format!("missing format argument '{name}'"));
            };
            out.push_str(val);
            rest = &after_open[close + 1..];
        } else {
            return Err(format!("unmatched '}}' in template: {template}"));
        }
    }
    out.push_str(rest);
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Messages {
    language: Language,
}

impl Messages {
    pub const fn new(language: Language) -> Self {
        Self { language }
    }

    pub fn from_code(code: &str) -> Result<Self, String> {
        Ok(Self {
            language: Language::parse(code)?,
        })
    }

    pub const fn english() -> Self {
        Self { language: Language::En }
    }

    pub const fn spanish() -> Self {
        Self { language: Language::Es }
    }

    pub const fn language(self) -> Language {
        self.language
    }

    pub const fn language_code(self) -> &'static str {
        self.language.as_str()
    }

    pub const fn catalog(self) -> &'static [(&'static str, &'static str)] {
        match self.language {
            Language::En => MESSAGES_EN,
            Language::Es => MESSAGES_ES,
        }
    }

    fn map(self) -> &'static HashMap<&'static str, &'static str> {
        match self.language {
            Language::En => en_map(),
            Language::Es => es_map(),
        }
    }

    pub fn contains_key(self, key: &str) -> bool {
        self.map().contains_key(key)
    }

    pub fn get(self, key: &str) -> Option<&'static str> {
        self.map().get(key).copied()
    }

    pub fn text(self, key: &str) -> &'static str {
        self.get(key)
            .unwrap_or_else(|| panic!("unknown message key '{key}' for language '{}'", self.language))
    }

    pub fn try_format(self, key: &str, args: &[(&str, &str)]) -> Result<String, String> {
        let template = self
            .get(key)
            .ok_or_else(|| format!("unknown message key '{key}' for language '{}'", self.language))?;
        format_template(template, args)
    }

    pub fn format(self, key: &str, args: &[(&str, &str)]) -> String {
        self.try_format(key, args)
            .unwrap_or_else(|err| panic!("failed to format message '{key}': {err}"))
    }

    pub fn value(self, value: Option<&str>) -> String {
        match value {
            None => self.text("unknown").to_string(),
            Some(v) => v.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn extract_placeholders(template: &str) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut rest = template;
        while let Some(open) = rest.find(['{', '}']) {
            let tail = &rest[open..];
            if let Some(after) = tail.strip_prefix("{{") {
                rest = after;
            } else if let Some(after) = tail.strip_prefix("}}") {
                rest = after;
            } else if let Some(after_open) = tail.strip_prefix('{') {
                let close = after_open
                    .find('}')
                    .unwrap_or_else(|| panic!("unmatched '{{' in: {template}"));
                names.insert(after_open[..close].to_string());
                rest = &after_open[close + 1..];
            } else {
                panic!("unmatched '}}' in: {template}");
            }
        }
        names
    }

    #[test]
    fn catalogs_have_exact_422_keys_and_placeholder_parity() {
        assert_eq!(MESSAGES_EN.len(), 422);
        assert_eq!(MESSAGES_ES.len(), 422);

        let mut en_keys = BTreeSet::new();
        for &(k, _) in MESSAGES_EN {
            assert!(en_keys.insert(k), "duplicate EN key: {k}");
        }
        let mut es_keys = BTreeSet::new();
        for &(k, _) in MESSAGES_ES {
            assert!(es_keys.insert(k), "duplicate ES key: {k}");
        }
        assert_eq!(en_keys, es_keys);

        let en = Messages::english();
        let es = Messages::spanish();
        for key in &en_keys {
            let en_ph = extract_placeholders(en.text(key));
            let es_ph = extract_placeholders(es.text(key));
            assert_eq!(en_ph, es_ph, "placeholder mismatch for key '{key}'");
        }
    }

    #[test]
    fn message_lookup_formatting_and_unicode_preservation() {
        let en = Messages::default();
        let es = Messages::from_code("es").unwrap();
        assert_eq!(en.text("open"), "Open ROM\u{2026}");
        assert_eq!(es.text("open"), "Abrir ROM\u{2026}");
        assert!(en.text("shunt_help").contains("12\u{00a0}V"));
        assert!(es.text("shunt_help").contains("12\u{00a0}V"));
        assert!(en.text("field.lpwr_gr_rail_gating_idle_us").contains("10 \u{00b5}s"));
        assert!(es.text("field.lpwr_gr_rail_gating_idle_us").contains("10 \u{00b5}s"));
        assert!(en.text("fan_stop.template").contains("\u{00b0}C"));
        assert!(en.text("memory.configuration").contains('\u{2192}'));
        assert!(en.text("memory.outside_table").contains('\u{2013}'));
        assert!(en.text("window_title").contains('\u{2014}'));
        assert!(en.text("order_hint").contains('\u{2264}'));
        assert!(en.text("runtime_offsets.note").contains('\u{00b1}'));

        // Single-pass formatting does not re-interpolate substituted braces.
        assert_eq!(
            en.format("failure", &[("message", "{code}"), ("code", "IO_ERROR")]),
            "{code} [IO_ERROR]"
        );

        assert_eq!(en.value(None), "Unknown");
        assert_eq!(es.value(None), "Desconocido");
        assert_eq!(en.value(Some("450")), "450");

        for (lang, warranty) in [(Language::En, "NO WARRANTY"), (Language::Es, "SIN GARANT\u{00cd}A")] {
            let note = Messages::new(lang).format("license_note", &[("version", "9.9.9")]);
            for part in [
                "9.9.9",
                "Copyright (C) 2026-2027 panchovix",
                "GNU GPL v3",
                warranty,
                "https://github.com/Panchovix/nvidia-vbios-vix-editor",
            ] {
                assert!(note.contains(part), "missing {part} in {note}");
            }
        }

        for bad in ["fr", "es_CL", "EN", ""] {
            assert!(Messages::from_code(bad).is_err());
        }
    }

    #[test]
    fn language_from_env_precedence() {
        assert_eq!(language_from_env_with(|_| None), Language::En);
        assert_eq!(
            language_from_env_with(|k| (k == "LANG").then(|| "es_CL.UTF-8".to_string())),
            Language::Es
        );
        assert_eq!(
            language_from_env_with(|k| match k {
                "LC_ALL" => Some("C".to_string()),
                "LANG" => Some("es_ES.UTF-8".to_string()),
                _ => None,
            }),
            Language::En
        );
        assert_eq!(
            language_from_env_with(|k| match k {
                "LC_ALL" => Some(String::new()),
                "LC_MESSAGES" => Some("ES_AR.UTF-8".to_string()),
                _ => None,
            }),
            Language::Es
        );
    }
}
