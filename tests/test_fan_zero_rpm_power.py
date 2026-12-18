"""Zero RPM power thresholds (bytes 34..41 of the fan policy entries): synthetic and opt-in corpus ROMs."""
import os
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'src'))
from nvidia_vbios.editor import edit
from nvidia_vbios.rom import from_bytes, load, VbiosError
from nvidia_vbios.rom.blackwell import BlackwellRom
from test_extended_fields import changed_bytes_within, descriptors, repair_fixture
from test_rom_formats import synthetic_blackwell

OWNERS = ('fan_1', 'fan_2', 'fan_extra_1', 'fan_extra_2')


def power_fields(image):
    return {k: v for k, v in descriptors(image).items() if k.endswith('_power_w') and '_zero_rpm_' in k}


class ZeroRpmPowerTests(unittest.TestCase):
    def setUp(self):
        self.image = from_bytes(synthetic_blackwell(fans=True))
        table = BlackwellRom(self.image.blob).fan_coolers()
        self.entries = [r['policy_offset'] for r in table['rows'] if r['active']] + [
            c['policy_offset'] for c in table['extra_curves']]
        self.pair = self.entries[0] + 34
        self.curve = self.entries[3] + 34

    def shaped(self, entry, data, at):
        blob = bytearray(self.image.blob)
        blob[self.entries[entry] + at:self.entries[entry] + at + len(data)] = data
        return from_bytes(repair_fixture(blob))

    def test_fields_cover_the_enabled_entries_with_bounds_from_the_stored_values(self):
        fields = power_fields(self.image)
        self.assertEqual(sorted(fields), sorted(f'{p}_zero_rpm_{side}_power_w' for p in OWNERS
                                                for side in ('low', 'high')))
        low, high = fields['fan_1_zero_rpm_low_power_w'], fields['fan_1_zero_rpm_high_power_w']
        self.assertEqual((low['current'], low['bounds']['minimum'], low['bounds']['maximum'], low['units'],
                          low['editable'], low['experimental'], low['opt_in'], low['fan_policy'], low['fan_channel']),
                         (90.0, 1.0, 99.999, 'W', True, True, True, 0, 0))
        # Up to 200 % of the stored value; requested together, each value is bounded by its encoding bounds.
        self.assertEqual((high['current'], high['bounds']['minimum'], high['bounds']['maximum']), (100.0, 90.001, 200.0))
        self.assertEqual((low['bounds']['encoding_maximum'], high['bounds']['encoding_maximum']), (180.0, 200.0))
        self.assertEqual({fields[k]['ordering_group'] for k in fields},
                         {'fan-stop-power-0', 'fan-stop-power-1', 'fan-stop-power-4', 'fan-stop-power-5'})
        self.assertEqual({fields[k]['value_semantics'] for k in fields},
                         {'stored-fan-zero-rpm-lower-power', 'stored-fan-zero-rpm-upper-power'})
        extra = fields['fan_extra_2_zero_rpm_low_power_w']
        self.assertEqual((extra['fan_policy'], extra['fan_rows']), (5, [0, 1]))
        self.assertEqual([e['kind'] for e in low['evidence']],
                         ['static-firmware-analysis', 'structural-table', 'owner-report'])

    def test_each_field_writes_its_own_dword_and_round_trips(self):
        result = edit(self.image, {'fan_1_zero_rpm_low_power_w': 95})
        self.assertTrue(result.manifest['integrity']['valid'])
        changed_bytes_within(self, self.image, result, [self.pair], width=4)
        self.assertEqual(struct.unpack_from('<II', result.blob, self.pair), (95000, 100000))
        self.assertEqual(edit(result.image, {'fan_1_zero_rpm_low_power_w': 90}).blob, self.image.blob)
        exact = edit(self.image, {'fan_1_zero_rpm_high_power_w': '150.5'})
        self.assertEqual(struct.unpack_from('<I', exact.blob, self.pair + 4)[0], 150500)
        # Both values of a pair move together past the stored ones, within 200 % of each.
        both = edit(self.image, {'fan_extra_2_zero_rpm_low_power_w': 120, 'fan_extra_2_zero_rpm_high_power_w': 190})
        changed_bytes_within(self, self.image, both, [self.curve], width=8)
        self.assertEqual(struct.unpack_from('<II', both.blob, self.curve), (120000, 190000))
        self.assertEqual(edit(both.image, {'fan_extra_2_zero_rpm_low_power_w': 90,
                                           'fan_extra_2_zero_rpm_high_power_w': 100}).blob, self.image.blob)

    def test_out_of_range_and_crossed_requests_are_refused(self):
        for request in ({'fan_1_zero_rpm_low_power_w': '0.999'}, {'fan_1_zero_rpm_low_power_w': 100},
                        {'fan_1_zero_rpm_high_power_w': 90}, {'fan_1_zero_rpm_high_power_w': '200.001'},
                        {'fan_1_zero_rpm_low_power_w': 181, 'fan_1_zero_rpm_high_power_w': 190},
                        {'fan_1_zero_rpm_low_power_w': 150, 'fan_1_zero_rpm_high_power_w': 140},
                        {'fan_1_zero_rpm_low_power_w': 120, 'fan_1_zero_rpm_high_power_w': 120}):
            with self.subTest(request=request), self.assertRaises(VbiosError) as exc:
                edit(self.image, request)
            self.assertEqual(exc.exception.code, 'OUT_OF_BOUNDS')
        with self.assertRaises(VbiosError) as exc:
            edit(self.image, {'fan_1_zero_rpm_low_power_w': 150, 'fan_1_zero_rpm_high_power_w': 140})
        self.assertEqual(exc.exception.details['field'], 'fan_1_zero_rpm_low_power_w')

    def test_entries_without_a_power_gate_or_with_a_refused_block(self):
        # Byte 46 = 0xff (as on the RTX PRO 6000 Max-Q): the entry has no power gate and gets no field.
        none = power_fields(self.shaped(0, b'\xff', 46))
        self.assertNotIn('fan_1_zero_rpm_low_power_w', none)
        self.assertIn('fan_2_zero_rpm_low_power_w', none)
        # An upper below the lower, which GSP-RM refuses with bit 1 set: shown, read-only.
        crossed = power_fields(self.shaped(1, struct.pack('<II', 100000, 90000), 34))
        for side in ('low', 'high'):
            field = crossed[f'fan_2_zero_rpm_{side}_power_w']
            self.assertFalse(field['editable'])
            self.assertIn('GSP-RM would refuse', field['reason'])
        self.assertTrue(crossed['fan_1_zero_rpm_low_power_w']['editable'])


if __name__ == '__main__':
    unittest.main()
