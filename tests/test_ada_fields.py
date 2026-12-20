"""Ada editable fields: generated images, and reference ROMs where they are available."""
from decimal import Decimal
import hashlib
import os
from pathlib import Path
import re
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'src'))
from nvidia_vbios.editor import edit, plan
from nvidia_vbios.editor.registry import registry
from nvidia_vbios.rom import VbiosError, from_bytes, inspect_image, load, normalize
from nvidia_vbios.rom.image import backend
from nvidia_vbios.rom.tables import PROFILE_BYTES
from test_extended_fields import changed_bytes_within, curve_step, custom_registry, descriptors, fan_stop_refusals
from test_rom_formats import synthetic_blackwell, synthetic_rom

# The maximum operating temperature and the factory offsets: test_thermal_factory_fields checks their editability
# image by image, and test_advanced_fields the Advanced section (PERF_CF and LPWR).
THERMAL_FACTORY_KEYS = ('max_operating_temp_c', 'factory_gpc_offset_mhz', 'factory_memory_offset_mhz')


def checked_elsewhere(key, field):
    """True for a field whose editability another module checks image by image."""
    return (key in THERMAL_FACTORY_KEYS or field.get('section') == 'advanced' or
            key.endswith('_power_w') and '_zero_rpm_' in key)  # test_fan_zero_rpm_power, image by image


# Tested on hardware on Ada, so not experimental there; the notebook TGP, a TGP bound to override profiles and a VMIN
# tree, per-chip equation or VMIN copy stay experimental.
ADA_TESTED = re.compile(r'power_(max|min|default)_w|nvvdd_rel_(equation_)?max_mv|gpc_offset_max_mhz|nvvdd_vmin_mv|'
                        r'fan_\d+_min_(rpm|pct)|slot_power_(max|rated)_w|input_current_max_ma')


def ada_tested(field):
    """True for an Ada field that is tested on hardware (ADA_TESTED) and takes no untested path."""
    if field.get('notebook_tgp') or field.get('override_profiles') or field.get('vmin_tree') or field.get('vfe_clone'):
        return False
    return bool(ADA_TESTED.fullmatch(field['key']))

GV_HAL = ['GPC', 'XBAR', 'DRAM', 'SYS', 'HUB', 'VID', 'PWR', 'DISP', 'PCIEGEN', 'HOST']


def patched(blob, at, data):
    """Write data at the same place in every duplicate chain and repair the image checksums."""
    blob = bytearray(blob)
    parser = backend(from_bytes(bytes(blob)))
    for copy in parser.copy_offsets(at, len(data)):
        blob[copy:copy + len(data)] = data
    for start, end in parser.image_regions:
        blob[end - 1] = (blob[end - 1] - sum(blob[start:end])) & 255
    return bytes(blob)


def messages(image):
    return [d.get('message', '') for d in inspect_image(image)['diagnostics']]


def sense_profiles(blob, top=(70000, 70000), lower=(30000, 40000, 50000), input_rated=25000, first=4,
                   direct=False):
    """The override profile selection chain of the MSI RTX 4090 Suprim 95.02.3C.40.EA, at the synthetic scale.

    Selection row 0 reads the cable sense code: codes 0 and 1 vote nothing, code 2 votes lower[2] and code 3
    votes top[0]. Row 1 maps lower + top[0] to profiles first..first + 3 (4..7 on that board). The first two
    set the TGP maximum to lower[0] and lower[1], the third sets the TGP maximum and rated value to lower[2]
    and the rated value of both 12 V input thresholds to input_rated, and the last holds top (TGP maximum,
    rated). direct stores each sense entry's code as its direct profile (byte 1) instead of 0xff.
    """
    at = backend(from_bytes(blob)).profile_table()
    table = bytearray(bytes.fromhex('10 0a 05 04 07 08 01 10 09 08') + bytes(PROFILE_BYTES - 10))
    rows = ((bytes.fromhex('01 08 00 00 00'), [struct.pack('<BBIB', 1, code if direct else 0xFF, vote, code)
                                               for code, vote in enumerate((0, 0, lower[2], top[0]))]),
            (bytes.fromhex('02 00 00 00 00'), [struct.pack('<BBIB', 1, first + i, value, 0xFF)
                                               for i, value in enumerate(lower + top[:1])]),
            (bytes(5), []), (bytes(5), []))
    for k, (header, entries) in enumerate(rows):
        start = 0x0A + 0x3D * k
        table[start:start + 5] = header
        for j in range(8):
            table[start + 5 + 7 * j:start + 12 + 7 * j] = entries[j] if j < len(entries) else b'\x00\xff' + bytes(5)
    profiles = {first: [(2, lower[0])], first + 1: [(2, lower[1])],
                first + 2: [(2, lower[2]), (0x102, lower[2]), (0x109, input_rated), (0x10A, input_rated)],
                first + 3: [(2, top[0]), (0x102, top[1])]}
    for index, entries in profiles.items():
        start = 0xFE + 0x49 * index
        table[start] = 1
        for j, (selector, value) in enumerate(entries):
            struct.pack_into('<BII', table, start + 1 + 9 * j, 1, selector, value)
    return patched(blob, at, bytes(table))


def gigabyte_sense_profiles(blob):
    """The override profile table of a Gigabyte RTX 4090 image (95.02.18.C0.75, issue #32), byte for byte, with the
    base rows the user reported: TGP row 2 150/450/600 W, 12 V input thresholds (rows 9 and 10) rated 45 A and
    58 A maximum. Row 6 (no field) takes 600 W rated and maximum, its value on the corpus image of that version.

    Sense row 0 names each code as its direct profile; codes 2 and 3 vote 450 and 600 W. Row 1 maps 150, 300,
    450 and 600 W to profiles 4..7, of which 4 and 5 are disabled. Direct profiles 2 and 3 set row 6 (maximum and
    rated) and the 12 V input maxima (rows 9 and 10); threshold profiles 6 and 7 set the TGP maximum only.
    """
    parser = backend(from_bytes(blob))
    rows = parser.power_rows()
    for row, limits in ((2, (150000, 450000, 600000)), (6, (10000, 600000, 600000)), (9, (1000, 45000, 58000)),
                        (10, (1000, 45000, 58000))):
        blob = patched(blob, rows[row]['offset'] + 2, struct.pack('<III', *limits))
    table = bytearray(bytes.fromhex('10 0a 05 04 07 08 01 10 09 08') + bytes(PROFILE_BYTES - 10))
    selection = ((bytes.fromhex('01 08 00 00 00'), [struct.pack('<BBIB', 1, code, vote, code)
                                                    for code, vote in enumerate((0, 0, 450000, 600000))]),
                 (bytes.fromhex('02 00 00 00 00'), [struct.pack('<BBIB', 1, 4 + i, value, 0xFF)
                                                    for i, value in enumerate((150000, 300000, 450000, 600000))]),
                 (bytes(5), []), (bytes(5), []))
    for k, (header, entries) in enumerate(selection):
        start = 0x0A + 0x3D * k
        table[start:start + 5] = header
        for j in range(8):
            table[start + 5 + 7 * j:start + 12 + 7 * j] = entries[j] if j < len(entries) else b'\x00\xff' + bytes(5)
    for index, entries in {2: ((6, 450000), (0x106, 450000), (9, 45000), (10, 45000)),
                           3: ((6, 600000), (0x106, 600000), (9, 60000), (10, 60000)),
                           6: ((2, 450000),), 7: ((2, 600000),)}.items():
        start = 0xFE + 0x49 * index
        table[start] = 1
        for j, (selector, value) in enumerate(entries):
            struct.pack_into('<BII', table, start + 1 + 9 * j, 1, selector, value)
    return patched(blob, parser.profile_table(), bytes(table))


# Byte changes (offset in the profile table, bytes) that leave the reviewed override profile shape, and the
# FormatError message each one gives: a threshold param other than 0xff, a direct profile (sense entry byte 1)
# naming another code or a disabled profile at a code that votes, a threshold a vote selects naming a disabled
# profile, the presence gate bit of the sense row, a field 2 (minimum) entry, a used selection row 2, and a
# top-level TGP entry that differs from the base. Profiles 0..3 are disabled on these images.
SENSE_PROFILE_VARIANTS = (
    ('threshold param', 0x47 + 5 + 6, b'\x00', 'unrecognized Ada override profile selection entry'),
    ('direct profile of another code', 0x0A + 5 + 7 * 3 + 1, b'\x02',
     'unrecognized Ada override profile selection entry'),
    ('disabled direct profile at a code that votes', 0x0A + 5 + 7 * 3 + 1, b'\x03',
     'Ada override direct profile 3 at code 3 is disabled'),
    ('selected threshold names a disabled profile', 0x47 + 5 + 7 * 2 + 1, b'\x03',
     'Ada override profile threshold selected at code 2 names disabled profile 3'),
    ('presence gate', 0x0A + 2, b'\x08', 'unrecognized Ada override profile selection rows'),
    ('field 2 entry', 0xFE + 4 * 0x49 + 1 + 2, b'\x02', 'unsupported Ada override profile entry'),
    ('extra selection row', 0x0A + 2 * 0x3D, b'\x02', 'unrecognized Ada override profile selection rows'),
    ('top differs from the base', 0xFE + 7 * 0x49 + 1 + 5, b'\x00',
     'override profile 7 of the top sense level holds a TGP value other than the base table'))
# The top-level entry that differs sits on the TGP row only: the other policies' fields bind their own rows.
TOP_TGP_VARIANT = 'top differs from the base'


def fan_limits(channels, sides=('min_rpm', 'max_rpm', 'min_pct', 'max_pct')):
    """Per-channel fan limit keys, by default all four of each channel."""
    return [f'fan_{n}_{side}' for n in range(1, channels + 1) for side in sides]


def fan_curves(channels, extras, skip=()):
    """Curve point keys of the channel curves and the extra curves, except those in skip."""
    owners = [f'fan_{n}' for n in range(1, channels + 1)] + [f'fan_extra_{m}' for m in range(1, extras + 1)]
    return [key for owner in owners for k in (1, 2, 3) for unit in ('temp_c', 'rpm', 'pct')
            if (key := f'{owner}_curve_{k}_{unit}') not in skip]


def dram_points(count):
    """Keys of the intermediate memory levels whose offset bit is offered (lowest first)."""
    return [f'memory_point_{k}_follows_offset' for k in range(1, count + 1)]


def zero_rpm_temps(channels, extras):
    """Zero RPM lower/upper temperature keys of the channel entries and the extra curves."""
    owners = [f'fan_{n}' for n in range(1, channels + 1)] + [f'fan_extra_{m}' for m in range(1, extras + 1)]
    return [f'{owner}_zero_rpm_{side}_temp_c' for owner in owners for side in ('low', 'high')]


class AdaPowerTests(unittest.TestCase):
    def test_every_power_variant_writes_the_tgp_row_in_both_chains(self):
        for variant in (0x53, 0x5B, 0x4B):
            with self.subTest(variant=variant):
                image = from_bytes(synthetic_rom(copies=2, power_variant=variant))
                parser = backend(image)
                tgp = parser.power_rows()[parser.tgp_index]
                result = edit(image, {'power_max_w': 100, 'power_default_w': 80, 'power_min_w': 20})
                self.assertTrue(result.manifest['integrity']['valid'])
                changed_bytes_within(self, image, result, [at for o in (2, 6, 10)
                                                           for at in parser.copy_offsets(tgp['offset'] + o, 4)])
                row = backend(result.image).power_rows()[2]
                self.assertEqual((row['minimum_raw'], row['default_raw'], row['maximum_raw']), (20000, 80000, 100000))
                self.assertEqual(edit(result.image, {'power_max_w': 70, 'power_default_w': 70,
                                                     'power_min_w': 30}).blob, image.blob)

    def test_hardware_tested_fields_are_not_experimental_on_every_ada_board(self):
        reference = descriptors(from_bytes(synthetic_rom()))
        other = descriptors(from_bytes(synthetic_rom(version=b'95.07.47.00.20')))
        for key in ('power_max_w', 'power_min_w', 'power_default_w', 'nvvdd_rel_max_mv', 'nvvdd_rel_equation_max_mv'):
            for fields in (reference, other):
                with self.subTest(key=key):
                    self.assertNotIn('experimental', fields[key])
                    self.assertTrue(fields[key]['editable'])
                    self.assertIn('tested on hardware', fields[key]['reason'])
                    self.assertFalse(fields[key]['reason'].startswith('experimental'))
        self.assertIn('RTX 4090', reference['power_max_w']['reason'])
        # The floor ran with those edits; the runtime minimum is not claimed known.
        self.assertIn('with the board power edits (an RTX 2000 Ada, where the NVML minimum equals the stored value',
                      reference['power_min_w']['reason'])
        self.assertIn('the runtime minimum remain unknown', reference['power_min_w']['reason'])
        self.assertIn('1100 mV REL ceiling', reference['nvvdd_rel_equation_max_mv']['reason'])

    def test_notebook_header_names_row_2(self):
        image = from_bytes(synthetic_rom(copies=2, notebook=True))
        fields = descriptors(image)
        self.assertEqual([fields[k]['current'] for k in ('power_min_w', 'power_default_w', 'power_max_w')], [30, 70, 70])
        self.assertTrue(fields['power_max_w']['experimental'])
        self.assertIn('notebook', fields['power_max_w']['reason'])
        self.assertEqual(backend(edit(image, {'power_max_w': 90}).image).power_rows()[2]['maximum_raw'], 90000)

    def test_tgp_identity_gates(self):
        blob = synthetic_rom(copies=2)
        parser = backend(from_bytes(blob))
        table, row = parser.pointer('P', 0x2C), parser.power_rows()[2]['offset']
        cases = ((parser.pointer('P', 0x3C) + 7, b'\xf6', 'total board power channel'),
                 (row + 1, b'\x01', 'total board power channel'),
                 (row, b'\x11', 'unknown identity, units'),
                 (table + 10, b'\xff', 'TGP policy index exceeds'),
                 (table + 2, b'\x5a', 'unvalidated 3x power table variant'))
        for at, data, message in cases:
            with self.subTest(message=message, at=at):
                image = from_bytes(patched(blob, at, data))
                self.assertTrue(inspect_image(image)['integrity']['valid'])
                self.assertNotIn('power_max_w', descriptors(image))
                self.assertTrue(any(message in m for m in messages(image)), messages(image))
                with self.assertRaises(VbiosError) as exc:
                    edit(image, {'power_max_w': 90})
                self.assertEqual(exc.exception.code, 'UNKNOWN_FIELD')

    def test_unpadded_data_image_keeps_fields_read_only(self):
        blob = bytearray(synthetic_rom(copies=2))
        parser = backend(from_bytes(bytes(blob)))
        image_end = parser.owner(parser.pointer('P', 0x2C), 1)['end']
        image = from_bytes(patched(blob, image_end - 8, b'\x00'))
        self.assertTrue(inspect_image(image)['integrity']['valid'])
        self.assertFalse(any(f['editable'] for f in inspect_image(image)['fields']))
        self.assertTrue(any('checksum padding' in m for m in messages(image)))


class AdaNotebookBaseTests(unittest.TestCase):
    KEY = 'notebook_base_tgp_w'

    def fixture(self, *, variant=0x5B, notebook=True, base=105000, copies=2):
        blob = synthetic_rom(copies=copies, power_variant=variant, notebook=notebook)
        p = backend(from_bytes(blob))
        row = p.power_rows()[2]['offset']
        blob = patched(blob, p.pointer('P', 0x2C) + 38, b'\x02')
        blob = patched(blob, row + 2, struct.pack('<III', 5000, 80000, 125000))
        blob = patched(blob, row + 34, bytes.fromhex('02 2b 07 85 0f 80 10 01'))
        if variant == 0x5B:
            blob = patched(blob, row + 87, struct.pack('<I', base))
        return from_bytes(blob)

    def test_only_the_reviewed_extended_notebook_policy_exposes_the_base(self):
        image = self.fixture()
        f = descriptors(image)[self.KEY]
        self.assertEqual((f['current'], f['bounds']['minimum'], f['bounds']['maximum']), (105, 80, 125))
        self.assertTrue(all(f[k] for k in ('editable', 'experimental', 'opt_in', 'notebook_tgp')))
        self.assertEqual((f['units'], f['stored_units'], f['ordering_group']), ('W', 'mW', 'board-power'))
        self.assertFalse(any(item['set_tested'] for item in f['evidence']))
        self.assertIn('inferred', f['reason'])
        from nvidia_vbios.gui.presentation import notebook_notes, row_title
        for language, label in [('en', 'Notebook base TGP'), ('es', 'TGP base del portátil')]:
            self.assertEqual(row_title(f, language), (label, True))
            note, = notebook_notes(f, 'ada', language)
            self.assertIn('Ada', note)
            self.assertNotIn('5090', note)
        for base in (80000, 125000):
            self.assertEqual(descriptors(self.fixture(base=base))[self.KEY]['current'], base / 1000)
        for kwargs in ({'variant': 0x53}, {'variant': 0x4B}, {'notebook': False},
                       {'base': 0}, {'base': 79999}, {'base': 125001}):
            with self.subTest(kwargs=kwargs):
                self.assertNotIn(self.KEY, descriptors(self.fixture(**kwargs)))
        p = backend(image)
        row = p.power_rows()[2]['offset']
        for offset in (p.pointer('P', 0x2C) + 38, row + 34, row + 66, row + 83):
            with self.subTest(offset=offset):
                changed = from_bytes(patched(image.blob, offset, b'\x03'))
                self.assertNotIn(self.KEY, descriptors(changed))
        self.assertNotIn(self.KEY, descriptors(from_bytes(sense_profiles(image.blob))))
        self.assertNotIn('runtime_power_limit_unlock', descriptors(image))

    def test_exact_copies_reversible_joint_edit_and_extension_guard(self):
        for copies in (1, 2):
            image = self.fixture(copies=copies)
            p = backend(image)
            at = p.power_rows()[2]['offset'] + 87
            offsets = p.copy_offsets(at, 4)
            self.assertEqual(len(offsets), copies)
            edited = edit(image, {self.KEY: '100.125'})
            self.assertTrue(edited.manifest['integrity']['valid'])
            self.assertEqual(edited.blob, patched(image.blob, at, struct.pack('<I', 100125)))
            self.assertEqual(edit(edited.image, {self.KEY: 105}).blob, image.blob)
            joint = edit(image, {'power_max_w': 130, self.KEY: 128, 'power_default_w': 110})
            self.assertEqual(descriptors(joint.image)[self.KEY]['current'], 128)
            self.assertEqual(edit(joint.image, {self.KEY: 105, 'power_default_w': 80, 'power_max_w': 125}).blob,
                             image.blob)
            raised = edit(image, {'power_max_w': 175})
            self.assertEqual(descriptors(raised.image)[self.KEY]['current'], 105)
            lower = edit(image, {'power_max_w': 90})
            self.assertNotIn(self.KEY, descriptors(lower.image))
            self.assertEqual(edit(lower.image, {'power_max_w': 125}).blob, image.blob)
        for binding, key, error in ((custom_registry(self.KEY, (at,)), self.KEY, 'INVALID_FIELD_EVIDENCE'),
                                    (custom_registry('alias', offsets), 'alias', 'PRESERVED_FIELD_CHANGED')):
            with self.assertRaises(VbiosError) as exc:
                edit(image, {key: 99}, field_registry=binding)
            self.assertEqual(exc.exception.code, error)

    def test_import_holds_the_ada_base_and_ceiling_together_until_opted_in(self):
        from nvidia_vbios.editor import import_fields
        image = self.fixture()
        donor = edit(image, {'power_max_w': 140, self.KEY: 135}).image
        report, _ = import_fields(image, donor, ['power'])
        self.assertEqual(report['changes'], {})
        report, result = import_fields(image, donor, ['power'], include_opt_in=True)
        self.assertEqual(report['changes'], {'power_max_w': 140, self.KEY: 135})
        self.assertEqual(result.blob, donor.blob)

    def test_limits_are_checked_against_the_result(self):
        image = self.fixture()
        for changes, bounds in (({self.KEY: 79}, (80, 125)), ({self.KEY: 126}, (80, 125)),
                                ({self.KEY: 90, 'power_default_w': 95}, (95, 125)),
                                ({self.KEY: 120, 'power_max_w': 110}, (80, 110))):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(image, changes)
            self.assertEqual((exc.exception.code, exc.exception.details['field']), ('OUT_OF_BOUNDS', self.KEY))
            reported = exc.exception.details['bounds']
            self.assertEqual((reported['minimum'], reported['maximum']), bounds)


class AdaShortPowerTableTests(unittest.TestCase):
    """30/2c/4b: rows are matched as the 0x53 rows they truncate; other header/entry pairs stay refused."""

    def test_truncated_rows_match_the_same_policies_and_a_changed_byte_does_not(self):
        full = backend(from_bytes(synthetic_rom(copies=2, policies=True, power_variant=0x53)))
        short_blob = synthetic_rom(copies=2, policies=True, power_variant=0x4B)
        short = backend(from_bytes(short_blob))
        self.assertEqual(short.power_entry_size if short.power_rows() else None, 0x4B)
        for role in ('slot_power', 'slot_current', 'input_current_0', 'input_current_1', 'nvvdd_power',
                     'nvvdd_current'):
            with self.subTest(role=role):
                found, reference = short.ada_policy(role), full.ada_policy(role)
                self.assertIsNotNone(found)
                self.assertEqual((found['vbios_row_index'], found['immutable_row_sha256']),
                                 (reference['vbios_row_index'], reference['immutable_row_sha256']))
        row = short.ada_policy('slot_power')['offset']
        for at in (14, 41, 0x4A):
            changed = bytearray(short_blob)
            for copy in short.copy_offsets(row + at, 1):
                changed[copy] ^= 0x40
            with self.subTest(byte=at):
                self.assertIsNone(backend(from_bytes(bytes(changed))).ada_policy('slot_power'))

    def test_other_header_and_entry_pairs_are_refused(self):
        for header, entry in ((0x2C, 0x53), (0x34, 0x4B), (0x32, 0x4B)):
            blob = bytearray(synthetic_rom(power_variant=0x4B))
            parser = backend(from_bytes(bytes(blob)))
            at = parser.pointer('P', 0x2C)
            blob[at + 1:at + 3] = bytes((header, entry))
            with self.subTest(header=header, entry=entry), self.assertRaisesRegex(Exception, 'unvalidated 3x power'):
                backend(from_bytes(bytes(blob))).power_rows()


class AdaPolicyTests(unittest.TestCase):
    def setUp(self):
        self.blob = synthetic_rom(copies=2, policies=True)
        self.image = from_bytes(self.blob)
        self.parser = backend(self.image)
        self.rows = self.parser.power_rows()

    def test_policy_rows_by_shape_and_channel(self):
        fields = descriptors(self.image)
        expected = {'slot_power_rated_w': 66, 'slot_power_max_w': 66, 'slot_current_threshold_rated_ma': 8250,
                    'slot_current_threshold_max_ma': 8250, 'input_current_rated_ma': 30000,
                    'input_current_max_ma': 30000, 'nvvdd_power_threshold_rated_w': 125.983,
                    'nvvdd_power_threshold_max_w': 125.983}
        for key, value in expected.items():
            with self.subTest(key=key):
                self.assertEqual(fields[key]['current'], value)
                self.assertTrue(fields[key]['editable'])
                # The slot power (RTX 2000 Ada) and the 12 V input ceiling (Gigabyte RTX 4090, issue #37) are tested
                # on hardware; the other thresholds stay experimental.
                self.assertEqual(fields[key].get('experimental', False),
                                 not (key.startswith('slot_power') or key == 'input_current_max_ma'))
                # Class-5 hardware thresholds (slot current, 12 V input, NVVDD power) are opt-in.
                threshold = 'threshold' in key or key.startswith('input_current')
                self.assertEqual(fields[key].get('opt_in', False), threshold)
                self.assertEqual(fields[key].get('policy_class'), 'hardware-threshold' if threshold else None)
                self.assertNotIn('same_channel_rows', fields[key])
        self.assertEqual(fields['input_current_rated_ma']['policy_indices'], [9, 10])
        self.assertEqual(fields['slot_power_rated_w']['bounds'], dict(fields['slot_power_rated_w']['bounds'],
                                                                      minimum=1, maximum=66))
        ocp = fields['nvvdd_output_ocp_max_ma']
        self.assertEqual((ocp['current'], ocp['editable']), (108000, False))
        self.assertIn('unproven', ocp['reason'])

    def test_policy_edits_write_their_rows_in_both_chains(self):
        changes = {'slot_power_max_w': 80, 'slot_power_rated_w': 75, 'input_current_max_ma': 35000,
                   'input_current_rated_ma': 32000, 'slot_current_threshold_max_ma': 9000,
                   'slot_current_threshold_rated_ma': 8500, 'nvvdd_power_threshold_max_w': 150,
                   'nvvdd_power_threshold_rated_w': 140}
        result = edit(self.image, changes)
        self.assertTrue(result.manifest['integrity']['valid'])
        expected = {5: (75000, 80000), 8: (8500, 9000), 9: (32000, 35000), 10: (32000, 35000), 16: (140000, 150000)}
        for index, (before, after) in enumerate(zip(self.rows, backend(result.image).power_rows())):
            if index in expected:
                self.assertEqual((after['default_raw'], after['maximum_raw']), expected[index])
                self.assertEqual(after['minimum_raw'], before['minimum_raw'])
            else:
                self.assertEqual(after, before)
        changed_bytes_within(self, self.image, result, [at for i in expected for o in (6, 10)
                                                        for at in self.parser.copy_offsets(self.rows[i]['offset'] + o, 4)])
        self.assertEqual(result.manifest['preservation']['changed_rated_defaults'],
                         sorted(k for k in changes if 'rated' in k))
        original = {key: descriptors(self.image)[key]['current'] for key in changes}
        self.assertEqual(edit(result.image, original).blob, self.image.blob)

    def test_joint_order_and_rated_exceptions_are_enforced(self):
        for changes in ({'slot_power_rated_w': 90}, {'slot_power_rated_w': 90, 'slot_power_max_w': 80},
                        {'input_current_rated_ma': 31000}, {'nvvdd_power_threshold_max_w': 100}):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(self.image, changes)
            self.assertEqual(exc.exception.code, 'OUT_OF_BOUNDS')
        # A rated exception covers only its own rows, not the NVVDD current row.
        from nvidia_vbios.editor.registry import slot_power
        other = tuple(self.parser.copy_offsets(self.rows[13]['offset'] + 6, 4))
        with self.assertRaises(VbiosError) as exc:
            edit(self.image, {'slot_power_rated_w': 60, 'alias': 100},
                 field_registry=custom_registry('alias', other, include=(slot_power,)))
        self.assertEqual(exc.exception.code, 'FACTORY_DEFAULT_CHANGED')

    def test_shape_channel_and_equal_thresholds_gate_the_fields(self):
        slot, channels = self.rows[5]['offset'], self.parser.pointer('P', 0x3C) + 6
        cases = (('parameter byte', slot + 20, b'\x01', ('slot_power_rated_w',), ('slot_current_threshold_rated_ma',)),
                 ('slot channel', channels + 26 * 4 + 1, b'\xfe', ('slot_power_rated_w', 'slot_current_threshold_rated_ma'),
                  ('input_current_rated_ma',)),
                 ('second slot shape', self.rows[7]['offset'], bytes((4, 4)), ('slot_power_rated_w',),
                  ('slot_current_threshold_rated_ma',)),
                 ('extended entry bytes', slot + 0x53, b'\x01', ('slot_power_rated_w',), ('input_current_rated_ma',)))
        for name, at, data, absent, present in cases:
            with self.subTest(case=name):
                blob = self.blob
                if name == 'second slot shape':
                    blob = patched(blob, at + 41, b'\x01')
                fields = descriptors(from_bytes(patched(blob, at, data)))
                for key in absent:
                    self.assertNotIn(key, fields)
                for key in present:
                    self.assertTrue(fields[key]['editable'])
        fields = descriptors(from_bytes(patched(self.blob, self.rows[10]['offset'] + 10, struct.pack('<I', 31000))))
        self.assertIsNone(fields['input_current_max_ma']['current'])
        self.assertFalse(fields['input_current_max_ma']['editable'])
        self.assertIn('different values', fields['input_current_max_ma']['reason'])
        self.assertEqual((fields['input_current_rated_ma']['current'], fields['input_current_rated_ma']['bounds']['maximum']),
                         (30000, 30000))

    def test_second_row_of_the_same_class_on_the_channel_keeps_both_values_read_only(self):
        # Row 17 as the RTX 4060 stores it: class 5 mW on the NVVDD power channel 18,
        # parameter byte 0 = 4, another shape, 1/100/100 W.
        at = self.rows[17]['offset']
        blob = patched(self.blob, at, bytes((0x05, 0x12)) + struct.pack('<III', 1000, 100000, 100000))
        image = from_bytes(patched(blob, at + 14, b'\x04'))
        fields = descriptors(image)
        for key in ('nvvdd_power_threshold_max_w', 'nvvdd_power_threshold_rated_w'):
            with self.subTest(key=key):
                field = fields[key]
                self.assertEqual((field['current'], field['editable']), (125.983, False))
                self.assertEqual(field['same_channel_rows'], [{'row': 17, 'parameter_byte_0': 4, 'minimum': 1000,
                                                               'rated': 100000, 'maximum': 100000, 'units': 'mW'}])
                self.assertIn('row 17 (parameter byte 0 = 4, rated 100 W, maximum 100 W) is another hardware '
                              'threshold', field['reason'])
                with self.assertRaises(VbiosError):
                    edit(image, {key: 130})
        # The other policies keep their fields; a class-5 mA row would not block the mW threshold.
        self.assertTrue(fields['slot_current_threshold_rated_ma']['editable'])
        self.assertTrue(fields['input_current_rated_ma']['editable'])
        other_unit = descriptors(from_bytes(patched(blob, at, b'\x15')))
        self.assertTrue(other_unit['nvvdd_power_threshold_rated_w']['editable'])

    def test_undecoded_profiles_keep_policy_fields_read_only(self):
        image = from_bytes(patched(self.blob, self.parser.pointer('P', 0xF4) + 0xFE, b'\x01'))
        fields = descriptors(image)
        self.assertNotIn('power_max_w', fields)
        changes = {'slot_power_rated_w': 60, 'input_current_rated_ma': 29000, 'nvvdd_power_threshold_rated_w': 120,
                   'slot_current_threshold_max_ma': 9000}
        for key, value in changes.items():
            with self.subTest(key=key):
                field = fields[key]
                self.assertIsNotNone(field['current'])
                self.assertFalse(field['editable'])
                self.assertIn('override profiles do not decode', field['reason'])
                with self.assertRaises(VbiosError):
                    edit(image, {key: value})

    def test_ada_input_thresholds_use_threshold_labels_and_blackwell_keeps_limit(self):
        from nvidia_vbios.gui.presentation import field_label, row_title
        ada_fields = descriptors(self.image)
        blackwell = {'key': 'input_current_rated_ma'}
        self.assertEqual(field_label(ada_fields['input_current_rated_ma']),
                         '12 V input current threshold, rated (advanced)')
        self.assertEqual(field_label(ada_fields['input_current_max_ma'], 'es'),
                         'Techo del umbral de corriente de entrada de 12 V (avanzado)')
        self.assertEqual(field_label(blackwell), '12 V input current limit, rated')
        # The badge follows the flag: the rated threshold stays experimental, the ceiling is tested (issue #37).
        self.assertEqual([row_title(ada_fields[k], 'es')[1] for k in ('input_current_rated_ma', 'input_current_max_ma')],
                         [True, False])

    def test_ampere_and_blackwell_offer_no_ada_policy_fields(self):
        for blob in (synthetic_rom(family='ampere'), synthetic_blackwell()):
            fields = descriptors(from_bytes(blob))
            self.assertFalse(any('threshold' in key for key in fields))
            self.assertFalse(any('equation_kind' in f and f['editable'] for f in fields.values()))


class AdaSenseProfileTests(unittest.TestCase):
    """Override profiles picked by the 16-pin cable sense inputs (P+0xF4), on a synthetic image."""

    def setUp(self):
        self.blob = sense_profiles(synthetic_rom(copies=2, policies=True))
        self.image = from_bytes(self.blob)
        self.parser = backend(self.image)

    def test_profiles_and_selection_decode(self):
        profiles = self.parser.power_profiles()
        self.assertEqual([p['index'] for p in profiles], [4, 5, 6, 7])
        self.assertEqual([(e['policy'], e['field'], e['value_raw']) for e in profiles[2]['entries']],
                         [(2, 'maximum', 50000), (2, 'default', 50000), (9, 'default', 25000), (10, 'default', 25000)])
        self.assertEqual(self.parser.profile_selection(), {0: None, 1: None, 2: 6, 3: 7})
        self.assertEqual([p['index'] for p in self.parser.matching_power_profiles()], [7])
        self.assertEqual(self.parser.top_power_profile()['selection_power_raw'], 70000)

    def test_direct_profiles_that_row_1_also_applies_decode_the_same(self):
        # A Gigabyte RTX 4090 image (95.02.18.C0.75) stores each sense entry's code as its direct profile (byte 1),
        # which the firmware applies before row 1. With row 1 on profiles 0..3, codes 2 and 3 get the same profile
        # either way, so the selection and the power fields are those of 0xff, and an edit keeps the bytes.
        base = synthetic_rom(copies=2, policies=True)
        stored, direct = (from_bytes(sense_profiles(base, first=0, direct=flag)) for flag in (False, True))
        self.assertEqual(backend(direct).profile_selection(), {0: None, 1: None, 2: 2, 3: 3})
        self.assertFalse(inspect_image(direct)['diagnostics'])
        changes = {'power_max_w': 90, 'power_default_w': 80}
        expected, at = edit(stored, changes).blob, backend(stored).profile_table()
        for code in range(4):
            expected = patched(expected, at + 0x0A + 5 + 7 * code + 1, bytes([code]))
        self.assertEqual(edit(direct, changes).blob, expected)

    def test_power_fields_write_the_top_profile_with_the_base_and_lower_levels_bound_them(self):
        fields = descriptors(self.image)
        bounds = {k: (fields[k]['bounds']['minimum'], fields[k]['bounds']['maximum'])
                  for k in ('power_max_w', 'power_default_w', 'power_min_w', 'input_current_rated_ma')}
        self.assertEqual(bounds, {'power_max_w': (70, 2147483.647), 'power_default_w': (50, 70),
                                  'power_min_w': (1, 50), 'input_current_rated_ma': (25000, 30000)})
        self.assertFalse(inspect_image(self.image)['diagnostics'])
        for key in ('power_max_w', 'power_default_w', 'power_min_w'):
            self.assertTrue(fields[key]['editable'] and fields[key]['experimental'], key)
            self.assertEqual(fields[key]['override_profiles']['top_profile'], 7)
        self.assertIn('600 W', fields['power_max_w']['reason'])
        self.assertIn('input_current_rated_ma', fields['power_max_w']['reason'])
        self.assertIn('override profile 6', fields['input_current_rated_ma']['reason'])
        self.assertIn('the other profiles (4, 5, 6; only 6 is selected, at code 2) keep their own limits',
                      fields['power_max_w']['reason'])
        # Profile 6 holds only the rated value of the 12 V input thresholds: the ceiling names it as such.
        self.assertIn('override profile 6 replaces the rated value with 25000 mA, so this ceiling stays at or above',
                      fields['input_current_max_ma']['reason'])
        self.assertNotIn('replaces this value', fields['input_current_max_ma']['reason'])
        self.assertIn('override profile 6 replaces this value with 25000 mA, so it stays at or above',
                      fields['input_current_rated_ma']['reason'])
        row = self.parser.power_rows()[2]['offset']
        top = {e['field']: e['value_offset'] for e in self.parser.top_power_profile()['entries']}
        result = edit(self.image, {'power_max_w': 90, 'power_default_w': 80})
        changed_bytes_within(self, self.image, result, [at for o in (row + 6, row + 10, top['maximum'], top['default'])
                                                        for at in self.parser.copy_offsets(o, 4)])
        after = backend(result.image)
        self.assertEqual(after.profile_selection(), {0: None, 1: None, 2: 6, 3: 7})
        self.assertEqual([p['index'] for p in after.matching_power_profiles()], [7])
        self.assertEqual(after.power_profiles()[:3], self.parser.power_profiles()[:3])
        self.assertEqual(edit(result.image, {'power_max_w': 70, 'power_default_w': 70}).blob, self.blob)
        # Profiles 4 and 5 (30 and 40 W) are selected by no sense code: as upper bounds they count twice (60 and
        # 80 W), so profile 6 (50 W, code 2) caps the floor.
        for changes in ({'power_max_w': 69}, {'power_default_w': 49}, {'power_min_w': 51},
                        {'input_current_rated_ma': 24999}):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(self.image, changes)
            self.assertEqual(exc.exception.code, 'OUT_OF_BOUNDS')

    def test_lower_level_profiles_change_only_through_canonical_bindings(self):
        profiles = {p['index']: p for p in self.parser.power_profiles()}
        for index in (6, 7):
            at = tuple(self.parser.copy_offsets(profiles[index]['entries'][0]['value_offset'], 4))
            with self.subTest(profile=index), self.assertRaises(VbiosError) as exc:
                edit(self.image, {'alias': 60}, field_registry=custom_registry('alias', at))
            self.assertEqual((exc.exception.code, str(exc.exception)),
                             ('PRESERVED_FIELD_CHANGED', 'power profile defaults and selectors must be preserved'))

    def test_other_profile_shapes_fail_closed(self):
        at = self.parser.profile_table()
        for name, offset, data, message in SENSE_PROFILE_VARIANTS:
            with self.subTest(name=name):
                image = from_bytes(patched(self.blob, at + offset, data))
                fields = descriptors(image)
                self.assertNotIn('power_max_w', fields)
                self.assertTrue(any(message in m for m in messages(image)), messages(image))
                field = fields['input_current_rated_ma']
                self.assertEqual(field['editable'], name == TOP_TGP_VARIANT)
                if name != TOP_TGP_VARIANT:
                    self.assertIn('override profiles do not decode', field['reason'])
                with self.assertRaises(VbiosError) as exc:
                    edit(image, {'power_max_w': 90})
                self.assertEqual(exc.exception.code, 'UNKNOWN_FIELD')


    def test_lower_level_maximum_below_the_base_rated_value_does_not_hide_the_fields(self):
        # Profile 6 (code 2) replaces the TGP maximum with 50 W and leaves the rated value (70 W) to the base. How
        # the firmware treats rated > max there is not analysed: the editor names it and leaves the choice to the
        # user, as 0.1.41 did, instead of hiding the power fields.
        at = self.parser.profile_table()
        row = bytearray(0x49)
        row[0] = 1
        for j, (selector, value) in enumerate(((2, 50000), (0x109, 25000), (0x10A, 25000))):
            struct.pack_into('<BII', row, 1 + 9 * j, 1, selector, value)
        image = from_bytes(patched(self.blob, at + 0xFE + 6 * 0x49, bytes(row)))
        self.assertEqual(inspect_image(image)['diagnostics'], [])
        fields = descriptors(image)
        for key, bounds in {'power_max_w': (70, 2147483.647), 'power_default_w': (30, 70),
                            'power_min_w': (1, 50)}.items():
            with self.subTest(key=key):
                self.assertTrue(fields[key]['editable'])
                self.assertEqual((fields[key]['bounds']['minimum'], fields[key]['bounds']['maximum']), bounds)
        self.assertIn('override profile 6 sets the TGP maximum to 50 W at its sense level',
                      fields['power_default_w']['reason'])

    def test_lower_profile_values_outside_the_stored_range_fail_closed(self):
        # A lower-level value the stored base value could not be requested again with (no image has one): profile
        # 4, which no sense code selects, bounds the floor with twice its value (28 W, below the stored 30 W).
        at = self.parser.profile_table()
        tgp = from_bytes(patched(self.blob, at + 0xFE + 4 * 0x49 + 1 + 5, struct.pack('<I', 14000)))
        fields = descriptors(tgp)
        self.assertNotIn('power_max_w', fields)
        self.assertTrue(any('override profile 4 of a lower cable sense level holds a TGP value outside' in m
                            for m in messages(tgp)), messages(tgp))
        self.assertTrue(fields['input_current_rated_ma']['editable'])
        current = from_bytes(patched(self.blob, at + 0xFE + 6 * 0x49 + 1 + 2 * 9 + 5, struct.pack('<I', 31000)))
        fields = descriptors(current)
        self.assertTrue(fields['power_max_w']['editable'])
        for key in ('input_current_rated_ma', 'input_current_max_ma'):
            self.assertFalse(fields[key]['editable'], key)
            self.assertIn('override profile 6 of a lower cable sense level holds a value outside the stored range',
                          fields[key]['reason'])


class AdaDirectAndThresholdProfileTests(unittest.TestCase):
    """Direct and threshold profiles applied together at one sense level (issue #32), on a synthetic image."""
    # SHA-256 of the 1422-byte profile table the user posted.
    TABLE_SHA256 = '09b28243ffe8ac33772e95ca4edf1cef0eefae90f3f1a8f8d173c1fb1883509a'

    def setUp(self):
        self.blob = gigabyte_sense_profiles(synthetic_rom(copies=2, policies=True))
        self.image = from_bytes(self.blob)
        self.parser = backend(self.image)

    def test_table_and_selection_decode(self):
        at = self.parser.profile_table()
        self.assertEqual(hashlib.sha256(self.blob[at:at + PROFILE_BYTES]).hexdigest(), self.TABLE_SHA256)
        self.assertEqual([p['index'] for p in self.parser.power_profiles()], [2, 3, 6, 7])
        self.assertEqual(self.parser.profile_selection(), {0: None, 1: None, 2: 6, 3: 7})
        self.assertEqual(self.parser.profile_levels(), {0: (), 1: (), 2: (2, 6), 3: (3, 7)})
        self.assertEqual([(p['index'], p['selected_by']) for p in self.parser.top_power_profiles()],
                         [(3, 'direct'), (7, 'threshold')])
        self.assertEqual(self.parser.top_power_profile()['index'], 7)
        self.assertEqual([p['index'] for p in self.parser.matching_power_profiles()], [7])
        self.assertFalse(inspect_image(self.image)['diagnostics'])

    def test_power_fields_bind_profile_7_and_the_other_reached_profiles_bound_them(self):
        fields = descriptors(self.image)
        # A lower level that replaces a maximum but not the rated value (profile 6 TGP, profile 2 input current)
        # does not bound the base rated value: the firmware's handling of rated > max is not analysed.
        # The 12 V input ceiling shows profile 3's 60 A, the value in force at the top level (see below).
        expected = {'power_max_w': (600, 450, 2147483.647), 'power_default_w': (450, 150, 600),
                    'power_min_w': (150, 1, 450), 'input_current_rated_ma': (45000, 1000, 58000),
                    'input_current_max_ma': (60000, 45000, 2147483647)}
        for key, (current, low, high) in expected.items():
            with self.subTest(key=key):
                field = fields[key]
                self.assertEqual((field['current'], field['bounds']['minimum'], field['bounds']['maximum']),
                                 (current, low, high))
                self.assertTrue(field['editable'])
        self.assertEqual(fields['power_max_w']['override_profiles'],
                         {'top_profile': 7, 'top_sense_code': 3, 'top_sense_level_w': 600,
                          'top_sense_level_basis': 'inferred', 'other_profiles': [2, 6], 'top_direct_profile': 3})
        reason = fields['power_max_w']['reason']
        # Row 6 has no field on this synthetic image (on the corpus image connector_1_power_* write it).
        for text in ('direct profile 3 (sense entry byte 1), which sets other limits (rows 6, 9 and 10) that '
                     'input_current_max_ma writes with their base rows; its entries on row 6 are kept as stored',
                     'the other profiles (6; 6 is selected, at code 2) keep their own limits',
                     'from below only: it has no upper bound but the encoding',
                     'override profile 7, used at the top level (code 3, most likely a 600 W cable; inferred, not '
                     'tested), holds the same value and is written with it',
                     'may also limit, though whether they bind is not known',
                     'raise input_current_rated_ma (opt-in) with it',
                     'override profile 2 sets their maximum to 45 A at its lower sense level',
                     'not known (not analysed) and the editor leaves it to you'):
            self.assertIn(text, reason)
        self.assertNotIn('may limit first', reason)
        # Profile 7 holds no TGP rated entry: power_default_w writes the base alone and says so.
        reason = fields['power_default_w']['reason']
        self.assertIn('override profile 7, used at the top level (code 3, most likely a 600 W cable; inferred, not '
                      'tested), holds no TGP rated entry, so the base value applies there', reason)
        self.assertNotIn('holds the same value', reason)
        self.assertIn('override profile 6 sets the TGP maximum to 450 W at its sense level', reason)
        self.assertIn('the editor leaves it to you', reason)
        # At code 3 direct profile 3 raises the 12 V input maximum to 60 A (base 58 A), and at code 2 profile 2 sets
        # 45 A, so the base ceiling is in force at no level: the field writes it with profile 3's entries.
        field = fields['input_current_max_ma']
        self.assertTrue(field['opt_in'])
        self.assertNotIn('experimental', field)
        self.assertEqual(field['stored_base_maximum'], 58000)
        for text in ('at a lower cable sense level override profile 2 replaces this value with 45000 mA',
                     'at the top cable sense level (code 3) override profile 3 replaces the base ceiling (58000 mA) '
                     'with this value: the edit writes both, so they end equal',
                     'the base ceiling is in force at no other level either',
                     'more current through the 16-pin cable and connector than their rating'):
            self.assertIn(text, field['reason'])
        self.assertIn('override profile 2 sets the ceiling to 45000 mA', fields['input_current_rated_ma']['reason'])
        self.assertIn('the editor leaves it to you', fields['input_current_rated_ma']['reason'])
        self.assertIn('above the base ceiling (58000 mA) it needs input_current_max_ma in the same edit',
                      fields['input_current_rated_ma']['reason'])
        from nvidia_vbios.gui.presentation import sense_profile_notes
        notes = sense_profile_notes(fields['power_max_w'], list(fields.values()))
        self.assertIn('If the power stops short, raise it too', notes[2])

    def test_power_max_edit_writes_the_base_and_profile_7_in_both_chains(self):
        result = edit(self.image, {'power_max_w': 800})
        offsets = [at for o in (self.parser.power_rows()[2]['maximum_offset'],
                                self.parser.top_power_profile()['entries'][0]['value_offset'])
                   for at in self.parser.copy_offsets(o, 4)]
        changed = {i for i, (a, b) in enumerate(zip(self.blob, result.blob)) if a != b}
        checksums = {end - 1 for _, end in self.parser.image_regions}
        # 600000 -> 800000 changes three bytes of each value; one checksum byte per chain.
        self.assertEqual(len(changed), 14)
        self.assertEqual(changed - checksums, {at + k for at in offsets for k in range(3)})
        after = backend(result.image)
        self.assertEqual(descriptors(result.image)['power_max_w']['current'], 800)
        self.assertEqual(after.profile_levels(), self.parser.profile_levels())
        self.assertEqual([p for p in after.power_profiles() if p['index'] != 7],
                         [p for p in self.parser.power_profiles() if p['index'] != 7])
        self.assertEqual(edit(result.image, {'power_max_w': 600}).blob, self.blob)
        rated = edit(self.image, {'input_current_rated_ma': 40000})
        self.assertEqual(backend(rated.image).power_profiles(), self.parser.power_profiles())
        # Above the maxima profiles 6 and 2 set at code 2: allowed, the base rated values alone change.
        tgp, inputs = self.parser.power_rows()[2], [self.parser.power_rows()[i] for i in (9, 10)]
        raised = edit(self.image, {'power_default_w': 550, 'input_current_rated_ma': 52000})
        changed_bytes_within(self, self.image, raised, [
            at for o in [tgp['maximum_offset'] - 4] + [r['maximum_offset'] - 4 for r in inputs]
            for at in self.parser.copy_offsets(o, 4)])
        self.assertEqual(backend(raised.image).power_profiles(), self.parser.power_profiles())
        self.assertEqual(edit(raised.image, {'power_default_w': 450, 'input_current_rated_ma': 45000}).blob, self.blob)
        for changes in ({'power_default_w': 601}, {'input_current_rated_ma': 58001}, {'power_max_w': 449}):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(self.image, changes)
            self.assertEqual(exc.exception.code, 'OUT_OF_BOUNDS')

    def test_input_current_max_writes_the_base_and_profile_3_in_both_chains(self):
        rows = self.parser.power_rows()
        profiles = {p['index']: p for p in self.parser.power_profiles()}
        base = [rows[9]['maximum_offset'], rows[10]['maximum_offset']]
        top = [e['value_offset'] for e in profiles[3]['entries'] if e['policy'] in (9, 10)]
        checksums = {end - 1 for _, end in self.parser.image_regions}

        def changed(result):
            return {i for i, (a, b) in enumerate(zip(self.blob, result.blob)) if a != b}

        def spans(offsets, size):
            return {at + k for o in offsets for at in self.parser.copy_offsets(o, 4) for k in range(size)}
        result = edit(self.image, {'input_current_max_ma': 72000})
        # 58000 and 60000 -> 72000 change three bytes of each value; one checksum byte per chain.
        self.assertEqual(len(changed(result)), 26)
        self.assertEqual(changed(result) - checksums, spans(base + top, 3))
        after = backend(result.image)
        self.assertEqual(after.profile_levels(), self.parser.profile_levels())
        self.assertEqual([p for p in after.power_profiles() if p['index'] != 3],
                         [p for p in self.parser.power_profiles() if p['index'] != 3])
        self.assertEqual([e['value_raw'] for e in after.power_profiles()[1]['entries']],
                         [600000, 600000, 72000, 72000])
        # Profile 3 now equals the base on these rows and is written with it; the rated value may follow up to it.
        fields = descriptors(result.image)
        self.assertEqual((fields['input_current_max_ma']['current'],
                          fields['input_current_rated_ma']['bounds']['maximum']), (72000, 72000))
        self.assertNotIn('replaces the base ceiling', fields['input_current_max_ma']['reason'])
        self.assertNotIn('stored_base_maximum', fields['input_current_max_ma'])
        # The value shown (60 A) rewrites only the base maxima, 58000 -> 60000 (two bytes each), and 72 A goes
        # back to that copy, not to the stored 58 A.
        shown = edit(self.image, {'input_current_max_ma': 60000})
        self.assertEqual(changed(shown) - checksums, spans(base, 2))
        self.assertEqual(edit(result.image, {'input_current_max_ma': 60000}).blob, shown.blob)
        joint = edit(self.image, {'input_current_max_ma': 72000, 'input_current_rated_ma': 70000})
        self.assertEqual([(row['default_raw'], row['maximum_raw']) for row in
                          (backend(joint.image).power_rows()[i] for i in (9, 10))], [(70000, 72000)] * 2)
        self.assertEqual(backend(joint.image).power_profiles()[0], profiles[2])
        # Profile 2 (45 A at code 2) bounds the ceiling from below; the rated value stays at or below it.
        for changes in ({'input_current_max_ma': 44999}, {'input_current_rated_ma': 59000},
                        {'input_current_max_ma': 72000, 'input_current_rated_ma': 72001}):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(self.image, changes)
            self.assertEqual(exc.exception.code, 'OUT_OF_BOUNDS')

    def test_top_ceilings_that_do_not_only_raise_the_base_stay_read_only(self):
        at = self.parser.profile_table()
        two, three = (0xFE + index * 0x49 + 1 for index in (2, 3))   # entries (6 max, 6 rated, 9 max, 10 max)
        variants = (
            ('lower than the base', [(three + 2 * 9 + 5, struct.pack('<I', 50000)),
                                     (three + 3 * 9 + 5, struct.pack('<I', 50000))], '50000 mA'),
            ('one row only', [(three + 3 * 9, bytes(9))], '60000 mA'),
            ('a value per row', [(three + 3 * 9 + 5, struct.pack('<I', 61000))], '60000 mA, 61000 mA'),
            # Profile 2 leaves rows 9 and 10 to the base at code 2, which votes: the base ceiling is in force there.
            ('base in force at code 2', [(two + 2 * 9, bytes(18))], '60000 mA'))
        for name, patches, values in variants:
            with self.subTest(name=name):
                blob = self.blob
                for offset, data in patches:
                    blob = patched(blob, at + offset, data)
                image = from_bytes(blob)
                self.assertFalse(inspect_image(image)['diagnostics'])
                field = descriptors(image)['input_current_max_ma']
                self.assertEqual((field['current'], field['editable']), (58000, False))
                self.assertNotIn('stored_base_maximum', field)
                self.assertIn('override profile 3 replaces this ceiling with %s, not the base value' % values,
                              field['reason'])
                with self.assertRaises(VbiosError) as exc:
                    edit(image, {'input_current_max_ma': 72000})
                self.assertEqual(exc.exception.code, 'FIELD_READ_ONLY')

    def test_layouts_whose_result_is_ambiguous_stay_refused(self):
        at = self.parser.profile_table()
        variants = (
            # Profile 3 also sets the TGP maximum that profile 7 sets at code 3.
            ('direct and threshold profile share an entry', 0xFE + 3 * 0x49 + 1 + 1, b'\x02',
             'Ada override profiles 3 (direct) and 7 (threshold) both set a limit at code 3'),
            ('selected threshold names a disabled profile', 0xFE + 6 * 0x49, bytes(0x49),
             'Ada override profile threshold selected at code 2 names disabled profile 6'),
            ('disabled direct profile at a code that votes', 0xFE + 2 * 0x49, bytes(0x49),
             'Ada override direct profile 2 at code 2 is disabled'))
        for name, offset, data, message in variants:
            with self.subTest(name=name):
                image = from_bytes(patched(self.blob, at + offset, data))
                fields = descriptors(image)
                self.assertNotIn('power_max_w', fields)
                self.assertTrue(any(message in m for m in messages(image)), messages(image))
                self.assertFalse(fields['input_current_rated_ma']['editable'])


class AdaVoltageTests(unittest.TestCase):
    def test_temperature_derated_rel_and_alt_take_ceiling_edits(self):
        image = from_bytes(synthetic_rom(copies=2, alt=True))
        parser = backend(image)
        fields = descriptors(image)
        alt = fields['nvvdd_alt_equation_max_mv']
        self.assertEqual((alt['current'], alt['editable'], alt['experimental'], alt['equation_kind']),
                         (975, True, True, 'temperature-derated'))
        self.assertEqual((fields['nvvdd_vmin_selector_index']['current'], fields['nvvdd_ov_selector_index']['current']), (4, 5))
        roles = {r['role']: r for r in parser.rail_equations()}
        result = edit(image, {'nvvdd_rel_equation_max_mv': 1000, 'nvvdd_alt_equation_max_mv': 1020})
        changed_bytes_within(self, image, result, [at for role in ('REL', 'ALT')
                                                   for at in parser.copy_offsets(roles[role]['maximum_offset'], 4)])
        after = {r['role']: r for r in backend(result.image).rail_equations()}
        self.assertEqual((after['REL']['output_maximum_uv'], after['ALT']['output_maximum_uv']), (1000000, 1020000))
        self.assertEqual(edit(result.image, {'nvvdd_rel_equation_max_mv': 955, 'nvvdd_alt_equation_max_mv': 975}).blob,
                         image.blob)

    def test_other_equation_kinds_stay_read_only(self):
        for rel, kind, reason in (('constant', 'constant', 'constant equation'), ('compare', 'compare', 'compare expression'),
                                  ('chained', 'chained', 'temperature-derated form'),
                                  ('shared', 'shared', 'temperature-derated form')):
            with self.subTest(rel=rel):
                image = from_bytes(synthetic_rom(copies=2, rel=rel))
                fields = descriptors(image)
                role = fields['nvvdd_rel_equation_max_mv']
                self.assertFalse(role['editable'])
                self.assertEqual(role['equation_kind'], kind)
                self.assertIn(reason, role['reason'])
                if rel == 'compare':
                    self.assertIsNone(role['current'])
                    self.assertNotIn('nvvdd_rel_max_mv', fields)
                    self.assertTrue(any('compare expression' in m for m in messages(image)))
                else:
                    self.assertFalse(fields['nvvdd_rel_max_mv']['editable'])
                for key in ('nvvdd_rel_equation_max_mv', 'nvvdd_rel_max_mv'):
                    with self.assertRaises(VbiosError) as exc:
                        edit(image, {key: 1000})
                    self.assertIn(exc.exception.code, ('FIELD_READ_ONLY', 'UNKNOWN_FIELD'))

    def test_selector_order_and_equation_count_gate_the_rail(self):
        blob = synthetic_rom(copies=2)
        parser = backend(from_bytes(blob))
        row, vfe = parser.pointer('P', 0x68) + 5, parser.pointer('P', 0x20)
        for name, at, data in (('VMIN', row + 11, b'\x02'), ('OV', row + 6, b'\x09'), ('ALT', row + 5, b'\x04'),
                               ('count', vfe + 5, b'\x00')):
            with self.subTest(selector=name):
                image = from_bytes(patched(blob, at, data))
                fields = descriptors(image)
                self.assertNotIn('nvvdd_rel_max_mv', fields)
                self.assertNotIn('nvvdd_rel_equation_max_mv', fields)
                self.assertTrue(any('unvalidated Ada rail selectors' in m or 'no equations' in m for m in messages(image)))


class AdaClockTests(unittest.TestCase):
    def test_rows_are_named_by_gv_hal_position_and_both_chains_are_written(self):
        image = from_bytes(synthetic_rom(copies=2))
        parser = backend(image)
        rows = parser.clock_ranges()
        self.assertEqual([r['domain'] for r in rows], GV_HAL)
        fields = descriptors(image)
        for key, value in {'gpc_offset_max_mhz': 3000, 'gpc_offset_min_mhz': -1000, 'memory_offset_max_mhz': 6000,
                           'memory_offset_min_mhz': -2000, 'dram_max_table_mhz': 3000, 'xbar_max_table_mhz': 3000,
                           'sys_min_table_mhz': -1000, 'vid_max_table_mhz': 3000}.items():
            with self.subTest(key=key):
                self.assertEqual(fields[key]['current'], value)
                self.assertTrue(fields[key]['editable'])
                # The GPC offset ceiling is tested on hardware (RTX 4090 +1200 MHz); the other ranges are not.
                self.assertEqual(fields[key].get('experimental', False), key != 'gpc_offset_max_mhz')
        self.assertIn('+1200 MHz', fields['gpc_offset_max_mhz']['reason'])
        changes = {'gpc_offset_max_mhz': 1500, 'memory_offset_min_mhz': -5000, 'sys_max_table_mhz': 2000,
                   'vid_min_table_mhz': -1500, 'memory_offset_max_mhz': 8000}
        result = edit(image, changes)
        after = {r['domain']: (r['minimum_mhz'], r['maximum_mhz']) for r in backend(result.image).clock_ranges()}
        self.assertEqual((after['GPC'], after['DRAM'], after['SYS'], after['VID'], after['XBAR']),
                         ((-1000, 1500), (-2500, 4000), (-1000, 2000), (-1500, 3000), (-1000, 3000)))
        named = {r['domain']: r for r in rows}
        offsets = [named['GPC']['maximum_offset'], named['DRAM']['minimum_offset'], named['SYS']['maximum_offset'],
                   named['VID']['minimum_offset'], named['DRAM']['maximum_offset']]
        changed_bytes_within(self, image, result, [at for o in offsets for at in parser.copy_offsets(o, 2)], width=2)
        self.assertEqual(edit(result.image, {'gpc_offset_max_mhz': 3000, 'memory_offset_min_mhz': -2000,
                                             'sys_max_table_mhz': 3000, 'vid_min_table_mhz': -1000,
                                             'memory_offset_max_mhz': 6000}).blob, image.blob)
        for changes, code in (({'memory_offset_min_mhz': -4001}, 'UNREPRESENTABLE_VALUE'),
                              ({'gpc_offset_max_mhz': -1}, 'OUT_OF_BOUNDS'),
                              ({'memory_offset_max_mhz': 7000, 'dram_max_table_mhz': 3500}, 'CONFLICTING_FIELDS')):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(image, changes)
            self.assertEqual(exc.exception.code, code)

    def test_shifted_programming_indices_keep_positions_and_gates_refuse_other_rows(self):
        blob = synthetic_rom(copies=2)
        parser = backend(from_bytes(blob))
        rows = parser.clock_ranges()
        shifted = blob
        for row in rows:  # the RTX 4080 Laptop image numbers its programming entries from 1
            at = row['minimum_offset'] - 3
            first, last = blob[at + 1:at + 3]
            shifted = patched(shifted, at + 1, bytes((first + 1, last + 1)))
            if blob[at + 15] == 1 and blob[at] == 1:
                shifted = patched(shifted, at + 16, bytes((first + 1, last + 1)))
        self.assertEqual([r['domain'] for r in backend(from_bytes(shifted)).clock_ranges()], GV_HAL)
        sys_row = rows[3]['minimum_offset'] - 3
        for name, at, data in (('ordering', sys_row + 7, b'\x45'), ('usage', sys_row, b'\x00'),
                               ('rail type', sys_row + 15, b'\x01'), ('fixed bytes', sys_row + 9, b'\x00'),
                               ('header', parser.pointer('C', 8) + 6, b'\x02')):
            with self.subTest(gate=name):
                image = from_bytes(patched(blob, at, data))
                fields = descriptors(image)
                self.assertNotIn('gpc_offset_max_mhz', fields)
                self.assertFalse(fields['memory_offset_max_mhz']['editable'])
                self.assertTrue(any('GV HAL' in m or 'clock table variant' in m for m in messages(image)))


# The fan-stop block past the temperature pair that the RTX 3080 Ti Founders Edition and the RTX 4000, 4000 SFF, 4500
# and 2000 Ada images store: dwords 30000/100000, words 61/5000, byte 46 = 0.
REFERENCE_BLOCK = bytes.fromhex('30750000a08601003d00881300')


def with_zero_rpm(blob, flags=(0x17, 0x07), pairs=((40, 50), (40, 50), (53, 63), (60, 70)), entries=None,
                  block=REFERENCE_BLOCK):
    """A two-channel image with the zero RPM flag bytes (channel entries, extra curves) and fan-stop blocks
    (temperature pairs in C, then block) on the enabled policy entries 0..3, in every chain, as the GeForce
    Ada images store them. block=b'' keeps zeros past the pair, a block GSP-RM refuses (word 44 = 0)."""
    t = backend(from_bytes(blob)).fan_coolers()
    covered = [r for r in t['rows'] if r['active']] + t['extra_curves']
    for k, e in enumerate(covered):
        if entries is not None and e['index'] not in entries:
            continue
        low, high = pairs[k]
        blob = patched(blob, e['policy_offset'] + 30, struct.pack('<HH', low * 32, high * 32) + block)
        blob = patched(blob, e['policy_offset'] + 0x32, bytes((flags[e['index'] >= len(t['rows'])],)))
    return blob


def with_policy_copy(blob, source=0, copy=1):
    """Fan policy entry `copy` set to a byte-for-byte copy of entry `source` (51 bytes, enable included), in every
    chain, as an HP OEM RTX 3060 12 GB stores the entry of its disabled second channel."""
    at = backend(from_bytes(blob)).fan_coolers()['policy_offset'] + 4
    return patched(blob, at + 0x33 * copy, blob[at + 0x33 * source:at + 0x33 * (source + 1)])


def with_low_extra(blob, mask=0x0F):
    """Fan policy entry 1 of a one-channel image enabled with its own curve (thermal channel 1, 95/100/103 C) and
    byte 5 of the channel 1 control entry set to mask (0x0f: entries 0..3), in every chain, as the RTX 3050 6GB
    and 8GB store an extra curve in the entry of their disabled second channel (mask 0x03 there)."""
    rows = backend(from_bytes(blob)).fan_coolers()['rows']
    at = rows[1]['policy_offset']
    blob = patched(blob, at, b'\x01\x01')
    blob = patched(blob, at + 18, struct.pack('<6H', 95 * 32, 1000, 100 * 32, 2000, 103 * 32, 3300))
    return patched(blob, rows[0]['control_offset'] + 5, bytes((mask,)))


def template_board(device=0x2230):
    """A one-channel Ampere image shaped like the RTX A-series blower boards (device 0x2230 is the RTX A6000):
    entries 0, 2 and 3 enabled with bytes 0..1 = 01 00 / 01 01 / 01 09, zeros and 0xff in bytes 30..46 and
    flag bytes 0x01, in both chains."""
    blob = synthetic_rom(family='ampere', copies=2, fans=1, device=device)
    t = backend(from_bytes(blob)).fan_coolers()
    for e, role in zip([t['rows'][0]] + t['extra_curves'], (0, 1, 9)):
        blob = patched(blob, e['policy_offset'] + 1, bytes((role,)))
        blob = patched(blob, e['policy_offset'] + 30, bytes(16) + b'\xff')
        blob = patched(blob, e['policy_offset'] + 0x32, b'\x01')
    return blob


class AdaFanTests(unittest.TestCase):
    def test_zero_rpm_temperatures_write_every_chain(self):
        for family in ('ada', 'ampere'):
            with self.subTest(family=family):
                image = from_bytes(with_zero_rpm(synthetic_rom(family=family, copies=2, fans=2)))
                parser = backend(image)
                fields = descriptors(image)
                keys = ['fan_1', 'fan_2', 'fan_extra_1', 'fan_extra_2']
                self.assertEqual(sorted(k for k in fields if '_zero_rpm_' in k and k.endswith('_temp_c')),
                                 sorted(f'{p}_zero_rpm_{s}_temp_c' for p in keys for s in ('low', 'high')))
                # The upper stays at most point 1 of its own curve: 55 C on this image's channel curves.
                high = fields['fan_1_zero_rpm_high_temp_c']
                self.assertEqual((high['current'], high['editable'], high['opt_in'], high['bounds']['minimum'],
                                  high['bounds']['maximum']), (50.0, True, True, 40.03125, 55.0))
                self.assertEqual(fields['fan_extra_2_zero_rpm_high_temp_c']['bounds']['maximum'], 92.0)
                self.assertEqual([e['kind'] for e in high['evidence']],
                                 ['static-firmware-analysis', 'static-firmware-analysis', 'structural-table'])
                self.assertEqual(high['evidence'][2]['source'], f'{family.capitalize()} VBIOS corpus')
                self.assertIn('not hardware-tested on Ada or Ampere', high['reason'])
                binding = {b.descriptor['key']: b for b in registry.bindings(image, parser)[0]}
                pair = parser.fan_coolers()['rows'][0]['policy_offset'] + 30
                offsets = binding['fan_1_zero_rpm_high_temp_c'].offsets
                self.assertEqual(sorted(offsets), parser.copy_offsets(pair + 2, 2))
                self.assertEqual(len(offsets), 2)
                result = edit(image, {'fan_1_zero_rpm_high_temp_c': 52})
                self.assertTrue(result.manifest['integrity']['valid'])
                changed_bytes_within(self, image, result, offsets, width=2)
                self.assertEqual({struct.unpack_from('<H', result.blob, at)[0] for at in offsets}, {52 * 32})
                self.assertEqual(edit(result.image, {'fan_1_zero_rpm_high_temp_c': 50}).blob, image.blob)
                both = edit(image, {'fan_extra_2_zero_rpm_low_temp_c': 75, 'fan_extra_2_zero_rpm_high_temp_c': 80})
                extra = parser.fan_coolers()['extra_curves'][1]['policy_offset'] + 30
                changed_bytes_within(self, image, both, parser.copy_offsets(extra, 4), width=4)
                with self.assertRaises(VbiosError) as exc:
                    edit(image, {'fan_1_zero_rpm_low_temp_c': 50})
                self.assertEqual(exc.exception.code, 'OUT_OF_BOUNDS')

    def test_zero_rpm_temperatures_follow_the_zero_rpm_flag(self):
        from nvidia_vbios.editor.registry import FAN_ZERO_RPM_MIXED_REASON, FAN_ZERO_RPM_NO_BLOCK_REASON
        blob = synthetic_rom(copies=2, fans=2)
        # Editable wherever fan_zero_rpm is offered and the entry stores a block GSP-RM accepts, whatever the
        # bits: RTX PRO-style bytes (bits clear) and bit 1 alone (some Ampere boards) too.
        for name, image, state in (('both bits', with_zero_rpm(blob), 1),
                                   ('bits clear', with_zero_rpm(blob, flags=(0x11, 0x01)), 0),
                                   ('bit 1 alone', with_zero_rpm(blob, flags=(0x13, 0x03)), 0)):
            with self.subTest(case=name):
                fields = descriptors(from_bytes(image))
                temps = {k: f for k, f in fields.items() if '_zero_rpm_' in k and k.endswith('_temp_c')}
                self.assertEqual(len(temps), 8)
                self.assertTrue(all(f['editable'] for f in temps.values()))
                self.assertEqual((fields['fan_zero_rpm']['current'], fields['fan_zero_rpm']['editable']), (state, True))
        # Read-only flag, read-only pairs: entries that disagree about bit 1, bit 2 on some entries only (mixed)
        # and a block GSP-RM would refuse (word 44 = 0).
        for name, image, current, reason in (
                ('one entry clear', with_zero_rpm(with_zero_rpm(blob), flags=(0x11, 0x01), entries=(2,)), None,
                 'disagree about bit 1'),
                ('mixed', with_zero_rpm(with_zero_rpm(blob, flags=(0x13, 0x03)), flags=(0x17, 0x07), entries=(2,)),
                 None, FAN_ZERO_RPM_MIXED_REASON),
                ('word 44 zero', with_zero_rpm(blob, flags=(0x11, 0x01), block=b''), 0, FAN_ZERO_RPM_NO_BLOCK_REASON)):
            with self.subTest(case=name):
                fields = descriptors(from_bytes(image))
                flag = fields['fan_zero_rpm']
                self.assertEqual((flag['current'], flag['editable']), (current, False))
                self.assertIn(reason, flag['reason'])
                self.assertEqual(flag.get('flag_state'), 'mixed' if name == 'mixed' else None)
                temps = {k: f for k, f in fields.items() if '_zero_rpm_' in k and k.endswith('_temp_c')}
                self.assertEqual(len(temps), 8)
                self.assertFalse(any(f['editable'] for f in temps.values()))
                with self.assertRaises(VbiosError) as exc:
                    edit(from_bytes(image), {'fan_1_zero_rpm_high_temp_c': 52})
                self.assertEqual(exc.exception.code, 'FIELD_READ_ONLY')
        # Zeros (RTX 5000/6000 Ada, RTX A-series) give no pair at all, and no flag without a template.
        fields = descriptors(from_bytes(blob))
        self.assertFalse([k for k in fields if '_zero_rpm_' in k])
        self.assertEqual((fields['fan_zero_rpm']['current'], fields['fan_zero_rpm']['editable']), (0, False))

    def test_zero_rpm_flag_sets_and_clears_bits_1_and_2_in_every_chain(self):
        for family in ('ada', 'ampere'):
            for flags, state in (((0x17, 0x07), 1), ((0x11, 0x01), 0), ((0x13, 0x03), 0)):
                with self.subTest(family=family, flags=flags):
                    image = from_bytes(with_zero_rpm(synthetic_rom(family=family, copies=2, fans=2), flags=flags))
                    parser = backend(image)
                    field = descriptors(image)['fan_zero_rpm']
                    self.assertEqual((field['current'], field['editable'], field['experimental'], field['opt_in'],
                                      field['fan_entries']), (state, True, True, True, [0, 1, 2, 3]))
                    self.assertEqual([e['kind'] for e in field['evidence']],
                                     ['static-firmware-analysis', 'structural-table'])
                    self.assertIn('not hardware-tested on Ada or Ampere', field['reason'])
                    self.assertIn('a fan tool that holds manual control keeps the fans running', field['reason'])
                    t = parser.fan_coolers()
                    offsets = [c for e in t['rows'] + t['extra_curves']
                               for c in parser.copy_offsets(e['policy_offset'] + 0x32, 1)]
                    # Asking for the stored value changes nothing.
                    self.assertEqual(edit(image, {'fan_zero_rpm': state}).manifest['changed_bytes'], 0)
                    other = edit(image, {'fan_zero_rpm': 1 - state})
                    self.assertTrue(other.manifest['integrity']['valid'])
                    self.assertEqual(fan_stop_refusals(other.image), [])
                    changed_bytes_within(self, image, other, offsets, width=1)
                    expected = [b | 0x06 if state == 0 else b & 0xF9 for b in (image.blob[at] for at in offsets)]
                    self.assertEqual([other.blob[at] for at in offsets], expected)
                    self.assertEqual(descriptors(other.image)['fan_zero_rpm']['current'], 1 - state)
                    back = edit(other.image, {'fan_zero_rpm': state})
                    if flags == (0x13, 0x03):
                        # Saved at 1, a board that stores bit 1 alone comes back with both bits clear.
                        self.assertEqual([back.blob[at] for at in offsets], [image.blob[at] & 0xFD for at in offsets])
                    else:
                        self.assertEqual(back.blob, image.blob)

    def test_zero_rpm_upper_stays_at_most_curve_point_1(self):
        # Channel pairs 40/60 under point 1 at 55 C, zero RPM off: turning it on needs the uppers lowered too.
        image = from_bytes(with_zero_rpm(synthetic_rom(family='ampere', copies=2, fans=2), flags=(0x11, 0x01),
                                         pairs=((40, 60), (40, 60), (53, 63), (60, 70))))
        upper = descriptors(image)['fan_1_zero_rpm_high_temp_c']
        self.assertEqual((upper['current'], upper['bounds']['maximum'], upper['editable']), (60.0, 55.0, True))
        with self.assertRaises(VbiosError) as exc:
            edit(image, {'fan_zero_rpm': 1})
        self.assertEqual((exc.exception.code, exc.exception.details['field'], exc.exception.details['bounds']),
                         ('ZERO_RPM_ABOVE_CURVE', 'fan_1_zero_rpm_high_temp_c', {'minimum': 40.03125, 'maximum': 55.0}))
        self.assertEqual(exc.exception.details['fan_policies'], [0, 1])
        on = edit(image, {'fan_zero_rpm': 1, 'fan_1_zero_rpm_high_temp_c': 55, 'fan_2_zero_rpm_high_temp_c': 55})
        self.assertEqual(fan_stop_refusals(on.image), [])
        parser = backend(on.image)
        first = parser.fan_coolers()['rows'][0]['policy_offset']
        self.assertEqual({struct.unpack_from('<H', on.blob, at)[0] for at in parser.copy_offsets(first + 32, 2)},
                         {55 * 32})
        # With zero RPM on, point 1 goes below the upper only with it.
        with self.assertRaises(VbiosError) as exc:
            edit(on.image, {'fan_1_curve_1_temp_c': 50})
        self.assertEqual((exc.exception.code, exc.exception.details['field']),
                         ('ZERO_RPM_ABOVE_CURVE', 'fan_1_curve_1_temp_c'))
        self.assertTrue(edit(on.image, {'fan_1_curve_1_temp_c': 50, 'fan_1_zero_rpm_high_temp_c': 50})
                        .manifest['integrity']['valid'])

    def test_zero_rpm_template_on_a_blower_board(self):
        from nvidia_vbios.editor.registry import AMPERE_FE_FAN_STOP, FAN_STOP_UNSET
        image = from_bytes(template_board())
        parser = backend(image)
        t = parser.fan_coolers()
        entries = [t['rows'][0]] + t['extra_curves']
        blocks = [(c, AMPERE_FE_FAN_STOP[e['index']][1]) for e in entries
                  for c in parser.copy_offsets(e['policy_offset'] + 30, 17)]
        flags = [c for e in entries for c in parser.copy_offsets(e['policy_offset'] + 0x32, 1)]
        field = descriptors(image)['fan_zero_rpm']
        self.assertEqual((field['current'], field['editable'], field['fan_entries']), (0, True, [0, 2, 3]))
        self.assertEqual(field['fan_stop_template'],
                         {'donor': 'RTX 3080 Ti Founders Edition', 'state': 'stock',
                          'entries': [{'entry': 0, 'low_c': 38.875, 'high_c': 60.0},
                                      {'entry': 2, 'low_c': 50.0, 'high_c': 72.0},
                                      {'entry': 3, 'low_c': 60.0, 'high_c': 70.0}]})
        self.assertEqual(field['evidence'][-1]['kind'], 'reference-image-template')
        for text in ('the blocks NVIDIA stores on the RTX 3080 Ti Founders Edition', 'no blower ships with fan stop on',
                     'memory and power stages included', 'a restart of a blower from 0 RPM is untested',
                     'bits 1 and 2 with bit 4 clear', 'not hardware-tested on this board'):
            self.assertIn(text, field['reason'])
        self.assertNotIn('clamshell', field['reason'])
        # Its channel entry keeps bit 4 clear (0x01 -> 0x07), a form no shipped image runs zero RPM with.
        self.assertTrue(field['channel_bit4_clear'])
        # Its curve starts at 55 C, below the template's 60 C upper: the switch goes with point 1 raised to it.
        with self.assertRaises(VbiosError) as exc:
            edit(image, {'fan_zero_rpm': 1})
        details = exc.exception.details
        self.assertEqual((exc.exception.code, details['field'], details['bounds'], details['joint_fields']),
                         ('ZERO_RPM_ABOVE_CURVE', 'fan_zero_rpm', None, ['fan_1_curve_1_temp_c']))
        self.assertIn('(60 C, written by fan_zero_rpm)', str(exc.exception))
        self.assertIn('keep fan_1_curve_1_temp_c at 60 C or more in this edit', str(exc.exception))
        on = edit(image, {'fan_zero_rpm': 1, 'fan_1_curve_1_temp_c': 60})
        self.assertTrue(on.manifest['integrity']['valid'])
        self.assertEqual(fan_stop_refusals(on.image), [])
        first = parser.copy_offsets(t['rows'][0]['policy_offset'] + 18, 2)
        allowed = ({at for c, _ in blocks for at in range(c, c + 17)} | set(flags) |
                   {at for c in first for at in range(c, c + 2)} | {r['offset'] for r in on.manifest['integrity_repairs']})
        self.assertLessEqual({i for i, (a, b) in enumerate(zip(image.blob, on.blob)) if a != b}, allowed)
        self.assertEqual([on.blob[c:c + 17] for c, _ in blocks], [block for _, block in blocks])
        self.assertEqual([on.blob[c] for c in flags], [0x07] * len(flags))
        copy = descriptors(on.image)
        self.assertEqual((copy['fan_zero_rpm']['current'], copy['fan_zero_rpm']['fan_stop_template']['state']),
                         (1, 'copy'))
        self.assertEqual([copy[f'{p}_zero_rpm_high_temp_c']['current'] for p in ('fan_1', 'fan_extra_1', 'fan_extra_2')],
                         [60.0, 72.0, 70.0])
        # 0 writes the stock zeros and 0xff back, also after a temperature edit, and with point 1 in the same edit.
        warmer = edit(on.image, {'fan_1_zero_rpm_high_temp_c': 58})
        stock = edit(warmer.image, {'fan_zero_rpm': 0, 'fan_1_curve_1_temp_c': 55})
        self.assertEqual(stock.blob, image.blob)
        self.assertTrue(all(stock.blob[c:c + 17] == FAN_STOP_UNSET for c, _ in blocks))
        # It writes over the zero RPM pairs too, so 0 and a zero RPM temperature are separate edits.
        for key in ('fan_1_zero_rpm_low_temp_c', 'fan_extra_2_zero_rpm_high_temp_c'):
            with self.subTest(key=key), self.assertRaises(VbiosError) as exc:
                edit(warmer.image, {'fan_zero_rpm': 0, key: copy[key]['current'] - 1})
            self.assertEqual((exc.exception.code, exc.exception.details['fields']),
                             ('SEPARATE_EDIT_REQUIRED', ['fan_zero_rpm', key]))
        # Another device with the same bytes gets no template: the block would fail the GSP-RM check.
        other = descriptors(from_bytes(template_board(device=0x2204)))['fan_zero_rpm']
        self.assertEqual((other['current'], other['editable']), (0, False))
        self.assertNotIn('fan_stop_template', other)

    def test_extension_bindings_cannot_write_the_template_blocks(self):
        # The probes of the review: a binding over a fan-stop block next to a fan_zero_rpm request that leaves the
        # field as it is, and next to one that writes the template over the same bytes.
        from nvidia_vbios.editor.registry import fan_zero_rpm, fans
        image = from_bytes(template_board())
        parser = backend(image)
        entry = parser.fan_coolers()['rows'][0]['policy_offset']
        copy = edit(image, {'fan_zero_rpm': 1, 'fan_1_curve_1_temp_c': 60}).image
        for label, source, offset, encoding, request, code in (
                ('stock, dword 34', image, 34, '<I', {'probe': 12345}, 'PRESERVED_FIELD_CHANGED'),
                ('stock, dword 34 next to a no-op 0', image, 34, '<I', {'probe': 12345, 'fan_zero_rpm': 0},
                 'PRESERVED_FIELD_CHANGED'),
                ('copy, word 44 = 0 next to a no-op 1', copy, 44, '<H', {'probe': 0, 'fan_zero_rpm': 1},
                 'PRESERVED_FIELD_CHANGED'),
                ('stock, word 44 = 0 next to 1', image, 44, '<H',
                 {'probe': 0, 'fan_zero_rpm': 1, 'fan_1_curve_1_temp_c': 60}, 'CONFLICTING_FIELDS')):
            probe = custom_registry('probe', tuple(parser.copy_offsets(entry + offset, struct.calcsize(encoding))),
                                    encoding=encoding, scale=1, bounds={'minimum': 0, 'maximum': 100000},
                                    include=(fan_zero_rpm, fans))
            with self.subTest(probe=label), self.assertRaises(VbiosError) as exc:
                edit(source, request, field_registry=probe)
            self.assertEqual(exc.exception.code, code)

    def test_two_channels_round_trip_in_both_chains(self):
        image = from_bytes(synthetic_rom(copies=2, fans=2))
        fields = descriptors(image)
        channels, pwm = fields['fan_channels'], fields['fan_pwm_frequency_hz']
        self.assertEqual((channels['current'], channels['bounds']['minimum'], channels['bounds']['maximum']), (2, 1, 2))
        self.assertTrue(channels['editable'] and channels['experimental'] and pwm['editable'])
        self.assertEqual(pwm['current'], 27000)
        lowered = edit(image, {'fan_channels': 1})
        self.assertEqual(backend(lowered.image).fan_coolers()['channels'], [0])
        bindings = {b.descriptor['key']: b for b in registry.bindings(image, backend(image))[0]}
        changed_bytes_within(self, image, lowered, bindings['fan_channels'].offsets, width=1)
        self.assertEqual(len(bindings['fan_channels'].offsets), 2 * (2 + 5 * 2))
        self.assertEqual(edit(lowered.image, {'fan_channels': 2}).blob, image.blob)
        slower = edit(image, {'fan_pwm_frequency_hz': 25000})
        changed_bytes_within(self, image, slower, bindings['fan_pwm_frequency_hz'].offsets, width=2)
        self.assertEqual({r['pwm_frequency_hz'] for r in backend(slower.image).fan_coolers()['rows']}, {25000})
        self.assertEqual(edit(slower.image, {'fan_pwm_frequency_hz': 27000}).blob, image.blob)

    def test_channel_layouts_laptops_and_guard(self):
        one = descriptors(from_bytes(synthetic_rom(copies=2, fans=1)))
        self.assertFalse(one['fan_channels']['editable'])
        self.assertTrue(one['fan_pwm_frequency_hz']['editable'])
        stored = from_bytes(synthetic_rom(copies=2, fans=3))
        self.assertEqual(descriptors(stored)['fan_channels']['bounds']['maximum'], 2)
        raised = edit(stored, {'fan_channels': 2})
        self.assertEqual(backend(raised.image).fan_coolers()['channels'], [0, 1])
        self.assertEqual(edit(raised.image, {'fan_channels': 1}).blob, stored.blob)
        laptop = descriptors(from_bytes(synthetic_rom(copies=2, fans=-1)))
        self.assertFalse(any(key.startswith('fan_') for key in laptop))
        parser = backend(stored)
        control = parser.fan_coolers()['rows'][1]['control_offset'] + 5
        with self.assertRaises(VbiosError) as exc:
            edit(stored, {'probe': 7}, field_registry=custom_registry('probe', tuple(parser.copy_offsets(control, 1)),
                                                                       encoding='<B', scale=1))
        self.assertEqual(exc.exception.code, 'PRESERVED_FIELD_CHANGED')

    def test_channel_limits_write_both_chains_and_revert(self):
        image = from_bytes(synthetic_rom(copies=2, fans=2))
        parser = backend(image)
        bindings = {b.descriptor['key']: b for b in registry.bindings(image, parser)[0]}
        rows = [r['offset'] for r in parser.fan_coolers()['rows']]
        fields = descriptors(image)
        self.assertEqual([(fields[k]['current'], fields[k]['editable']) for k in
                          ('fan_2_min_rpm', 'fan_2_max_rpm', 'fan_2_min_pct', 'fan_2_max_pct')],
                         [(1000, True), (3300, True), (20, True), (100, True)])
        for key, at, width, value in (('fan_1_min_rpm', rows[0] + 14, 2, 900), ('fan_2_max_rpm', rows[1] + 16, 2, 3500),
                                      ('fan_1_min_pct', rows[0] + 2, 1, 15)):
            with self.subTest(key=key):
                offsets = bindings[key].offsets
                self.assertEqual(offsets, tuple(parser.copy_offsets(at, width)))
                self.assertEqual(len(offsets), 2)
                result = edit(image, {key: value})
                changed_bytes_within(self, image, result, offsets, width=width)
                self.assertEqual({struct.unpack_from(bindings[key].encoding, result.blob, o)[0] for o in offsets}, {value})
                self.assertEqual(edit(result.image, {key: fields[key]['current']}).blob, image.blob)

    def test_an_extra_curve_above_a_channel_maximum_keeps_that_maximum_read_only(self):
        # As on the RTX 4080 Super: channel 2 and its own curve top out at 3000 RPM, the extra curve at 3300.
        # Entry 3 is disabled, so entry 2 alone (the only extra one on the RTX 4060 and 4060 Ti) has to stop it.
        image = from_bytes(synthetic_rom(copies=2, fans=2))
        row = backend(image).fan_coolers()['rows'][1]
        blob = patched(patched(image.blob, row['offset'] + 16, struct.pack('<H', 3000)),
                       row['policy_offset'] + 28, struct.pack('<H', 3000))
        blob = patched(blob, row['policy_offset'] + 2 * 0x33, b'\x00')
        self.assertEqual([c['index'] for c in backend(from_bytes(blob)).fan_coolers()['extra_curves']], [2])
        fields = descriptors(from_bytes(blob))
        self.assertFalse(fields['fan_2_max_rpm']['editable'])
        self.assertEqual(fields['fan_2_max_rpm']['reason'], 'fan row or policy curves hold values outside the reviewed shape')
        self.assertEqual((fields['fan_2_max_rpm']['bounds']['minimum'], fields['fan_2_max_rpm']['bounds']['maximum']),
                         (3300, 32767))
        self.assertTrue(fields['fan_2_min_rpm']['editable'] and fields['fan_1_max_rpm']['editable'])

    def test_curve_points_write_both_chains_and_move_with_the_maximum(self):
        image = from_bytes(synthetic_rom(copies=2, fans=2))
        parser = backend(image)
        table = parser.fan_coolers()
        bindings = {b.descriptor['key']: b for b in registry.bindings(image, parser)[0]}
        fields = descriptors(image)
        # Channel curves 55/70/85 C, extra curves (entries 2 and 3) 98/103/108 and 92/97/102 C, 1000/2000/3300 RPM.
        self.assertEqual([fields[k]['current'] for k in ('fan_2_curve_2_temp_c', 'fan_extra_1_curve_3_temp_c',
                                                         'fan_extra_2_curve_1_temp_c', 'fan_extra_2_curve_3_rpm')],
                         [70, 108, 92, 3300])
        self.assertEqual(sum(1 for k, f in fields.items() if '_curve_' in k and f['editable']), 4 * 9)
        self.assertEqual(bindings['fan_extra_2_curve_3_rpm'].offsets,
                         tuple(parser.copy_offsets(table['extra_curves'][1]['policy_offset'] + 28, 2)))
        top = ['fan_1_max_rpm', 'fan_1_curve_3_rpm', 'fan_extra_1_curve_3_rpm', 'fan_extra_2_curve_3_rpm']
        lowered = edit(image, {key: 3000 for key in top})
        offsets = [o for key in top for o in bindings[key].offsets]
        self.assertEqual(len(offsets), 2 * len(top))
        changed_bytes_within(self, image, lowered, offsets, width=2)
        self.assertEqual({struct.unpack_from('<H', lowered.blob, o)[0] for o in offsets}, {3000})
        self.assertEqual(edit(lowered.image, {key: 3300 for key in top}).blob, image.blob)
        # Without the extra curves, or below the speed value (2295 RPM), the maximum stays.
        for changes in ({key: 3000 for key in top[:2]}, {key: 2200 for key in top}):
            with self.subTest(changes=changes), self.assertRaises(VbiosError) as exc:
                edit(image, changes)
            self.assertEqual((exc.exception.code, exc.exception.details['field']), ('OUT_OF_BOUNDS', 'fan_1_max_rpm'))
        warmer = edit(image, {'fan_2_curve_1_temp_c': '55.5'})
        changed_bytes_within(self, image, warmer, bindings['fan_2_curve_1_temp_c'].offsets, width=2)
        self.assertEqual({struct.unpack_from('<H', warmer.blob, o)[0] for o in bindings['fan_2_curve_1_temp_c'].offsets},
                         {1776})


if __name__ == '__main__':
    unittest.main()
