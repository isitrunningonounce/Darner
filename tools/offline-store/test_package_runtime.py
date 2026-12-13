import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('store_packaging', Path(__file__).with_name('package_runtime.py'))
store = importlib.util.module_from_spec(spec)
spec.loader.exec_module(store)


class StorePackaging(unittest.TestCase):
    def launcher(self, newline=b'\n', switch=b''):
        return b'\xef\xbb\xbf# launcher' + newline + newline.join([
            b'param([string]$Console'  + switch + b')',
            b'Get-ChildItem env:DARNER_* | ForEach-Object { Remove-Item "env:$($_.Name)" }',
            b"$env:DARNER_DATA_DIR = Join-Path $here 'data'", b''])

    def test_adds_opt_in_after_environment_cleanup_without_changing_settings(self):
        for newline in [b'\n', b'\r\n']:
            original = self.launcher(newline)
            expected = original.replace(b'param([string]$Console)', b'param([string]$Console, [switch]$OfflineStore)')
            end = expected.index(newline, expected.index(b'Get-ChildItem')) + len(newline)
            expected = expected[:end] + b"if ($OfflineStore) { $env:DARNER_OFFLINE_STORE = '1' }" + newline + expected[end:]
            self.assertEqual(store.configure_launcher(original), expected)
            self.assertEqual(store.configure_launcher(expected), expected)

    def test_existing_store_activation_moves_after_cleanup_and_is_idempotent(self):
        original = self.launcher(b'\r\n', b', [switch]$OfflineStore')
        original = original.replace(b'Get-ChildItem', b"if ($OfflineStore) { $env:DARNER_OFFLINE_STORE = '1' }\r\nGet-ChildItem")
        result = store.configure_launcher(original)
        self.assertEqual(result.count(b"$env:DARNER_OFFLINE_STORE = '1'"), 1)
        self.assertLess(result.index(b'Get-ChildItem'), result.index(b"$env:DARNER_OFFLINE_STORE = '1'"))
        self.assertIn(b"Join-Path $here 'data'", result)
        self.assertEqual(store.configure_launcher(result), result)

    def test_environment_inventory_is_not_mistaken_for_cleanup(self):
        inventory = b'Get-ChildItem Env:DARNER_* | Sort-Object Name | ForEach-Object { $effective[$_.Name] = $_.Value }\n'
        original = self.launcher() + inventory
        configured = store.configure_launcher(original)
        self.assertEqual(configured, store.configure_launcher(configured))
        self.assertTrue(configured.endswith(inventory))
        self.assertLess(configured.index(b"$env:DARNER_OFFLINE_STORE = '1'"), configured.index(b'$env:DARNER_DATA_DIR'))

    def test_command_line_prepares_a_stock_runtime(self):
        import subprocess
        import sys
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'bin').mkdir()
            (root / 'bin/launch.ps1').write_bytes(self.launcher())
            subprocess.run([sys.executable, str(Path(store.__file__)), str(root)], check=True)
            self.assertEqual((root / 'bin/launch.ps1').read_bytes(), store.configure_launcher(self.launcher()))
            self.assertTrue((root / 'store-series-s.cmd').is_file())
            self.assertTrue((root / 'store-series-x.cmd').is_file())

    def test_rejects_missing_duplicate_or_ambiguous_configuration(self):
        normal = self.launcher()
        for original in [b'', normal.replace(b'param(', b'# param('),
                         normal + normal,
                         self.launcher(switch=b', [switch]$OfflineStore, [switch]$OfflineStore'),
                         normal + b"$env:DARNER_OFFLINE_STORE = '1'\n"]:
            with self.subTest(original=original), self.assertRaises(ValueError):
                store.configure_launcher(original)

    def test_console_launchers_use_the_regular_store_switch(self):
        with tempfile.TemporaryDirectory() as tmp:
            store.write_launchers(tmp)
            self.assertEqual(sorted(p.name for p in Path(tmp).iterdir()), ['store-series-s.cmd', 'store-series-x.cmd'])
            s = (Path(tmp) / 'store-series-s.cmd').read_bytes()
            x = (Path(tmp) / 'store-series-x.cmd').read_bytes()
            self.assertIn(b'-Console series-s -OfflineStore %*', s)
            self.assertIn(b'-Console series-x -OfflineStore %*', x)
            self.assertIn(b'-OfflineStore %*', x)
            self.assertNotIn(b'Test', s + x)
            self.assertNotIn(b'DARNER_DLC_OWNED', s + x)
            self.assertNotIn(b'\n', s.replace(b'\r\n', b''))


if __name__ == '__main__':
    unittest.main()
