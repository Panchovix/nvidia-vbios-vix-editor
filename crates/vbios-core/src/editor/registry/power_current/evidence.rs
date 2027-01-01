//! Evidence records, prose constants, and family-specific hardware-test notes for power and current resolvers.

use crate::editor::registry::common::{
    ada_structural_evidence, ampere_structural_evidence, extend_json_object, hardware_tested, is_blackwell, is_turing,
    turing_structural_evidence, turing_xoc_evidence, TURING_CHANNEL_FORMAT, TURING_DECODES, TURING_NOTE,
    TURING_TGP_LINKS,
};
use crate::families::Family;
use crate::rom::image::RomBackend;
use crate::rom::tables::SOURCE;
use serde_json::{json, Value};

/// Ampere and Ada no-limit sentinel value (`5001 A` / `5001 W` in raw mA/mW).
pub const AMPERE_UNLIMITED_RAW: u32 = 5_001_000;

/// Turing notebook D-notifier levels in descending order.
pub const DNOTIFIER_LEVELS: [u8; 4] = [2, 3, 4, 5];

pub const ADA_NOTEBOOK_DEFAULT_REASON: &str = "experimental: stored notebook rated TGP; one RTX 4090 Laptop GPU reported the stored 80 W default before and after a ceiling edit; changing the default is untested";
pub const ADA_NOTEBOOK_REASON: &str = "experimental: stored notebook TGP ceiling; one RTX 4090 Laptop GPU reported the edited 175 W ceiling but the platform kept the running limit lower";
pub const ADA_BASE_TGP_REASON: &str = "experimental, opt-in: inferred notebook base TGP before Dynamic Boost; changing this field on Ada has not been tested on hardware. Platform limits can still apply.";

pub const AMPERE_NOTEBOOK_REASON: &str = "stored notebook TGP; the platform (Dynamic Boost, nvidia-powerd) requests the running limit and may keep it lower; tested on hardware: on one RTX 3050 6GB Laptop GPU a ceiling lowered from 75 to 70 W loaded (Windows loader) and the driver reported a 70 W limit";
pub const AMPERE_NOTEBOOK_DEFAULT_REASON: &str = "stored notebook rated TGP; taken as the default power limit by structural analogy with the GB20x notebook layout; the platform requests the running limit; tested on hardware: on one RTX 3050 6GB Laptop GPU a 55 W boot default with a 70 W ceiling loaded (Windows loader)";

pub const TURING_CONNECTOR_TESTED: &str = "tested on hardware: on one RTX 2080 Ti (Windows loader) a 500 W TGP with 250 W per connector channel loaded and the card reached about 458 W under load (near 300 W with these rows at stock); the signed hash list over this table is left stale";

pub const NOTEBOOK_LAYOUT_SCOPE: &str = "RTX 50 laptop images with the notebook layout; in the corpus the RTX 5050 Laptop GPU 98.07.29.00.7E (10de:2d98), RTX 5080 Laptop GPU 98.03.5C.00.F2 (10de:2c59) and RTX 5090 Laptop GPU 98.03.5C.00.72 (10de:2c18)";

pub const FIXED_RATED_NOTE: &str =
    "also writes the rated value of the fixed board policies 2/7, which every stock image stores equal to the ceiling; ";

pub const NOTEBOOK_POWER_REASON: &str = "stored notebook TGP ceiling; on a laptop Dynamic Boost (the NVIDIA platform framework on Windows, nvidia-powerd on Linux) requests the running limit at runtime and this value only caps it, while monitoring tools show this stored ceiling; raising it alone usually does not raise the running limit: on one RTX 5090 Laptop GPU the ceiling alone, or with only the boot default or only the notebook base TGP, left the running limit at 175 W, and the three raised together (190, 110 and 165 W) gave about 185 W; raise them together; output OCP, cooling and the laptop VRM still apply";
pub const NOTEBOOK_DEFAULT_REASON: &str = "notebook default TGP (nvidia-smi Default Power Limit); Dynamic Boost requests the running limit at runtime, so this value alone may not move it; tested on hardware: on one RTX 5090 Laptop GPU, raising it with the ceiling left the running limit at 175 W, and raising it with the ceiling and the notebook base TGP, by as many watts as the base (95 -> 110 W with the base 150 -> 165 W and a 190 W ceiling), gave about 185 W";
pub const NOTEBOOK_BASE_TGP_REASON: &str = "opt-in: the base TGP that Dynamic Boost adds its boost to (row 2 +73); tested on hardware on one RTX 5090 Laptop GPU: raised with the ceiling and the boot default it raised the running limit (to about 185 W), with the ceiling alone it did not; raise the boot default by as many watts as this value is raised; an edited value stays between the boot default and the ceiling, so a value above the ceiling takes a higher ceiling in the same edit; the laptop VRM, cooling and power adapter were sized for the stock limit";

pub const RUNTIME_LIMIT_TURING_TESTED: &str = "tested on hardware: on one RTX 2070 Laptop GPU (Windows driver 621.01, Windows loader) MSI Afterburner's power limit slider, refused before the edit, became available with the switch on and the power limits at stock, and at 64 % (73.6 W) the GPU drew 71.1 W under load; nothing above the stock 115 W was tried; the signed hash list over this table is left stale, as for the board and connector power, whose edits a driver used on one RTX 2080 Ti";

pub const TURING_BATTERY_RISK: &str = "the battery, the power adapter, the VRM and the cooling were sized for the stock values; the signed hash list over this table is left stale, as with the other Turing power fields; not hardware-tested";

pub const AMPERE_CHANNEL_FORMAT: &str = "Ampere power row class/unit flags (byte 0) and channel (byte 1); power channel table P+0x3c v0x20 with 22- or 26-byte entries: class 5 single input at 12 V (bytes 2..7), rail byte 1, no parameter but the provider byte 15";

pub const CONNECTOR_INPUT_RATING: &str = "the connector type is not stored (a PCIe 8-pin connector is rated 150 W, a 12V-2x6 cable at the level its sense pins report); a value above what the connector and its cable are rated for puts the cable, the connector and the power supply at risk, and is your call";

pub const INPUT_CURRENT_TESTED: &str = "tested on hardware on RTX 50 boards";
pub const ADA_INPUT_CURRENT_TESTED: &str = "tested on hardware: on one RTX 4090 (Gigabyte 95.02.18.C0.75, loader) a 70 A ceiling, written with direct profile 3, moved the board power plateau from about 700 W to about 780 W";

pub fn turing_notebook_reason() -> String {
    format!(
        "experimental: stored notebook TGP; the platform (Dynamic Boost, nvidia-powerd) requests the running limit and may keep it lower; {TURING_NOTE}"
    )
}

pub fn turing_notebook_default_reason() -> String {
    format!(
        "experimental: stored notebook rated TGP; taken as the default power limit by structural analogy with the GB20x notebook layout; no Turing laptop reading; the platform requests the running limit; {TURING_NOTE}"
    )
}

pub fn power_tested(family: Family) -> String {
    match family {
        Family::Turing => format!(
            "{TURING_DECODES}; tested on hardware (Windows loader): one RTX 2070 took a 225 W limit (stock 200 W) and reached it, and one RTX 2080 Ti a 500 W TGP, reaching about 458 W with the connector power rows at 250 W each (near 300 W with them at stock); the signed hash list over this table, which the editor cannot update, is left stale"
        ),
        Family::Ampere => "tested on hardware (Windows loader): one RTX 3050 6GB Laptop GPU took a ceiling lowered to 70 W, and an RTX A2000 a 5 W floor".to_string(),
        Family::Ada => "tested on hardware: an RTX 2000 Ada booted a 100 W ceiling, and an RTX 4090 (95.02.18, Windows loader) took a 671 W limit".to_string(),
        _ => String::new(),
    }
}

pub fn default_tested(family: &str) -> String {
    match family {
        "turing" => format!(
            "{TURING_DECODES}; tested on hardware: on one RTX 2080 Ti (Windows loader) nvidia-smi reported an edited 500 W default; the signed hash list over this table, which the editor cannot update, is left stale"
        ),
        "ampere" => "tested on hardware (Windows loader) on an RTX A2000 and on one RTX 3050 6GB Laptop GPU (55 W)".to_string(),
        "ada" => "tested on hardware on an RTX 4090 (Windows loader)".to_string(),
        "gb20x" => "tested on hardware on RTX PRO 6000 Blackwell Max-Q boards (Linux loader)".to_string(),
        _ => String::new(),
    }
}

pub fn power_min_tested(family: Family) -> String {
    match family {
        Family::Turing => format!(
            "{TURING_DECODES}; tested on hardware with the board power edits (one RTX 2070 and one RTX 2080 Ti, Windows loader); the signed hash list over this table, which the editor cannot update, is left stale"
        ),
        Family::Ampere => "tested on hardware with the board power edits (an RTX A2000 took a 5 W floor, and one RTX 3050 6GB Laptop GPU; Windows loader)".to_string(),
        Family::Ada => "tested on hardware with the board power edits (an RTX 2000 Ada, where the NVML minimum equals the stored value, and an RTX 4090 95.02.18)".to_string(),
        _ => String::new(),
    }
}

pub fn slot_power_tested(family: &str) -> &'static str {
    match family {
        "ampere" => "tested on hardware on an RTX A2000 (Windows loader)",
        "ada" => "tested on hardware on an RTX 2000 Ada",
        "gb20x" => "tested on hardware on an RTX PRO 4000 SFF",
        _ => "",
    }
}

pub fn ada_power_evidence() -> Value {
    json!({
        "kind": "nvidia-struct-prefix-and-structural-rule",
        "source": SOURCE,
        "format": "Ada 3x power 30/32/53, 30/34/5b or 30/2c/4b (the first 0x2c header and 0x4b entry bytes of 30/32/53); TGP row = header byte 10 (notebook: byte 13 when bytes 11..13 are ff ff 02 and byte 10 is ff or 02); class 1 mW on power channel 0 = class-2 sum on rail 0xf5",
        "observation": "the TGP row is row 2 on every parseable Ada image; its rated value equals the published board power of the reference desktop and workstation boards in the corpus (a partner RTX 4090 image, VBIOS 95.02.18, is rated 550 W)",
    })
}

pub fn ada_profile_evidence() -> Value {
    json!({
        "kind": "firmware-static-analysis",
        "source": "GSP-RM 615.78.08 (gsp_ga10x.bin), profile parser 0x17cd67c",
        "format": "P+0xF4 v0x10: selection row 0 (type 1) maps a two-input sense code to a vote in mW and to a direct profile (entry byte 1, 0xff none; applied first by 0x17bbf34), row 1 (type 2) maps the vote to a profile by threshold; profile entry selector = policy row | field << 8 (0 maximum, 1 rated)",
        "observation": "the profile apply 0x17bc69c calls policy vtable +0x2d0, the wrapper 0x17b2340, which calls the limit setter 0x177fd2c (client 0xfe) and then a notify method; the policy constructor 0x178aa44 seeds the row limits with the same client, so a selected profile replaces the row value (it does not clamp it); at a code with a vote a direct profile other than the threshold profile is applied too, first; it must be enabled and set other limits (row and field) than the threshold profile, so the order does not change the result; thresholds no vote selects are never applied; the top sense code's entries on the edited rows equal the base and are written with it; a differing one keeps that field read-only, except a 12 V input current maximum the top code only raises (one value above the base on both rows, and every other code that votes replaces it too), which is written with the base so they end equal; the other profiles keep their values and bound the edit",
        "inferred": "static analysis only: that code 3 is the 600 W level of a 12V-2x6 cable (the RTX PRO 6000 Max-Q images map codes 0..3 to 150/300/450/600 W) and that raising only the base would be undone by the top profile; DCB GPIO functions 0xee/0xed are on this image but also on a GB202 image without selection rows (RTX PRO 6000 Workstation), so they do not identify the sense inputs by themselves; not analysed: how the limit setter treats a base rated value above a maximum that a lower level sets while leaving the rated value to the base (the editor does not bound it)",
        "runtime_active_profile": "inferred from the selection chain; not measured",
        "set_tested": false,
    })
}

pub fn ada_runtime_evidence() -> Value {
    json!({
        "kind": "saved-get-policy-correlation",
        "source": "saved runtime GET capture",
        "scope": "RTX 2000 Ada 95.07.47.00.19 (10de:28b0), stock image",
        "set_tested": false,
    })
}

pub fn ada_notebook_evidence() -> Value {
    extend_json_object(
        ada_structural_evidence(),
        json!({
            "format": "Ada 3x power notebook header: bytes 10..13 ff ff ff 02; TGP row 2 class 1 mW on channel 0",
            "observation": "row 2 has the identity of the desktop TGP row; stored minimum/rated/maximum match OEM laptop TGP plus Dynamic Boost (for example 5/150/175 W on an RTX 4080 Laptop GPU)",
        }),
    )
}

pub fn ada_base_tgp_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "static-firmware-analysis",
            "source": "GSP-RM 620.85.02 class-1 power policy parser",
            "format": "Ada 30/34/5b notebook TGP row 2 +87, u32 mW",
            "observation": "maps to the same descriptor member as GB20x notebook row 2 +73; the effect of an Ada edit is inferred",
            "set_tested": false,
        }),
        json!({
            "kind": "structural-row-comparison",
            "scope": "RTX 4090 Laptop GPU and RTX 5000 Ada Laptop GPU",
            "observation": "105 and 150 W on two different RTX 4090 Laptop images, 90 W on one RTX 5000 Ada Laptop image",
            "set_tested": false,
        }),
        json!({
            "kind": "owner-report",
            "scope": "one RTX 4090 Laptop GPU, Windows 621.47",
            "observation": "the Windows loader verified a ceiling-only edit from 125 to 175 W; the stored base stayed at 105 W and the running limit stayed lower than the ceiling. The other 175 W ROM also differed in voltage and current policies.",
            "set_tested": false,
        }),
    ]
}

pub fn ampere_power_evidence() -> Value {
    extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": "Ampere 3x power 30/2c/47, 30/2c/43 or 30/32/47; TGP row = header byte 10 (notebook: byte 13 when bytes 11..13 are ff ff 02 and byte 10 is ff or 02); class 1 mW on power channel 0 = class-2 sum on rail 0xf5",
            "observation": "the TGP row is row 2 on every image; its rated value is the board power of the model on the desktop and workstation images (for example RTX A6000 300 W, RTX A4000 140 W, RTX 3060 170 W)",
        }),
    )
}

pub fn turing_power_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "format": "Turing 3x power 30/2c/42 or 30/27/42 (the first 0x27 header bytes of 30/2c/42); TGP row = header byte 10 (notebook: byte 13 when bytes 11..13 are ff ff 02 and byte 10 is ff or 02); class 1 mW on the board-total power channel, the only class-2 sum on rail 0xf5 of the 20-entry channel table (channel 9 on desktop TU10x/TU116, 0 on TU117 and laptops)",
            "observation": "the table decodes like the Ampere power table: minimum/rated/maximum u32 mW at row bytes 2/6/10; the TGP row is row 2 on every image; its rated value is the board power of the model (for example RTX 2080 Ti 260 W, TITAN RTX 280 W, GTX 1660 SUPER 125 W, GTX 1650 75 W)",
        }),
    )
}

pub fn turing_hash_evidence() -> Value {
    json!({
        "kind": "integrity-observation",
        "source": "Turing VBIOS corpus, 22 TU102-TU117 images",
        "observation": "the type-0x70 image that ends each Turing chain holds a signed list of 16-byte digests (algorithm unknown) covering the data images and the legacy image, this table included; the editor cannot update it, and the loader payload carries it; on one RTX 2080 Ti (Windows driver 617.70, GSP 615.78.08) the override loaded and nvidia-smi reported an edited TGP with the list left stale",
        "set_tested": false,
    })
}

pub fn turing_slot_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "format": format!("{TURING_CHANNEL_FORMAT}; class 4 mW row on the PCIe slot channel (rail 0xff)"),
                "observation": format!(
                    "the slot channel 3 is byte-identical (zero padded) to the Ada slot channel of the GET-reviewed RTX 2000 Ada policy 5 and to the Ampere one; one such row (row 3) on the 16 desktop and workstation images, rated 63-64 W, maximum 63-76 W on the stock ones (2000 W on the Galax HOF XOC image); the Max-Q, laptop, GTX 1630 and Gigabyte GTX 1650 images store none; {TURING_TGP_LINKS}"
                ),
            }),
        ),
        extend_json_object(
            turing_xoc_evidence(),
            json!({
                "observation": "the XOC image stores row 3 at 372.8 W rated and maximum (stock 63/74 W)",
            }),
        ),
    ]
}

pub fn turing_slot_class1_evidence() -> Vec<Value> {
    vec![extend_json_object(
        turing_structural_evidence(),
        json!({
            "format": format!("{TURING_CHANNEL_FORMAT}; class 1 mW row (the TGP class) on the PCIe slot channel (rail 0xff)"),
            "observation": "one slot-powered MSI GTX 1650 image stores row 3 as class 1, 30/63/74 W, with the first parameter byte and the tail bytes of its TGP row (the TGP alone sets flag 0x40 and parameter byte 22 = 6, which name the 3.3 V channel, inferred); there the board power stopped near 66 W under a 75 W and a 90 W TGP while a load log read 62.5 W on the slot 12 V input, at this row's 63 W rated value (plus the 3.3 V channel, 1 W or 4 W by P-state, inferred), so this row is the limit; no other Turing, Ampere or Ada image of the corpus has a class-1 row on a slot channel",
        }),
    )]
}

pub fn turing_connector_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "format": format!("{TURING_CHANNEL_FORMAT}; class 4 mW rows on the external 12 V connector channels, rails 0xfa, 0xfb, 0xfc and 0xe4"),
                "observation": format!(
                    "one row per connector sense channel (rows 4 and 5, channels 4 and 5), numbered in power-row order, on the 16 desktop and workstation images: two on the TU10x boards, one on the GTX 1660, 1660 SUPER, 1660 Ti and 1650 SUPER; rated 70-167 W, maximum 82-172 W on the stock images; the Galax HOF XOC image sets rows 4 and 5 to 2000 W and leaves a third (row 6, channel 6, rail 0xe4) at 143/167 W; the RTX 2070 channels hold a current correction offset (200 and 300) and are accepted on Turing only; rail names are inferred; with the slot row they cap the board power below a TGP raised past their sum: on one RTX 2080 Ti a 500 W TGP stopped near 300 W with them at stock and reached about 458 W with them at 250 W; {TURING_TGP_LINKS}"
                ),
            }),
        ),
        extend_json_object(
            turing_xoc_evidence(),
            json!({
                "observation": "the XOC image stores rows 4 and 5 at 648 W rated and maximum (stock 143/167 W) with its 1000 W TGP",
            }),
        ),
    ]
}

fn turing_xoc_class0_evidence() -> Value {
    extend_json_object(
        turing_xoc_evidence(),
        json!({
            "observation": "the XOC image changes rows 7, 8 and 9 to class 0 (no field), which the editor does not reproduce",
        }),
    )
}

pub fn turing_slot_current_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "format": format!("{TURING_CHANNEL_FORMAT}; class 5 (hardware threshold, nvgpu bios.h) mA row on the PCIe slot channel, threshold index 0 (parameter byte 0)"),
                "observation": "the same class, unit and channel as the GET-reviewed RTX 2000 Ada policy 8 (CONTROL current = rated there); row 7 on 16 desktop and workstation images, rated 10-11 A, maximum 11-16.5 A on the stock ones (2000 A on the Galax HOF XOC image); the Max-Q and laptop images read another rail (0xf1) there and give no field",
            }),
        ),
        turing_xoc_class0_evidence(),
    ]
}

pub fn turing_connector_current_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "format": format!("{TURING_CHANNEL_FORMAT}; class 5 (hardware threshold) mA row on the channel of a connector power row"),
                "observation": "row 8 (channel 4, threshold index 1) on 15 images, rated 14.5-22.5 A, maximum 14.5-33.75 A; row 9 (channel 5, threshold index 2) on the 11 two-connector images, rated 17-22.5 A, maximum 17-33.75 A (2000 A on the Galax HOF XOC image, whose third-connector threshold row 10, 22.5/33.75 A, is class 0 and gives no field); the threshold indices (parameter byte 0) run slot 0, connector 1, connector 2 as on Ampere",
            }),
        ),
        turing_xoc_class0_evidence(),
    ]
}

pub fn turing_nvvdd_limit_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "format": "Turing power row class 10 mA on the NVVDD output current channel (class 1, rail 1, sensor byte 14 = 6)",
                "observation": format!(
                    "row 13 on 24 images reads channel 19, whose 22 bytes equal the first 22 bytes of the Ada NVVDD output current channel 19 (the GB20x NVVDD current sensor identified by saved GET); rated 40.25-350.94 A (2000 A on the Galax HOF XOC image); class 10 is not described in nvgpu, so whether the firmware enforces the row is unknown; {TURING_TGP_LINKS}"
                ),
            }),
        ),
        extend_json_object(
            turing_xoc_evidence(),
            json!({
                "observation": "the XOC image changes row 13 to class 0 (no field)",
            }),
        ),
    ]
}

pub fn notebook_power_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell notebook table layout",
        "scope": NOTEBOOK_LAYOUT_SCOPE,
        "format": "GB20x power v40 notebook layout: header bytes 21..23 ff ff 02 (ff 02 02 with runtime_power_limit_unlock on), rows 7/8 empty, TGP row 2 type 1",
        "set_tested": false,
        "runtime_get": false,
    })
}

pub fn notebook_base_tgp_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell notebook table layout",
        "scope": NOTEBOOK_LAYOUT_SCOPE,
        "format": "GB20x power v40 notebook layout: TGP row 2 bytes 0..12 010200000000012b07000ccc10; u32 mW at row 2 +73, 0 on every desktop and Max-Q row 2",
        "observation": "the only such value in each image: 150000 on the RTX 5080 and 5090 Laptop GPU, 60000 on the RTX 5050 Laptop GPU; a public log from another RTX 5090 Laptop shows the firmware's TGP policy base at 150000 while the running limit was base + 25 W Dynamic Boost; for the set test on one RTX 5090 Laptop GPU see the hardware-test entry",
        "set_tested": false,
        "runtime_get": false,
    })
}

pub fn notebook_power_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "set_tested": true,
        "source": "user report: edited images loaded as an override (Windows loader)",
        "scope": "one RTX 5090 Laptop GPU 98.03.5C.00.72 (10de:2c18), stock row 2 5000/95000/175000 mW, +73 150000 mW; the RTX 5080 Laptop GPU and other laptops are untested",
        "observed": "power_max_w 225 alone left the GPU at 175 W with a power cap (the tools showed 225 W); power_max_w 225 with a raised power_default_w left it at 175 W; power_max_w 190 with notebook_base_tgp_w 165 (default 95 W) left it at about 172-175 W with a power cap (the tools showed 190 W), no rail near its limit; power_max_w 190, power_default_w 110 and notebook_base_tgp_w 165 together gave about 185 W under load",
        "inferred": "running limit ~ min(boot default + the platform's configurable TGP (cTGP) offset, base TGP) + Dynamic Boost, capped by the ceiling; on this laptop +55 W and +25 W, both from its system BIOS",
    })
}

pub fn notebook_smi_evidence() -> Value {
    json!({
        "kind": "owner-nvidia-smi-reading",
        "source": "nvidia-smi -q -d POWER on an RTX 5080 Laptop GPU running that VBIOS, shared by its owner",
        "scope": "RTX 5080 Laptop GPU 98.03.5C.00.F2 (10de:2c59)",
        "relation": "nvidia-smi Min/Default/Max Power Limit = row 2 minimum/rated/maximum",
        "observed": "Min 5 W, Default 80 W, Max 175 W (Current 175 W) for row 2 5000/80000/175000 mW",
        "set_tested": false,
    })
}

pub fn top_profile_evidence() -> Value {
    json!({
        "kind": "vendor-image-comparison",
        "source": "two ASUS RTX 5090 XOC vendor images (no profile matches the base table)",
        "format": "GB20x override profile bound through selection stage 1 (top code -> mW) and stage 2 (mW -> profile); no profile matches base rows 2/7/8/9",
        "observation": "stage 1 top code 3 -> 600 W -> profile 7 on the stock FE and both XOC images; stock FE profiles 4..7 cap at 150/300/450/600 W; the XOC images keep the base at 2001 W / 5001 A and store profile 7 = 1000 W default, 1200/1600 W maximum, 120/160 A, and set the row 7 linked 12 V limit to the profile 7 value; that the stage 1 code is the 12V-2x6 sense level is inferred",
        "runtime_active_profile": "inferred from the selection chain; not measured here",
        "set_tested": false,
    })
}

pub fn fixed_rated_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "reviewed-layout",
            "format": "GB20x power v40 rows 2/7 rated value and complete matching profiles",
            "source": "reviewed table layout",
            "runtime_active_profile": "unknown",
        }),
        json!({
            "kind": "saved-get-policy-correlation",
            "source": "saved runtime GET capture",
            "set_tested": false,
            "observed": "policies 2/7: CONTROL current = rated, also when their maxima were raised (325000 of 350000 mW and 70000 of 100000 mW)",
            "units_basis": "GET INFO+8 is 0 (mW) on rows 2/7",
        }),
        json!({
            "kind": "vendor-image-comparison",
            "observed": "ASUS XOC and MSI 2500 W images store rows 2/7 rated = maximum (2001000/2500000 mW)",
        }),
        json!({
            "kind": "structural-row-comparison",
            "source": "GB20x desktop and workstation VBIOS corpus",
            "observation": "every stock image stores rows 2/7 rated = rows 2/7/8 maximum (600000 mW on the FE, where row 8 rated is 575000 mW); only copies saved by this editor with the ceiling raised alone differ",
        }),
        json!({
            "kind": "user-reports",
            "source": "reports from users of edited images",
            "observed": "a raised ceiling had no effect until the rated value of rows 2/7 was raised to the same value",
        }),
    ]
}

pub fn sense_level_evidence() -> Value {
    json!({
        "kind": "owner-observation",
        "source": "RTX PRO 6000 Blackwell Max-Q, stock image",
        "observed": "300 W maximum with the bundled 2x8-pin adapter, 325 W with a native 12V-2x6 cable or a 3x8 or 4x8-pin adapter; the image reaches override profile 5 (300 W) at sense code 1 and profiles 6/7 (equal to the base, 325 W) at codes 2/3",
    })
}

pub fn runtime_limit_evidence() -> Value {
    json!({
        "kind": "firmware-static-analysis",
        "source": "GSP-RM 615.78.08 (gsp_ga10x.bin) client power limit handler 0x178ed60, Windows driver 621.01 (nvlddmkm.sys) 0x1404f01c1, R525 525.89.02 power policy table parser; for Turing, GSP-RM 621.01 (gsp_tu10x.bin) power policies and NvAPI 621.01 client power policies (0x18023be80)",
        "observation": "the client power limit (RM control 0x2080e61e SET, which nvidia-smi -pl uses through NVML, and 0x2080a61d GET) is served by the TGP policy the header names and returns NV_ERR_NOT_SUPPORTED while that index is 0xff (0x178edb0); the NvAPI client power policies (MSI Afterburner) need the same index; neither checks for a laptop; R525 took the first row of class 1 (byte 0 & 0xf | (byte 66 & 0xf) << 4 on rows of 0x43 bytes or more) as the TGP when the index was 0xff, the 615 and 621 drivers do not; Dynamic Boost and the configurable TGP request the same row on these images as another client: the client requests combine by minimum (0x17b8030), and while the platform holds one its update drops the nvidia-smi request (0x17cbc98); on Turing (621.01) the client request starts at the row rated value (power_default_w) at every driver load (0x4b979e4), nvidia-smi -pl (0x4b9b66c) and NvAPI's client policy SET (0x4b8caf4) take the row minimum to maximum, NvAPI gives the slider in percent of the rated value (0x18023c382), and the platform request is capped by the row maximum (0x4be456c; the configurable TGP mode without its turbo offset requests that maximum); that the power controller holds a client limit above the rated value is not verified",
        "set_tested": false,
    })
}

pub fn runtime_limit_layout_evidence(is_gb20x: bool) -> Value {
    let format = if is_gb20x {
        "GB20x power v40 header byte 22 (TGP index) and byte 23 (D-notifier index): ff ff 02 in bytes 21..23 of the notebook layout, ff 02 02 with the switch on; row 2 in mW (row byte 1 bit 0 clear); object 0x13 hash, directory digest and checksum repaired"
    } else {
        "3x power header byte 10 (TGP index) and byte 13 (D-notifier index): ff ff ff 02 in bytes 10..13 of the notebook header, 02 ff ff 02 with the switch on; written in every chain, additive checksum repaired"
    };
    json!({
        "kind": "structural-row-comparison",
        "source": "Turing, Ampere, Ada and GB20x VBIOS corpus",
        "observation": "the TGP index is 0xff on the laptop images only (7 Turing, 10 Ampere, 6 Ada, 3 GB20x) and names the TGP row on every desktop and workstation image; the D-notifier index names row 2 on every laptop image, the first R525 class-1 row on the Turing and Ampere ones",
        "set_tested": false,
        "runtime_get": false,
        "format": format,
    })
}

pub fn runtime_limit_turing_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "set_tested": true,
        "source": "user report: an edited image loaded as an override (Windows loader, Windows driver 621.01)",
        "scope": "one RTX 2070 Laptop GPU 90.06.58.40.08 (10de:1f14), row 2 stock 1000/115000/115000 mW; other Turing laptops and the Ampere and GB20x laptops are untested",
        "observed": "before the edit nvidia-smi -pl and MSI Afterburner's power limit slider were refused; with runtime_power_limit_unlock 1 and the power limits at stock the slider became available, and at 64 % the GPU was limited to 73.6 W (64 % of 115 W); under load (a Vulkan game, 99 % GPU use) it drew 71.1 W at 1245 MHz and 64 C; which of the two Turing loader files was loaded, whether Dynamic Boost was active and the behaviour on battery were not reported, and no limit above the stock 115 W was tried",
    })
}

pub fn runtime_limit_reason(parser: &RomBackend, row: usize) -> String {
    let precedent = if is_blackwell(parser) {
        "no NVIDIA driver did this on GB20x: R525, which did it by itself on older laptop images, predates it"
    } else {
        "NVIDIA drivers through R525 (Linux 525.89.02, Windows 528.49) did this by themselves on such images"
    };
    let prefix = if hardware_tested(parser, "runtime_power_limit_unlock") {
        ""
    } else {
        "experimental, "
    };
    let ending = if is_turing(parser) {
        RUNTIME_LIMIT_TURING_TESTED
    } else {
        "not hardware-tested"
    };
    format!(
        "{prefix}opt-in: 1 names the TGP row (row {row}) in the power table header, where laptop images leave the TGP index empty (0xff), so that the driver accepts runtime power limit changes (nvidia-smi -pl, MSI Afterburner); 0 writes 0xff back; {precedent}, and later drivers refuse runtime power limit changes on laptops; Dynamic Boost and the laptop's configurable TGP (the NVIDIA platform framework, NVPCF, on Windows; nvidia-powerd on Linux, Ampere and newer) keep their own request on the same row and the lowest request wins: while they hold one, a higher value has no effect and their next update drops yours, and without one yours stays until the driver loads again; on battery the lower battery limits still apply; the accepted range is the TGP row minimum to maximum, so raise power_max_w alone for a higher limit from the slider or nvidia-smi -pl: power_default_w, 100 % on MSI Afterburner's slider (whose top is power_max_w over power_default_w), can stay at stock; the requests of Dynamic Boost and the configurable TGP are capped by power_max_w too, so with it raised they may go above the stock limit by themselves (the laptop VRM, cooling and power adapter were sized for the stock limit); {ending}"
    )
}

pub fn turing_battery_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "static-firmware-analysis",
            "source": "GSP-RM firmware 621.01 (gsp_tu10x.bin), power policy table parser",
            "observation": "the TGP row of a Turing notebook image keeps a battery limit at row bytes 30..33 (mW) that the driver requests only while the laptop runs on battery (client 0xfc), and the header keeps the D-notifier levels D2..D5 in the four dwords after the D-notifier byte (bytes 14..29), which apply when the platform sets that level; the lowest request on the TGP row wins, so a value above the TGP ceiling has no effect",
        }),
        json!({
            "kind": "structural-table",
            "source": "Turing notebook and Max-Q images of the corpus and the GitHub issue 43 image",
            "observation": "every Turing notebook image stores a battery limit of 30 to 50 W and D2..D5 levels that never rise from one level to the next, between 5 and 50 W: 41 W and 30/20/20/10 W on an RTX 2070 Laptop GPU (10de:1f14), 30 W and 30/30/20/10 W on a GTX 1660 Ti Laptop GPU (10de:2191); desktop images store zeros there",
        }),
        json!({
            "kind": "owner-report",
            "set_tested": false,
            "source": "GitHub issue 43: GTX 1660 Ti Max-Q laptop (ASUS ROG Zephyrus G14 2020, Windows, driver 616.92)",
            "observation": "on battery or USB-C power the driver reports a 30 W current power limit against a 60 W requested and default limit; the image stores 30 W as both the battery limit and D2",
        }),
    ]
}

pub fn ada_slot_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ada_runtime_evidence(),
            json!({
                "format": "Ada power row class 4 mW on channel 4",
                "observation": "policy 5: API type 3, monitor 4 (class 8, rail 255), 1000/66000/66000 mW, CONTROL current 66000; the same identity as the GET-reviewed GB20x SFF slot policy row 19",
            }),
        ),
        extend_json_object(
            ada_structural_evidence(),
            json!({
                "format": "Ada power row shape 830b68bb (range bytes excluded) on a channel byte-identical to the GB20x slot input channel 1",
                "observation": "66 W (5.5 A x 12 V) on every Ada image with this row",
            }),
        ),
    ]
}

pub fn ada_input_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ada_structural_evidence(),
            json!({
                "format": "Ada power rows class 5 (hardware threshold, nvgpu bios.h) mA, shapes 619656b5/6951b88d, threshold index 0/1 (parameter byte 0), channel 9",
                "observation": "channel 9 is byte-identical to the GB20x 12 V input-current channel 9 that saved GET identifies (policy 9, mA); rated values 16-66 A (maxima up to 70 A), about 1.2-1.69 x rated TGP / 12 V on the 18 stock images with these rows; thresholds 0 and 1 hold equal rated values on all 18 and equal maxima on 17 (RTX 4500 Ada: 22000/21000 mA), minima differ on two (0/1000 mA); a value is editable only where both rows hold it",
            }),
        ),
        extend_json_object(
            ada_runtime_evidence(),
            json!({
                "observation": "units only: the class-5 mA row 8 of this board reports limit unit 1 (mA); the 12 V input rows are not present on this board",
            }),
        ),
    ]
}

pub fn ampere_slot_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": format!("{AMPERE_CHANNEL_FORMAT}; class 4 mW row on the PCIe slot channel (rail 0xff)"),
            "observation": "the slot channel is byte-identical (zero padded) to the Ada slot channel of the GET-reviewed RTX 2000 Ada policy 5; one such row (row 5) on every desktop and workstation image that has it, rated 66 W; laptops, the A1000 and the RTX 3050 8GB store none",
        }),
    )]
}

pub fn ampere_connector_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": format!("{AMPERE_CHANNEL_FORMAT}; class 4 mW rows on the external 12 V connector channels, rails 0xfa, 0xfb, 0xfc and 0xe4"),
            "observation": "one row per connector sense channel, numbered in power-row order; rated 150-175 W on rails 0xfa/0xfb/0xe4 and 75-87.5 W on 0xfc; the PCIe CEM 8-pin (150 W) and 6-pin (75 W) ratings are a hint, not an identity: one physical connector can span several channels (RTX A6000 and A40 EPS 8-pin: two at 150 W; RTX 3090 Ti 16-pin: three at 162 W); rail names are inferred, not read at runtime; with the slot policy they likely cap the board power below a TGP raised past their sum, and a class-4 row on a sum of these channels (RTX 3080 Ti 300 or 450 W, RTX A6000 280 W) may bind first (inferred, untested)",
        }),
    )]
}

pub fn ampere_connector_sum_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": format!("{AMPERE_CHANNEL_FORMAT}; class 4 mW row on a class-2 sum channel with the 12 V bytes of a connector channel and no other parameter whose relationship entries (byte 1: channel, bytes 2..5: weight, 0x1000 = 1.0) add only connector channels (rails 0xfa, 0xfb, 0xfc, 0xe4), at least two, each with weight 1.0"),
            "observation": "one such row (row 11) on three images: an RTX 3080 Ti with two connector channels (channels 5 and 6; 300 W rated, below 2 x 162 W; 350 W maximum, 2 x 175 W), an RTX 3080 Ti with three (channels 5-7; 450 W, below 3 x 162 W) and the RTX A6000 (channels 5 and 6; 280 W, below 2 x 150 W); none on the other images; the sum channel reads rail 0xe0 on the RTX 3080 Ti and 0xe4 on the A6000, so it is identified by its members, not its rail; channel 1 of the three-connector RTX 3080 Ti also adds two connector channels but holds 0x11c7 in bytes 6..7 (only a class-0 row reads it); enforcement never observed",
        }),
    )]
}

pub fn ampere_input_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": format!("{AMPERE_CHANNEL_FORMAT}; class 5 (hardware threshold, nvgpu bios.h) mA rows on the 12 V input channel, rail 0xe0"),
            "observation": "the Ada 12 V input-current rows and the GB20x input channel 9 read rail 0xe0; one row on most images (14-37.8 A, about 1.1-1.9 x rated TGP / 12 V), two equal 45 A rows (thresholds 0 and 1) on the RTX 3090 Ti; none on the RTX 3080/3090, A40, A6000, laptops and slot-powered boards; a value is editable only where every row holds it",
        }),
    )]
}

pub fn ampere_slot_current_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": format!("{AMPERE_CHANNEL_FORMAT}; class 5 (hardware threshold) mA row on the PCIe slot channel"),
            "observation": "the same class, unit and channel as the GET-reviewed RTX 2000 Ada policy 8 (CONTROL current = rated there); 7-11.35 A rated (row 8) on the desktop and workstation images",
        }),
    )]
}

pub fn ampere_connector_current_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "format": format!("{AMPERE_CHANNEL_FORMAT}; class 5 (hardware threshold) mA row on the channel of a connector power row"),
            "observation": "row 9 (threshold index 1, parameter byte 0) on the first connector channel and row 10 (threshold index 2) on the second, on the desktop and workstation images with connector rows: rated 13-22.75 A, maximum 13-32 A; a connector channel without such a row (RTX 3080 Ti channel 7, RTX 3070 rail 0xfc) has no field; the laptop row 9 has no connector power row on its channel (threshold index 0) and no field; the threshold indices run slot 0, connector 1, connector 2 as on Turing; rows on the 12 V input channel (rail 0xe0) stay input_current",
        }),
    )]
}

pub fn ampere_nvvdd_current_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ampere_structural_evidence(),
            json!({
                "source": "Ampere VBIOS corpus, 40 GA102-GA107 images (images were added after the 35-image structural checks)",
                "format": "Ampere power row class 0 mA on the NVVDD output current channel (class 1, rail 1, sensor byte 14 = 6)",
                "observation": "row 13 on every corpus image reads channel 19, rated 54-445 A; 29 of the 40 images also store row 18 there (class 0 mA, 5001 A rated and maximum, the no-limit value of 269 Ampere rows); on every image row 12 (class 1 mA, 5001 A, on channel 19 or, on GA102, on sum channel 17) names rows 13 and 18 in the relationship entries of the power policy table (inferred: a combined policy over them); on the RTX 2000 Ada, RTX 4000 Ada and RTX 4000 Ada SFF row 12 is class 0 with unused entries, which may be why row 13 is absent from the RTX 2000 Ada runtime list; rows 16 and 17 read the other NVVDD channel 18 (sensor byte 14 = 5; class 5 mW, the hardware threshold class, or class 0 on the RTX 3090 Ti row 16 and the RTX A2000 row 17; 12.5-250 W); row 16 is the NVVDD output power threshold (nvvdd_power_threshold_*_w), row 17 has no known meaning",
            }),
        ),
        json!({
            "kind": "owner-report",
            "set_tested": false,
            "source": "RTX 3050 Ti Laptop GPU owner (10de:25a0, 50 W rated / 55 W maximum stock image, not in the corpus), loader",
            "observation": "with a 72-75 W ceiling and a 70 W boot default the GPU stopped at about 60-64 W with power limit as the reason, also at low CPU load; the stock image stores 45 A in row 13, the lowest seen; the corpus 80 W image of the same GPU stores 90 A there, rows 16 and 17 at 28.125/21.5 W against 18.75/12.5 W, a 1081.25 mV reliability voltage ceiling against 900 mV and other power sensor bytes, and with it flashed (older driver) the laptop reached 80 W; 45 A at 0.85-0.90 V is about 38-41 W of core power, which fits a 60-64 W board power: row 13 is the likely cap (inferred, not proven)",
        }),
    ]
}

pub fn ada_nvvdd_current_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ada_structural_evidence(),
            json!({
                "source": "Ada VBIOS corpus, 35 parseable images",
                "format": "Ada power row class 0 mA on the NVVDD output current channel 19 (class 1, rail 1, sensor byte 14 = 6)",
                "observation": "row 13 on every parseable image but the RTX 4060 reads channel 19 (rated 108-756 A; RTX 4090 images 378-756 A); on 28 images row 12 is class 1 mA on that channel and, as on every Ampere image, names rows 13 and 18 in the relationship entries of the power policy table (inferred: a combined policy over them); row 18 there holds 5001 A, the no-limit value; the ASUS ROG Strix RTX 4090 XOC image (95.02.18.80.83, 1000 W TGP) raises row 13 to 1000 A and keeps it class 0, while it turns rows 6, 9, 10 and 16 from class 4 or 5 into class 0 instead of raising them",
            }),
        ),
        extend_json_object(
            ada_runtime_evidence(),
            json!({
                "observation": "row 13 is absent from the runtime policy list (mask 0x1c13f), on an image whose row 12 is class 0",
            }),
        ),
    ]
}

pub fn ampere_nvvdd_power_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ampere_structural_evidence(),
            json!({
                "source": "Ampere VBIOS corpus, 40 GA102-GA107 images",
                "format": "Ampere power row class 5 (hardware threshold) mW with parameter byte 0 (threshold index) = 0 on the NVVDD output power channel (class 1, rail 1, sensor byte 14 = 5; channel 18)",
                "observation": "row 16 on every corpus image but the RTX 3090 Ti, whose row 16 is class 0 (no field there); 18.75-250 W rated (RTX 3050 GA106 37.5 W, RTX 3080 93.75 W, RTX A40 and the GA103 RTX 3060 Ti 250 W), maxima up to 125 W above rated (RTX A1000 18.75/125 W); the same class, unit and channel as the GET-reviewed Ada row (RTX 2000 Ada policy 16, CONTROL current = rated); row 17 reads the same channel with parameter byte 0 = 7 (class 5 mW, or class 0 on the RTX A2000 images) and is never the field",
            }),
        ),
        json!({
            "kind": "owner-report",
            "set_tested": true,
            "source": "SkatterBencher RTX 3050 findings (github.com/SkatterBencher/rtx3050-tool, docs/findings.md); EVGA GeForce RTX 3050 XC GAMING (GA106, 10de:2507, 94.06.37.00.ED), driver 621.40, rated and maximum written together through another BIOS override tool (not this editor or loader)",
            "observation": "stock 37.5 W: the core clock dropped to about 2/3 of the set clock under load, reported as HW slowdown / HW thermal at 56 C or less; FurMark 2 1080p median effective clock 1442 / 1534 / 1578 / 1722 / 1895 / 2036 MHz of about 2047 MHz set at 34 / 37.5 / 40 / 42.5 / 45 / 50 W (HW slowdown share 86.5 % at 34 W, 78.4 % at stock, 20.8 % at 45 W, 0.8 % at 50 W); channel 18 median 40.5 W at 50 W, above row 17 (32.5 W), which did not bind; at 50 W the GPU dropped off the bus in 2 of 4 runs with no regulator fault flag (45 W and below passed): the row may protect the core VRM",
        }),
    ]
}

pub fn slot_power_evidence() -> Value {
    json!({
        "kind": "saved-get-policy-correlation",
        "source": "saved runtime GET capture",
        "format": "GB20x power40/3d/66/14 row19 type2; byte1 0; monitor index 1; class8 monitor",
        "observed": "policy19 only on the SFF: INFO+8 0 (mW), monitor 1, 1/66000/66000, CONTROL current 66000",
        "set_tested": false,
    })
}

pub fn connector_input_report() -> Value {
    json!({
        "kind": "owner-report",
        "set_tested": false,
        "source": "monitoring readings under load from an RTX 4070 with one 8-pin connector, shared by its owner",
        "observation": "with the board power limit raised to 240 W (verified) the board stopped at about 195-198 W with the power limit reason set: 8-pin input 142.6 W (maximum 145.7 W), PCIe slot input 52.5 W, total power 81.2 % of the limit; the normalized power reading, 95.3 % (maximum 103 %), is close to 142.6 / 150 (95.1 %), which points to a 150 W limit on the 8-pin input (inferred, not hardware-tested); a similar stop was reported on an RTX 5060 Ti with one 8-pin connector (no readings)",
    })
}

pub fn ada_connector_input_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ada_structural_evidence(),
            json!({
                "source": "Ada VBIOS corpus, 32 parseable images",
                "format": "Ada power row class 4 mW with the slot power row shape (830b68bb) minus its channel byte (e48af26e), on a board input channel: a class-5 single input at 12 V that channel 0 (the class-2 board total, rail 0xf5) adds with weight 1.0, rail 0xda, 0xdb, 0xdc, 0xfa, 0xfb, 0xfc or 0xe4, no parameter but the provider byte 15 (0..2) and, on the 16-pin boards, bytes 10..13 = 200 (channel 05da001bb7000010 0000c80000000001; as the Turing current correction offset, nvgpu curr_corr_offset, about 0.2 A); notebook images excluded",
                "observation": "one such row on the images of eight products, all on channel 5: 150 W on the RTX 4070 (rail 0xfa), the RTX 4060 Ti 8 GB and 16 GB and the RTX 4000 Ada (rail 0xda), 300 W on the RTX 4500, 5000 and 6000 Ada (rail 0xda), 600 W on a Gigabyte RTX 4090 95.02.18.C0.75 (rail 0xda, the 16-pin channel with bytes 10..13 = 200; its cable sense override profiles 2 and 3 set it to 450 and 600 W; GitHub issue #32); the other RTX 4090, 4080, 4080 SUPER, 4070 Ti SUPER and 4070 SUPER images read their connector channel only with class-0 rows and get no field; rail 0xda is the auxiliary connector input of the GB20x saved GET (monitor class 8, rail 218), 0xfa the first Ampere connector channel (150-175 W); the rail does not name the connector type (0xda on the 8-pin RTX 4060 Ti and on 16-pin boards alike)",
            }),
        ),
        connector_input_report(),
    ]
}

pub fn connector_input_channel_evidence() -> Value {
    json!({
        "kind": "saved-get-monitor-correlation",
        "source": "saved runtime GET capture",
        "set_tested": false,
        "format": "GB20x power channel 05da001bb7000010 0000000000000001 (class 5 single input at 12 V, rail 0xda, provider byte 1)",
        "observed": "monitor 2, class 8, rail 218 on every connector-powered reviewed source (RTX PRO 6000 Max-Q, RTX 5090, 5080, 5070 Ti), where the Max-Q 12 V input policy 9 reads it (32500 mA); no such monitor on the slot-powered RTX PRO 4000 SFF; channel 2 holds these bytes on every connector-powered GB20x image",
    })
}

pub fn input_current_evidence() -> Value {
    json!({
        "kind": "saved-get-policy-correlation",
        "source": "saved runtime GET capture",
        "format": "GB20x power40/38-or-3d/66/14 row9 type11; unit discriminator1; class8 monitor",
        "indices_matched": "row9 range/current equal on all seven reviewed sources",
        "set_tested": false,
        "units_basis": "row byte1 and GET INFO+8 are 1 on rows9-14 as on the mA output-OCP rows13/14; GET INFO+8 is 0 on every mW row",
    })
}
