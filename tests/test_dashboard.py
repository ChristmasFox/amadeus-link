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

    def test_current_game_has_named_fallbacks(self):
        panel = runpy.run_path(str(ROOT / "grafana/dashboard.py"))["build"]()["panels"][1]
        target = panel["targets"][0]
        self.assertEqual(target["legendFormat"], "{{title}}")
        game, idle, absent = target["expr"].split(" or on() ")
        self.assertIn("== on(instance) group_left()", game)
        self.assertIn("gamepc_reported_seconds", idle)
        self.assertIn("未检测到游戏", idle)
        self.assertIn("暂无上报", absent)

    def test_public_comparison_is_scoped_and_admin_is_separate(self):
        module = runpy.run_path(str(ROOT / "grafana/dashboard.py"))
        labels = {"PC-123456789abc": "Alice", "PC-987654321abc": "Bob"}
        public = module["comparison"](labels, "Owner")
        admin = module["admin"](labels)
        self.assertNotEqual(public["uid"], admin["uid"])
        self.assertFalse(public["templating"]["list"])
        self.assertEqual(len(public["panels"]), 7)
        self.assertEqual(len(admin["panels"]), 30)
        summary, *charts = public["panels"]
        self.assertEqual(summary["type"], "table")
        self.assertEqual(summary["fieldConfig"]["defaults"]["noValue"], "—")
        self.assertEqual(summary["transformations"][0]["options"]["valueLabel"], "metric")
        self.assertEqual([chart["title"] for chart in charts[:3]], ["CPU 负载", "GPU 负载", "内存占用"])
        self.assertEqual(len(charts[3]["targets"]), 6)
        self.assertEqual([chart["title"] for chart in charts[-2:]], ["FPS", "1% Low"])
        for member in ("Owner", *labels.values()):
            self.assertIn(f'"member", "{member}"', summary["targets"][0]["expr"])
        for p in public["panels"]:
            for target in p["targets"]:
                expr = target["expr"]
                self.assertNotIn("$", expr)
                self.assertNotIn("collector_", expr)
                self.assertNotIn("_status", expr)
                self.assertNotIn("version_info", expr)
                self.assertIn("max", expr)
                self.assertTrue(any(k in expr for k in [*labels, "IBM-5100"]))
        with self.assertRaises(ValueError):
            module["comparison"]({}, "Owner")
