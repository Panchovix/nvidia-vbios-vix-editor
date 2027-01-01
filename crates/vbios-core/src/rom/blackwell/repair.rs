//! Object SHA-384, directory digest, and additive image checksum repair primitives
//! for editing [`super::BlackwellRom`] images.

use crate::errors::{VbiosError, VbiosResult};
use crate::rom::blackwell::BlackwellRom;
use crate::rom::image::sha384_bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One integrity byte-range repair performed after editing a [`BlackwellRom`] buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlackwellRepair {
    pub kind: String,
    pub offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// Summary of repairs applied to a mutated Blackwell VBIOS buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairOutcome {
    pub touched_objects: Vec<u32>,
    pub repairs: Vec<BlackwellRepair>,
    pub modified_offsets: BTreeSet<usize>,
}

impl BlackwellRom {
    /// Repairs main/legacy object SHA-384 hashes, directory SHA-384 digests, and image additive
    /// checksums for all byte ranges listed in `writes` (`(start, end_exclusive)`).
    ///
    /// Mirrors the exact repair sequence of the editor apply path and adds every written integrity
    /// byte offset to `allowed`.
    pub fn repair_writes(
        &self,
        target: &mut [u8],
        writes: &[(usize, usize)],
        allowed: &mut BTreeSet<usize>,
    ) -> VbiosResult<RepairOutcome> {
        if target.len() != self.blob.len() {
            return Err(VbiosError::invalid_image(
                "repair target buffer length disagrees with source ROM",
            ));
        }

        let mut touched_objects = Vec::new();
        let mut repairs = Vec::new();
        let mut modified_offsets = BTreeSet::new();

        for obj in &self.objects {
            if !writes.iter().any(|&(a, b)| a < obj.data + obj.size && obj.data < b) {
                continue;
            }
            let at = obj.hash_offset;
            let digest = sha384_bytes(&target[obj.data..obj.data + obj.size]);
            target[at..at + 48].copy_from_slice(&digest);
            allowed.extend(at..at + 48);
            modified_offsets.extend(at..at + 48);
            touched_objects.push(obj.id);
            repairs.push(BlackwellRepair {
                kind: "object_sha384".to_string(),
                offset: at,
                object_id: Some(obj.id),
                directory: None,
            });
        }

        let dir = self.directory;
        let dir_digest = sha384_bytes(&target[dir.header..dir.data_base]);
        target[dir.digest_offset..dir.digest_offset + 48].copy_from_slice(&dir_digest);
        allowed.extend(dir.digest_offset..dir.digest_offset + 48);
        modified_offsets.extend(dir.digest_offset..dir.digest_offset + 48);
        repairs.push(BlackwellRepair {
            kind: "directory_sha384".to_string(),
            offset: dir.digest_offset,
            object_id: None,
            directory: None,
        });

        let legacy_touched: Vec<_> = self
            .legacy_objects
            .iter()
            .filter(|o| writes.iter().any(|&(a, b)| a < o.data + o.size && o.data < b))
            .collect();
        for obj in &legacy_touched {
            let at = obj.hash_offset;
            let digest = sha384_bytes(&target[obj.data..obj.data + obj.size]);
            target[at..at + 48].copy_from_slice(&digest);
            allowed.extend(at..at + 48);
            modified_offsets.extend(at..at + 48);
            repairs.push(BlackwellRepair {
                kind: "object_sha384".to_string(),
                offset: at,
                object_id: Some(obj.id),
                directory: Some("legacy".to_string()),
            });
        }
        if !legacy_touched.is_empty() {
            let Some(ldir) = self.legacy_directory else {
                return Err(VbiosError::format(
                    "no valid legacy object directory owns legacy-image bytes",
                ));
            };
            let ldigest = sha384_bytes(&target[ldir.header..ldir.data_base]);
            target[ldir.digest_offset..ldir.digest_offset + 48].copy_from_slice(&ldigest);
            allowed.extend(ldir.digest_offset..ldir.digest_offset + 48);
            modified_offsets.extend(ldir.digest_offset..ldir.digest_offset + 48);
            repairs.push(BlackwellRepair {
                kind: "directory_sha384".to_string(),
                offset: ldir.digest_offset,
                object_id: None,
                directory: Some("legacy".to_string()),
            });
        }

        let mut regions = self.image_regions.clone();
        if writes
            .iter()
            .any(|&(a, _)| self.legacy.start <= a && a < self.legacy.end)
        {
            regions.push((self.legacy.start, self.legacy.end));
        }

        for (start, end) in regions {
            let region_written = writes.iter().any(|&(a, b)| a < end && start < b);
            let region_allowed = allowed.range(start..end).next().is_some();
            if !region_written && !region_allowed {
                continue;
            }
            let csum_at = end - 1;
            if self
                .objects
                .iter()
                .chain(self.legacy_objects.iter())
                .any(|o| o.data <= csum_at && csum_at < o.data + o.size)
            {
                return Err(VbiosError::new(
                    "UNSUPPORTED_CHECKSUM_LAYOUT",
                    "checksum overlaps a hashed object",
                ));
            }
            if allowed.contains(&csum_at) {
                return Err(VbiosError::new(
                    "CONFLICTING_FIELDS",
                    "explicit field overlaps the checksum byte",
                ));
            }
            let sum = target[start..end].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
            target[csum_at] = target[csum_at].wrapping_sub(sum);
            allowed.insert(csum_at);
            modified_offsets.insert(csum_at);
            repairs.push(BlackwellRepair {
                kind: "additive_checksum".to_string(),
                offset: csum_at,
                object_id: None,
                directory: None,
            });
        }

        Ok(RepairOutcome {
            touched_objects,
            repairs,
            modified_offsets,
        })
    }

    /// Validates ownership of every `(offset, bytes)` patch via [`Self::write_owner`], applies the
    /// non-overlapping writes to a copy of this image, and repairs all affected object/directory
    /// digests and additive image checksums.
    pub fn patch(&self, patches: &[(usize, &[u8])]) -> VbiosResult<(Vec<u8>, RepairOutcome)> {
        let mut target = self.blob.to_vec();
        let mut writes = Vec::with_capacity(patches.len());
        let mut allowed = BTreeSet::new();

        for &(at, data) in patches {
            let size = data.len();
            self.write_owner(at, size)?;
            let end = at
                .checked_add(size)
                .ok_or_else(|| VbiosError::format(format!("read outside ROM: {at:#x}, {size} bytes")))?;
            for pos in at..end {
                if !allowed.insert(pos) {
                    return Err(VbiosError::new(
                        "CONFLICTING_FIELDS",
                        "requested fields overlap; choose one unit representation",
                    ));
                }
            }
            target[at..end].copy_from_slice(data);
            writes.push((at, end));
        }

        let outcome = if writes.is_empty() {
            RepairOutcome {
                touched_objects: Vec::new(),
                repairs: Vec::new(),
                modified_offsets: BTreeSet::new(),
            }
        } else {
            self.repair_writes(&mut target, &writes, &mut allowed)?
        };
        Ok((target, outcome))
    }
}
