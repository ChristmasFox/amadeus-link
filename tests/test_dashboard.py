import runpy
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class DashboardTest(unittest.TestCase):
    def test_isolated_device_and_metric_schema(self):
        board = runpy.run_path(str(ROOT / "grafana/dashboard.py"))["build"]()
        limits = runpy.run_path(str(ROOT / "collector/server/collector.py"))["LIMITS"]
        self.assertFalse(board["templating"]["list"][0]["includeAll"])
        self.assertEqual(len(board["panels"]), 14)
        for panel in board["panels"]:
            for target in panel["targets"]:
                selector = target["expr"].split("gamepc_")[1]
                self.assertIn(selector.split("{")[0], {*limits, "reported_seconds", "game_info"})
                self.assertIn('{job="group_pc",instance="$device"}', selector)

    def test_named_devices_keep_original_ids_and_dynamic_discovery(self):
        variable = runpy.run_path(str(ROOT / "grafana/dashboard.py"))["device_variable"]
        key = "PC-123456789abc"
        v = variable({key: "Example"})
        self.assertIn('instance!~"' + key + '"', v["query"])
        self.assertEqual(v["staticOptions"], [{"text": "Example", "value": key}])
        with self.assertRaises(ValueError):
            variable({"any.*": "Example"})
