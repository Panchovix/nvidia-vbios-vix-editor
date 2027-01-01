//! Explicit PCI architecture inventory from NVIDIA's 615.71.09 product table.
//!
//! This inventory is an architecture gate, not evidence of table/editor support.
//! Unknown IDs fail closed. Product names and BIOS version family corroborate scope;
//! PCI neighborhoods alone do not authorize any device. `EDITOR_ONLY` IDs come from
//! another explicit source and are recognized only for offline file editing
//! (`architecture(..., true)`). No hardware is accessed.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Authoritative product table reference for `DEVICES`.
pub const SOURCE: &str = "https://raw.githubusercontent.com/NVIDIA/open-gpu-kernel-modules/615.71.09/README.md";

/// Recognized architecture families and fail-closed states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Family {
    #[serde(rename = "turing")]
    Turing,
    #[serde(rename = "ampere")]
    Ampere,
    #[serde(rename = "ada")]
    Ada,
    #[serde(rename = "blackwell-gb20x")]
    BlackwellGb20x,
    #[serde(rename = "excluded")]
    Excluded,
    #[serde(rename = "unknown")]
    Unknown,
}

impl Family {
    /// Canonical schema-v1 family string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Family::Turing => "turing",
            Family::Ampere => "ampere",
            Family::Ada => "ada",
            Family::BlackwellGb20x => "blackwell-gb20x",
            Family::Excluded => "excluded",
            Family::Unknown => "unknown",
        }
    }

    /// Parses a canonical family string.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "turing" => Some(Family::Turing),
            "ampere" => Some(Family::Ampere),
            "ada" => Some(Family::Ada),
            "blackwell-gb20x" => Some(Family::BlackwellGb20x),
            "excluded" => Some(Family::Excluded),
            "unknown" => Some(Family::Unknown),
            _ => None,
        }
    }

    /// Returns `true` if this family is in offline-editor scope.
    pub const fn in_scope(self) -> bool {
        matches!(
            self,
            Family::Turing | Family::Ampere | Family::Ada | Family::BlackwellGb20x
        )
    }

    /// Default expected BIOS version prefix for this family (excluding GA100 special case).
    pub const fn expected_bios_prefix(self) -> Option<&'static str> {
        match self {
            Family::Turing => Some("90."),
            Family::Ampere => Some("94."),
            Family::Ada => Some("95."),
            Family::BlackwellGb20x => Some("98."),
            Family::Excluded | Family::Unknown => None,
        }
    }
}

impl fmt::Display for Family {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Family {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::parse(s).ok_or(())
    }
}

/// One PCI device entry from the explicit inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceEntry {
    pub device_id: u16,
    pub family: Family,
    pub product: &'static str,
}

/// One offline-editor-only PCI device entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorOnlyEntry {
    pub device_id: u16,
    pub family: Family,
    pub product: &'static str,
    pub note: &'static str,
}

/// Explicit PCI device inventory (sorted by `device_id` for O(log n) lookup).
pub const DEVICES: &[DeviceEntry] = &[
    DeviceEntry {
        device_id: 0x1E02,
        family: Family::Turing,
        product: "NVIDIA TITAN RTX",
    },
    DeviceEntry {
        device_id: 0x1E04,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080 Ti",
    },
    DeviceEntry {
        device_id: 0x1E07,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080 Ti",
    },
    DeviceEntry {
        device_id: 0x1E09,
        family: Family::Turing,
        product: "NVIDIA CMP 50HX",
    },
    DeviceEntry {
        device_id: 0x1E30,
        family: Family::Turing,
        product: "Quadro RTX 6000",
    },
    DeviceEntry {
        device_id: 0x1E36,
        family: Family::Turing,
        product: "Quadro RTX 6000",
    },
    DeviceEntry {
        device_id: 0x1E78,
        family: Family::Turing,
        product: "Quadro RTX 8000",
    },
    DeviceEntry {
        device_id: 0x1E81,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080 SUPER",
    },
    DeviceEntry {
        device_id: 0x1E82,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080",
    },
    DeviceEntry {
        device_id: 0x1E84,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070 SUPER",
    },
    DeviceEntry {
        device_id: 0x1E87,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080",
    },
    DeviceEntry {
        device_id: 0x1E89,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1E90,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080",
    },
    DeviceEntry {
        device_id: 0x1E91,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070 Super",
    },
    DeviceEntry {
        device_id: 0x1E93,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080 Super",
    },
    DeviceEntry {
        device_id: 0x1EB0,
        family: Family::Turing,
        product: "Quadro RTX 5000",
    },
    DeviceEntry {
        device_id: 0x1EB1,
        family: Family::Turing,
        product: "Quadro RTX 4000",
    },
    DeviceEntry {
        device_id: 0x1EB5,
        family: Family::Turing,
        product: "Quadro RTX 5000",
    },
    DeviceEntry {
        device_id: 0x1EB6,
        family: Family::Turing,
        product: "Quadro RTX 4000",
    },
    DeviceEntry {
        device_id: 0x1EB8,
        family: Family::Turing,
        product: "Tesla T4",
    },
    DeviceEntry {
        device_id: 0x1EC2,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070 SUPER",
    },
    DeviceEntry {
        device_id: 0x1EC7,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070 SUPER",
    },
    DeviceEntry {
        device_id: 0x1ED0,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080",
    },
    DeviceEntry {
        device_id: 0x1ED1,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070 Super",
    },
    DeviceEntry {
        device_id: 0x1ED3,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2080 Super",
    },
    DeviceEntry {
        device_id: 0x1EF5,
        family: Family::Turing,
        product: "Quadro RTX 5000",
    },
    DeviceEntry {
        device_id: 0x1F02,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070",
    },
    DeviceEntry {
        device_id: 0x1F03,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F06,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060 SUPER",
    },
    DeviceEntry {
        device_id: 0x1F07,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070",
    },
    DeviceEntry {
        device_id: 0x1F08,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F0A,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1F0B,
        family: Family::Turing,
        product: "NVIDIA CMP 40HX",
    },
    DeviceEntry {
        device_id: 0x1F10,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070",
    },
    DeviceEntry {
        device_id: 0x1F11,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F12,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F14,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070",
    },
    DeviceEntry {
        device_id: 0x1F15,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F36,
        family: Family::Turing,
        product: "Quadro RTX 3000",
    },
    DeviceEntry {
        device_id: 0x1F42,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060 SUPER",
    },
    DeviceEntry {
        device_id: 0x1F47,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060 SUPER",
    },
    DeviceEntry {
        device_id: 0x1F50,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070",
    },
    DeviceEntry {
        device_id: 0x1F51,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F54,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2070",
    },
    DeviceEntry {
        device_id: 0x1F55,
        family: Family::Turing,
        product: "NVIDIA GeForce RTX 2060",
    },
    DeviceEntry {
        device_id: 0x1F76,
        family: Family::Turing,
        product: "Quadro RTX 3000",
    },
    DeviceEntry {
        device_id: 0x1F82,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1F83,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1630",
    },
    DeviceEntry {
        device_id: 0x1F91,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1F95,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650 Ti",
    },
    DeviceEntry {
        device_id: 0x1F96,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1F97,
        family: Family::Turing,
        product: "NVIDIA GeForce MX450",
    },
    DeviceEntry {
        device_id: 0x1F98,
        family: Family::Turing,
        product: "NVIDIA GeForce MX450",
    },
    DeviceEntry {
        device_id: 0x1F99,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1F9C,
        family: Family::Turing,
        product: "NVIDIA GeForce MX450",
    },
    DeviceEntry {
        device_id: 0x1F9D,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1F9F,
        family: Family::Turing,
        product: "NVIDIA GeForce MX550",
    },
    DeviceEntry {
        device_id: 0x1FA0,
        family: Family::Turing,
        product: "NVIDIA GeForce MX550",
    },
    DeviceEntry {
        device_id: 0x1FB0,
        family: Family::Turing,
        product: "NVIDIA T1000",
    },
    DeviceEntry {
        device_id: 0x1FB1,
        family: Family::Turing,
        product: "NVIDIA T600",
    },
    DeviceEntry {
        device_id: 0x1FB2,
        family: Family::Turing,
        product: "NVIDIA T400",
    },
    DeviceEntry {
        device_id: 0x1FB6,
        family: Family::Turing,
        product: "NVIDIA T600 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x1FB7,
        family: Family::Turing,
        product: "NVIDIA T550 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x1FB8,
        family: Family::Turing,
        product: "Quadro T2000",
    },
    DeviceEntry {
        device_id: 0x1FB9,
        family: Family::Turing,
        product: "Quadro T1000",
    },
    DeviceEntry {
        device_id: 0x1FBA,
        family: Family::Turing,
        product: "NVIDIA T600 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x1FBB,
        family: Family::Turing,
        product: "NVIDIA T500",
    },
    DeviceEntry {
        device_id: 0x1FBC,
        family: Family::Turing,
        product: "NVIDIA T1200 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x1FDD,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x1FF0,
        family: Family::Turing,
        product: "NVIDIA T1000 8GB",
    },
    DeviceEntry {
        device_id: 0x1FF2,
        family: Family::Turing,
        product: "NVIDIA T400 4GB",
    },
    DeviceEntry {
        device_id: 0x1FF9,
        family: Family::Turing,
        product: "Quadro T1000",
    },
    DeviceEntry {
        device_id: 0x20B0,
        family: Family::Ampere,
        product: "NVIDIA A100-SXM4-40GB",
    },
    DeviceEntry {
        device_id: 0x20B2,
        family: Family::Ampere,
        product: "NVIDIA A100-SXM4-80GB",
    },
    DeviceEntry {
        device_id: 0x20B3,
        family: Family::Ampere,
        product: "NVIDIA A100-SXM-64GB",
    },
    DeviceEntry {
        device_id: 0x20B5,
        family: Family::Ampere,
        product: "NVIDIA A100 80GB PCIe",
    },
    DeviceEntry {
        device_id: 0x20B7,
        family: Family::Ampere,
        product: "NVIDIA A30",
    },
    DeviceEntry {
        device_id: 0x20BD,
        family: Family::Ampere,
        product: "NVIDIA A800-SXM4-40GB",
    },
    DeviceEntry {
        device_id: 0x20F1,
        family: Family::Ampere,
        product: "NVIDIA A100-PCIE-40GB",
    },
    DeviceEntry {
        device_id: 0x20F3,
        family: Family::Ampere,
        product: "NVIDIA A800-SXM4-80GB",
    },
    DeviceEntry {
        device_id: 0x20F5,
        family: Family::Ampere,
        product: "NVIDIA A800 80GB PCIe",
    },
    DeviceEntry {
        device_id: 0x20F6,
        family: Family::Ampere,
        product: "NVIDIA A800 40GB Active",
    },
    DeviceEntry {
        device_id: 0x2182,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1660 Ti",
    },
    DeviceEntry {
        device_id: 0x2184,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1660",
    },
    DeviceEntry {
        device_id: 0x2187,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650 SUPER",
    },
    DeviceEntry {
        device_id: 0x2188,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650",
    },
    DeviceEntry {
        device_id: 0x2189,
        family: Family::Turing,
        product: "NVIDIA CMP 30HX",
    },
    DeviceEntry {
        device_id: 0x2191,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1660 Ti",
    },
    DeviceEntry {
        device_id: 0x2192,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1650 Ti",
    },
    DeviceEntry {
        device_id: 0x21C4,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1660 SUPER",
    },
    DeviceEntry {
        device_id: 0x21D1,
        family: Family::Turing,
        product: "NVIDIA GeForce GTX 1660 Ti",
    },
    DeviceEntry {
        device_id: 0x2203,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3090 Ti",
    },
    DeviceEntry {
        device_id: 0x2204,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3090",
    },
    DeviceEntry {
        device_id: 0x2206,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080",
    },
    DeviceEntry {
        device_id: 0x2207,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070 Ti",
    },
    DeviceEntry {
        device_id: 0x2208,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080 Ti",
    },
    DeviceEntry {
        device_id: 0x220A,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080",
    },
    DeviceEntry {
        device_id: 0x220D,
        family: Family::Ampere,
        product: "NVIDIA CMP 90HX",
    },
    DeviceEntry {
        device_id: 0x2216,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080",
    },
    DeviceEntry {
        device_id: 0x2230,
        family: Family::Ampere,
        product: "NVIDIA RTX A6000",
    },
    DeviceEntry {
        device_id: 0x2231,
        family: Family::Ampere,
        product: "NVIDIA RTX A5000",
    },
    DeviceEntry {
        device_id: 0x2232,
        family: Family::Ampere,
        product: "NVIDIA RTX A4500",
    },
    DeviceEntry {
        device_id: 0x2233,
        family: Family::Ampere,
        product: "NVIDIA RTX A5500",
    },
    DeviceEntry {
        device_id: 0x2235,
        family: Family::Ampere,
        product: "NVIDIA A40",
    },
    DeviceEntry {
        device_id: 0x2236,
        family: Family::Ampere,
        product: "NVIDIA A10",
    },
    DeviceEntry {
        device_id: 0x2237,
        family: Family::Ampere,
        product: "NVIDIA A10G",
    },
    DeviceEntry {
        device_id: 0x2238,
        family: Family::Ampere,
        product: "NVIDIA A10M",
    },
    DeviceEntry {
        device_id: 0x230E,
        family: Family::Excluded,
        product: "NVIDIA H20 NVL16",
    },
    DeviceEntry {
        device_id: 0x2321,
        family: Family::Excluded,
        product: "NVIDIA H100 NVL",
    },
    DeviceEntry {
        device_id: 0x2322,
        family: Family::Excluded,
        product: "NVIDIA H800 PCIe",
    },
    DeviceEntry {
        device_id: 0x2324,
        family: Family::Excluded,
        product: "NVIDIA H800",
    },
    DeviceEntry {
        device_id: 0x2329,
        family: Family::Excluded,
        product: "NVIDIA H20",
    },
    DeviceEntry {
        device_id: 0x232C,
        family: Family::Excluded,
        product: "NVIDIA H20-3e",
    },
    DeviceEntry {
        device_id: 0x2330,
        family: Family::Excluded,
        product: "NVIDIA H100 80GB HBM3",
    },
    DeviceEntry {
        device_id: 0x2331,
        family: Family::Excluded,
        product: "NVIDIA H100 PCIe",
    },
    DeviceEntry {
        device_id: 0x2335,
        family: Family::Excluded,
        product: "NVIDIA H200",
    },
    DeviceEntry {
        device_id: 0x2339,
        family: Family::Excluded,
        product: "NVIDIA H100",
    },
    DeviceEntry {
        device_id: 0x233A,
        family: Family::Excluded,
        product: "NVIDIA H800 NVL",
    },
    DeviceEntry {
        device_id: 0x233B,
        family: Family::Excluded,
        product: "NVIDIA H200 NVL",
    },
    DeviceEntry {
        device_id: 0x2342,
        family: Family::Excluded,
        product: "NVIDIA GH200 120GB",
    },
    DeviceEntry {
        device_id: 0x2348,
        family: Family::Excluded,
        product: "NVIDIA GH200 144G HBM3e",
    },
    DeviceEntry {
        device_id: 0x2414,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Ti",
    },
    DeviceEntry {
        device_id: 0x2420,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2438,
        family: Family::Ampere,
        product: "NVIDIA RTX A5500 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2460,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2482,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070 Ti",
    },
    DeviceEntry {
        device_id: 0x2484,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070",
    },
    DeviceEntry {
        device_id: 0x2486,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Ti",
    },
    DeviceEntry {
        device_id: 0x2487,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060",
    },
    DeviceEntry {
        device_id: 0x2488,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070",
    },
    DeviceEntry {
        device_id: 0x2489,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Ti",
    },
    DeviceEntry {
        device_id: 0x248A,
        family: Family::Ampere,
        product: "NVIDIA CMP 70HX",
    },
    DeviceEntry {
        device_id: 0x249C,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x249D,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24A0,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24B0,
        family: Family::Ampere,
        product: "NVIDIA RTX A4000",
    },
    DeviceEntry {
        device_id: 0x24B1,
        family: Family::Ampere,
        product: "NVIDIA RTX A4000H",
    },
    DeviceEntry {
        device_id: 0x24B6,
        family: Family::Ampere,
        product: "NVIDIA RTX A5000 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24B7,
        family: Family::Ampere,
        product: "NVIDIA RTX A4000 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24B8,
        family: Family::Ampere,
        product: "NVIDIA RTX A3000 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24B9,
        family: Family::Ampere,
        product: "NVIDIA RTX A3000 12GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24BA,
        family: Family::Ampere,
        product: "NVIDIA RTX A4500 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24BB,
        family: Family::Ampere,
        product: "NVIDIA RTX A3000 12GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24C7,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060",
    },
    DeviceEntry {
        device_id: 0x24C9,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Ti",
    },
    DeviceEntry {
        device_id: 0x24DC,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3080 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24DD,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24E0,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3070 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x24FA,
        family: Family::Ampere,
        product: "NVIDIA RTX A4500 Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2503,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060",
    },
    DeviceEntry {
        device_id: 0x2504,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060",
    },
    DeviceEntry {
        device_id: 0x2507,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050",
    },
    DeviceEntry {
        device_id: 0x2508,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 OEM",
    },
    DeviceEntry {
        device_id: 0x2520,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2521,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2523,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2531,
        family: Family::Ampere,
        product: "NVIDIA RTX A2000",
    },
    DeviceEntry {
        device_id: 0x2544,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060",
    },
    DeviceEntry {
        device_id: 0x2560,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2563,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2571,
        family: Family::Ampere,
        product: "NVIDIA RTX A2000 12GB",
    },
    DeviceEntry {
        device_id: 0x2582,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050",
    },
    DeviceEntry {
        device_id: 0x2584,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050",
    },
    DeviceEntry {
        device_id: 0x25A0,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25A2,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25A5,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25A6,
        family: Family::Ampere,
        product: "NVIDIA GeForce MX570",
    },
    DeviceEntry {
        device_id: 0x25A7,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 2050",
    },
    DeviceEntry {
        device_id: 0x25A9,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 2050",
    },
    DeviceEntry {
        device_id: 0x25AA,
        family: Family::Ampere,
        product: "NVIDIA GeForce MX570 A",
    },
    DeviceEntry {
        device_id: 0x25AB,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 4GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25AC,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 6GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25AD,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 2050",
    },
    DeviceEntry {
        device_id: 0x25B0,
        family: Family::Ampere,
        product: "NVIDIA RTX A1000",
    },
    DeviceEntry {
        device_id: 0x25B2,
        family: Family::Ampere,
        product: "NVIDIA RTX A400",
    },
    DeviceEntry {
        device_id: 0x25B6,
        family: Family::Ampere,
        product: "NVIDIA A16",
    },
    DeviceEntry {
        device_id: 0x25B8,
        family: Family::Ampere,
        product: "NVIDIA RTX A2000 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25B9,
        family: Family::Ampere,
        product: "NVIDIA RTX A1000 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25BA,
        family: Family::Ampere,
        product: "NVIDIA RTX A2000 8GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25BB,
        family: Family::Ampere,
        product: "NVIDIA RTX A500 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25BC,
        family: Family::Ampere,
        product: "NVIDIA RTX A1000 6GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25BD,
        family: Family::Ampere,
        product: "NVIDIA RTX A500 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25E0,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25E2,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25E5,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25EC,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 3050 6GB Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x25ED,
        family: Family::Ampere,
        product: "NVIDIA GeForce RTX 2050",
    },
    DeviceEntry {
        device_id: 0x25F9,
        family: Family::Ampere,
        product: "NVIDIA RTX A1000 Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x25FA,
        family: Family::Ampere,
        product: "NVIDIA RTX A2000 Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x25FB,
        family: Family::Ampere,
        product: "NVIDIA RTX A500 Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2684,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4090",
    },
    DeviceEntry {
        device_id: 0x2685,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4090 D",
    },
    DeviceEntry {
        device_id: 0x2689,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070 Ti SUPER",
    },
    DeviceEntry {
        device_id: 0x26B1,
        family: Family::Ada,
        product: "NVIDIA RTX 6000 Ada Generation",
    },
    DeviceEntry {
        device_id: 0x26B2,
        family: Family::Ada,
        product: "NVIDIA RTX 5000 Ada Generation",
    },
    DeviceEntry {
        device_id: 0x26B3,
        family: Family::Ada,
        product: "NVIDIA RTX 5880 Ada Generation",
    },
    DeviceEntry {
        device_id: 0x26B5,
        family: Family::Ada,
        product: "NVIDIA L40",
    },
    DeviceEntry {
        device_id: 0x26B9,
        family: Family::Ada,
        product: "NVIDIA L40S",
    },
    DeviceEntry {
        device_id: 0x26BA,
        family: Family::Ada,
        product: "NVIDIA L20",
    },
    DeviceEntry {
        device_id: 0x2702,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4080 SUPER",
    },
    DeviceEntry {
        device_id: 0x2704,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4080",
    },
    DeviceEntry {
        device_id: 0x2705,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070 Ti SUPER",
    },
    DeviceEntry {
        device_id: 0x2709,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070",
    },
    DeviceEntry {
        device_id: 0x2717,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4090 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2730,
        family: Family::Ada,
        product: "NVIDIA RTX 5000 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2757,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4090 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2770,
        family: Family::Ada,
        product: "NVIDIA RTX 5000 Ada Generation Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2782,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070 Ti",
    },
    DeviceEntry {
        device_id: 0x2783,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070 SUPER",
    },
    DeviceEntry {
        device_id: 0x2786,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070",
    },
    DeviceEntry {
        device_id: 0x2788,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060 Ti",
    },
    DeviceEntry {
        device_id: 0x27A0,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4080 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x27B0,
        family: Family::Ada,
        product: "NVIDIA RTX 4000 SFF Ada Generation",
    },
    DeviceEntry {
        device_id: 0x27B1,
        family: Family::Ada,
        product: "NVIDIA RTX 4500 Ada Generation",
    },
    DeviceEntry {
        device_id: 0x27B2,
        family: Family::Ada,
        product: "NVIDIA RTX 4000 Ada Generation",
    },
    DeviceEntry {
        device_id: 0x27B6,
        family: Family::Ada,
        product: "NVIDIA L2",
    },
    DeviceEntry {
        device_id: 0x27B8,
        family: Family::Ada,
        product: "NVIDIA L4",
    },
    DeviceEntry {
        device_id: 0x27BA,
        family: Family::Ada,
        product: "NVIDIA RTX 4000 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x27BB,
        family: Family::Ada,
        product: "NVIDIA RTX 3500 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x27E0,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4080 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x27FB,
        family: Family::Ada,
        product: "NVIDIA RTX 3500 Ada Generation Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2803,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060 Ti",
    },
    DeviceEntry {
        device_id: 0x2805,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060 Ti",
    },
    DeviceEntry {
        device_id: 0x2808,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060",
    },
    DeviceEntry {
        device_id: 0x2820,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2822,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 3050 A Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2838,
        family: Family::Ada,
        product: "NVIDIA RTX 3000 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2860,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4070 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2882,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060",
    },
    DeviceEntry {
        device_id: 0x28A0,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28A1,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28A3,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 3050 A Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28B0,
        family: Family::Ada,
        product: "NVIDIA RTX 2000 Ada Generation",
    },
    DeviceEntry {
        device_id: 0x28B8,
        family: Family::Ada,
        product: "NVIDIA RTX 2000 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28B9,
        family: Family::Ada,
        product: "NVIDIA RTX 1000 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28BA,
        family: Family::Ada,
        product: "NVIDIA RTX 500 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28BB,
        family: Family::Ada,
        product: "NVIDIA RTX 500 Ada Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28E0,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28E1,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 4050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28E3,
        family: Family::Ada,
        product: "NVIDIA GeForce RTX 3050 A Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x28F8,
        family: Family::Ada,
        product: "NVIDIA RTX 2000 Ada Generation Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2901,
        family: Family::Excluded,
        product: "NVIDIA B200",
    },
    DeviceEntry {
        device_id: 0x2909,
        family: Family::Excluded,
        product: "NVIDIA B200",
    },
    DeviceEntry {
        device_id: 0x2941,
        family: Family::Excluded,
        product: "NVIDIA GB200",
    },
    DeviceEntry {
        device_id: 0x29BB,
        family: Family::Excluded,
        product: "NVIDIA DRIVE P2021",
    },
    DeviceEntry {
        device_id: 0x2B85,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5090",
    },
    DeviceEntry {
        device_id: 0x2B87,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5090 D",
    },
    DeviceEntry {
        device_id: 0x2B8C,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5090 D v2",
    },
    DeviceEntry {
        device_id: 0x2BB1,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 6000 Blackwell Workstation Edition",
    },
    DeviceEntry {
        device_id: 0x2BB3,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 5000 Blackwell",
    },
    DeviceEntry {
        device_id: 0x2BB4,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 6000 Blackwell Max-Q Workstation Edition",
    },
    DeviceEntry {
        device_id: 0x2BB5,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 6000 Blackwell Server Edition",
    },
    DeviceEntry {
        device_id: 0x2BB9,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX 6000D",
    },
    DeviceEntry {
        device_id: 0x2C02,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5080",
    },
    DeviceEntry {
        device_id: 0x2C05,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070 Ti",
    },
    DeviceEntry {
        device_id: 0x2C09,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070",
    },
    DeviceEntry {
        device_id: 0x2C18,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5090 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2C19,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5080 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2C31,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 4500 Blackwell",
    },
    DeviceEntry {
        device_id: 0x2C33,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 4000 Blackwell SFF Edition",
    },
    DeviceEntry {
        device_id: 0x2C34,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 4000 Blackwell",
    },
    DeviceEntry {
        device_id: 0x2C38,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 5000 Blackwell Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2C39,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 4000 Blackwell Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2C3A,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 4500 Blackwell Server Edition",
    },
    DeviceEntry {
        device_id: 0x2C58,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5090 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2C59,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5080 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2C77,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 5000 Blackwell Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2C79,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 4000 Blackwell Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2D04,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5060 Ti",
    },
    DeviceEntry {
        device_id: 0x2D05,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5060",
    },
    DeviceEntry {
        device_id: 0x2D18,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2D19,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2D30,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 2000 Blackwell",
    },
    DeviceEntry {
        device_id: 0x2D39,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 2000 Blackwell Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2D58,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2D59,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5060 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2D79,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 2000 Blackwell Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2D83,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5050",
    },
    DeviceEntry {
        device_id: 0x2D98,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2DB8,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 1000 Blackwell Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2DB9,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 500 Blackwell Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2DD8,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5050 Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2DF9,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 500 Blackwell Embedded GPU",
    },
    DeviceEntry {
        device_id: 0x2F04,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070",
    },
    DeviceEntry {
        device_id: 0x2F06,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5060",
    },
    DeviceEntry {
        device_id: 0x2F18,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2F38,
        family: Family::BlackwellGb20x,
        product: "NVIDIA RTX PRO 3000 Blackwell Generation Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x2F58,
        family: Family::BlackwellGb20x,
        product: "NVIDIA GeForce RTX 5070 Ti Laptop GPU",
    },
    DeviceEntry {
        device_id: 0x3182,
        family: Family::Excluded,
        product: "NVIDIA B300 SXM6 AC",
    },
    DeviceEntry {
        device_id: 0x31C2,
        family: Family::Excluded,
        product: "NVIDIA GB300",
    },
    DeviceEntry {
        device_id: 0x31C3,
        family: Family::Excluded,
        product: "NVIDIA GB300",
    },
];

/// Offline editor only: absent from NVIDIA's table, so outside loader and enrollment scope.
pub const EDITOR_ONLY: &[EditorOnlyEntry] = &[EditorOnlyEntry {
    device_id: 0x2501,
    family: Family::Ampere,
    product: "NVIDIA GeForce RTX 3060",
    note: "pci.ids: 10de:2501 GA106 [GeForce RTX 3060] (PG190 SKU 50, BIOS 94.06)",
}];

/// GA100 uses a different GSP firmware; its receiver capacity has not been audited.
pub const GA100_DEVICE_IDS: &[u16] = &[
    0x20B0, 0x20B2, 0x20B3, 0x20B5, 0x20B7, 0x20BD, 0x20F1, 0x20F3, 0x20F5, 0x20F6,
];

/// Returns `true` if `device` is a GA100 PCI device ID.
pub fn is_ga100(device: u16) -> bool {
    GA100_DEVICE_IDS.binary_search(&device).is_ok()
}

/// Looks up `device` in the primary `DEVICES` inventory.
pub fn device_entry(device: u16) -> Option<&'static DeviceEntry> {
    DEVICES
        .binary_search_by_key(&device, |entry| entry.device_id)
        .ok()
        .map(|idx| &DEVICES[idx])
}

/// Looks up `device` in the offline `EDITOR_ONLY` table.
pub fn editor_only_entry(device: u16) -> Option<&'static EditorOnlyEntry> {
    EDITOR_ONLY.iter().find(|entry| entry.device_id == device)
}

/// Resolves `(family, product)` for `device`, honoring `editor` for `EDITOR_ONLY` entries.
pub fn lookup_device(device: u16, editor: bool) -> Option<(Family, &'static str)> {
    if editor {
        if let Some(entry) = editor_only_entry(device) {
            return Some((entry.family, entry.product));
        }
    }
    device_entry(device).map(|entry| (entry.family, entry.product))
}

/// Returns the architecture family for `device`, or `Family::Unknown`.
pub fn family_of(device: u16, editor: bool) -> Family {
    lookup_device(device, editor)
        .map(|(family, _)| family)
        .unwrap_or(Family::Unknown)
}

/// Returns the product name for `device`, or `"unknown PCI device"`.
pub fn product_name(device: u16, editor: bool) -> &'static str {
    lookup_device(device, editor)
        .map(|(_, product)| product)
        .unwrap_or("unknown PCI device")
}

/// Expected BIOS version prefix for `device` (`"92."` for GA100, family prefix otherwise).
pub fn expected_bios_prefix(device: u16, editor: bool) -> Option<&'static str> {
    if is_ga100(device) {
        return Some("92.");
    }
    family_of(device, editor).expected_bios_prefix()
}

/// Evidence item emitted inside [`ArchitectureReport::evidence`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArchitectureEvidence {
    PciId {
        source: String,
        kind: String,
        device: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
    BiosVersionFamily {
        kind: String,
        versions: Vec<String>,
        expected_prefix: Option<String>,
    },
}

/// Architecture identification result matching `families.architecture()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureReport {
    pub family: Family,
    pub product: String,
    pub in_scope: bool,
    pub bios_family_consistent: bool,
    pub evidence: Vec<ArchitectureEvidence>,
    pub reason: String,
}

impl ArchitectureReport {
    /// Fallback report when an image has zero or multiple NVIDIA legacy PCI IDs.
    pub fn ambiguous_or_missing() -> Self {
        Self {
            family: Family::Unknown,
            product: "ambiguous or missing PCI identity".to_string(),
            in_scope: false,
            bios_family_consistent: false,
            evidence: Vec::new(),
            reason: "requires a unique NVIDIA legacy PCI identity".to_string(),
        }
    }
}

/// Evaluates PCI architecture scope and BIOS version-family consistency for `device`.
pub fn architecture<S: AsRef<str>>(device: u16, versions: &[S], editor: bool) -> ArchitectureReport {
    let device_hex = format!("{device:04x}");
    let (mut family, mut product) = device_entry(device)
        .map(|entry| (entry.family, entry.product))
        .unwrap_or((Family::Unknown, "unknown PCI device"));
    let mut source = ArchitectureEvidence::PciId {
        source: SOURCE.to_string(),
        kind: "explicit-pci-id".to_string(),
        device: device_hex.clone(),
        scope: None,
    };
    if editor {
        if let Some(entry) = editor_only_entry(device) {
            family = entry.family;
            product = entry.product;
            source = ArchitectureEvidence::PciId {
                source: entry.note.to_string(),
                kind: "pci-ids-entry".to_string(),
                device: device_hex,
                scope: Some("offline editor only".to_string()),
            };
        }
    }

    let expected = if is_ga100(device) {
        Some("92.")
    } else {
        family.expected_bios_prefix()
    };

    let versions_vec: Vec<String> = versions.iter().map(|v| v.as_ref().to_string()).collect();
    let coherent = match expected {
        Some(prefix) if !versions_vec.is_empty() => versions_vec.iter().all(|v| v.starts_with(prefix)),
        _ => false,
    };

    let reason = if expected.is_none() {
        "architecture excluded or unknown"
    } else {
        "PCI ID identified; table recognition required independently"
    };

    ArchitectureReport {
        family,
        product: product.to_string(),
        in_scope: family.in_scope(),
        bios_family_consistent: coherent,
        evidence: vec![
            source,
            ArchitectureEvidence::BiosVersionFamily {
                kind: "bios-version-family".to_string(),
                versions: versions_vec,
                expected_prefix: expected.map(str::to_string),
            },
        ],
        reason: reason.to_string(),
    }
}
