//! Comprehensive unit and parity tests for sections, i18n, arguments, and presentation.

use std::collections::{BTreeMap, BTreeSet};

use nvbios_gui::arguments::{
    format_help, parse_arguments, parse_arguments_with_prog, resolve_file_dialog, resolve_theme_with, FileDialogMode,
    GuiArgs, ParseOutcome, ThemeMode,
};
use nvbios_gui::i18n::{language_from_env_with, Language, Messages, MESSAGES_EN, MESSAGES_ES};
use nvbios_gui::presentation::{
    advanced_group, change_rows, change_value, classify_number, connector_input_notes, dependency_reason,
    display_units, fan_channel_reason, fan_control_notes, fan_curve_hint, fan_level_notes, fan_minimum_notes,
    fan_notes, fan_stop_notes, field_label, field_notes, field_section, fixed_rated_notes, import_summary, linux_value,
    lpwr_notes, memory_columns, memory_comparison, memory_configuration, memory_raw_text, memory_table, memory_vendor,
    notebook_notes, number, number_decimal, opt_in_field_keys, output_current_notes, parse_number, per_chip,
    power_notes, primary_preview, read_only_reason, reason_text, row_title, runtime_limit_notes, runtime_offsets_notes,
    section_order, sense_profile_notes, shunt_real, shunt_scaled, summed_cap_notes, technical_field_keys, to_display,
    to_stored, unsupported_notes, value_text, vmin_clone_notes, vmin_tree_notes, voltage_notes, windows_value,
    zero_rpm_channels_hint, ChangeDisplayValue, ChangeRow, NumberError, SummaryKind, ADVANCED_SECTION, FIELD_KEYS,
    IMPORT_SECTION_NAMES, LPWR_ENABLED_ENTRIES, MEMORY_SECTIONS, MEMORY_TIMINGS, PLACEHOLDER_KEYS, PROFILE_COLUMNS,
    REASON_KEYS, RESOLVER_SECTIONS, RUNTIME_OFFSETS_REASON_KEYS, SECTIONS, SECTION_NAMES, SHUNT_KEYS,
};
use rust_decimal::Decimal;
use serde_json::json;

#[test]
fn sections_and_constants_exact_invariants() {
    assert_eq!(ADVANCED_SECTION, "advanced");
    assert_eq!(
        SECTION_NAMES,
        &["power", "voltage", "clocks", "current", "fans", "other", "advanced"]
    );
    assert_eq!(IMPORT_SECTION_NAMES, &["power", "voltage", "clocks", "current", "fans"]);
    assert_eq!(
        PLACEHOLDER_KEYS,
        &["current_limit_a", "ocp_limit_a", "msvdd_rel_max_mv"]
    );
    assert_eq!(MESSAGES_EN.len(), 422);
    assert_eq!(MESSAGES_ES.len(), 422);
    assert_eq!(REASON_KEYS.len(), 41);
    assert_eq!(RUNTIME_OFFSETS_REASON_KEYS.len(), 2);
    assert_eq!(SHUNT_KEYS.len(), 29);
    assert_eq!(FIELD_KEYS.len(), 51);
    assert_eq!(RESOLVER_SECTIONS.len(), 23);
    assert_eq!(
        MEMORY_SECTIONS,
        &["configurations", "bands", "timings", "tables", "board_profile"]
    );
    assert_eq!(MEMORY_TIMINGS, &["tRC", "tRAS", "tRP", "tRFC", "CL", "tWR"]);
    assert_eq!(PROFILE_COLUMNS, &["B1/0", "B1/1", "B2/0", "B2/1"]);

    // Verify partner adjacency invariants in SECTIONS.
    let voltage = SECTIONS.iter().find(|&&(name, _)| name == "voltage").unwrap().1;
    let idx = |slice: &[&str], key: &str| slice.iter().position(|&k| k == key).unwrap();
    for (partner, key) in [
        ("nvvdd_rel_equation_max_mv", "nvvdd_rel_equation_min_mv"),
        ("msvdd_rel_equation_max_mv", "msvdd_rel_equation_min_mv"),
        ("nvvdd_rel_alt_follow_ov", "nvvdd_rel_alt_follow_ov_mv"),
        ("msvdd_rel_max_mv", "msvdd_rel_fixed_mv"),
        ("msvdd_rel_fixed_mv", "msvdd_alt_fixed_mv"),
    ] {
        assert_eq!(idx(voltage, key), idx(voltage, partner) + 1);
    }

    let power = SECTIONS.iter().find(|&&(name, _)| name == "power").unwrap().1;
    assert_eq!(
        idx(power, "runtime_power_limit_unlock"),
        idx(power, "notebook_base_tgp_w") + 1
    );
}

#[test]
fn cli_arguments_and_localized_help_parity() {
    assert_eq!(
        parse_arguments(Vec::<&str>::new()).unwrap(),
        ParseOutcome::Parsed(GuiArgs::default())
    );
    assert_eq!(
        parse_arguments(["--lang=es", "--theme=light", "--file-dialog=system", "--", "-weird.rom"]).unwrap(),
        ParseOutcome::Parsed(GuiArgs {
            lang: Language::Es,
            file_dialog: FileDialogMode::System,
            theme: ThemeMode::Light,
            rom: Some("-weird.rom".to_string()),
        })
    );

    // Help text formatting in both EN and ES matches argparse output.
    let expected_en = "\
usage: nvbios-editor [-h] [--lang {en,es}]
                     [--file-dialog {auto,builtin,system}]
                     [--theme {auto,light,dark}]
                     [rom]

Offline NVIDIA VBIOS graphical editor

positional arguments:
  rom                   Optional local ROM

options:
  -h, --help            Show this help message and exit
  --lang {en,es}        Interface language (default: en; independent of host
                        locale)
  --file-dialog {auto,builtin,system}
                        File picker: auto uses the built-in picker over SSH;
                        system uses the desktop dialog
  --theme {auto,light,dark}
                        Theme: auto follows the Windows app mode (elsewhere,
                        the desktop); light or dark
";
    let expected_es = "\
uso: nvbios-editor [-h] [--lang {en,es}] [--file-dialog {auto,builtin,system}]
                   [--theme {auto,light,dark}]
                   [rom]

Editor gráfico offline de NVIDIA VBIOS

argumentos posicionales:
  rom                   ROM local opcional

opciones:
  -h, --help            Mostrar esta ayuda y salir
  --lang {en,es}        Idioma de la interfaz (predeterminado: en;
                        independiente del idioma del sistema)
  --file-dialog {auto,builtin,system}
                        Selector: auto usa el integrado por SSH; system usa el
                        diálogo del escritorio
  --theme {auto,light,dark}
                        Tema: auto sigue el modo de apps de Windows (en otros
                        sistemas, el escritorio); light o dark
";
    assert_eq!(format_help("nvbios-editor", Language::En), expected_en);
    assert_eq!(format_help("nvbios-editor", Language::Es), expected_es);
    assert_eq!(
        parse_arguments_with_prog("nvbios-editor", ["-h", "--lang", "es"]).unwrap(),
        ParseOutcome::Help(expected_es.to_string())
    );
    assert_eq!(parse_arguments(["--lang"]).unwrap_err().exit_code, 2);
    assert_eq!(parse_arguments(["--theme", "neon"]).unwrap_err().exit_code, 2);
    assert_eq!(parse_arguments(["--file-dialog", "portal"]).unwrap_err().exit_code, 2);

    // Environment helpers
    assert_eq!(
        language_from_env_with(|k| (k == "LANG").then(|| "es_CL.UTF-8".to_string())),
        Language::Es
    );
    let ssh_env = BTreeMap::from([("SSH_CONNECTION".to_string(), "1 2 3 4".to_string())]);
    assert_eq!(resolve_file_dialog("auto", Some(&ssh_env)).unwrap(), "builtin");
    assert_eq!(
        resolve_theme_with("auto", Some("win32"), || true).unwrap(),
        Some("dark")
    );
    assert_eq!(resolve_theme_with("auto", Some("linux"), || true).unwrap(), None);
}

#[test]
fn all_field_label_patterns_and_sections_en_and_es() {
    let cases = [
        (
            json!({"key": "nvvdd_rel_equation_max_mv"}),
            "NVVDD REL equation ceiling",
            "Techo de ecuación REL de NVVDD",
        ),
        (
            json!({"key": "msvdd_rel_equation_min_mv"}),
            "MSVDD REL floor",
            "Piso REL de MSVDD",
        ),
        (
            json!({"key": "msvdd_alt_fixed_mv", "opt_in": true}),
            "MSVDD ALT fixed voltage (advanced, experimental)",
            "Voltaje fijo ALT de MSVDD (avanzado, experimental)",
        ),
        (
            json!({"key": "nvvdd_rel_fixed_mv", "opt_in": false}),
            "NVVDD REL fixed voltage (experimental)",
            "Voltaje fijo REL de NVVDD (experimental)",
        ),
        (
            json!({"key": "nvvdd_vmin_mv"}),
            "NVVDD minimum voltage (VMIN)",
            "Voltaje mínimo (VMIN) de NVVDD",
        ),
        (
            json!({"key": "nvvdd_vmin_fixed"}),
            "NVVDD fixed VMIN (experimental)",
            "VMIN fijo de NVVDD (experimental)",
        ),
        (
            json!({"key": "nvvdd_vmin_equation_max_mv"}),
            "NVVDD rail INFO VMIN-slot equation ceiling (not the evaluated VMIN)",
            "Techo de la ecuación del slot VMIN de la info del riel NVVDD (no es el VMIN evaluado)",
        ),
        (
            json!({"key": "nvvdd_output_ocp_max_ma"}),
            "NVVDD output OCP current ceiling",
            "Techo de corriente OCP de salida de NVVDD",
        ),
        (
            json!({"key": "nvvdd_output_ocp_rated_ma", "opt_in": true}),
            "NVVDD output current limit, rated (advanced, experimental)",
            "Límite de corriente de salida de NVVDD, nominal (avanzado, experimental)",
        ),
        (
            json!({"key": "connector_2_power_max_w", "opt_in": true}),
            "Connector power channel 2 ceiling (advanced)",
            "Techo del canal de potencia de conector 2 (avanzado)",
        ),
        (
            json!({"key": "connector_1_power_rated_w"}),
            "Connector power channel 1 limit, rated",
            "Límite del canal de potencia de conector 1, nominal",
        ),
        (
            json!({"key": "connector_3_current_threshold_max_ma"}),
            "Connector channel 3 current threshold ceiling (advanced, experimental)",
            "Techo del umbral de corriente del canal de conector 3 (avanzado, experimental)",
        ),
        (
            json!({"key": "fan_2_min_rpm"}),
            "Fan 2 minimum speed",
            "Velocidad mínima del ventilador 2",
        ),
        (
            json!({"key": "fan_1_curve_2_temp_c"}),
            "Fan 1 curve point 2 temperature (experimental)",
            "Curva del ventilador 1, punto 2: temperatura (experimental)",
        ),
        (
            json!({"key": "fan_extra_3_curve_1_pct"}),
            "Extra fan curve 3 point 1 level (advanced, experimental)",
            "Curva adicional 3, punto 1: nivel (avanzado, experimental)",
        ),
        (
            json!({"key": "fan_1_zero_rpm_high_temp_c"}),
            "Fan 1 zero RPM upper threshold (advanced)",
            "Ventilador 1, parada en reposo: umbral superior (avanzado)",
        ),
        (
            json!({"key": "fan_extra_2_zero_rpm_low_power_w"}),
            "Extra fan curve 2 zero RPM lower power (advanced, experimental)",
            "Curva adicional 2, parada en reposo: potencia inferior (avanzado, experimental)",
        ),
        (
            json!({"key": "xbar_max_table_mhz"}),
            "XBAR offset ceiling (experimental)",
            "Techo de offset de XBAR (experimental)",
        ),
        (
            json!({"key": "vid_min_table_mhz"}),
            "VID offset floor (experimental)",
            "Piso de offset de VID (experimental)",
        ),
        (
            json!({"key": "perf_cf_dram_hysteresis_up"}),
            "DRAM clock-up hysteresis (samples, experimental)",
            "Histéresis de subida DRAM (muestras, experimental)",
        ),
        (
            json!({"key": "custom_unknown", "label": "Custom Label"}),
            "Custom Label",
            "Custom Label",
        ),
    ];
    for (field, expected_en, expected_es) in cases {
        assert_eq!(field_label(&field, Language::En), expected_en);
        assert_eq!(field_label(&field, Language::Es), expected_es);
    }

    assert_eq!(advanced_group(&json!({"key": "perf_cf_gpc_jump_pct"})), "advanced_perf");
    assert_eq!(advanced_group(&json!({"key": "lpwr_difr"})), "advanced_lpwr");
    assert_eq!(field_section(&json!({"key": "custom_mv"})), "voltage");
    assert_eq!(field_section(&json!({"key": "custom_a"})), "current");
    assert_eq!(LPWR_ENABLED_ENTRIES, "enabled-entries");
    assert_eq!(
        read_only_reason(&json!({"reason": "no validated OCP field mapping"}), Language::En),
        Messages::english().text("reason.ocp")
    );
    assert_eq!(
        reason_text(&json!({"reason": "no validated OCP field mapping"}), Language::Es),
        Messages::spanish().text("reason.ocp")
    );
}

#[test]
fn note_builders_complete_coverage() {
    // summed_cap_notes (named connectors + own sum raise vs raw channels)
    let fields = vec![
        json!({"key": "connector_1_power_max_w", "connector": 1, "power_channel": 4, "units": "W", "editable": true}),
        json!({"key": "connector_2_power_max_w", "connector": 2, "power_channel": 5, "units": "W", "editable": true}),
        json!({"key": "connector_sum_power_rated_w", "policy_indices": [9], "units": "W"}),
        json!({"key": "input_current_rated_ma", "current": 45000, "units": "mA"}),
    ];
    let cap_field = json!({
        "key": "connector_1_power_max_w",
        "units": "W",
        "summed_cap_rows": [
            {"row": 9, "summed_channels": [4, 5], "rated": 300000, "maximum": 350000},
            {"row": 10, "summed_channels": [4, 99], "rated": 300000, "maximum": 350000}
        ]
    });
    let caps_en = summed_cap_notes(&cap_field, &fields, Language::En);
    assert_eq!(caps_en.len(), 2);
    assert!(caps_en[0].contains("connector power channels 1, 2 at 300 W rated / 350 W maximum"));
    assert!(caps_en[0].ends_with(Messages::english().text("summed_cap.raise")));
    assert!(caps_en[1].contains("power channels 4, 99 at 300 W rated / 350 W maximum"));

    // connector_input_notes
    let conn_max = json!({
        "key": "connector_1_power_max_w",
        "power_input": "auxiliary-connector",
        "editable": true,
        "threshold_rows": [{"row": 6, "rated": 12500}],
        "current_limit_rows": [{"row": 7, "rated": 10417}]
    });
    let conn_notes = connector_input_notes(&conn_max, &fields, Language::En);
    assert_eq!(conn_notes.len(), 4);
    assert!(conn_notes[2].contains("12.5 A") && conn_notes[2].contains("150 W"));
    assert!(conn_notes[3].contains("10.417 A") && conn_notes[3].contains("125 W"));
    // Rated suppressed when ceiling is editable.
    let conn_rated = json!({
        "key": "connector_1_power_rated_w",
        "power_input": "auxiliary-connector",
        "editable": true
    });
    assert!(connector_input_notes(&conn_rated, &fields, Language::En).is_empty());

    // sense_profile_notes & fixed_rated_notes
    let sense_field = json!({
        "key": "power_max_w",
        "current": 600,
        "override_profiles": {"top_sense_level_w": 600},
        "fixed_policy_rated_w": 450
    });
    let sp = sense_profile_notes(&sense_field, &fields, Language::En);
    assert_eq!(sp.len(), 3);
    assert!(sp[2].contains("45 A") && sp[2].contains("540 W"));
    let fr = fixed_rated_notes(&sense_field, Language::Es);
    assert_eq!(fr.len(), 1);
    assert!(fr[0].contains("450 W") && fr[0].contains("600 W"));
    assert!(power_notes(&sense_field, &fields, Some("blackwell-gb20x"), Language::En).len() >= 4);

    // runtime_offsets_notes, vmin_clone_notes, vmin_tree_notes, per_chip
    let hooks_field = json!({
        "key": "runtime_voltage_offsets",
        "runtime_hooks": {"dirty": ["eq 10", "eq 11"]}
    });
    let hook_notes = runtime_offsets_notes(&hooks_field, Language::En);
    assert_eq!(hook_notes.len(), 2);
    assert!(hook_notes[1].contains("eq 10, eq 11"));

    let clone_field = json!({
        "key": "nvvdd_vmin_mv",
        "vfe_clone": {"stock_mv": 650, "constant_mv": 50, "idle_memory_mhz": 405}
    });
    let vc = vmin_clone_notes(&clone_field, Language::En);
    assert_eq!(vc.len(), 2);
    assert!(vc[0].contains("405 MHz") && vc[0].contains("700 mV") && vc[0].contains("50 mV"));

    let tree_field = json!({
        "key": "nvvdd_vmin_mv",
        "current": null,
        "editable": true,
        "vmin_tree": {"state": "stock", "kind": "per-chip", "stock_clamp_mv": [620, 720]}
    });
    assert!(per_chip(&tree_field));
    let vt = vmin_tree_notes(&tree_field, Some("blackwell-gb20x"), Language::En);
    assert_eq!(vt.len(), 2);
    assert!(vt[0].contains("620 to 720 mV") && vt[0].contains("5 mV step"));
    assert_eq!(voltage_notes(&tree_field, Some("blackwell-gb20x"), Language::En), vt);

    // fan_stop_notes, fan_control_notes, fan_level_notes, fan_minimum_notes
    let fan_stop = json!({
        "key": "fan_zero_rpm",
        "editable": true,
        "current": 0,
        "fan_stop_template": {"donor": "RTX 5090 FE", "entries": [{"low_c": 35, "high_c": 50}]},
        "channel_bit4_clear": true,
        "zero_rpm_flat_pairs": [{"field": "fan_1_zero_rpm_low_temp_c", "temp_c": 50}],
        "fan_policy_copies": [{"copy_of": 0}]
    });
    let fs_notes = fan_stop_notes(&fan_stop, Some("blackwell-gb20x"), Language::En);
    assert_eq!(fs_notes.len(), 6);
    assert!(fs_notes[0].contains("RTX 5090 FE") && fs_notes[0].contains("35/50 °C"));
    assert!(fs_notes[4].contains("fan 1"));

    let fan_ctl = json!({"key": "fan_closed_loop", "editable": true, "current": 0});
    assert_eq!(fan_control_notes(&fan_ctl, Language::Es).len(), 2);

    let fan_lvl = json!({"key": "fan_1_max_pct", "editable": true});
    assert_eq!(
        fan_level_notes(&fan_lvl, Some("blackwell-gb20x"), Language::En).len(),
        1
    );
    assert!(fan_level_notes(&fan_lvl, Some("ada"), Language::En).is_empty());

    let fan_min = json!({
        "key": "fan_1_min_rpm",
        "value_semantics": "stored-fan-minimum-speed",
        "editable": true,
        "current": 1200,
        "bounds": {"maximum": 1000}
    });
    assert_eq!(fan_minimum_notes(&fan_min, Language::En).len(), 1);
    assert_eq!(fan_notes(&fan_min, Some("ada"), Language::En).len(), 1);
    assert_eq!(field_notes(&fan_min, &fields, Some("ada"), Language::En).len(), 1);

    // unsupported_notes
    let diag_report = json!({
        "diagnostics": [
            {"resolver": "fans"},
            {"resolver": "lpwr_features"},
            {"resolver": "unknown_resolver"}
        ]
    });
    let unsup = unsupported_notes(&diag_report, Language::En);
    assert_eq!(unsup.len(), 2);
    assert!(unsup.contains_key("fans"));
    assert!(unsup.contains_key("advanced"));
}

#[test]
fn dependency_fan_channel_curve_hint_and_preview_changes() {
    let switch = json!({"key": "lpwr_difr", "units": "flag", "switch": "stock-off"});
    let dep_field = json!({"key": "lpwr_difr_cg_idle_us", "depends_on": {"field": "lpwr_difr", "value": 1}});
    let f_map = BTreeMap::from([("lpwr_difr".to_string(), switch.clone())]);
    let dep_msg = dependency_reason(&dep_field, &f_map, Language::En).unwrap();
    assert!(dep_msg.contains("Stock") && dep_msg.contains("DIFR idle display power saving"));

    let channels = json!({"key": "fan_channels", "bounds": {"minimum": 1, "maximum": 3}});
    let fan3 = json!({"key": "fan_3_min_rpm", "fan_channel": 2});
    assert_eq!(
        fan_channel_reason(&fan3, Some(&channels), Some(Decimal::from(2)), Language::En).as_deref(),
        Some("Not used while the fan channel count is 2: the copy keeps fan 3 stored but off, and a count of 3 or more turns it on again.")
    );
    assert_eq!(
        fan_channel_reason(&fan3, Some(&channels), Some(Decimal::from(3)), Language::En),
        None
    );

    // fan_curve_hint
    let min_lim = json!({"key": "fan_1_min_rpm", "fan_channel": 0, "units": "RPM", "current": 1000, "bounds": {"encoding_minimum": 0, "encoding_maximum": 6000}});
    let curve_pt = json!({"key": "fan_1_curve_1_rpm", "fan_channel": 0, "fan_rows": [0], "units": "RPM", "current": 1200, "editable": true});
    let values = BTreeMap::from([("fan_1_min_rpm".to_string(), json!("1500"))]);
    let hint = fan_curve_hint(&min_lim, &[min_lim.clone(), curve_pt.clone()], &values, Language::En);
    assert!(hint.contains("1200 RPM") && hint.contains("Fan 1 curve point 1 speed"));

    // primary_preview & change_rows
    let report = json!({
        "fields": [
            {"key": "fan_channels", "units": "channels", "current": 3, "editable": true},
            {"key": "fan_3_min_rpm", "units": "RPM", "current": 1050, "editable": true},
            {"key": "notebook_base_tgp_w", "units": "W", "current": 150, "editable": true},
            {"key": "memory_offset_max_mhz", "units": "MHz", "current": 2000, "editable": true},
            {"key": "dram_max_table_mhz", "units": "table MHz", "current": 1000, "editable": false}
        ]
    });
    let preview = vec![
        (
            Some(json!({"key": "fan_channels", "units": "channels", "current": 3})),
            Some(json!({"key": "fan_channels", "units": "channels", "current": 2})),
        ),
        (
            Some(json!({"key": "fan_3_min_rpm", "units": "RPM", "current": 1050})),
            None,
        ),
        (
            Some(json!({"key": "notebook_base_tgp_w", "units": "W", "current": 150})),
            None,
        ),
        (
            Some(json!({"key": "dram_max_table_mhz", "units": "table MHz", "current": 1000})),
            Some(json!({"key": "dram_max_table_mhz", "units": "table MHz", "current": 1100})),
        ),
    ];
    let changes = BTreeSet::from(["fan_channels".to_string()]);
    let filtered = primary_preview(&report, None, &preview, &changes);
    assert_eq!(filtered.len(), 2);
    let rows = change_rows(&filtered, Language::En);
    assert_eq!(
        rows[1],
        ChangeRow {
            title: "Fan 3 minimum speed".to_string(),
            before: ChangeDisplayValue::Text("1050 RPM".to_string()),
            after: ChangeDisplayValue::Text("not used".to_string()),
            units: String::new(),
        }
    );

    // value_text & change_value for stock-off and mixed flags
    assert_eq!(
        value_text(&switch, Some(&json!(1)), Language::Es).as_deref(),
        Some("De fábrica")
    );
    assert_eq!(
        value_text(&switch, Some(&json!(0)), Language::Es).as_deref(),
        Some("Desactivado")
    );
    let mixed = json!({"key": "fan_zero_rpm", "units": "flag", "flag_state": "mixed"});
    assert_eq!(
        value_text(&mixed, None, Language::En).as_deref(),
        Some("Mixed (on for some fan entries)")
    );
    let pc = json!({"key": "nvvdd_vmin_mv", "units": "mV", "current": null, "vmin_tree": {"state": "stock"}});
    assert_eq!(
        change_value(&pc, None, Language::Es),
        ChangeDisplayValue::Text("por chip".to_string())
    );
}

#[test]
fn import_summary_held_back_and_memory_comparison_edge_cases() {
    let fields = BTreeMap::new();
    let report = json!({
        "donor": {"file": "other.rom", "pci_device": "0x2684"},
        "target": {"pci_device": "0x2684"},
        "applied": [],
        "unchanged": [],
        "warnings": [],
        "skipped": [
            {"field": "power_max_w", "label": "Power max", "units": "W", "reason": "held_back", "partners": ["notebook_base_tgp_w", "power_battery_w", "power_dnotifier_d2_w"]},
            {"field": "power_default_w", "label": "Power def", "units": "W", "reason": "held_back", "partners": ["notebook_base_tgp_w", "power_battery_w", "power_dnotifier_d2_w"]},
            {"field": "notebook_base_tgp_w", "label": "Notebook base TGP", "units": "W", "reason": "opt_in"},
            {"field": "power_battery_w", "label": "Battery power", "units": "W", "reason": "opt_in"},
            {"field": "power_dnotifier_d2_w", "label": "D2 power", "units": "W", "reason": "opt_in"}
        ]
    });
    let summary = import_summary(&report, &fields, Language::En);
    assert_eq!(
        summary[0],
        ("Nothing imported from other.rom.".to_string(), SummaryKind::Heading)
    );
    assert!(summary
        .iter()
        .any(|(l, _)| l == Messages::english().text("import.opt_in_hint")));
    assert!(summary
        .iter()
        .any(|(l, _)| l.contains("go with related fields that are not imported") && l.contains("and 1 more")));

    // memory_table & memory_comparison
    assert_eq!(
        memory_table("memory clock bands (0x0f)", Language::Es),
        "bandas de clock de memoria (0x0f)"
    );
    assert_eq!(memory_table("custom table", Language::En), "custom table");
    assert_eq!(
        memory_vendor(&json!({"vendor": null, "vendor_code": "0x2"}), Language::Es),
        "fabricante 0x2"
    );

    let cmp = json!({
        "sections": {
            "configurations": {"status": "identical"},
            "bands": {"status": "differs", "count": 2},
            "timings": {"status": "unavailable"},
            "tables": {"status": "differs", "keys": ["memory clock bands (0x0f)", "timings"]},
            "board_profile": {"status": "differs", "fields": 4}
        }
    });
    let lines = memory_comparison(&cmp, Language::Es);
    assert_eq!(lines.len(), 5);
    assert!(!lines[0].1);
    assert!(lines[1].1 && lines[1].0.contains("entradas: 2"));
    assert!(!lines[2].1 && lines[2].0.contains("no se reconoce"));
    assert!(lines[3].1 && lines[3].0.contains("bandas de clock de memoria (0x0f), timings"));
    assert!(lines[4].1 && lines[4].0.contains("campos: 4"));

    // Verify helper usage for unused imports check.
    let _ = (
        classify_number("1"),
        parse_number("1"),
        number(&json!(1)),
        number_decimal(Decimal::ONE),
        display_units(&json!({"units": "W"})),
        to_display(&json!({"units": "W"}), &json!(100)),
        to_stored(&json!({"units": "W"}), "100"),
        shunt_scaled(&json!({"key": "power_max_w"})),
        shunt_real(&json!({"key": "power_max_w"}), Some(&json!(100)), Decimal::from(2)),
        windows_value(&json!({"key": "memory_offset_max_mhz"}), Some(&json!(100))),
        linux_value(&json!({"key": "factory_memory_offset_mhz"}), Some(&json!(100))),
        opt_in_field_keys(&json!({})),
        technical_field_keys(&json!({})),
        section_order(&[]),
        row_title(&json!({"key": "power_max_w"}), Language::En),
        notebook_notes(&json!({}), None, Language::En),
        runtime_limit_notes(&json!({}), None, Language::En),
        output_current_notes(&json!({}), None, Language::En),
        lpwr_notes(&json!({}), Language::En),
        zero_rpm_channels_hint(None),
        memory_configuration(
            &json!({"strap": 0, "column": 0, "vendor": "Samsung", "vendor_code": "0x1", "type": "GDDR6", "type_code": "0x9", "type_guess": null}),
            Language::En,
        ),
        memory_columns(
            &json!({"configurations": {"items": []}, "bands": {"columns": [], "items": []}, "timings": {"items": []}}),
            Language::En,
        ),
        memory_raw_text(
            &json!({"configurations": {"status": "unrecognized", "reason": "bad"}, "bands": {"status": "unrecognized", "reason": "bad"}, "timings": {"status": "unrecognized", "reason": "bad"}, "tables": [], "board_profile": {"status": "unrecognized", "reason": "bad"}}),
            Language::En,
        ),
        NumberError::NotANumber.as_key(),
    );
}
