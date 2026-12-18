"""Immutable offline edits, dry-run manifests, and no-overwrite publication."""
from dataclasses import dataclass
from decimal import Decimal, InvalidOperation
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import struct
import tempfile
import time
from ..rom import BiosImage, VbiosError
from ..rom.blackwell import (BlackwellRom, FAN_POLICY_FLAG_OFFSET, LPWR_TABLES,
                             PERF_CF_CONTROLLERS as PERF_CF_TABLE, PERF_CF_POLICIES)
from ..rom.image import backend, inspect_image
from ..rom.tables import ADVANCED_TABLES, PROFILE_BYTES, TableRom, checksum_tail
from .registry import (registry, power, turing_battery_limits, input_current, output_ocp, slot_power, power_thresholds, fans, fan_zero_rpm,
                       fan_closed_loop, fan_zero_rpm_temperatures, fan_zero_rpm_power, connector_power,
                       connector_sum_power, evaluated_vmin, rail_follow_ov, fixed_voltage, dram_offset_points, gpc_curve_offset,
                       max_operating_temperature, factory_clocks, perf_cf_controllers, lpwr_features, rel_clamps,
                       runtime_voltage_offsets, rel_above_alt, LPWR_ENABLED_ENTRIES, RUNTIME_OFFSETS_SEMANTICS,
                       FAN_ZERO_RPM_POWER_SEMANTICS, FAN_ZERO_RPM_POWER_FLOOR, BATTERY_LIMIT_SEMANTICS,
                       DNOTIFIER_SEMANTICS,
                       VMIN_SEMANTICS, VMIN_FIXED_SEMANTICS, FOLLOW_OV_SEMANTICS, FOLLOW_OV_VOLTAGE_SEMANTICS,
                       FIXED_SEMANTICS, REL_FLOOR_SEMANTICS, DRAM_POINT_SEMANTICS, GPC_CURVE_SEMANTICS,
                       MAX_TEMP_SEMANTICS, FACTORY_SEMANTICS, ADVANCED_SEMANTICS, PERF_CF_CONTROLLERS, fxp_percent,
                       FAN_ZERO_RPM_BITS, FAN_ZERO_RPM_TEMP_CEILING, FAN_ZERO_RPM_TEMP_FLOOR, fan_stop_accepted,
                       fan_stop_parameters, RUNTIME_LIMIT_SEMANTICS)

# The value semantics of the two zero RPM temperatures of a fan policy entry: the lower, then the upper.
ZERO_RPM_PAIR_SEMANTICS = ('stored-fan-zero-rpm-lower-temperature', 'stored-fan-zero-rpm-upper-temperature')
# Reviewed resolvers whose bindings are canonical for range and joint checks.
REVIEWED_RESOLVERS = (power, turing_battery_limits, input_current, output_ocp, slot_power, power_thresholds, fans, fan_zero_rpm,
                      fan_closed_loop, fan_zero_rpm_temperatures, fan_zero_rpm_power, connector_power,
                      connector_sum_power,
                      evaluated_vmin, rail_follow_ov, fixed_voltage, dram_offset_points, gpc_curve_offset,
                      max_operating_temperature, factory_clocks, perf_cf_controllers, lpwr_features, rel_clamps,
                      runtime_voltage_offsets)
# Fields that change otherwise preserved rail bytes, each only through its reviewed binding:
# the evaluated VMIN equation and the switch that restores a VMIN tree root's stock clamp, the
# XOC-style NVVDD REL/ALT selectors and the flat value they then share with OV, the fixed Ada/Ampere/Turing
# REL/ALT values and the GB20x and Ada REL floors.
RAIL_EXCEPTIONS = (VMIN_SEMANTICS, VMIN_FIXED_SEMANTICS, FOLLOW_OV_SEMANTICS, FOLLOW_OV_VOLTAGE_SEMANTICS,
                   FIXED_SEMANTICS, REL_FLOOR_SEMANTICS)
# Layout fields whose bytes no other check rereads through the canonical parser, the runtime power
# limit switch (the TGP index of the power table header) and the runtime voltage-offset hooks: only the
# reviewed complete binding (offsets, encoding, scale and layout) may write them.
COMPLETE_BINDING_SEMANTICS = (RAIL_EXCEPTIONS + (DRAM_POINT_SEMANTICS, GPC_CURVE_SEMANTICS, MAX_TEMP_SEMANTICS,
                                                 RUNTIME_LIMIT_SEMANTICS, RUNTIME_OFFSETS_SEMANTICS,
                                                 BATTERY_LIMIT_SEMANTICS, DNOTIFIER_SEMANTICS) +
                              FACTORY_SEMANTICS + ADVANCED_SEMANTICS)
# Fields that take the first unused VFE slot or move the NVVDD REL/ALT/OV selectors: each changes in another
# edit than the runtime voltage-offset hooks, which take the first unused VFE entries and hold those selectors.
HOOK_SEPARATE_FIELDS = ('gpc_curve_offset_mhz', 'nvvdd_rel_alt_follow_ov', 'nvvdd_rel_alt_follow_ov_mv')
# GB20x Advanced section: the objects of its tables (BIT P offset -> object), which change only at
# the bytes the canonical Advanced bindings declare.
ADVANCED_OBJECTS = {0xA8: PERF_CF_TABLE[-1], 0xAC: PERF_CF_POLICIES[-1],
                    **{pointer: owner for pointer, owner, *_ in LPWR_TABLES.values()}}
# The only requests that may change otherwise preserved power-row values:
# canonical key -> preserved row attribute it may change. 'linked_limit' is
# the opaque policy7 copy of the 12 V input limit and 'base_tgp' the notebook
# base TGP (row 2 +73), each limited to its own bytes.
PRESERVATION_EXCEPTIONS = {'power_min_w': 'minimum_raw', 'power_default_w': 'default_raw',
                           'notebook_base_tgp_w': 'base_tgp', 'power_battery_w': 'battery_limit',
                           'input_current_rated_ma': 'default_raw',
                           'nvvdd_output_ocp_rated_ma': 'default_raw', 'msvdd_output_ocp_rated_ma': 'default_raw',
                           'slot_power_rated_w': 'default_raw',
                           'slot_current_threshold_rated_ma': 'default_raw',
                           'nvvdd_power_threshold_rated_w': 'default_raw',
                           'input_current_policy7_limit_ma': 'linked_limit',
                           # Ampere/Turing external connector policies, numbered in power-row order, and
                           # their sum (Ampere).
                           **{f'connector_{n}_power_rated_w': 'default_raw' for n in range(1, 5)},
                           'connector_sum_power_rated_w': 'default_raw',
                           **{f'connector_{n}_current_threshold_rated_ma': 'default_raw' for n in range(1, 5)}}
# Fields bound to a top-level override profile -> its (policy, field) entries.
# The tail of the first Ada/Ampere data image (the clock programming table's image) on most
# corpus images: x86 filler (cs: mov eax, eax) and then the checksum byte; others end with a
# tail checksum_tail accepts.
X86_FILLER_TAIL = bytes.fromhex('2e8bc0') * 6 + b'\x8b'
TOP_PROFILE_ENTRIES = {'power_max_w': {(2, 'maximum'), (7, 'maximum'), (8, 'maximum'), (2, 'default'), (7, 'default')},
                       'power_default_w': {(8, 'default')},
                       'input_current_max_ma': {(9, 'maximum')}, 'input_current_rated_ma': {(9, 'default')}}


@dataclass(frozen=True)
class EditResult:
    image: BiosImage
    manifest: dict

    @property
    def blob(self):
        return self.image.blob

    def to_dict(self):
        return dict(self.manifest)


def _amount(value, key):
    if isinstance(value, bool) or not isinstance(value, (int, float, str, Decimal)):
        raise VbiosError('INVALID_VALUE', f'{key} requires a finite number')
    try:
        amount = Decimal(str(value))
    except InvalidOperation as exc:
        raise VbiosError('INVALID_VALUE', f'{key} requires a finite number') from exc
    if not amount.is_finite():
        raise VbiosError('INVALID_VALUE', f'{key} requires a finite number')
    return amount


def _within(amount, lo, hi):
    return not ((lo is not None and amount < Decimal(str(lo))) or (hi is not None and amount > Decimal(str(hi))))


def _number(value, binding, *, joint=False):
    """Encode one value; joint requests defer partner-dependent bounds to the result."""
    key, desc = binding.descriptor['key'], binding.descriptor
    amount = _amount(value, key)
    bounds = desc['bounds']
    lo, hi = ((bounds['encoding_minimum'], bounds['encoding_maximum']) if joint else
              (bounds['minimum'], bounds['maximum']))
    if not _within(amount, lo, hi):
        raise VbiosError('OUT_OF_BOUNDS', f'{key} exceeds supported bounds', details={'field': key, 'bounds': desc['bounds']})
    stored = amount * binding.scale
    if stored != stored.to_integral_value():
        raise VbiosError('UNREPRESENTABLE_VALUE', f'{key} is not exact in stored units')
    value = int(stored)
    try:
        encoded = struct.pack(binding.encoding, value)
        decoded = struct.unpack(binding.encoding, encoded)[0]
    except (OverflowError, struct.error) as exc:
        raise VbiosError('UNREPRESENTABLE_VALUE', f'{key} does not fit its encoding') from exc
    if not math.isfinite(decoded) or decoded != value:
        raise VbiosError('UNREPRESENTABLE_VALUE', f'{key} is not exact in its encoding')
    return encoded, decoded


def _reviewed(image, parser):
    result = {}
    for resolver in REVIEWED_RESOLVERS:
        try:
            result.update((b.descriptor['key'], b) for b in resolver(image, parser))
        except VbiosError:
            continue
    return result


def _lpwr_off_without_switch(binding, value, key, rebuilt):
    """True for the canonical binding of an LPWR switch over the entries the image enables (lpwr_coverage
    LPWR_ENABLED_ENTRIES) requested Off, when the reparsed table enables none of its entries: such a copy has no
    switch to read back, since Stock could not tell which entries to enable."""
    if (binding is None or binding.descriptor.get('lpwr_coverage') != LPWR_ENABLED_ENTRIES or
            _amount(value, key) != 0):
        return False
    from ..rom.errors import FormatError
    try:
        table = rebuilt.lpwr_table(binding.descriptor['lpwr_table'])
    except FormatError:
        return False
    return table is not None and not any(e['value'] & 1 for e in table['entries'])


def _rated_ceiling_offsets(parser, canonical):
    """The offsets of the rated values of the fixed board policies 2/7 (rated_policy_indices) that a canonical GB20x
    board power ceiling request writes: base rows at +17 and the profile default entries among its offsets."""
    binding = canonical.get('power_max_w')
    indices = binding.descriptor.get('rated_policy_indices') if binding is not None else None
    if not indices or not isinstance(parser, BlackwellRom):
        return set()
    rated = {row['offset'] + 17 for i, row in enumerate(parser.power_rows()) if i in indices}
    rated.update(e['value_offset'] for p in parser.power_profiles() for e in p['entries']
                 if e['policy'] in indices and e['field'] == 'default')
    return rated & set(binding.offsets)


def _same(left, right):
    return ((left.offsets, left.encoding, left.scale, left.layout, left.companion, left.followers, left.capped) ==
            (right.offsets, right.encoding, right.scale, right.layout, right.companion, right.followers,
             right.capped))


def _companion_bytes(bindings, semantics):
    """Every byte the companion sets of these bindings with this value semantics may write."""
    return {at for binding in bindings if binding.descriptor['value_semantics'] == semantics
            for _, writes in binding.companion for start, data in writes for at in range(start, start + len(data))}


def _celsius(raw):
    """A temperature stored in 1/32 C as exact text: 1661 -> '51.90625'."""
    return str(Decimal(raw) / 32)


def _zero_rpm_start(image, output, fans, reviewed, changes, ran):
    """The start temperature rule, on the edited result of a GB20x, Ada or Ampere image (fans: its fan tables;
    ran: the fan policy entries GSP-RM ran in the source, its active channels and extra curves).

    With zero RPM on (bits 1 and 2 of the flag byte both set), the upper (start) zero RPM temperature
    of an enabled fan policy entry (bytes 32..33) stays at most point 1 of the same entry's fan curve
    (bytes 18..19, both in 1/32 C), so idle fans never stay stopped past the temperature where their
    curve starts them. Any write can break it: the upper, point 1, fan_zero_rpm turning the bits on,
    the template block it writes, or a larger channel count that enables a stored channel entry with
    its stored bytes. Only an entry GSP-RM ran in the source with both bits set there and the same
    upper and point 1 is exempt, so stock images that ship the upper above point 1 keep working. The
    refusal names the field to change, with the range it may take in this edit: the upper where it
    is editable and the request moves it or turns zero RPM on (with the lower where that is at or
    above point 1), else point 1; fan_zero_rpm where it turns on an upper no field holds (a template's
    or a stored pair no field edits, as on the RTX 3050 6GB, where a refusal of point 1 also names
    turning the switch off); fan_channels where the count enables the entry, with what works.
    """
    word = lambda blob, at: struct.unpack_from('<H', blob, at)[0]
    sides = dict(zip(ZERO_RPM_PAIR_SEMANTICS, ('lower', 'upper')))
    keys = {}
    for key, binding in reviewed.items():
        desc = binding.descriptor
        if not desc['editable'] or 'fan_policy' not in desc:
            continue
        if desc['value_semantics'] in sides:
            keys.setdefault(desc['fan_policy'], {})[sides[desc['value_semantics']]] = key
        elif desc['value_semantics'] == 'stored-fan-curve-temperature' and key.endswith('_curve_1_temp_c'):
            keys.setdefault(desc['fan_policy'], {})['first'] = key
    switch = reviewed.get('fan_zero_rpm')
    found = []
    for entry in [r for r in fans['rows'] if r['active']] + fans['extra_curves']:
        at = entry['policy_offset']
        flags = output.blob[at + FAN_POLICY_FLAG_OFFSET], image.blob[at + FAN_POLICY_FLAG_OFFSET]
        on, was_on = (f & FAN_ZERO_RPM_BITS == FAN_ZERO_RPM_BITS for f in flags)
        low, upper, first = word(output.blob, at + 30), word(output.blob, at + 32), word(output.blob, at + 18)
        if not on or upper <= first:
            continue
        if entry['index'] not in ran and 'fan_channels' in changes:
            # A larger channel count enables a stored channel entry with its stored bytes and zero RPM on: the count
            # goes. A copy with zero RPM off enables it with the bits clear, and zero RPM then goes back on with its
            # upper lowered, where the switch is editable and the entry stores a pair the editor shows.
            prefix, count = f"fan_{entry['index'] + 1}", changes['fan_channels']
            stuck = low >= first
            if switch is not None and switch.descriptor['editable'] and (
                    upper <= FAN_ZERO_RPM_TEMP_CEILING and fan_stop_parameters(output.blob, at) and
                    fan_stop_accepted(output.blob, at)):
                remedy = 'separate-edits'
                fix = (f'turn fan_zero_rpm off first, raise fan_channels on that copy, then turn fan_zero_rpm on with '
                       f'{prefix}_zero_rpm_high_temp_c at {_celsius(first)} C or less' +
                       (f' and {prefix}_zero_rpm_low_temp_c below it' if stuck else '') + ', each in its own edit')
            else:
                remedy = 'none'
                fix = ('the stored entry would start above its curve, and ' +
                       ('fan_zero_rpm is read-only on this image' if switch is None or not switch.descriptor['editable']
                        else 'the editor shows no zero RPM pair for it') +
                       ', so fan_channels cannot be raised on this image')
            found.append(dict(field='fan_channels', bounds=None, policy=entry['index'], keys=['fan_channels'],
                              channel_count=remedy,
                              message=f"{prefix}: fan_channels {count} enables the stored fan policy entry "
                                      f"{entry['index']} with zero RPM on and its zero RPM upper (start) temperature "
                                      f'({_celsius(upper)} C) above point 1 of its fan curve ({_celsius(first)} C); '
                                      f'{fix}'))
            continue
        stored = (word(image.blob, at + 32), word(image.blob, at + 18)) == (upper, first)
        if was_on and entry['index'] in ran and stored:
            continue  # shipped that way and left as it is
        upper_key, first_key, lower_key = (keys.get(entry['index'], {}).get(k) for k in ('upper', 'first', 'lower'))
        # No upper field but a new block: the template fan_zero_rpm writes on a board that stores none.
        written = upper_key is None and output.blob[at + 30:at + 47] != image.blob[at + 30:at + 47]
        # A lower at or above point 1: an upper at most point 1 needs the lower below it in the same edit.
        stuck = low >= first and lower_key is not None
        lowered = f'set {upper_key} to {_celsius(first)} C or less' + (f' and {lower_key} below it' if stuck else '')
        if upper_key and (upper != word(image.blob, at + 32) or not was_on or not first_key):
            key = upper_key
            bounds = {'minimum': (FAN_ZERO_RPM_TEMP_FLOOR + 1 if stuck else low + 1) / 32,
                      'maximum': min(first, FAN_ZERO_RPM_TEMP_CEILING) / 32}
            fix = f'{lowered} in the same edit'
        elif first_key and (upper_key or was_on or 'fan_zero_rpm' not in changes):
            # Point 1 stays below point 2: where the upper is not, point 2 moves up with it.
            second = word(output.blob, at + 22)
            key, bounds = first_key, {'minimum': upper / 32,
                                      'maximum': (min(second - 1, FAN_ZERO_RPM_TEMP_CEILING) if upper < second else
                                                  FAN_ZERO_RPM_TEMP_CEILING) / 32}
            # No editable upper (the RTX 3050 6GB stores its pair with byte 46 = 0xff): the switch is the other way.
            off = (upper_key is None and 'fan_zero_rpm' not in changes and switch is not None and
                   switch.descriptor['editable'])
            fix = (f'keep {first_key} at {_celsius(upper)} C or more' +
                   ('' if upper < second else f" with {first_key.replace('_curve_1_', '_curve_2_')} above it") +
                   (f', or {lowered} in the same edit' if upper_key else
                    ', or turn fan_zero_rpm off in the same edit' if off else ''))
        else:
            # fan_zero_rpm turns zero RPM on with an upper no field holds: the template's, which gets one on the saved
            # copy, or a stored pair no field edits (a copy of the RTX 3050 6GB saved at 0). The switch is what goes,
            # unless point 1 stays at or above that upper in the same edit.
            key, bounds = ('fan_zero_rpm' if 'fan_zero_rpm' in changes else None), None
            fix = (f'keep {first_key} at {_celsius(upper)} C or more in this edit ' +
                   ('(both can move lower together on the saved copy)' if written else
                    '(the zero RPM pair of this entry is not editable on this image, so its upper stays as stored)') +
                   ', or leave fan_zero_rpm off' if first_key else 'neither temperature of this entry is editable here')
        name = ((upper_key or first_key or '').split('_zero_rpm_')[0].split('_curve_')[0] or
                f"fan policy entry {entry['index']}")
        what = (f'{upper_key}, {_celsius(upper)} C' if upper_key else
                f'{_celsius(upper)} C, written by fan_zero_rpm' if written else f'{_celsius(upper)} C')
        point = f'{first_key}, {_celsius(first)} C' if first_key else f'{_celsius(first)} C'
        found.append(dict(field=key, bounds=bounds, policy=entry['index'],
                          keys=[k for k in (upper_key, first_key, lower_key if stuck else None) if k],
                          message=f'{name}: with zero RPM on, the zero RPM upper (start) temperature ({what}) may be '
                                  f'at most point 1 of the same fan curve ({point}); {fix}'))
    if found:
        counts = {f['channel_count'] for f in found if 'channel_count' in f}
        raise VbiosError('ZERO_RPM_ABOVE_CURVE', '; '.join(f['message'] for f in found),
                         details={'field': found[0]['field'], 'bounds': found[0]['bounds'],
                                  'fan_policies': [f['policy'] for f in found],
                                  'joint_fields': sorted({k for f in found for k in f['keys']}),
                                  **({'channel_count': 'none' if 'none' in counts else 'separate-edits'}
                                     if counts else {})})


def _keep_notebook_base(parser, rebuilt, output, changes):
    """A requested Blackwell notebook base TGP (row 2 +73) ends between the rated value and the ceiling of row 2.

    The base TGP bounds no other field, so only a request that includes it is checked. Alone its bounds are the
    stored rated value and ceiling; requested with them (ordering group board-power), a result outside that order
    is refused here, naming the base TGP with its range in the result. An edit without it may leave the base TGP
    outside that order: the field is then no longer recognized on the result.
    """
    if 'notebook_base_tgp_w' not in changes or not isinstance(parser, BlackwellRom):
        return
    from ..rom.errors import FormatError
    try:
        source = parser.notebook_base_tgp()
        if source is None or rebuilt.notebook_base_tgp():
            return
        row = rebuilt.power_rows()[2]
    except FormatError:
        return  # a broken power table is refused by the power row checks
    value = struct.unpack_from('<I', output.blob, source['offset'])[0]
    if (not 0 <= row['minimum_raw'] <= row['default_raw'] <= row['maximum_raw'] or
            row['default_raw'] <= value <= row['maximum_raw']):
        return  # a broken order of the row itself, or other changed row bytes, is refused by the checks that follow
    raise VbiosError('OUT_OF_BOUNDS', 'notebook_base_tgp_w violates the minimum/default/maximum ordering of the joint '
                     'result: the notebook base TGP stays between the boot default and the ceiling',
                     details={'field': 'notebook_base_tgp_w',
                              'bounds': {'minimum': row['default_raw'] / 1000, 'maximum': row['maximum_raw'] / 1000},
                              'joint_fields': sorted(changes)})


def _keep_rel_below_alt(parser, rebuilt, changes, available):
    """Refuse a voltage edit whose result puts REL above ALT on a rail where both can be evaluated (rel_above_alt).
    A rail the source already has REL above ALT on is left alone while the edit changes neither equation nor any
    of its REL/ALT fields (an image saved before this check stays editable elsewhere).
    The requested REL field of that rail names the refusal (the floor first where only a lower REL helps; else its
    ALT field, else the first requested voltage field), with the rail's editable ALT field as its partner. No bounds
    are reported: the limit depends on both equations."""
    before = {item['rail']: (item['rel'], item['alt']) for item in rel_above_alt(parser)}
    for item in rel_above_alt(rebuilt):
        prefix = item['rail'].lower() + '_'
        own = sorted((k for k in changes if k.startswith((prefix + 'rel_', prefix + 'alt_'))),
                     key=lambda k: (not k.startswith(prefix + 'rel_'), item['alt_floor'] != k.endswith('_min_mv'), k))
        if not own and before.get(item['rail']) == (item['rel'], item['alt']):
            continue
        partners = [k for k in (prefix + 'alt_equation_max_mv', prefix + 'alt_fixed_mv')
                    if k in available and available[k].descriptor['editable']]
        key = (own or sorted(k for k in changes if available[k].descriptor['units'] == 'mV'))[0]
        where = '' if item['variable'] is None else f" at input {item['x']:.1f} (VFE variable {item['variable']})"
        if item['alt_floor']:
            fix = 'ALT is at its clamp minimum there, which no field raises: lower REL (its floor)'
            if prefix == 'nvvdd_' and 'nvvdd_rel_alt_follow_ov' in available:
                fix += ' or set REL = ALT = OV with nvvdd_rel_alt_follow_ov'
        else:
            fix = 'raise ' + (' or '.join(partners) if partners else 'ALT') + ' in the same edit, or lower REL'
        raise VbiosError('OUT_OF_BOUNDS', f"{key} would put {item['rail']} REL above ALT: {item['rel_uv'] / 1000:g} mV "
                         f"against {item['alt_uv'] / 1000:g} mV{where}; REL must stay at or below ALT at every input "
                         'value: ' + fix, details={'field': key, 'bounds': None,
                                                   'joint_fields': sorted(set(own) | set(partners) | {key})})


def _profile_pairs(profile):
    values = {(e['policy'], e['field']): e['value_raw'] for e in profile['entries']}
    return {policy: (values[(policy, 'default')], values[(policy, 'maximum')])
            for policy, name in values if name == 'default' and (policy, 'maximum') in values}


def _ranges(before, after, block=4096):
    ranges, size = [], min(len(before), len(after))
    for base in range(0, size, block):
        # Compare whole blocks first: an edit changes a few bytes of a 1-2 MiB image.
        if before[base:base + block] == after[base:base + block]:
            continue
        for at in range(base, min(base + block, size)):
            if before[at] == after[at]:
                continue
            if ranges and ranges[-1][1] == at:
                ranges[-1][1] += 1
            else:
                ranges.append([at, at + 1])
    return [dict(start=a, end_exclusive=b, before=before[a:b].hex(), after=after[a:b].hex())
            for a, b in ranges]


def edit(image, changes, *, dry_run=False, field_registry=None):
    if not isinstance(image, BiosImage):
        raise VbiosError('INVALID_IMAGE', 'edit requires an immutable BiosImage')
    if not isinstance(changes, dict):
        raise VbiosError('INVALID_CHANGES', 'changes must be an object mapping field keys to values')
    parser = backend(image)
    if not parser.integrity()['valid']:
        raise VbiosError('INTEGRITY_FAILED', 'source integrity failed; refusing edits')
    selected_registry = registry if field_registry is None else field_registry
    if not hasattr(selected_registry, 'bindings'):
        raise VbiosError('INVALID_FIELD_EVIDENCE', 'field_registry must provide bindings')
    bindings, diagnostics = selected_registry.bindings(image, parser)
    available = {b.descriptor['key']: b for b in bindings}
    # Reviewed bindings supply the bounds of their keys; a custom resolver or
    # alias cannot relax them. Only a canonical request with identical encoding
    # and complete offsets enables a narrowly scoped preservation exception.
    reviewed = _reviewed(image, parser)
    canonical = {key: reviewed[key] for key in changes
                 if key in available and key in reviewed and _same(available[key], reviewed[key])}
    # Moving the REL/ALT selectors changes which equation the voltage fields bind; the flat follow-OV value is
    # read-only until the copy stores them moved, so with the switch editable this comes before the read-only check
    # (a read-only switch fails there).
    voltages = sorted(k for k in changes if k in available and available[k].descriptor.get('units') == 'mV')
    if ('nvvdd_rel_alt_follow_ov' in changes and 'nvvdd_rel_alt_follow_ov' in available and voltages and
            reviewed.get('nvvdd_rel_alt_follow_ov', available['nvvdd_rel_alt_follow_ov']).descriptor['editable']):
        raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change nvvdd_rel_alt_follow_ov and the voltage fields in separate '
                         'edits', details={'fields': ['nvvdd_rel_alt_follow_ov'] + voltages})
    # No extension binding with a reviewed key, whatever its offsets or
    # encoding, can unlock a field the reviewed resolver marks read-only.
    for key in changes:
        if key in available and key in reviewed and not reviewed[key].descriptor['editable']:
            raise VbiosError('FIELD_READ_ONLY', f'{key} is read-only', details={'field': reviewed[key].descriptor})
    # A field that depends on a switch (depends_on, the Advanced section) changes only while the
    # switch has the required value, stored or requested in the same edit; its stored value may
    # always be requested again.
    for key in changes:
        dependency = reviewed[key].descriptor.get('depends_on') if key in available and key in reviewed else None
        if not dependency or _amount(changes[key], key) == Decimal(str(reviewed[key].descriptor['current'])):
            continue
        switch = dependency['field']
        stored = reviewed[switch].descriptor['current'] if switch in reviewed else None
        value = changes.get(switch, stored)
        if value is None or _amount(value, switch) != Decimal(str(dependency['value'])):
            raise VbiosError('DEPENDENT_FIELD_DISABLED', f"{key} changes only while {switch} is "
                             f"{dependency['value']}; set {switch} to {dependency['value']} in the same edit",
                             details={'field': key, 'bounds': None, 'depends_on': dict(dependency)})
    # A channel count adds or removes per-channel fan fields, changes the limits every extra
    # curve has to fit and the policy entries the flag switches (fan_entries: fan_zero_rpm,
    # fan_closed_loop) cover: change it and the fan limits, curves, flags and temperatures in
    # separate edits.
    per_channel = sorted(k for k in changes if k in reviewed and
                         {'fan_channel', 'fan_policy', 'fan_entries'} & set(reviewed[k].descriptor))
    if 'fan_channels' in changes and per_channel:
        raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change fan_channels and the fan limits, curves, zero-RPM flag or '
                         'control unit in separate edits', details={'fields': ['fan_channels'] + per_channel})
    # The zero RPM switch and the control unit switch each write the whole flag byte (0x32) of the same
    # policy entries, computed from the source: one per edit.
    if 'fan_zero_rpm' in changes and 'fan_closed_loop' in changes and 'fan_closed_loop' in reviewed:
        raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change fan_zero_rpm and fan_closed_loop in separate edits: both '
                         'write the fan policy flag bytes (0x32)',
                         details={'fields': ['fan_closed_loop', 'fan_zero_rpm']})
    # The runtime voltage-offset hooks take the first unused VFE entries and hold the REL/ALT/OV selectors, which
    # the GPC curve offset, the follow-OV switch and the flat follow-OV value's copy use too. Those fields requested
    # at their current value with the switch change nothing and are left out (their bytes overlap the switch's).
    def moves(key):
        current = reviewed[key].descriptor['current'] if key in reviewed else None
        return current is None or _amount(changes[key], key) != Decimal(str(current))
    hooks = reviewed.get('runtime_voltage_offsets')
    if ('runtime_voltage_offsets' in changes and hooks is not None and hooks.descriptor['editable'] and
            moves('runtime_voltage_offsets')):
        idle = {k for k in HOOK_SEPARATE_FIELDS if k in changes and k in canonical and not moves(k)}
        changes = {k: v for k, v in changes.items() if k not in idle}
        canonical = {k: v for k, v in canonical.items() if k not in idle}
        others = sorted(k for k in HOOK_SEPARATE_FIELDS if k in changes)
        if others:
            raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change runtime_voltage_offsets and ' + ', '.join(others) +
                             ' in separate edits: the hooks take the first unused VFE entries and hold the REL, ALT '
                             'and OV selectors', details={'fields': ['runtime_voltage_offsets'] + others})
    # A VMIN tree root's value and its fixed switch write the same clamp bytes.
    pairs = sorted(key for key in changes if key in reviewed and
                   reviewed[key].descriptor['value_semantics'] == VMIN_FIXED_SEMANTICS and
                   key[:-len('fixed')] + 'mv' in changes)
    if pairs:
        raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change ' + ', '.join(pairs) + ' and the VMIN value in separate '
                         'edits: both write the clamp of the VMIN equation',
                         details={'fields': [k for key in pairs for k in (key[:-len('fixed')] + 'mv', key)]})
    # A VMIN that copies its equation into the first unused VFE slot (Ada, a constant shares it), the flat
    # follow-OV value that copies a shared OV constant there (GB20x) and the GPC curve offset, which takes that
    # slot too.
    cloned = sorted(k for k in changes if k in reviewed and reviewed[k].companion and
                    reviewed[k].descriptor['value_semantics'] in (VMIN_SEMANTICS, FOLLOW_OV_VOLTAGE_SEMANTICS))
    if cloned and 'gpc_curve_offset_mhz' in changes:
        raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change ' + ', '.join(cloned) + ' and gpc_curve_offset_mhz in '
                         'separate edits: on this ROM both use the first unused VFE slot',
                         details={'fields': cloned + ['gpc_curve_offset_mhz']})
    # On a copy that holds a reviewed fan-stop template, fan_zero_rpm 0 writes the stock zeros and 0xff back over
    # the fan-stop blocks, zero RPM temperatures included: those change in another edit.
    switch = reviewed.get('fan_zero_rpm')
    if 'fan_zero_rpm' in changes and switch is not None and switch.companion:
        blocks = {at for start, data in dict(switch.companion).get(_amount(changes['fan_zero_rpm'], 'fan_zero_rpm'), ())
                  for at in range(start, start + len(data))}
        temperatures = sorted(k for k in changes if k in reviewed and
                              reviewed[k].descriptor['value_semantics'] in ZERO_RPM_PAIR_SEMANTICS and
                              blocks & {at for start in reviewed[k].offsets for at in range(start, start + 2)})
        if temperatures:
            raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change fan_zero_rpm and ' + ', '.join(temperatures) +
                             ' in separate edits: on this copy fan_zero_rpm 0 writes the stock zeros and 0xff back '
                             'over the fan-stop blocks, zero RPM temperatures included',
                             details={'fields': ['fan_zero_rpm'] + temperatures})
    for key in changes:
        if (key in available and key in reviewed and
                reviewed[key].descriptor['value_semantics'] in COMPLETE_BINDING_SEMANTICS and key not in canonical):
            raise VbiosError('INVALID_FIELD_EVIDENCE', f'{key} must use the reviewed complete binding')
    exceptions = {}
    for key, attribute in PRESERVATION_EXCEPTIONS.items():
        if key in changes and key in available:
            if key not in canonical:
                raise VbiosError('INVALID_FIELD_EVIDENCE', f'{key} must use the reviewed complete binding')
            exceptions.setdefault(attribute, set()).update(canonical[key].descriptor['policy_indices'])
    # The canonical GB20x desktop ceiling also writes the rated value of the fixed board policies 2/7; an alias or
    # another binding of the ceiling may not.
    rated_ceiling = _rated_ceiling_offsets(parser, canonical)
    if rated_ceiling:
        exceptions.setdefault('default_raw', set()).update(canonical['power_max_w'].descriptor['rated_policy_indices'])
    # Partners requested together (for example default and maximum) are
    # checked against the reviewed bounds of the joint result after building.
    groups = {}
    for key, binding in canonical.items():
        if binding.descriptor.get('ordering_group'):
            groups.setdefault(binding.descriptor['ordering_group'], set()).add(key)
    joint = {key for keys in groups.values() if len(keys) > 1 for key in keys}
    target, writes, edits, allowed = bytearray(image.blob), [], [], set()

    def owned(at, size):
        if isinstance(parser, BlackwellRom):
            parser.write_owner(at, size)
            return
        # All writes must be the same relative field in each structurally
        # validated duplicate chain. Extension resolvers cannot select
        # archive records outside a chain.
        primary_at = at
        for chain in parser.chains:
            if chain[0]['start'] <= at and at + size <= chain[-1]['end']:
                primary_at = parser.legacy['start'] + at - chain[0]['start']
                break
        parser.owner(primary_at, size)

    def claim(at, size):
        field_bytes = set(range(at, at + size))
        if allowed & field_bytes:
            raise VbiosError('CONFLICTING_FIELDS', 'requested fields overlap; choose one unit representation')
        allowed.update(field_bytes)
    for key, value in changes.items():
        if key not in available:
            raise VbiosError('UNKNOWN_FIELD', f'unrecognized or unvalidated field {key!r}', details={'diagnostics': diagnostics})
        binding = available[key]
        if not binding.descriptor['editable']:
            raise VbiosError('FIELD_READ_ONLY', f'{key} is read-only', details={'field': binding.descriptor})
        if not binding.descriptor['evidence'] or not binding.offsets or not binding.encoding or binding.scale <= 0:
            raise VbiosError('INVALID_FIELD_EVIDENCE', f'{key} lacks complete encoding/format evidence')
        encoded, decoded = _number(value, canonical.get(key, binding), joint=key in joint)
        chunks = [encoded] * len(binding.offsets)
        if binding.layout:
            # A layout field writes its own bytes per offset for each allowed value.
            chunks = dict(binding.layout).get(decoded)
            if chunks is None or len(chunks) != len(binding.offsets) or any(len(c) != len(encoded) for c in chunks):
                raise VbiosError('OUT_OF_BOUNDS', f'{key} has no stored layout for {decoded}',
                                 details={'field': key, 'bounds': binding.descriptor['bounds']})
        for at, encoded in zip(binding.offsets, chunks):
            size = len(encoded)
            owned(at, size)
            claim(at, size)
            old = struct.unpack_from(binding.encoding, image.blob, at)[0]
            target[at:at + size] = encoded
            writes.append((at, at + size))
            if target[at:at + size] != image.blob[at:at + size]:
                written = struct.unpack(binding.encoding, encoded)[0] if binding.layout else decoded
                # A layout writes raw table bytes, not the field's value.
                edits.append(dict(field=key, offset=at, before=old, after=written,
                                  stored_units='layout byte' if binding.layout else
                                  binding.descriptor.get('stored_units', binding.descriptor['units'])))
        if binding.companion:
            # Raw bytes written with the value (the Ada VMIN copy and its link): the set listed for the
            # value, else the default set. Only the reviewed binding may carry them.
            if key not in canonical:
                raise VbiosError('INVALID_FIELD_EVIDENCE', f'{key} must use the reviewed complete binding')
            sets = dict(binding.companion)
            for at, data in sets.get(decoded, sets.get(None, ())):
                owned(at, len(data))
                claim(at, len(data))
                target[at:at + len(data)] = data
                writes.append((at, at + len(data)))
                if data != image.blob[at:at + len(data)]:
                    edits.append(dict(field=key, offset=at, before=image.blob[at:at + len(data)].hex(),
                                      after=data.hex(), stored_units='raw bytes'))
        if binding.followers or binding.capped:
            # The lower cable sense levels: a follower takes a value raised above the stored one (offsets[0]) and is
            # capped by a lower one, a capped offset is only capped, so lowering never raises either. Only the
            # reviewed binding may write them.
            if key not in canonical:
                raise VbiosError('INVALID_FIELD_EVIDENCE', f'{key} must use the reviewed complete binding')
            stored = struct.unpack_from(binding.encoding, image.blob, binding.offsets[0])[0]
            for at in binding.followers + binding.capped:
                old = struct.unpack_from(binding.encoding, image.blob, at)[0]
                new = decoded if decoded > stored and at in binding.followers else min(old, decoded)
                data = struct.pack(binding.encoding, new)
                owned(at, len(data))
                claim(at, len(data))
                target[at:at + len(data)] = data
                writes.append((at, at + len(data)))
                if new != old:
                    edits.append(dict(field=key, offset=at, before=old, after=new,
                                      stored_units=binding.descriptor.get('stored_units', binding.descriptor['units'])))
    touched_objects = []
    repairs = []
    if edits:
        if isinstance(parser, BlackwellRom):
            for obj in parser.objects:
                if not any(a < obj['data'] + obj['size'] and obj['data'] < b for a, b in writes):
                    continue
                at = obj['hash_offset']
                target[at:at + 48] = hashlib.sha384(target[obj['data']:obj['data'] + obj['size']]).digest()
                allowed.update(range(at, at + 48))
                touched_objects.append(obj['id'])
                repairs.append(dict(kind='object_sha384', offset=at, object_id=obj['id']))
            directory = parser.directory
            at = directory['digest_offset']
            target[at:at + 48] = hashlib.sha384(target[directory['header']:directory['data_base']]).digest()
            allowed.update(range(at, at + 48))
            repairs.append(dict(kind='directory_sha384', offset=at))
            # Legacy-image writes (write_owner proved a valid legacy directory) repair
            # every legacy object they touch, its directory digest and the legacy checksum.
            legacy = [o for o in parser.legacy_objects if any(a < o['data'] + o['size'] and o['data'] < b
                                                              for a, b in writes)]
            for obj in legacy:
                at = obj['hash_offset']
                target[at:at + 48] = hashlib.sha384(target[obj['data']:obj['data'] + obj['size']]).digest()
                allowed.update(range(at, at + 48))
                repairs.append(dict(kind='object_sha384', offset=at, object_id=obj['id'], directory='legacy'))
            if legacy:
                directory = parser.legacy_directory
                at = directory['digest_offset']
                target[at:at + 48] = hashlib.sha384(target[directory['header']:directory['data_base']]).digest()
                allowed.update(range(at, at + 48))
                repairs.append(dict(kind='directory_sha384', offset=at, directory='legacy'))
        regions = list(parser.image_regions)
        if isinstance(parser, BlackwellRom) and any(parser.legacy['start'] <= a < parser.legacy['end'] for a, _ in writes):
            regions.append((parser.legacy['start'], parser.legacy['end']))
        for start, end in regions:
            if not any(a < end and start < b for a, b in writes) and not any(start <= at < end for at in allowed):
                continue
            if isinstance(parser, BlackwellRom):
                if any(o['data'] <= end - 1 < o['data'] + o['size'] for o in parser.objects + parser.legacy_objects):
                    raise VbiosError('UNSUPPORTED_CHECKSUM_LAYOUT', 'checksum overlaps a hashed object')
            else:
                # The tail is read from the source; a field may write neither it nor the checksum byte.
                tail = checksum_tail(parser.blob, end, parser.family)
                if tail is None and parser.blob[end - 20:end - 1] == X86_FILLER_TAIL:
                    tail = len(X86_FILLER_TAIL)
                if tail is None:
                    raise VbiosError('UNSUPPORTED_CHECKSUM_LAYOUT', 'data image lacks reviewed checksum padding')
                if any(at in allowed for at in range(end - 1 - tail, end - 1)):
                    raise VbiosError('CONFLICTING_FIELDS', 'explicit field overlaps the checksum padding')
            if end - 1 in allowed:
                raise VbiosError('CONFLICTING_FIELDS', 'explicit field overlaps the checksum byte')
            target[end - 1] = (target[end - 1] - sum(target[start:end])) & 255
            allowed.add(end - 1)
            repairs.append(dict(kind='additive_checksum', offset=end - 1))
    output = BiosImage(bytes(target), image.name, image.source_sha256, image.source_path)
    rebuilt = backend(output)
    if not rebuilt.integrity()['valid']:
        raise VbiosError('INTEGRITY_FAILED', 'edited image failed full integrity validation')
    if (rebuilt.pci_images != parser.pci_images or rebuilt.directory != parser.directory or
            rebuilt.objects != parser.objects or rebuilt.tokens != parser.tokens):
        raise VbiosError('IDENTITY_CHANGED', 'edit changed structural identity')
    if isinstance(parser, BlackwellRom):
        if (rebuilt.legacy_directory, rebuilt.legacy_objects) != (parser.legacy_directory, parser.legacy_objects):
            raise VbiosError('IDENTITY_CHANGED', 'edit changed the legacy object directory')
        if parser.legacy_valid() and not rebuilt.legacy_valid():
            raise VbiosError('INTEGRITY_FAILED', 'edited image failed legacy directory validation')
    ranges = _ranges(image.blob, output.blob)
    if any(at not in allowed for r in ranges for at in range(r['start'], r['end_exclusive'])):
        raise VbiosError('UNDECLARED_CHANGE', 'edit changed bytes outside declared fields/integrity bytes')
    # A profile bound at the top level of the selection table (ASUS XOC) must
    # stay bound through the same chain, so later edits keep the same targets.
    from ..rom.errors import FormatError
    source_top = parser.top_power_profile() if isinstance(parser, BlackwellRom) else None
    if source_top is not None:
        try:
            rebuilt.matching_power_profiles()
        except FormatError:
            source_top = None  # a broken power or profile table is reported below, as on other images
    if source_top is not None:
        try:
            target_top = rebuilt.selected_top_profile()
        except FormatError as exc:
            entry = (exc.details.get('policy'), exc.details.get('field'))
            key = next((k for k, entries in TOP_PROFILE_ENTRIES.items() if entry in entries), None)
            key = key if key in changes else next((k for k in sorted(changes) if k in TOP_PROFILE_ENTRIES), key)
            details = {'field': key, 'bounds': None, 'profile': source_top['index'],
                       'joint_fields': sorted(joint or changes)}
            if exc.details.get('ordering'):
                raise VbiosError('OUT_OF_BOUNDS', f'{key} violates the minimum/default/maximum ordering of the '
                                 'joint result', details=details) from None
            reason = ('it would equal the base table and become a matching profile; keep at least one of its values '
                      'below the base table' if source_top['index'] in
                      {p['index'] for p in rebuilt.matching_power_profiles()} else str(exc))
            raise VbiosError('OUT_OF_BOUNDS', 'override profile %d would no longer be the profile selected at the '
                             'top level: %s' % (source_top['index'], reason), details=details) from None
        if target_top['index'] != source_top['index']:
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'the top-level override profile must stay the same')
    # A zero RPM pair stays rising. Its lower is bounded by the stored upper, but an upper whose stored lower is at
    # or above point 1 takes the minimum an edit that also lowers the lower allows, and a pair requested together
    # is bounded by its encoding alone: a result whose lower is not below its upper names the lower and its range.
    for key in sorted(changes):
        binding = canonical.get(key)
        if binding is None or binding.descriptor['value_semantics'] not in ZERO_RPM_PAIR_SEMANTICS:
            continue
        upper = binding.descriptor['value_semantics'] == ZERO_RPM_PAIR_SEMANTICS[1]
        partner = key.replace('_high_', '_low_') if upper else key.replace('_low_', '_high_')
        if partner not in reviewed:
            continue
        low, high = struct.unpack_from('<HH', output.blob, binding.offsets[0] - (2 if upper else 0))
        if not low < high:
            lower, top = (partner, key) if upper else (key, partner)
            raise VbiosError('OUT_OF_BOUNDS', f'{top} ({_celsius(high)} C) must stay above {lower} ({_celsius(low)} C); '
                             f'set {lower} to {_celsius(high - 1)} C or less in the same edit',
                             details={'field': lower, 'bounds': {'minimum': FAN_ZERO_RPM_TEMP_FLOOR / 32,
                                                                 'maximum': (high - 1) / 32},
                                      'joint_fields': sorted((key, partner))})
    # A zero RPM power pair stays rising too. Requested together, each value is bounded by its encoding bounds alone
    # (1 W up to 200 % of the stored value), and a result whose lower is not below its upper names the lower.
    for key in sorted(changes):
        binding = canonical.get(key)
        if binding is None or binding.descriptor['value_semantics'] not in FAN_ZERO_RPM_POWER_SEMANTICS:
            continue
        upper = binding.descriptor['value_semantics'] == FAN_ZERO_RPM_POWER_SEMANTICS[1]
        partner = key.replace('_high_', '_low_') if upper else key.replace('_low_', '_high_')
        low, high = struct.unpack_from('<II', output.blob, binding.offsets[0] - (4 if upper else 0))
        if not low < high:
            lower, top = (partner, key) if upper else (key, partner)
            raise VbiosError('OUT_OF_BOUNDS', f'{top} ({high / 1000:g} W) must stay above {lower} ({low / 1000:g} W); '
                             f'set {lower} below it in the same edit',
                             details={'field': lower, 'bounds': {'minimum': FAN_ZERO_RPM_POWER_FLOOR / 1000,
                                                                 'maximum': max(high - 1, 0) / 1000},
                                      'joint_fields': sorted((key, partner))})
    # A requested notebook base TGP is checked before its partners, so the refusal gives its range in the result.
    _keep_notebook_base(parser, rebuilt, output, changes)
    # A voltage value moves the bounds of the reviewed voltage fields (VMIN below REL, a fixed REL <= ALT), so
    # with a voltage field in the request every requested reviewed voltage field is checked against the result
    # too, and every other one that was editable must stay so: outside its new range it turns read-only.
    checked, kept = set(joint), set()
    if voltages:
        checked |= {key for key, b in canonical.items() if b.descriptor['units'] == 'mV'}
        kept = {key for key, b in reviewed.items()
                if key not in changes and b.descriptor['units'] == 'mV' and b.descriptor['editable']}
    if checked or kept:
        # A reviewed resolver refuses a result whose minimum/default/maximum
        # ordering is broken, so a missing binding is also out of bounds.
        after_reviewed = _reviewed(output, rebuilt)
        # A notebook base TGP cannot break the order of its row, but it is no field on a result whose row order
        # is broken: it is checked last, so such a result names the power field that broke it.
        for key in sorted(checked, key=lambda k: (k == 'notebook_base_tgp_w', k)):
            after = after_reviewed.get(key)
            bounds = after.descriptor['bounds'] if after is not None else None
            if (bounds is None or not _within(_amount(changes[key], key), bounds['minimum'], bounds['maximum']) or
                    key not in joint and not after.descriptor['editable']):
                # A field read-only in the result may keep no range to report.
                raise VbiosError('OUT_OF_BOUNDS', f'{key} violates the minimum/default/maximum ordering of the joint result',
                                 details={'field': key, 'bounds': bounds if bounds and bounds['minimum'] is not None
                                          else None, 'joint_fields': sorted(checked)})
        for key in sorted(kept):
            if key not in after_reviewed or not after_reviewed[key].descriptor['editable']:
                raise VbiosError('OUT_OF_BOUNDS', f'{key} would be outside its range in the result; change it in the '
                                 'same edit', details={'field': key, 'bounds': None,
                                                       'joint_fields': sorted(set(changes) | {key})})
    if voltages:
        _keep_rel_below_alt(parser, rebuilt, changes, available)
    try:
        source_rows = parser.power_rows()
    except FormatError:
        source_rows = None
    if source_rows is not None:
        try:
            target_rows = rebuilt.power_rows()
        except FormatError as exc:
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated a recognized power table') from exc
    if source_rows is not None:
        if len(source_rows) != len(target_rows):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'power policy count must be preserved')
        minimum_indices = exceptions.get('minimum_raw', set())
        default_indices = exceptions.get('default_raw', set())
        linked_bytes = {at for key, binding in canonical.items()
                        if PRESERVATION_EXCEPTIONS.get(key) in ('linked_limit', 'base_tgp', 'battery_limit')
                        for start in binding.offsets for at in range(start, start + 4)}
        if ([r['default_raw'] for i, r in enumerate(source_rows) if i not in default_indices] !=
                [r['default_raw'] for i, r in enumerate(target_rows) if i not in default_indices]):
            raise VbiosError('FACTORY_DEFAULT_CHANGED', 'power factory/rated defaults must be preserved')
        table = parser.pointer('P', 0x2C)
        header_size, stride = image.blob[table + 1:table + 3]
        # The header changes only at the TGP index the canonical runtime power limit switch writes and at the
        # D-notifier levels the canonical Turing notebook fields write.
        slot = {at for binding in canonical.values() if binding.descriptor['value_semantics'] == RUNTIME_LIMIT_SEMANTICS
                for at in binding.offsets}
        slot.update(at for binding in canonical.values() if binding.descriptor['value_semantics'] == DNOTIFIER_SEMANTICS
                    for start in binding.offsets for at in range(start, start + 4))
        if any(image.blob[at] != output.blob[at] and at not in slot for at in range(table, table + header_size)):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'power table header identity must be preserved')
        for index, (left, right) in enumerate(zip(source_rows, target_rows)):
            if index not in minimum_indices and left['minimum_raw'] != right['minimum_raw']:
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'unrequested power minima must be preserved')
            changeable = ({'maximum_raw'} | ({'minimum_raw'} if index in minimum_indices else set()) |
                          ({'default_raw'} if index in default_indices else set()))
            fixed_left = {k: v for k, v in left.items() if k not in changeable}
            fixed_right = {k: v for k, v in right.items() if k not in changeable}
            if fixed_left != fixed_right:
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'power row identity must be preserved')
            # Protect opaque row fields too, including current/rated semantics
            # not exposed as typed fields. Maxima remain available to reviewed
            # extension bindings; minima and rated defaults have only the
            # canonical exceptions.
            row = left['offset']
            maximum_at = row + 21 if isinstance(parser, BlackwellRom) else left['maximum_offset']
            row_allowed = set(range(maximum_at, maximum_at + 4))
            if index in minimum_indices:
                minimum_at = row + 13 if isinstance(parser, BlackwellRom) else maximum_at - 8
                row_allowed.update(range(minimum_at, minimum_at + 4))
            if index in default_indices:
                default_at = row + 17 if isinstance(parser, BlackwellRom) else maximum_at - 4
                row_allowed.update(range(default_at, default_at + 4))
            row_allowed.update(at for at in linked_bytes if row <= at < row + stride)
            if any(image.blob[at] != output.blob[at] and at not in row_allowed
                   for at in range(row, row + stride)):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'unrequested power row bytes must be preserved')
            if (0 <= left['minimum_raw'] <= left['default_raw'] <= left['maximum_raw'] and
                    not 0 <= right['minimum_raw'] <= right['default_raw'] <= right['maximum_raw']):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'power minimum/default/maximum ordering must be preserved')
        # Matching max/default overrides are unchanged by a floor-only edit.
        # Profile defaults stay immutable through aliases; only the canonical
        # rated-default bindings may change their own matching-profile entries.
        # A canonical binding may also write the lower sense levels' profile entries (followers, capped).
        default_offsets = rated_ceiling | {at for binding in canonical.values()
                                           for at in binding.followers + binding.capped} | {
            at for key, binding in canonical.items()
            if PRESERVATION_EXCEPTIONS.get(key) == 'default_raw' for at in binding.offsets}
        try:
            source_profiles = parser.power_profiles()
        except FormatError:
            source_profiles = None
        if source_profiles is not None:
            try:
                target_profiles = rebuilt.power_profiles()
            except FormatError as exc:
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated recognized power profiles') from exc
            changeable = lambda e: e['field'] == 'maximum' or e['value_offset'] in default_offsets
            if isinstance(parser, TableRom):
                # Ada: a profile entry changes only through a canonical binding of this request (the
                # top sense level's profile, written with the base); the lower levels stay as stored.
                canonical_offsets = {at for binding in canonical.values() for at in binding.offsets}
                changeable = lambda e: e['value_offset'] in canonical_offsets
            profile_fixed = lambda profiles: [dict(p, entries=[{k: v for k, v in e.items()
                if k != 'value_raw' or not changeable(e)} for e in p['entries']]) for p in profiles]
            if profile_fixed(source_profiles) != profile_fixed(target_profiles):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'power profile defaults and selectors must be preserved')
            # Profiles matching the base stay matching, and no profile may end up
            # with a policy default above its maximum, whatever bound each edit.
            if not ({p['index'] for p in parser.matching_power_profiles()} <=
                    {p['index'] for p in rebuilt.matching_power_profiles()}):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'matching override profiles must stay matching')
            for before, after in zip(source_profiles, target_profiles):
                for policy, (default, maximum) in _profile_pairs(before).items():
                    if default <= maximum and not _profile_pairs(after)[policy][0] <= _profile_pairs(after)[policy][1]:
                        raise VbiosError('OUT_OF_BOUNDS', 'override profile default must not exceed its maximum',
                                         details={'profile': after['index'], 'policy': policy})
            profile_table = parser.profile_table() if hasattr(parser, 'profile_table') else (
                parser.pointer('P', 0xF4) if parser.tokens['P']['size'] >= 0xF8 else None)
            if profile_table is not None:
                profile_allowed = {at for p in source_profiles for e in p['entries'] if changeable(e)
                                   for at in range(e['value_offset'], e['value_offset'] + 4)}
                tables = [profile_table]
                if isinstance(parser, TableRom):
                    # The same bytes in every duplicate chain.
                    tables = parser.copy_offsets(profile_table, PROFILE_BYTES)
                    profile_allowed = {copy + at - profile_table for copy in tables for at in profile_allowed}
                if any(image.blob[at] != output.blob[at] and at not in profile_allowed
                       for start in tables for at in range(start, start + 0xFE + 16 * 0x49)):
                    raise VbiosError('PRESERVED_FIELD_CHANGED', 'power profile metadata and opaque bytes must be preserved')
    # Clock rows keep their identity, and every range that contained a zero
    # offset still contains it, including simultaneous minimum/maximum edits.
    # An Ampere or Turing range stored as 0..0 reads as disabled (read-only), so an
    # edit may not collapse a wider one to 0..0: it could not be reverted.
    try:
        source_clocks = parser.clock_ranges()
    except FormatError:
        source_clocks = None
    if source_clocks is not None:
        try:
            target_clocks = rebuilt.clock_ranges()
        except FormatError as exc:
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated a recognized clock table') from exc
        identity = lambda rows: [{k: v for k, v in r.items() if k not in ('minimum_mhz', 'maximum_mhz')} for r in rows]
        if identity(source_clocks) != identity(target_clocks):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'clock row identity must be preserved')
        for left, right in zip(source_clocks, target_clocks):
            if left['minimum_mhz'] <= 0 <= left['maximum_mhz'] and not right['minimum_mhz'] <= 0 <= right['maximum_mhz']:
                raise VbiosError('OUT_OF_BOUNDS', 'clock offset ranges must keep minimum <= 0 <= maximum',
                                 details={'clock_row': right['row'], 'domain': right['domain']})
            family = getattr(parser, 'family', None)
            if (family in ('ampere', 'turing') and (left['minimum_mhz'], left['maximum_mhz']) != (0, 0)
                    and (right['minimum_mhz'], right['maximum_mhz']) == (0, 0)):
                article = 'an Ampere' if family == 'ampere' else 'a Turing'
                raise VbiosError('OUT_OF_BOUNDS', f'{article} clock offset range must not collapse to '
                                 '0..0 (it would read as disabled and become read-only)',
                                 details={'clock_row': right['row'], 'domain': right['domain']})
    # Only the canonical REL/ALT follow-OV field moves the NVVDD REL and ALT selectors, and the flat follow-OV
    # value that copies a shared OV constant into an unused VFE slot moves them with the OV selector.
    moved = ({('NVVDD', 'REL'), ('NVVDD', 'ALT')} if any(b.descriptor['value_semantics'] == FOLLOW_OV_SEMANTICS
                                                         for b in canonical.values()) else set())
    flat_copy = {at for binding in canonical.values()
                 if binding.descriptor['value_semantics'] == FOLLOW_OV_VOLTAGE_SEMANTICS and binding.companion
                 for start in binding.offsets for at in range(start, start + 4)}
    flat_copy |= _companion_bytes(canonical.values(), FOLLOW_OV_VOLTAGE_SEMANTICS)
    if flat_copy:
        moved |= {('NVVDD', 'REL'), ('NVVDD', 'ALT'), ('NVVDD', 'OV')}
    # The canonical runtime voltage-offset hook switch: its rail row words, and its VFE entries (the first unused
    # ones, where a GPC curve offset would go too). The selectors keep reading the same equations through the
    # hooks, so the rail checks below hold with only their runtime_hook entries changed.
    hook_binding = next((b for b in canonical.values() if b.descriptor['value_semantics'] == RUNTIME_OFFSETS_SEMANTICS),
                        None)
    hook_words = set() if hook_binding is None else {at for start in hook_binding.offsets for at in (start, start + 1)}
    hook_entries = _companion_bytes(canonical.values(), RUNTIME_OFFSETS_SEMANTICS)
    # Only the canonical fixed REL/ALT fields change an equation's constant (with its clamp maximum), a GB20x or Ada
    # REL floor its clamp minimum and the flat follow-OV value the clamp and constant of the OV constant; an equation
    # whose clamp minimum (byte 3) is declared may change its output minimum.
    fixed_bytes = {at for binding in canonical.values()
                   if binding.descriptor['value_semantics'] in (FIXED_SEMANTICS, REL_FLOOR_SEMANTICS,
                                                                FOLLOW_OV_VOLTAGE_SEMANTICS)
                   for start in binding.offsets for at in range(start, start + 4)}
    minimum = lambda at: ('output_minimum_uv',) if at is not None and at + 3 in fixed_bytes else ()
    try:
        source_rails = parser.rail_limits()
    except FormatError:
        source_rails = None
    if source_rails is not None:
        try:
            target_rails = rebuilt.rail_limits()
        except FormatError as exc:
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated a recognized rail table') from exc
        if len(source_rails) != len(target_rails):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'editing rail identity is unsupported')
        for source_rail, target_rail in zip(source_rails, target_rails):
            if (source_rail['rail_name_inferred'], 'REL') in moved:
                continue  # the declared selector bytes alone changed; its old equation is checked below
            # The coefficient bytes are compared instead, except a declared fixed-value constant.
            values = ('output_maximum_uv', 'equation_coefficients') + minimum(source_rail.get('equation_offset'))
            source_fixed = {k: v for k, v in source_rail.items() if k not in values}
            target_fixed = {k: v for k, v in target_rail.items() if k not in values}
            at = source_rail['maximum_offset'] + 4
            if source_fixed != target_fixed or any(image.blob[i] != output.blob[i] and i not in fixed_bytes
                                                   for i in range(at, at + 12)):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'rail minima, identity and equation coefficients must be preserved')
    # All recognized extended equations preserve selectors, boot values and the
    # entire expression payload except the explicitly editable maximum float.
    # This covers constant/other equation kinds without interpreting their bytes
    # as quadratic coefficients and catches changes through shared references.
    if metadata_family := getattr(parser, 'family', None):
        extended_roles = metadata_family in ('ada', 'ampere', 'turing')
    else:
        extended_roles = isinstance(parser, BlackwellRom)
    if extended_roles:
        try:
            source_roles = parser.rail_equations()
        except FormatError:
            source_roles = None
        if source_roles is not None:
            try:
                target_roles = rebuilt.rail_equations()
            except FormatError as exc:
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated extended rail selectors') from exc
            if len(source_roles) != len(target_roles):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'rail role identity changed')
            for left, right in zip(source_roles, target_roles):
                values = ('output_maximum_uv',) + minimum(left['equation_offset']) + (
                    ('runtime_hook',) if hook_binding is not None else ())
                left_fixed = {k: v for k, v in left.items() if k not in values}
                right_fixed = {k: v for k, v in right.items() if k not in values}
                if (left['logical_rail_id'], left['role']) not in moved and left_fixed != right_fixed:
                    raise VbiosError('PRESERVED_FIELD_CHANGED', 'role selectors, boot and equation minima must be preserved')
                at = left['equation_offset']
                if at is not None:
                    width = left['equation_size']
                    if any(image.blob[i] != output.blob[i] and i not in fixed_bytes
                           for i in (*range(at, at + 7), *range(at + 11, at + width))):
                        raise VbiosError('PRESERVED_FIELD_CHANGED', 'equation expression bytes must be preserved')
            # Turing: no field writes the equation the boot voltage selector (1x row byte 8) picks.
            for item in parser.rail_boot_equations() if hasattr(parser, 'rail_boot_equations') else ():
                at, width = item['equation_offset'], item['equation_size']
                if image.blob[at:at + width] != output.blob[at:at + width]:
                    raise VbiosError('PRESERVED_FIELD_CHANGED', 'the boot voltage equation bytes must be preserved',
                                     details={'rail': item['logical_rail_id']})
    # The rail table (legacy image; Ada/Ampere/Turing: of every chain) changes only at the REL/ALT selector
    # bytes of the canonical follow-OV binding and the REL/ALT/OV selectors the flat follow-OV value's copy
    # moves; the role checks above cover its selectors and boot values again.
    try:
        rail, length = parser.rail_table()
        tables = [rail] if isinstance(parser, BlackwellRom) else parser.copy_offsets(rail, length)
    except FormatError:
        tables, length = [], 0
    follow = {at for binding in canonical.values() if binding.descriptor['value_semantics'] == FOLLOW_OV_SEMANTICS
              for start in binding.offsets for at in range(start, start + struct.calcsize(binding.encoding))}
    follow |= flat_copy | hook_words
    if any(image.blob[i] != output.blob[i] and i not in follow for start in tables for i in range(start, start + length)):
        raise VbiosError('PRESERVED_FIELD_CHANGED', 'rail table bytes must be preserved')
    # Runtime voltage-offset hooks change only through the canonical switch: the same state, slots and hook bytes.
    try:
        source_hooks = parser.runtime_hooks() if isinstance(parser, BlackwellRom) else None
    except FormatError:
        source_hooks = None
    if source_hooks is not None:
        try:
            target_hooks = rebuilt.runtime_hooks()
        except FormatError as exc:
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated the runtime voltage-offset hooks') from exc
        keys = ('rail', 'role', 'word', 'hook', 'variable', 'target')
        # Without hooks the words may move (the follow-OV switch); with hooks (or a partial set) nothing may.
        shape = lambda hooks: (hooks['state'], [tuple(slot[k] for k in keys) for slot in hooks['slots']]
                               if hooks['state'] != 'off' else [])
        entries = [(slot[at], size) for slot in source_hooks['slots'] if slot['hook'] is not None
                   for at, size in (('hook_offset', 25), ('variable_offset', 29))]
        # Unless the switch changes value in this edit (requested at its current value, it holds the same bytes).
        if (hook_binding is None or not moves('runtime_voltage_offsets')) and (
                shape(source_hooks) != shape(target_hooks) or
                any(image.blob[start:start + size] != output.blob[start:start + size] for start, size in entries)):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'the runtime voltage-offset hooks change only through '
                             'runtime_voltage_offsets')
        # The unused VFE entries stay one end block under installed hooks, as the switch keeps them (mVolt+ refuses
        # to install over a gap, no image has one, and how the firmware takes one is unknown): an edit that frees an
        # entry before the hooks (the GPC curve offset set to 0 after the hooks were installed on top of it) waits
        # until the hooks are removed.
        if target_hooks['state'] == 'on' and source_hooks['unused_tail'] and not target_hooks['unused_tail']:
            fields = sorted(k for k in changes if moves(k))
            raise VbiosError('SEPARATE_EDIT_REQUIRED', 'change ' + ', '.join(fields) + ' and runtime_voltage_offsets '
                             'in separate edits: this edit frees an unused VFE entry before the runtime voltage-offset '
                             'hooks, which need the unused entries as one block at the end of each table; set '
                             'runtime_voltage_offsets to 0, make this edit, then set it to 1 again',
                             details={'fields': ['runtime_voltage_offsets'] + fields})
    # The evaluated VMIN selector stays, and its equation changes only at the floats
    # the canonical *_vmin_mv binding declares (GB20x minimum, maximum and value;
    # Ada/Ampere clamp minimum and maximum) or its *_vmin_fixed switch writes back.
    clone_bytes = _companion_bytes(canonical.values(), VMIN_SEMANTICS)
    try:
        source_vmin = parser.rail_vmin() if hasattr(parser, 'rail_vmin') else None
    except FormatError:
        source_vmin = None
    if source_vmin is not None:
        try:
            target_vmin = rebuilt.rail_vmin()
        except FormatError as exc:
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated the evaluated VMIN selectors') from exc
        vmin_bytes = {at for binding in canonical.values()
                      if binding.descriptor['value_semantics'] in (VMIN_SEMANTICS, VMIN_FIXED_SEMANTICS)
                      for start in binding.offsets for at in range(start, start + 4)}
        for left, right in zip(source_vmin, target_vmin):
            at, tree = left['equation_offset'], left.get('tree')
            if (left['selector_raw'], at) != (right['selector_raw'], right['equation_offset']) or (
                    left['pinned'] or tree) and any(image.blob[i] != output.blob[i] and i not in vmin_bytes
                                                    for i in range(at, at + left['equation_size'])):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'the evaluated VMIN selector and equation bytes must be '
                                 'preserved', details={'rail': left['logical_rail_id']})
            # A tree root or per-chip VMIN equation keeps its shape: stock or a fixed whole-uV clamp.
            if tree and (right.get('tree') or {}).get('kind') != tree['kind']:
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'the evaluated VMIN tree root must keep a reviewed clamp',
                                 details={'rail': left['logical_rail_id']})
            # Ada, a constant sharing the VMIN equation (TableRom._vmin_clone): the constant, and the copy it
            # links, change only at the companion bytes of the canonical binding, and the shape stays recognized
            # with the same constant (a copy stays in its slot until the stock value frees it).
            clone, after = left.get('clone'), right.get('clone')
            if clone is None and after is None:
                continue
            starts = [] if clone is None else [clone['referrer_offset']] + (
                [clone['slot_offset']] if clone['state'] == 'decoupled' else [])
            if (clone is None or after is None or after['referrer'] != clone['referrer'] or
                    after['state'] == 'decoupled' and after['slot'] != clone['slot'] or
                    any(image.blob[i] != output.blob[i] and i not in clone_bytes
                        for start in starts for copy in parser.copy_offsets(start, 25) for i in range(copy, copy + 25))):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'the constant linked to the evaluated VMIN equation and '
                                 'its copy must be preserved', details={'rail': left['logical_rail_id']})
    # The GPC curve root equation and the VFE slot of its offset (linked or first unused) change only
    # at the bytes the canonical gpc_curve_offset_mhz binding declares, in every chain, and at the
    # copy and link bytes of a canonical VMIN binding that clones its equation into that unused slot
    # or of the flat follow-OV value's copy.
    try:
        source_curve = parser.gpc_curve() if hasattr(parser, 'gpc_curve') else None
    except FormatError:
        source_curve = None
    if source_curve is not None:
        curve_bytes = {at for binding in canonical.values() if binding.descriptor['value_semantics'] == GPC_CURVE_SEMANTICS
                       for start in binding.offsets for at in range(start, start + struct.calcsize(binding.encoding))}
        curve_bytes |= clone_bytes | flat_copy | hook_entries
        size, starts = source_curve['size'], (source_curve['root_offset'], source_curve['slot_offset'])
        if not isinstance(parser, BlackwellRom):
            starts = [copy for at in starts for copy in parser.copy_offsets(at, size)]
        if any(image.blob[i] != output.blob[i] and i not in curve_bytes for start in starts for i in range(start, start + size)):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'the GPC curve root and offset slot bytes must be preserved')
    # The per-fan-channel tables change only through the reviewed fan fields,
    # and only at the bytes their bindings declare: the PWM frequency bytes,
    # the channel list/enable bytes, the row limits of the active channels,
    # the points of the enabled curves, the policy entry flag bytes (0x32)
    # fan_zero_rpm and fan_closed_loop cover, the fan-stop blocks the zero RPM
    # template writes and
    # the zero RPM temperature and power pairs (bytes 30..41) of the enabled entries, and
    # the same bytes of an unused copy of a channel's policy entry, which those
    # bindings declare with their source (policy_mirrors). They must still
    # decode and agree afterwards (a copy stays equal to its source). Tables
    # that do not decode or agree accept no change at all.
    regions = parser.fan_regions() if hasattr(parser, 'fan_regions') else []
    if regions:
        try:
            source_fans = parser.fan_coolers()
        except FormatError:
            source_fans = None
        fan_allowed = set()
        if source_fans is not None:
            try:
                target_fans = rebuilt.fan_coolers()
            except FormatError as exc:
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated recognized fan tables') from exc
            names = ('offset', 'policy_offset', 'mapping_offset', 'control_offset', 'speed_offset')
            if target_fans is None or any(target_fans[k] != source_fans[k] for k in names):
                raise VbiosError('PRESERVED_FIELD_CHANGED', 'edit invalidated recognized fan tables')
            for key in changes:
                binding = canonical.get(key)
                if binding is not None and binding.descriptor.get('value_semantics', '').startswith('stored-fan-'):
                    size = struct.calcsize(binding.encoding)
                    fan_allowed.update(at for start in binding.offsets for at in range(start, start + size))
                    if binding.companion:
                        # fan_zero_rpm on a board with a reviewed fan-stop template: only the set written for
                        # the requested value (the template blocks, or the stock zeros and 0xff), only when the
                        # request changes the field, and only holding exactly those bytes, so no other binding
                        # can write the blocks, not even with a request that leaves the field as it is.
                        decoded = _number(changes[key], binding)[1]
                        sets = dict(binding.companion)
                        for start, data in (sets.get(decoded, sets.get(None, ()))
                                            if decoded != binding.descriptor['current'] else ()):
                            if output.blob[start:start + len(data)] != data:
                                raise VbiosError('PRESERVED_FIELD_CHANGED', 'fan-stop block bytes must be the ones '
                                                 f'{key} writes')
                            fan_allowed.update(range(start, start + len(data)))
        if any(image.blob[at] != output.blob[at] and at not in fan_allowed
               for start, size in regions for at in range(start, start + size)):
            raise VbiosError('PRESERVED_FIELD_CHANGED', 'fan table bytes must be preserved')
        if source_fans is not None and (isinstance(parser, BlackwellRom) or parser.family in ('ada', 'ampere')):
            ran = {e['index'] for e in [r for r in source_fans['rows'] if r['active']] + source_fans['extra_curves']}
            _zero_rpm_start(image, output, target_fans, reviewed, changes, ran)
    # The thermal policy table and the factory clock record change only at the bytes the canonical
    # max_operating_temp_c and factory_gpc/memory_offset_mhz bindings declare, whatever the field
    # registry, decoded or not: on GB20x the whole object holding each (0x1b, 0x26), on Turing,
    # Ampere and Ada the table as its header sizes it, in every chain.
    for semantics, pointer, owner, noun in (((MAX_TEMP_SEMANTICS,), 0x50, 0x1B, 'thermal policy table'),
                                            (FACTORY_SEMANTICS, 0x98, 0x26, 'factory clock record')):
        declared = {at for binding in canonical.values() if binding.descriptor['value_semantics'] in semantics
                    for start in binding.offsets for at in range(start, start + struct.calcsize(binding.encoding))}
        if isinstance(parser, BlackwellRom):
            try:
                obj = parser.object_for(parser.pointer('P', pointer))
            except FormatError:
                continue
            if obj['id'] != owner:
                continue
            regions = [(obj['data'], obj['size'])]
        elif isinstance(parser, TableRom):
            regions = _table_copies(parser, pointer)
        else:
            continue
        if any(image.blob[at] != output.blob[at] and at not in declared
               for start, size in regions for at in range(start, start + size)):
            raise VbiosError('PRESERVED_FIELD_CHANGED', f'{noun} bytes must be preserved')
    if isinstance(parser, (BlackwellRom, TableRom)):
        # The PERF_CF and LPWR tables change only at the bytes the canonical Advanced bindings declare, whatever
        # the field registry: on GB20x the whole object holding each (on the RTX PRO 4000 SFF object 0x60 also
        # covers the policy table header), on Turing, Ampere and Ada each table as its header sizes it, in every
        # chain.
        declared = {at for binding in canonical.values() if binding.descriptor['value_semantics'] in ADVANCED_SEMANTICS
                    for start in binding.offsets for at in range(start, start + struct.calcsize(binding.encoding))}
        if isinstance(parser, BlackwellRom):
            for pointer, owner in ADVANCED_OBJECTS.items():
                try:
                    at = parser.pointer('P', pointer)
                except FormatError:
                    continue
                for obj in parser.objects:
                    if obj['id'] == owner and obj['data'] <= at < obj['data'] + obj['size'] and any(
                            image.blob[i] != output.blob[i] and i not in declared
                            for i in range(obj['data'], obj['data'] + obj['size'])):
                        raise VbiosError('PRESERVED_FIELD_CHANGED', f'object {owner:#x} bytes (PERF_CF or LPWR '
                                         'table) must be preserved')
        else:
            for _, pointer in ADVANCED_TABLES:
                if any(image.blob[i] != output.blob[i] and i not in declared
                       for start, size in _table_copies(parser, pointer) for i in range(start, start + size)):
                    raise VbiosError('PRESERVED_FIELD_CHANGED', 'PERF_CF or LPWR table bytes must be preserved')
        # PERF_CF: a reviewed utilization controller whose target was below its jump threshold keeps it so.
        try:
            source_cf, target_cf = parser.perf_cf(), rebuilt.perf_cf()
        except FormatError:
            source_cf = target_cf = None
        if source_cf is not None and target_cf is not None:
            for index, part, *_ in PERF_CF_CONTROLLERS:
                left, right = (t['controllers']['entries'][index] for t in (source_cf, target_cf))
                if (fxp_percent(left['target_raw']) < fxp_percent(left['jump_raw']) and
                        not fxp_percent(right['target_raw']) < fxp_percent(right['jump_raw'])):
                    keys = [k for k in (f'perf_cf_{part}_target_pct', f'perf_cf_{part}_jump_pct') if k in changes]
                    raise VbiosError('OUT_OF_BOUNDS', f'the {part} utilization target must stay below its jump '
                                     'threshold', details={'field': keys[0] if keys else None, 'bounds': None,
                                                           'joint_fields': sorted(keys)})
    before, after = inspect_image(image), inspect_image(output)
    if before['versions'] != after['versions']:
        raise VbiosError('IDENTITY_CHANGED', 'editing BIOS identity is unsupported')
    # Independent post-reparse validation checks the requested field value and
    # preserves every unrequested known field (and all unmentioned raw bytes).
    after_bindings, _ = selected_registry.bindings(output, rebuilt)
    before['fields'] = [dict(b.descriptor) for b in bindings]
    after['fields'] = [dict(b.descriptor) for b in after_bindings]
    by_after = {f['key']: f for f in after['fields']}
    # An LPWR switch over the entries the image enables has no field once they are all Off: its value is the
    # requested 0, read from the reparsed table.
    switched_off = {key for key, value in changes.items()
                    if key not in by_after and _lpwr_off_without_switch(canonical.get(key), value, key, rebuilt)}
    # Its idle times go with it: one requested again at its stored value (which depends_on always allows) is
    # checked at its bytes instead, which the edit leaves as stored.
    unchanged = {key for key, value in changes.items()
                 if key not in by_after and key in canonical and
                 (canonical[key].descriptor.get('depends_on') or {}).get('field') in switched_off and
                 _amount(value, key) == Decimal(str(canonical[key].descriptor['current'])) and
                 all(image.blob[at:at + struct.calcsize(canonical[key].encoding)] ==
                     output.blob[at:at + struct.calcsize(canonical[key].encoding)] for at in canonical[key].offsets)}
    for key, value in changes.items():
        if key in switched_off or key in unchanged:
            continue
        if (key not in by_after or by_after[key]['current'] is None or
                Decimal(str(by_after[key]['current'])) != Decimal(str(value))):
            raise VbiosError('POSTCONDITION_FAILED', f'{key} did not survive format reparse')
    before_fields = {f['key']: f for f in before['fields']}
    affected_fields = [dict(field=key, before=before_fields[key]['current'], after=value['current'],
                            units=value['units'], requested=key in changes)
                       for key, value in by_after.items() if key in before_fields and
                       before_fields[key]['current'] != value['current']]
    affected_fields += [dict(field=key, before=before_fields[key]['current'], after=0,
                             units=before_fields[key]['units'], requested=True)
                        for key in sorted(switched_off) if before_fields[key]['current'] != 0]
    rated_changes = sorted({e['field'] for e in edits if PRESERVATION_EXCEPTIONS.get(e['field']) == 'default_raw' or
                            e['field'] == 'power_max_w' and e['offset'] in rated_ceiling})
    manifest = dict(schema_version=1, operation='plan' if dry_run else 'edit',
                    source=image.name, source_sha256=image.sha256, original_source_sha256=image.source_sha256,
                    output_sha256=output.sha256, size=len(output.blob), pci_device=after['pci_device'],
                    format=after['format'], requested={key: str(value) for key, value in changes.items()},
                    edits=edits, affected_fields=affected_fields, integrity_repairs=repairs, changed_object_ids=sorted(touched_objects),
                    changed_bytes=sum(r['end_exclusive'] - r['start'] for r in ranges), byte_ranges=ranges,
                    before={'fields': before['fields'], 'sha256': image.sha256},
                    after={'fields': after['fields'], 'sha256': output.sha256}, integrity=after['integrity'],
                    preservation={'factory_defaults': not rated_changes, 'changed_rated_defaults': rated_changes,
                                  'identity_and_unknown_bytes': True,
                                  'temperature_coefficients': True, 'archive_tail': True},
                    runtime_validation={'new_edit_hardware_tested': False,
                                        'source_hardware_tested': None},
                    cryptographic_signatures='not verified or regenerated')
    return EditResult(output, manifest)


def _table_copies(parser, pointer):
    """Turing, Ampere and Ada: (start, size) in every chain of the P-token table at pointer, sized by its header
    (header size + entry size x count; the factory clock record: header size + four 5-byte entries) and cut at the
    end of the image that holds it; [] when no table is referenced."""
    from ..rom.errors import FormatError
    try:
        at = parser.pointer('P', pointer)
    except FormatError:
        return []
    blob = parser.blob
    size = blob[at + 1] + (20 if pointer == 0x98 else blob[at + 2] * blob[at + 3])
    size = min(size, parser.owner(at, 1)['end'] - at)
    return [(start, size) for start in parser.copy_offsets(at, size)]


def plan(image, changes, *, field_registry=None):
    """Fully build and verify staged bytes and a manifest, without filesystem I/O."""
    return edit(image, changes, dry_run=True, field_registry=field_registry)


def _save(result, path, *, manifest=None):
    """Publish complete bytes and optional JSON using exclusive hard links.

    Existing destinations, symlinks, source paths, and hard-link aliases are
    refused. If JSON publication fails, only our newly linked ROM is rolled back.
    """
    if isinstance(result, EditResult):
        image, manifest = result.image, result.manifest if manifest is None else manifest
    elif isinstance(result, BiosImage):
        image = result
    else:
        raise VbiosError('INVALID_IMAGE', 'save requires BiosImage or EditResult')
    try:
        output = Path(path)
    except (TypeError, ValueError) as exc:
        raise VbiosError('INVALID_PATH', 'output must be a filesystem path') from exc
    report = output.with_name(output.name + '.json') if manifest is not None else None
    paths = [output] + ([] if report is None else [report])
    if image.source_path and Path(image.source_path).resolve() in [p.resolve() for p in paths]:
        raise VbiosError('SOURCE_OVERWRITE', 'output must not overwrite the source ROM')
    for p in paths:
        if p.exists() or p.is_symlink():
            raise VbiosError('OUTPUT_EXISTS', f'refusing to overwrite {p}')
    # Editing retains the original file provenance across staged operations.
    if image.source_path:
        try:
            actual = hashlib.sha256(Path(image.source_path).read_bytes()).hexdigest()
        except OSError as exc:
            raise VbiosError('IO_ERROR', f'cannot verify original source: {exc}') from exc
        if actual != image.source_sha256:
            raise VbiosError('SOURCE_CHANGED', 'original source changed since load')
    try:
        output.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix='.vbios-save-', dir=output.parent) as tmp:
            rom = Path(tmp) / 'image'
            with rom.open('wb') as stream:
                stream.write(image.blob)
                stream.flush()
                os.fsync(stream.fileno())
            if report is not None:
                text = Path(tmp) / 'manifest'
                with text.open('w', encoding='utf-8') as stream:
                    json.dump(dict(manifest, output=str(output)), stream, indent=2, allow_nan=False)
                    stream.write('\n')
                    stream.flush()
                    os.fsync(stream.fileno())
            created = []
            try:
                created.append(_publish(rom, output, image.blob))
                if report is not None:
                    created.append(_publish(text, report, text.read_bytes()))
                for item in created:
                    item.close()
            except BaseException as exc:
                _raise_if_left(exc, [item.path for item in reversed(created) if not item.remove()])
                raise
    except FileExistsError as exc:
        kept = getattr(exc, 'incomplete', None)
        raise VbiosError('OUTPUT_EXISTS', f'refusing to overwrite {exc.filename}'
                         + (f'; could not remove the incomplete {kept}' if kept else '')) from exc
    except (OSError, TypeError, ValueError) as exc:
        raise VbiosError('IO_ERROR', f'cannot save ROM: {exc}') from exc
    return {'schema_version': 1, 'output': str(output), 'sha256': image.sha256,
            'manifest': None if report is None else str(report)}


_WINDOWS = os.name == 'nt'  # open files cannot be removed; others cannot remove ours


class _Created:
    """A file this save published: an exclusive copy (open until closed) or a hard link."""

    def __init__(self, path, data, source):
        self.path, self.data, self.source = path, data, source
        self.handle = self.stat = None

    def ours(self, content=True):
        """Whether path is still this file and, with content, holds exactly its bytes.

        An open copy is provably ours (POSIX keeps its inode; Windows lets nobody
        else delete or rename it); a closed copy and a hard link are compared with
        the identity recorded at close and with the private temporary source.
        """
        if self.handle is not None:
            same = _WINDOWS or os.path.samestat(os.fstat(self.handle.fileno()), os.lstat(self.path))
        else:
            same = os.path.samestat(self.stat or os.stat(self.source), os.lstat(self.path))
        return same and (not content or Path(self.path).read_bytes() == self.data)

    def close(self):
        """Close an exclusive copy; the file is closed even when this raises."""
        if self.handle is not None:
            handle, self.handle = self.handle, None
            self.stat = os.fstat(handle.fileno())
            handle.close()

    def remove(self, content=True):
        """Remove the file while it is still ours; False only when ours but not removed."""
        try:
            ours = self.ours(content)
        except FileNotFoundError:
            ours = False
        except OSError:
            ours = None
        if ours and not _WINDOWS and self.handle is not None:
            removed = _unlink(self.path)  # POSIX: unlink while the open file pins the inode
            self._close_quietly()
            return removed
        self._close_quietly()  # Windows cannot remove a file that is still open
        if ours is None:
            return False
        return _unlink(self.path) if ours else True

    def _close_quietly(self):
        try:
            self.close()
        except Exception:
            pass  # the handle is closed; a failed flush of a discarded copy does not matter


def _publish(source, target, data):
    """Create target from source without overwriting anything; return it as _Created.

    A hard link publishes the complete file at once. Without hard links (FAT/exFAT
    drives, some network shares) target is an exclusive copy kept open until the
    save closes it. A copy that fails is removed before the error is raised.
    """
    created = _Created(target, data, source)
    try:
        os.link(source, target)
        return created
    except FileExistsError:
        raise
    except OSError:
        pass
    with open(source, 'rb') as stream:
        created.handle = open(target, 'xb')
        try:
            shutil.copyfileobj(stream, created.handle)
            created.handle.flush()
            os.fsync(created.handle.fileno())
        except BaseException as exc:
            _raise_if_left(exc, [] if created.remove(content=False) else [target])
            raise
    return created


def _unlink(path):
    # Windows scanners may hold a new file briefly; retry before giving up.
    for attempt in range(5 if _WINDOWS else 1):
        try:
            os.unlink(path)
            return True
        except FileNotFoundError:
            return True
        except PermissionError:
            if attempt < 4 and _WINDOWS:
                time.sleep(0.1)
        except OSError:
            break
    return False


def _raise_if_left(exc, left):
    """Name the files this save created but could not remove in the error."""
    if not left or not isinstance(exc, OSError):
        return
    paths = ', '.join(str(path) for path in left)
    if isinstance(exc, FileExistsError):  # stays OUTPUT_EXISTS for the path that existed
        error = FileExistsError(exc.errno, exc.strerror, exc.filename)
        error.incomplete = paths
        raise error from exc
    raise OSError(exc.errno, f'{exc.strerror or exc}; could not remove the incomplete {paths}') from exc


def normalize_manifest(source, result, representation, source_label):
    """Manifest of a normalize export: the source image, the exported payload and how to re-verify it."""
    note = 'Transport export only. Deployment must bind and verify the original archival board identity.'
    if representation in ('ada-relocated-v2', 'ampere-relocated-v1'):
        recognized = 'do not' if representation == 'ada-relocated-v2' else 'may not'
        note = ('Experimental, not hardware validated. Verified only while exporting from the source ROM; '
                f'inspect and verify {recognized} recognize this payload, so re-run normalize on the source to '
                're-verify. ' + note)
    elif representation == 'turing-e0-end-v1':
        note = ('Experimental, not hardware validated. The chain ends at its last data image: the type-0x70 image '
                'and the bytes after it are dropped and two last-image flags are set. ' + note)
    return dict(schema_version=1, operation='normalize', representation=representation,
                source=str(source_label), source_sha256=source.sha256, source_size=len(source.blob),
                output_sha256=result.sha256, output_size=len(result.blob),
                archival_identity_checked=False, note=note)


def save(result, path, *, manifest=None):
    """Publish without overwrite; normalize filesystem failures to API errors."""
    try:
        return _save(result, path, manifest=manifest)
    except VbiosError:
        raise
    except (OSError, TypeError, ValueError, RuntimeError) as exc:
        raise VbiosError('IO_ERROR', f'cannot save ROM: {exc}') from exc
