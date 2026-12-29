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
                self.assertIn(selector.split("{")[0], {*limits, "reported_seconds"})
                self.assertIn('{job="group_pc",instance="$device"}', selector)
