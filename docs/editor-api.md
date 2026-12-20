# Offline editor API, schema version 1

The public API uses stdlib Python and never accesses a GPU or driver. It recognizes
formats from bounded PCI/NPDS chains, BIT tokens and, on GB20x, an object directory.
A filename, total dump size, board serial or complete-file hash never selects an
editor. Unknown ROMs retain raw PCI/NPDS/checksum inspection and explicitly refuse
editing. A recognized architecture does not imply a recognized editable table.

```python
from nvidia_vbios.editor import load, inspect, edit, plan, save, normalize, VbiosError

original = load("source.rom")
report = inspect("source.rom")         # JSON-compatible dict, schema_version=1
proposal = plan(original, {"power_max_w": 100})  # builds and verifies bytes in memory
staged = edit(original, {"power_max_w": 100})
next_stage = edit(staged.image, {"nvvdd_rel_max_mv": 1100})
saved = save(next_stage, "output.rom")  # exclusive ROM plus output.rom.json
payload = normalize(next_stage.image)  # primary NVGI bank if duplicated; otherwise exact bytes
reverted = original                   # retain immutable original for UI revert
```

Choose requested values from that ROM's `fields`, not this example. `load(path)`
returns immutable `BiosImage`; `from_bytes(data, name)` is available from
`nvidia_vbios.rom`. `inspect_image(image)` inspects staged bytes without reopening
the original. `edit(image, changes, dry_run=False)` and `plan(image, changes)`
return `EditResult(image, manifest)`; `.blob` and `.to_dict()` are convenience
accessors. Staging is an in-memory operation; save is always explicit. An empty
or already-satisfied request returns a verified zero-change result.

`save(result, path)` publishes the ROM and manifest without replacing an existing
file or symlink. It uses hard links where available and an exclusive copy on
filesystems without hard-link support. It rejects the source path and verifies
that the original file still has its loaded SHA256. A failed copy, manifest or
close rolls back every file this save created, and only those: an exclusive copy stays open until
the save ends, so its path is provably ours (POSIX keeps the inode; Windows lets
nobody else delete or rename it), and a hard link is checked against the private
temporary file it shares. The ROM is removed only if it still holds exactly the
saved bytes; a file another writer replaced or changed is kept. If a file of
this save cannot be removed, the error names it. A copy can be visible while it
is written; a replacement racing the final check and unlink is not detected.
Successful publication is reported only after both writes complete.
`save(image, path)` saves an exact copy without a manifest; pass `manifest=...` to include one. Source provenance persists across
staged edits. No cryptographic signature is verified or regenerated; integrity
reports identify which non-signature checks were run.

## Fields and capabilities

Every field has a stable `key`, numeric `type`, explicit `units`, `current`,
`bounds`, `editable`, `capability_status` and `evidence`. Read-only unknown values
are `null`; unknown hardware limits are `null`, and so is the stock value of an
editable VMIN that each chip sets for itself (see below). Bounds marked
`encoding-and-preserved-defaults` describe exact storage, protected minima and
factory defaults. They are not hardware-safe operating maxima. For a field with an
`ordering_group`, the bounds hold its partners' current values; partners requested
together are checked on the combined result (see `extended-fields.md`). The descriptor
retains the `factory_default` for board power and the temperature coefficients
for the Ada REL equation. Fields that fail an independent variant check are
omitted with a diagnostic; other independently recognized fields can remain
editable.

| Field key | Public unit | Stored unit | Recognized support |
| --- | --- | --- | --- |
| `power_min_w` | W | mW, uint32 | TGP minimum: Ada/Ampere/Turing header index; GB20x row8, 1 W through the TGP rated default |
| `power_default_w`, `input_current_*_ma`, `*_output_ocp_rated_ma`, `slot_power_*_w`, `connector_N_power_*_w`, `connector_sum_power_*_w`, `connector_N_current_threshold_*_ma`, `notebook_base_tgp_w`, clock offset ranges, `nvvdd_vmin_mv`, fan fields | W, mA, MHz, mV, Hz, RPM, %, °C | see `extended-fields.md` | Experimental, not hardware-tested, except where a family's test on hardware dropped the `experimental` flag (`HARDWARE_TESTED` in the registry, see `extended-fields.md`): `power_default_w` on every family (not the Ada and Turing notebook TGP or a value bound to an override profile), `slot_power_*_w` on Ampere, Ada and GB20x, the Turing `connector_N_power_*_w` (one RTX 2080 Ti, see `turing.md`), the GB20x `input_current_*_ma` (not bound to an override profile) and `notebook_base_tgp_w` (one RTX 5090 Laptop GPU), `gpc_offset_max_mhz` on Ada and GB20x, the GB20x `memory_offset_min_mhz`, a constant or pinned `nvvdd_vmin_mv` on Ada and GB20x, and the fan fields GB20x `fan_zero_rpm` (except where it writes a template or bit 4 is clear), `fan_N_max_rpm` (except where bit 0 of the channel's fan policy flag byte is clear, see `fan_closed_loop`) and `fan_N_zero_rpm_high_temp_c`, Ada and Ampere `fan_N_min_rpm` and `fan_N_min_pct` and Ampere `fan_N_curve_1_rpm` and `fan_N_curve_1_pct`; the notebook `notebook_base_tgp_w` (GB20x row 2 +73 or experimental Ada row 2 +87 on reviewed 91-byte rows) and the Ada/Ampere `input_current_*_ma`, Ada/Ampere/Turing `slot_current_threshold_*_ma`, Ampere/Turing `connector_N_current_threshold_*_ma` and Ada/Ampere `nvvdd_power_threshold_*_w` hardware thresholds (`policy_class: "hardware-threshold"`) are opt-in (`opt_in: true`), as are the Turing `nvvdd_output_ocp_*_ma` (row 13, class 10), the Ampere one (row 13, class 0) and the Ada/GB20x `connector_N_power_*_w`; `connector_N_power_*_w` are the Ampere/Turing external connector-channel policies (a sense channel, not a physical connector) and, on Ada and GB20x, the auxiliary power connector input policy (`power_input: "auxiliary-connector"`; Ada hardware current thresholds on the same input, which have no field, in `threshold_rows`, and Ada class-0 current limits on that input, also without a field, in `current_limit_rows`), and `connector_N_current_threshold_*_ma` the current threshold row on the same channel; `connector_sum_power_*_w` is the Ampere policy on their sum, where one row caps it |
| `power_max_w` | W | mW, uint32 | Ada V3x 30/32/53, 30/34/5b and 30/2c/4b; Ampere V3x 30/2c/47, 30/2c/43 and 30/32/47; Turing V3x 30/2c/42 and 30/27/42 (see `turing.md`); GB20x V40 40/38-or-3d/66, where it also writes the rated value of the fixed board policies 2/7 when they hold the same value (`rated_policy_indices`, not on the notebook layout); with `power_min_w`, tested on hardware on every family, so experimental only on the Ada and Turing notebook TGP and where override profiles bind the TGP |
| `runtime_power_limit_unlock` | flag | u8 TGP index of the power table header (3x byte 10 in every chain, GB20x byte 22), written as stored bytes (`layout`): `ff` for 0, the TGP row for 1 | Opt-in, experimental on Ampere and GB20x; Turing, Ampere and GB20x notebook headers (3x bytes 10..13 `ff ff ff 02`, GB20x bytes 21..23 `ff ff 02` with row 2 in mW, or the same with the TGP index filled in), not Ada; 1 lets current drivers take runtime power limit changes (`nvidia-smi -pl`, NvAPI client policies) between `power_min_w` and `power_max_w` (raise `power_max_w` alone for a higher one), where the lowest request on the row, Dynamic Boost's included, still wins; 0 gives back the stock bytes; hardware-tested on one RTX 2070 Laptop GPU (Turing, Windows) with the limits at stock, not on Ampere or GB20x (see `extended-fields.md`) |
| `nvvdd_rel_max_mv` | mV | uV, exact float32 | Ada single logic rail V20 (tested on hardware on an RTX 2000 Ada, not experimental); GB20x V30; Ampere and Turing read-only (constant equations) |
| `nvvdd_rel_fixed_mv`, `nvvdd_alt_fixed_mv`, `msvdd_rel_fixed_mv`, `msvdd_alt_fixed_mv` | mV | uV, exact float32 (constant and clamp maximum; the clamp minimum is kept) | Constant Ada and Turing NVVDD and Ampere (every rail) REL/ALT equations; experimental (opt-in on Ampere and Turing); ordering group `nvvdd-rel-alt` (`msvdd-rel-alt`), with `nvvdd_vmin_mv` and `nvvdd_rel_alt_follow_ov_mv` on Turing |
| `nvvdd_rel_equation_min_mv`, `msvdd_rel_equation_min_mv` | mV | uV, exact float32 (REL clamp minimum) | GB20x and Ada REL floor (Ada: NVVDD, every chain), experimental on Ada (GB20x: tested on hardware); editable with the REL ceiling while REL does not select the OV equation; up to the ceiling and at most the OV equation's clamp minimum (1200 mV), on Ada at least the highest value of a VMIN set per chip (or the stored floor, if lower); ordering group `nvvdd-rel-clamp` or `msvdd-rel-clamp` with `*_rel_equation_max_mv`, whose encoding bounds keep both limits: a floor above the stored ceiling needs `*_rel_equation_max_mv` in the same request (the hidden alias `nvvdd_rel_max_mv` is not in the group) |
| `nvvdd_rel_alt_follow_ov_mv` | mV | uV, exact float32 (minimum, maximum and constant of the OV constant, or of its copy) | GB20x, Ada, Ampere and Turing (in place only, every chain, on Ada, Ampere and Turing), experimental, opt-in; one value for REL = ALT = OV on a copy saved with `nvvdd_rel_alt_follow_ov` 1 (see below) |
| `runtime_voltage_offsets` | flag | u16 rail row words (`layout`) and VFE variables and equations (`companion`) | GB20x, opt-in, tested on hardware on one RTX PRO 4000 SFF; 1 installs mVolt+-compatible runtime voltage-offset hooks on the REL, ALT, OV and VMIN (+0x13) selectors, 0 removes them (see below) |
| `*_vmin_mv` on a VMIN set per chip, `*_vmin_fixed` | mV; flag | uV, exact float32 (clamp minimum and maximum, every chain); the switch writes stored clamp bytes (`layout`) | Experimental, GB20x and Ampere tree roots and Ada per-chip equations; `current` `null` while stock; the switch offers only 1 -> 0 (see below) |
| `msvdd_rel_max_mv` | mV | uV, exact float32 | GB20x; Ampere two-rail GA102 read-only (constant equations); Ada exposes one rail and refuses MSVDD |
| `dram_max_table_mhz` | table MHz | signed int16 | GB20x clock V50 with reviewed identity descriptors; Ada/Ampere GV HAL clocks table and Turing v0x35 clocks table, experimental |
| `memory_offset_max_mhz` | MHz | signed int16 table MHz | GB20x; MHz (NVML/Linux scale) = 2 × table MHz, validated relationship supplied by user (Ada: NVML reading; Ampere and Turing: by analogy, experimental); Windows tools such as MSI Afterburner show the table value |
| `current_limit_a`, `ocp_limit_a` | A | unknown | Read-only pending independent field evidence |

### Factory offsets and maximum operating temperature

`factory_gpc_offset_mhz` and `factory_memory_offset_mhz` (GB20x, Ada, Ampere and Turing)
report the effective offset of their entry in the factory clock record: the stored value
while the entry's flag is 1, and 0 while it is 0, whatever value bytes are stored. Their
descriptors carry `factory_entry` (0 for the GPC entry, 1 for the memory entry) and
`stored_flag` (the flag this image stores; with 0, a value other than 0 turns the offset
on); `factory_gpc_offset_mhz` also carries `rated_boost_mhz` (the stored rated boost, or
`null`). An editable one has `unit_metadata.storage_encoding` `"<xi"`: each value writes the
flag byte and a signed 32-bit kHz value (flag 1 and the value for anything but 0; for 0,
the stored five bytes where the entry already reads 0, else flag 0 with 0 kHz, the bytes of
ROMs without the offset, so an edited copy of such a ROM set back to 0 matches it again).
`factory_memory_offset_mhz` is in the memory clock `nvidia-smi` shows, half the scale of
`memory_offset_max_mhz`. `max_operating_temp_c` carries `thermal_policy` (the index of the
entry it writes) and `stock_c` (the product's reviewed stock value, or `null`); on Turing,
Ampere and Ada a read-only one may also carry `lower_limits`, the other entries (`"entry N
(T C)"`) that keep it read-only.

### VMIN set per chip

Where the evaluated VMIN equation is a min/max or compare tree root (GB20x row+`0x13`,
Ampere row byte 7) or an Ada quadratic on a fused input whose clamp is its own range,
each chip computes its own VMIN and the image stores no single value. `*_vmin_mv` is then
editable with `current` `null`; a value pins the equation's clamp (minimum = maximum, in
every chain), from 450 mV up to the lowest REL value (less what chained equations add on
Ada). Next to it, `*_vmin_fixed` (units `flag`) is 1 while the clamp is pinned and 0 while
stock; it is editable only at 1, and 0 writes the stock clamp back (the unclamped
-FLT_MAX/+FLT_MAX of a root, the quadratic's own range on Ada), so the copy matches the
stock image at those bytes. Requesting both in one edit fails with
`SEPARATE_EDIT_REQUIRED`. Both descriptors carry `vmin_tree`: `state` (`stock` or
`pinned`), `kind` (`min-max`, `compare` or `per-chip`), `root` (the equation index),
`equations` (how many the tree evaluates) and `stock_clamp_mv` (`[minimum, maximum]`, or
`null` when the stock clamp clamps nothing). The equation must be named by nothing else:
no other equation (criterion links included), rail row word or byte, clock programming
entry, FLL entry, voltage policy entry or, on GB20x, P+`0x104` entry; a table at another
layout keeps it read-only. Not hardware-tested; see `extended-fields.md`.

### Flat follow-OV value

`nvvdd_rel_alt_follow_ov_mv` (opt-in) reads the constant the NVVDD OV selector picks,
also while `nvvdd_rel_alt_follow_ov` is 0, and is editable where that switch is stored at 1:
request the switch, save, then the value on the copy (both in one request fail with
`SEPARATE_EDIT_REQUIRED`). Where only the NVVDD REL, ALT and OV selectors use that constant,
the value goes into its minimum, maximum and constant. Where a rail row word, another equation
or a table also names it (the rule of a VMIN set per chip; a table at another layout keeps the
field read-only), the binding instead writes a constant equation into the first unused VFE
slot and carries `companion` bytes that point the three selectors at it; `vfe_copy_slot` names
that slot, `null` when the value goes in place. The GPC curve offset uses the same first
unused slot, so a request with both fails with `SEPARATE_EDIT_REQUIRED` there. On Ada, Ampere
and Turing no copy is written: the value goes into the OV constant, in every chain, only where
nothing else names it (no other rail row selector or evaluated VMIN byte, equation or table),
else the field stays read-only. Its range is 850-1560 mV on GB20x, 830-1560 mV on Ada,
900-1430 mV on Ampere and 950-1462 mV on Turing, where it also stays at or above the stored boot
voltage and the highest VMIN and joins the `nvvdd-rel-alt` ordering group with `nvvdd_vmin_mv`.
On Ada and Ampere, while VMIN is set per chip (a stock tree root or per-chip equation, no single
stored value), the flat value and the Ada REL floor also stay at or above the highest value that
VMIN reaches with its chained equations (or the stored value, if lower) until `nvvdd_vmin_mv`
fixes VMIN. On the RTX 4090 95.02.3C images, whose memory clock constant keeps the stock VMIN,
the flat value stays at or above that stock VMIN plus its chain (926 mV). While REL or ALT select a constant OV equation, the NVVDD REL, ALT and OV ceilings
(and `nvvdd_rel_max_mv`), the NVVDD REL floor and the NVVDD fixed REL and ALT values are
read-only.

### Runtime voltage offsets

`runtime_voltage_offsets` (GB20x, opt-in, tested on hardware on one RTX PRO 4000 SFF) adds the hooks mVolt+ installs for
its runtime voltage offsets. For each REL, ALT, OV and evaluated VMIN (+0x13) word of each rail
that names an equation (NVVDD then MSVDD; absent words 0xffff and other words at or past the
equation count are skipped, as mVolt+ does), 1 copies the stock type-9 template variable
into the first unused VFE variable and writes into the first unused equation a quadratic on it
(type 1, clamp -1250000.0..+1250000.0 uV, constant 0, slope 1.0, curvature 0, uV output) whose
next link is the word's original equation; the word then selects it. A tool that writes the
variable at runtime (a VALUE in uV, NvAPI `PerfVfeVarSetControl`) adds that offset to the limit;
the image stores none, so with no such tool every limit equals its original equation. 0 points
the words back and writes the clean unused bytes over the hook entries, so install then remove
gives back the stock bytes, except where the entries held other unused bytes (the first two unused
variables of the RTX PRO 6000 Max-Q images), which the reason and `runtime_hooks.dirty` name.
Installing needs the VFE header and BIT P token runtime tools accept, original equations in use (words
that share one, as REL, ALT and OV of the vendor XOC images or of a copy whose REL and ALT follow OV,
each get their own hook linking it), a stock template variable, the unused variables and equations
as one block at the end of each table with room for the hooks and named by no VFE equation, rail row
word or table that names equations (`equation_index_names`), and the rail table as legacy object
0x21; the unused entries stay one end block. An image whose words all select complete hooks
(mVolt+-made ones too) reads 1; a partial or foreign set is read-only, and the voltage fields of the
words that select one are too. The descriptor's `runtime_hooks` lists per slot the rail, role,
stored word, hook equation, variable and target equation, the untouched template variable runtime
tools read as the reference (`reference_variable`), and `dirty`, the unused entries an install
would take that hold leftover bytes.

With the hooks installed, the voltage fields follow each hook to its original equation: the REL
floor and ceilings, ALT/OV ceilings and VMIN edit the same bytes as without hooks, so a request with
the switch and those fields gives the same bytes as two edits in either order. Their `selector`
(REL, ALT and OV ceilings, REL floor, evaluated VMIN and the `*_selector_index` fields) carries
`runtime_hook` (`word` is the stored word, the hook), and `raw` names the original equation, as does
the `current` of `*_selector_index`. The follow-OV switch and the copy of the flat follow-OV value
would move the hooked selectors, so they are read-only while hooks are installed, and the GPC curve
offset takes the first unused VFE slot too: requesting the switch with any of them at another value
than its current one fails with `SEPARATE_EDIT_REQUIRED`. Removal stays read-only while an edit made
after the hooks (a GPC curve offset or the flat value's copy) holds the next unused entries, and an
edit that would free an unused entry before installed hooks (the GPC curve offset set to 0 when the
hooks were installed after it) fails with `SEPARATE_EDIT_REQUIRED`: remove the hooks first. An
import (`nvbios import`) that would set the switch and the GPC curve offset or the follow-OV switch
applies the other field and reports the switch as refused; import again to add it. Older editors
(0.1.41 and before) read the hook as the selected equation: open and edit copies with hooks only
with 0.1.42 or newer.

### Runtime VFE layout document

`nvbios vfe-layout PAYLOAD [--output FILE]` prints the document a runtime offset tool reads to trust
the hooks of one image (`nvidia_vbios.rom.vfe_layout.layout_document(image)` in the API):

```json
{"schema_version": "nvidia-runtime-vfe-layout/v1", "image_sha256": "<SHA-256 of the file>",
 "reference_variable": 4, "variable_bitmap_hex": "<32 bytes>", "equation_bitmap_hex": "<1024 bytes>",
 "slots": [{"rail": "NVVDD", "field": "REL", "wrapper": 1818, "next": 3, "variable": 74,
            "min_uv": -1250000, "max_uv": 1250000}]}
```

Give it the payload the loader loads: `image_sha256` is the SHA-256 of the file as given.
`reference_variable` is `runtime_hooks.reference_variable`, and the bitmaps mark the used VFE
variables (255) and equations (type byte not 0; bit i is byte i // 8, bit i % 8, least significant
first). There is one slot per hook, in the `runtime_hooks` order: `field` is its role, `wrapper` the
hook equation, `next` the equation it links, `variable` its variable and `min_uv`/`max_uv` its clamp.
Unlike the other commands, it prints the document itself, not the result envelope: the exact bytes
(two-space indented JSON with LF line ends, also on Windows, keys in this order, no `note`), and
`--json` changes nothing. With `--output` it is written through a temporary file in the same
directory and replaced in one step (mode 0644), and the usual envelope reports the path; an existing
FILE is replaced (regenerating a layout), where edit, import and normalize refuse one. Refused with
the usual error envelope (exit status 2): an image that is not GB20x (`UNSUPPORTED_ARCHITECTURE`),
one without a complete set of hooks (`NO_RUNTIME_HOOKS`), and one that breaks a rule of the document
(`VFE_LAYOUT_REFUSED`): unused variables or equations that are not one block at the end of their
table, no untouched template variable left, other than the exact hook bytes, two slots sharing a
hook or a variable, a hook that is another slot's linked equation, or an index past 0x1FFF.

### Fan zero RPM and the start temperature rule

`fan_zero_rpm` (GB20x, Ada and Ampere; units `flag`, opt-in) is 1 when every enabled fan policy
entry sets bits 1 and 2 of its flag byte, 0 when none sets bit 2 (on Ada and Ampere bit 1 may stay
set); a write changes only those two bits. Where the entries set bit 1 everywhere and bit 2 on some
only, `current` is `null` with `flag_state: "mixed"` and the field is read-only. On boards whose
stock image stores no fan-stop block (RTX PRO 6000 Max-Q, RTX 5000/6000 Ada, RTX A1000-A6000) the
binding writes a reviewed template with 1 and the stock bytes back with 0, and the descriptor
carries `fan_stop_template`: `donor` (the image the values come from), `state` (`stock`, or `copy`
once the template is written) and `entries` (`entry`, `low_c`, `high_c` of each block). On such a
copy, 0 writes the stock bytes back over the zero RPM pairs too, so a request with 0 and a zero RPM
temperature is refused with `SEPARATE_EDIT_REQUIRED`. An editable switch also carries
`channel_bit4_clear: true` where a written channel entry keeps bit 4 of its flag byte clear (with 1
it holds a flag form no shipped ROM runs zero RPM with) and `zero_rpm_flat_pairs` (`field`, the
lower field, and `temp_c`) for each enabled entry that stores the same lower and upper temperature.
Where a disabled fan channel keeps a copy of an active channel's policy entry (an HP OEM RTX 3060 12
GB), the switch, that channel's curve points and its zero RPM pair carry `fan_policy_copies`
(`entry`, the copy's policy entry, and `copy_of`, the channel it copies): their offsets include the
same bytes of the copy in every chain, so it stays equal to its source, and `fan_entries` lists it.
On the RTX 3050 6GB and 8GB the extra curve is policy entry 1, the entry of a second channel they
disable: `fan_extra_1_*` carry `fan_policy: 1`, `fan_entries` lists entry 1 after the channel entry,
and `fan_channels` is read-only.
The zero RPM temperature pairs (`fan_N_zero_rpm_*_temp_c`, `fan_extra_M_zero_rpm_*_temp_c`) share
the `fan-temperature` ordering group with the curve temperatures, and an upper's maximum is point 1
of its own curve; where the stored lower is at or above point 1, the upper's minimum is 0.0625 °C,
what an edit that also lowers the lower allows. An upper requested at or below its lower (alone or
with it) is refused with `OUT_OF_BOUNDS`, `details.field` the lower and `details.bounds` its range.
With zero RPM on, `edit` refuses a result that leaves an enabled entry's upper above point 1 of its
curve with `ZERO_RPM_ABOVE_CURVE`, unless GSP-RM ran that entry in the source with both bits set
and the same upper and point 1. Its message names the upper and point 1 of each entry, their values
and what to change; `details.field` is the field to change (the upper where editable and moved or
turned on, `fan_zero_rpm` where it brings a template's upper or a stored one no field edits,
`fan_channels` where a larger count enables a stored entry, else point 1), `details.bounds` its
range in this edit (`null` for the switch and the count), `details.joint_fields` the fields of the
entries named (the lower too where it is at or above point 1) and `details.fan_policies` their
policy entry indices. A refusal of
`fan_channels` adds `details.channel_count`: `separate-edits` (turn zero RPM off, raise the count,
then turn zero RPM on with that upper lowered, each in its own edit) or `none` (the count cannot be
raised on that image). See `extended-fields.md`.

### Fan control unit

`fan_closed_loop` (GB20x desktop and workstation images; units `flag`, experimental, opt-in) is bit 0
of the flag byte of every fan policy entry `fan_zero_rpm` covers (`fan_entries`): 1, the form of every
shipped ROM but the ASUS XOC and MSI Lightning ones, makes a fan percent an RPM target held on the
tachometer, 0 makes it set the PWM as a share of the level maximum (on the one card tested the fans
then followed the level points of the curves; the fan controller code is encrypted, so this is not
verified) (`value_semantics` `stored-fan-control-unit`, a layout binding over the flag bytes). All
entries change together and keep their other bits. It is read-only where the enabled entries disagree
about bit 0, where a stored channel entry that a larger `fan_channels` count would enable has another
bit 0 (the count stops below it), and where an active cooler row stores byte 0 other than 2 (the XOC
and Lightning images, read-only at 0). A request with `fan_zero_rpm` or `fan_channels` is refused with
`SEPARATE_EDIT_REQUIRED` and `details.fields`; an import takes `fan_zero_rpm` and refuses it, and a
second import brings it. Where bit 0 is clear the GB20x `fan_N_max_rpm` is experimental and the limit
and curve speed point reasons say so. Not on the notebook layout, Ada, Ampere or Turing. See
`extended-fields.md`.

### Advanced section and dependent fields

GB20x, Ada, Ampere and Turing images also list the fields of the Advanced section: the
PERF_CF utilization policy switch and its controllers (`perf_cf_*`) and the LPWR idle power
switches and idle times (`lpwr_*`), all experimental (see `extended-fields.md`). Their
descriptors carry `section: "advanced"`, which `nvbios fields` shows; the GUI lists them in
a collapsed section of their own, and `import_fields` never copies them. A switch is a 0/1
flag; an LPWR switch also carries `switch: "stock-off"` (1 is Stock, 0 is Off). An LPWR
switch with `lpwr_coverage: "enabled-entries"` (a product whose stock entries the editor
has not reviewed) covers the entries the image enables, so the copy an Off request makes
enables none of them and lists no such switch (nor its idle times): `edit` accepts that
result once the reparsed table enables no entry, and `affected_fields` lists the switch
with `after: 0`. An idle time requested in that edit at its stored value is accepted too:
its bytes are checked to stay as stored, and it is not listed. A field that only matters while a switch is on carries
`depends_on: {"field": <switch key>, "value": 1}`: `edit` changes it only while that switch
has that value, stored in the image or requested in the same edit, and otherwise refuses
with `DEPENDENT_FIELD_DISABLED` (`details.field` is the refused key, `details.depends_on`
the dependency). Requesting the stored value again is accepted and changes nothing, and
turning a switch off leaves its dependent values as stored. A dependent field keeps
`editable: true` while its switch is off; callers decide from `depends_on` and the switch's
value whether to offer it.

The two GB20x memory keys edit the same field. Supply one representation per
request; an overlapping request produces `CONFLICTING_FIELDS`. When an Ada, Ampere or Turing
clock table is not recognized, a read-only `memory_offset_max_mhz` with unknown current value remains, so callers
can explicitly present the missing unit/domain evidence.

`capabilities.inspect`, `capabilities.edit`, and `capabilities.normalize` contain
`status` and, where relevant, a reason. The schema separates architecture,
format, field capabilities and integrity. `integrity.valid=null` means the full
format is unknown; raw image sums do not establish full integrity. A corrupt
recognized image reports failed integrity and cannot be edited or normalized.

## Memory view (read-only)

`nvidia_vbios.rom.memory.memory_report(image, *, raw=False)` decodes the memory tables of a
Turing, Ampere, Ada or GB20x image (a `BiosImage` or a parsed ROM) and writes nothing;
`nvbios memory ROM [--raw]` prints it. It is separate from `inspect` and `fields`, whose
output does not change.

- `configurations`: the memory configuration table (BIT M+0x03, nouveau M0203). Per used
  entry: the hardware `strap`, the `column` of the per-configuration tables (the entry's
  group, which need not equal the strap), the `vendor` (`1` Samsung, `6` SK hynix, `0xf`
  Micron; always `vendor_code`), `type_code` and the `raw` entry bytes. Only type 9 is named
  (`type`: GDDR6); 0xa and 0xd carry `type_guess` GDDR6X and GDDR7. The board's strap pins
  select the entry; the ROM cannot tell which one a card uses (`strap_note`).
- `bands`: the memory clock table (BIT P+0x04): per band `min_mhz`, `max_mhz`, the
  `timing_index` of each used column (`null` when the band has no entry), the band's `raw`
  bytes, the `sub_entries` bytes of the used columns and the stock DRAM clocks it holds
  (`stock_points`; Blackwell, Ada and Ampere, when the ROM's clock points are read).
  `column_count` is the table's number of columns; used columns at or beyond it are listed
  in `outside_table`. A 0–0 MHz band is a placeholder that no clock selects.
- `timings`: the timing entries the bands above 0 MHz select (BIT P+0x08) with their
  `raw` bytes and `decoded` values in controller cycles (`unit`). `confidence` names how each was
  identified: `tRC`, `tRAS` and `tRP` (word 0) are inferred from byte patterns, `tRFC` is
  probable, `CL` (word 1 bits 5..0) and `tWR` (word 2 bits 22..16) are tentative. No time
  in ns is derived: the cycle length depends on the memory type.
- `tables`: offset, size and SHA-256 of each decoded table and, on GB20x, of the other
  memory objects BIT M points to, with the owning object.
- `board_profile`: on GB20x, object 0x89, undecoded per-board boot data, probably
  memory-interface training. It is recognized only when its two signatures are 0x8b0
  apart at a reviewed position, and reports a `tag` (two big-endian header words; that
  they are an ID and a revision is unconfirmed), a `fingerprint` (SHA-256 prefix of the
  group B header and record B1 column 0) and a `sha256` of every byte the view reports
  (the header, both records and, when recognized, the arrays and flags). `raw` adds every
  paired field of records B1 and B2 in both columns, their index lists, two u16[4] arrays
  and a flag pair. Only flashing the whole ROM applies this data; the override cannot.

A section that fails a check reads `{"status": "unrecognized", "reason": ...}`; when no
parser accepts the image, the whole report does. `compare(a, b)` (`nvbios memory ROM
--compare OTHER`; with `--raw` it also returns both reports) gives each section's
`status`: `identical`, `differs` with the count and keys of the differing entries or
tables, `unavailable` when either report lacks the section, or, for the board profile only,
`not-applicable` when either ROM is not Blackwell. `configurations`, `bands`
and `timings` compare the bytes of the entries in use (the configurations, the bands above
0 MHz with their used sub-entries, and the timing entries those bands select); `tables`
compares every byte of each table and names the tables that differ, so it can differ
while the other sections are identical. The board profile status follows its `sha256`;
with `raw=True` reports it also counts differing fields per column and says which other
parts differ. Its `meaning` is `unknown`. It never says which ROM is better.

## Import from another ROM

`import_fields(target, donor, sections, *, include_opt_in=False, dry_run=False)` copies the
editable values of the chosen sections from `donor` into `target`, two `BiosImage`s of the same
family and format. The sections are the GUI's (`IMPORT_SECTIONS`: `power`, `voltage`, `clocks`,
`current`, `fans`); the Advanced section (`advanced`, PERF_CF and LPWR tuning) is never
imported, and asking for it is refused with `INVALID_SECTIONS`. The maximum operating
temperature (Power) is never copied either. The factory GPC and memory offsets
(`factory_gpc_offset_mhz`, `factory_memory_offset_mhz`, Clock offsets) are copied like the other
clock offsets: they are editable on almost every ROM, so a donor that stores none gives 0 MHz and a
target that stores none takes the donor's value (the editor sets the entry's flag). Another family
or format is refused with `FAMILY_MISMATCH`; another device of the family (another PCI device ID)
is allowed with a `DIFFERENT_DEVICE` warning. `nvbios import ROM DONOR [OUTPUT] --sections
fans[,power,...] [--include-opt-in] [--dry-run]` prints the report with the `manifest` of the edit;
without `--dry-run` it saves OUTPUT and `OUTPUT.json` through the same path as `edit`, and with
nothing to import it refuses with `NOTHING_TO_IMPORT`.

A field is proposed when its donor value differs and it is editable in both ROMs, means the same
quantity in both and the value is inside the target's bounds, checked as `edit` checks them (an
ordering group's encoding bounds when its partners are proposed with it). The same quantity means
the same `units`, memory level (`memory_mhz`), power layout (`notebook_tgp`, which marks the board
power fields of a notebook TGP layout) and `equation_type`, and a voltage field on an
equation shared by the same fields (REL and ALT that follow OV share its equation, so their values
are not those of a ROM where each has its own). Aliases and placeholders the GUI hides are left
out, opt-in fields unless `include_opt_in`, and the fan channel count, which describes the board's
fans. The levels of a fan curve (`fan_N_min/max_pct` and the curve points' `*_pct`) are opt-in
fields that come with their curve all the same: each ROM pairs its speeds with levels set for its
own fans, so speeds without their levels would run the fans at other speeds than the curve says.
A dependent set comes whole from the donor: an ordering group (a minimum, rated value and
maximum), the fan curve (`fan_N_min/max_rpm/pct` and every curve point's temperature, speed and
level), the zero RPM pair of one fan policy entry and the 12 V input limit with
`input_current_policy7_limit_ma`. When a field of a set
differs but is left out (opt-in, read-only in either ROM, another quantity, out of bounds), the
rest of the set is held back. The proposal is one `edit` request, so the cross-field checks see
the final set. A unit the editor refuses is dropped whole and the rest tried again: every voltage
field (each bounds the others), a set or one field; nothing is applied in part. A VMIN the donor
sets per chip (`vmin_tree` stock) has no number to copy: a target whose VMIN is fixed gets
`*_vmin_fixed` 0, its own stock clamp, instead. A VMIN the donor fixes comes as its `*_vmin_mv`
value, and the target's switch is not listed. Both need the same `vmin_tree` `kind` in both ROMs:
a constant VMIN, or one a plain clamp fixes, and a tree root or per-chip equation are other
quantities (`different_meaning`), whatever the equation types. `fan_zero_rpm` is an opt-in field like the zero RPM
pairs: with `include_opt_in`, a donor's 1 turns zero RPM on in the target, with the target's own
template where it has one (an RTX A6000 from an RTX 3080 Ti Founders Edition). The start temperature
rule applies to the proposal like any edit: a donor curve whose point 1 is below the target's upper
with zero RPM on is refused (`refused`, `ZERO_RPM_ABOVE_CURVE`) unless the donor's pair, or its
`fan_zero_rpm` 0, comes with it (without `include_opt_in`, the refused fields list those left out
as their `partners`), a donor upper above the target's new point 1 is refused as out of bounds
while the rest applies, and on a template board a donor curve that starts below the template's
upper comes while `fan_zero_rpm` is refused. `runtime_power_limit_unlock` is an opt-in
field too, copied only between ROMs that both have it (a ROM without it, a desktop one for
example, gives `absent_in_donor` or `absent_in_target`).

It returns `(report, result)`. `result` is the verified `EditResult` of the applied values, or
`None` when none is applied. `report` holds `changes` (key → value, as `edit` takes them), the
`applied` and `skipped` fields (`field`, `section`, `label`, `units` and the `target` and `donor`
values), `unchanged` (the keys editable in the target whose value already equals the donor's,
except the `product_specific` field), `warnings` and a `note`. A skipped field's `reason` is
`absent_in_donor`, `absent_in_target`, `read_only_in_donor`, `read_only_in_target`,
`per_chip_in_donor` (a VMIN the donor sets per chip), `read_only` (in
both ROMs; listed only when it holds a set back), `opt_in`, `board_specific` (the fan channel
count), `product_specific` (`max_operating_temp_c`, set for each product),
`different_meaning`, `out_of_bounds` (with the `bounds`), `held_back` (with the `partners` that
held its set back) or `refused` (with the editor's `code` and `message`; a zero RPM start refusal
also with the opt-in fields left out that would lift it as `partners`). An opt-in field left out
is listed only when both ROMs hold it with different values.

Values are copied as stored numbers, not adapted to the board: fan speeds, power or current
limits and voltage limits from another board can exceed this board's hardware (fans rated for a
lower speed, a single 12V-2x6 connector), and a factory GPC or memory offset from another board may
not be stable on this one.

## Structural and preservation checks

PCI and NPDS image lengths bound every read and table. BIT header sums, token
uniqueness, token bounds and requested pointer widths are checked. Ada/Ampere/Turing
require contiguous legacy/EFI/NPDS chains (Ampere and Turing: or a legacy image marked last
followed directly by its NPDS images), an explicit last NPDS image (Turing: a type-0x70
NPDS image flagged last after the data images), consistent
PCI/chip identity (Ampere also accepts the shared GA10x NPDS ID 0x2200) and
identical duplicate image chains. The complete primary NVGI bank
can be selected using repeated chain positions and NVGI bank headers, independently
of total dump size or serial. Single-chain dumps retain all their bytes. The archival editor updates every duplicate chain symmetrically and
preserves bank padding and board records. Normalization preserves the primary NVGI envelope and padding when its bank
boundary is established. Wrapperless synthetic multi-chain containers select
the bounded primary PCI chain. These transformations do not replace the full
archive or prove the identity of a live GPU.

GB20x recognizes the reviewed directory version 3/header-size 16/60-byte SHA384
entry format and the examined metadata digest envelope at `metadata+0x209`.
The envelope location is an explicit format constraint. Every object SHA384,
directory SHA384 and bounded image sum is verified. Shared/partially overlapping
object data is permitted as observed in the corpus; editable fields must have
unambiguous ownership. Every hash owner intersecting a write is repaired.
The legacy image carries its own directory of the same format (digest at
`legacy+0x209`); `integrity.legacy_directory` reports its hashes without
changing `integrity.valid`. A write inside the legacy image (only the opt-in
`nvvdd_rel_alt_follow_ov` and `runtime_voltage_offsets`, and the selectors `nvvdd_rel_alt_follow_ov_mv` moves
to a copy)
requires that directory to verify, repairs every legacy
object it touches, its digest and the legacy image checksum, and must reparse
valid; those repairs carry `"directory": "legacy"` in the manifest.
On Ada, Ampere and Turing the rail table lies in the legacy image of every chain, without an
object directory: `nvvdd_rel_alt_follow_ov` writes its selectors in each chain and repairs
each legacy image checksum, which needs the reviewed checksum padding (on Ampere and Turing
the switch checks it itself and stays read-only without it; the other fields do not need it).
The examined portable Blackwell EFI GOP explicitly allows identity `0000:0000`;
NVIDIA/chip identities remain checked on legacy, metadata and NPDS images.
Unknown directory/envelope versions do not become editable merely because they
have a plausible marker.

On Turing, Ampere and Ada the writer repairs an image's additive checksum by
rewriting only the image's last byte, and only after a reviewed tail: 15 0xff
bytes or, on Ampere and Ada, the 8 bytes `10 08 00 00 00 00 00 00` and 0 to 14
0xff bytes. The check reads these bytes only. On the Ampere and Ada images
examined they are an empty table, the one BIT `i`+0x6a names, which closes the
power table's image. Some builds, such as the RTX 3060 Laptop 94.06.22, RTX 3050
6GB 94.07.91 and RTX 4070 Laptop 95.06.15, end that image the second way (0, 2
and 3 0xff bytes). The first Ampere/Ada data image may also end with x86
filler. An image that holds edited tables, sums to zero but has no such tail
keeps every field read-only, and a field that would write the tail or the
checksum byte is refused (`CONFLICTING_FIELDS`).

The writer repairs only declared fields, affected hashes and bounded checksum
padding. It reparses and verifies the output, checks structural identity and
BIT tokens, and rejects all undeclared byte changes. Unrequested factory/rated
defaults and power minima stay unchanged; only the canonical `power_default_w` and
`input_current_rated_ma` requests, and on GB20x desktop images the canonical `power_max_w` request (rows 2/7),
change a rated value (see `extended-fields.md`).
`power_min_w` permits only the reviewed TGP minimum bytes from 1 W through the
rated default; aliases and custom registries cannot bypass that protection. GB20x board power ceiling
changes update the maxima of policies 2/7/8 and the rated value of policies 2/7 (the boot default, policy 8 rated,
is not written) plus complete profiles matching the original base bounds; policy 9, lower profiles
and OCP remain unchanged. When no profile matches the base (ASUS XOC-style images), `power_max_w`,
`power_default_w`, `input_current_max_ma` and `input_current_rated_ma` bind to the profile
reached at the top level of the ROM's selection table and write only its entries; the base maximum and rated
values stay unchanged (see `extended-fields.md`). Ada power uses its header's TGP index rather than a
fixed board row. The power table header changes only at its TGP index, through the canonical
`runtime_power_limit_unlock` binding, and the runtime voltage-offset hooks (rail row words, VFE variables and
equations) only through the canonical `runtime_voltage_offsets` binding. Ada REL editing changes only the clamp maximum (the ceiling) and
minimum (the floor) and preserves its temperature equation coefficients and sensed-temperature input. The evaluated
VMIN equation and the NVVDD REL/ALT selectors change only through the canonical
`*_vmin_mv`, `*_vmin_fixed` and `nvvdd_rel_alt_follow_ov` bindings (the REL/ALT/OV
selectors also through the copy of `nvvdd_rel_alt_follow_ov_mv`), the constant and clamp maximum
of a constant Ada, Ampere or Turing REL/ALT equation only through the `*_rel_fixed_mv` and
`*_alt_fixed_mv` fields, a GB20x or Ada REL clamp minimum only through `*_rel_equation_min_mv`, and the
OV constant's clamp and value only through `nvvdd_rel_alt_follow_ov_mv`, at their declared
bytes; the rail table of every chain changes nowhere else.

## Architecture gate and sources

The gate uses an explicit PCI-ID inventory from NVIDIA's
[615.71.09 product table](https://github.com/NVIDIA/open-gpu-kernel-modules/blob/615.71.09/README.md),
and corroborates the ROM's BIOS version family (`92` GA100, `94` GA10x,
`95` Ada, `98` GB20x). The inventory records product names and excludes Hopper,
datacenter Blackwell, GB10 and unknown PCI IDs. GB20x Server/Embedded branding
alone does not exclude an otherwise recognized architecture. Numeric PCI neighborhoods and strings
inside an arbitrary filename never authorize a device. PCI architecture
recognition is distinct from supported table variants and hardware validation.

BIT pointer/token structure derives from NVIDIA's
[BIT specification](https://nvidia.github.io/open-gpu-doc/BIOS-Information-Table/BIOS-Information-Table.html).
V3x power prefix/unit flags, the V1x rail prefix, and VFE output layouts derive
from NVIDIA-authored
[nvgpu bios.h](https://github.com/OE4T/linux-nvgpu/blob/patches-rel-36/drivers/gpu/nvgpu/include/nvgpu/bios.h)
(the linked tree is a mirror). The Python Blackwell parser applies the reviewed
clock-domain, power/profile and rail shape checks. These are format/evidence
checks, not an assertion that arbitrary GPUs or drivers accept edited bytes.
No source ROM, executable or NVIDIA driver binary belongs in Git.

## Errors, manifests and extensions

Catch `VbiosError`; `.code` is stable and `.to_dict()` returns:

```json
{"schema_version": 1, "error": {"code": "FIELD_READ_ONLY", "message": "...", "details": {}}}
```

Codes include `INVALID_IMAGE`, `INVALID_CHANGES`, `INVALID_PATH`, `INVALID_VALUE`,
`UNKNOWN_FIELD`, `FIELD_READ_ONLY`, `OUT_OF_BOUNDS`, `UNREPRESENTABLE_VALUE`,
`CONFLICTING_FIELDS`, `SEPARATE_EDIT_REQUIRED`, `DEPENDENT_FIELD_DISABLED`, `ZERO_RPM_ABOVE_CURVE`,
`UNSUPPORTED_ARCHITECTURE`,
`ARCHITECTURE_MISMATCH`,
`UNSUPPORTED_FORMAT`, `INTEGRITY_FAILED`, `INVALID_FIELD_EVIDENCE`,
`REGISTRY_CONFLICT`, `UNSUPPORTED_CHECKSUM_LAYOUT`, `IDENTITY_CHANGED`,
`FACTORY_DEFAULT_CHANGED`, `PRESERVED_FIELD_CHANGED`, `POSTCONDITION_FAILED`, `UNDECLARED_CHANGE`,
`SOURCE_OVERWRITE`, `SOURCE_CHANGED`, `OUTPUT_EXISTS`, `IO_ERROR`, and for imports `INVALID_SECTIONS`,
`FAMILY_MISMATCH` and `NOTHING_TO_IMPORT`.

Version-1 manifests contain source/original/output SHA256, requested values,
before/after field descriptors, every explicit edit, byte diff ranges, integrity
repairs, changed object IDs and preservation claims. Hardware validation of a
new edit is always false; original-source hardware validation is unknown to the
library and must be supplied independently by callers with evidence.

`FieldRegistry` and immutable `Binding` provide an explicit extension point for
new independently reviewed fields. A resolver receives `(image, parser)`, returns
bindings with descriptor/evidence, exact encoding/scale and bounded offsets, and
must establish the format and units before marking a field editable. A built-in
binding may also carry `companion` raw bytes written with its value (the Ada VMIN
copy on the RTX 4090 95.02.3C images, the fan-stop template blocks of `fan_zero_rpm`, the
copy of a shared OV constant and its selectors for `nvvdd_rel_alt_follow_ov_mv`);
only the reviewed binding may write them, and a request through any other binding that
carries them fails with `INVALID_FIELD_EVIDENCE`. The fan table guard admits the
`fan_zero_rpm` blocks only for the value requested, only when it changes the field and
only with exactly those bytes in the result, so no extension binding writes them. Pass a
registry via `edit(..., field_registry=registry)` or register a resolver with the
default registry. The writer rechecks ownership, overlap, factory defaults and
post-edit field values. New resolvers do not bypass the architecture gate.

The `nvbios` CLI and the GUI call these functions directly; this package adds no
CLI entry point, installation behavior or GPU activation command.

## Validation

The tests build small synthetic PCI/NPDS and SHA384-directory images; no ROM file,
GPU or driver is needed:

```sh
PYTHONPATH=src python3 -m unittest discover -s tests
PYTHONPATH=src python3 -m unittest discover -s tests -p 'test_rom*.py'
PYTHONPATH=src python3 -m unittest discover -s tests -p 'test_editor*.py'
```

Development also checks real reference ROMs, which are not distributed; the suite
here is synthetic only. Eight archival images are recognized and
survive independently verified power/voltage edits in memory, three generated
1.10 V images match independently made reference edits byte for byte, and an RTX
3090 image validates the Ampere power variant offline (its voltage fields stay
read-only and its clock fields experimental). These tests neither activate a ROM
nor establish a driver's runtime acceptance of new edits.
