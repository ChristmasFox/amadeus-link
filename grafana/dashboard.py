"""Render a dashboard for the existing game PC Grafana folder and VictoriaMetrics source."""
import argparse
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DS = {"type": "prometheus", "uid": "ano-ibm5100-vm"}
VARIABLE = 'label_values(gamepc_reported_seconds{job="group_pc"}, instance)'
PANELS = []
SELECTOR = '{job="group_pc",instance="$device"}'


def panel(title, fields, unit, x, y, width, instant=False, mappings=None):
    defaults = {"unit": unit, "min": 0, "noValue": "暂无读数", "decimals": 1}
    if mappings:
        defaults["mappings"] = mappings
    if unit == "percent":
        defaults["max"] = 100
    targets = []
    for i, (label, field) in enumerate(fields):
        metric = "gamepc_" + field + SELECTOR
        expr = "last_over_time(" + metric + "[30s])"
        if field == "reported_seconds":
            expr = "time() - last_over_time(" + metric + "[24h])"
        if not instant:
            expr = "avg_over_time(" + metric + "[$__interval])"
        targets.append(dict(refId=chr(65+i), expr=expr, legendFormat=label, instant=instant,
                            range=not instant, datasource=DS, interval="10s"))
    if instant:
        defaults["color"] = {"mode": "fixed", "fixedColor": "light-blue"}
        options = {"graphMode": "none", "textMode": "value", "colorMode": "value",
                   "reduceOptions": {"calcs": ["lastNotNull"], "fields": "", "values": False}}
    else:
        defaults["custom"] = {"lineWidth": 2, "fillOpacity": 9, "spanNulls": False, "showPoints": "never"}
        options = {"legend": {"showLegend": True, "displayMode": "list", "placement": "bottom"},
                   "tooltip": {"mode": "multi", "sort": "desc"}}
    PANELS.append(dict(id=len(PANELS)+1, title=title, type="stat" if instant else "timeseries",
                       datasource=DS, gridPos=dict(x=x, y=y, w=width, h=4 if instant else 8),
                       targets=targets, fieldConfig=dict(defaults=defaults, overrides=[]), options=options))


def device_variable(labels):
    query = VARIABLE
    options = []
    for value, name in labels.items():
        if not re.fullmatch(r"PC-[a-f0-9]{12}", value) or not isinstance(name, str) or not name.strip() or not name.isprintable():
            raise ValueError("Invalid display mapping")
        options.append({"text": name, "value": value})
    if options:
        query = query.replace('}', ',instance!~"' + '|'.join(labels) + '"}')
    return dict(name="device", label="电脑", type="query", datasource=DS, query=query, definition=query,
                refresh=2, multi=False, includeAll=False, sort=1, regex="/^PC-[a-f0-9]{12}$/",
                staticOptions=options, allowCustomValue=False)


def build(labels=None):
    PANELS.clear()
    panel("距上报时间 · 24 小时内", [("样本年龄", "reported_seconds")], "s", 0, 0, 5, True)
    panel("当前游戏", [("{{title}}", "game_info")], "none", 5, 0, 7, True)
    info = PANELS[-1]
    info["options"]["textMode"] = "name"
    info["targets"][0]["expr"] = (
        f'topk(1, last_over_time(gamepc_game_info{SELECTOR}[30s])) '
        f'== on(instance) group_left() last_over_time(gamepc_reported_seconds{SELECTOR}[30s])'
    )
    for i, (title, field, unit) in enumerate([
        ("FPS", "present_fps", "fps"), ("1% Low", "present_low_fps", "fps"),
        ("CPU 温度", "cpu_temperature_celsius", "celsius"), ("GPU 温度", "gpu_temperature_celsius", "celsius")
    ]):
        panel(title, [(title, field)], unit, 12+i*3, 0, 3, True)
    for i, (title, fields, unit) in enumerate([
        ("游戏帧率", [("FPS", "present_fps"), ("1% Low", "present_low_fps")], "fps"),
        ("帧时间", [("平均", "present_frame_time_ms"), ("P99", "present_frame_p99_ms")], "ms"),
        ("负载", [("CPU", "cpu_busy_percent"), ("最忙核心", "cpu_busiest_percent"), ("GPU", "gpu_busy_percent")], "percent"),
        ("温度", [("CPU", "cpu_temperature_celsius"), ("GPU", "gpu_temperature_celsius")], "celsius"),
        ("功耗", [("CPU", "cpu_power_watts"), ("GPU", "gpu_power_watts")], "watt"),
        ("网络流量", [("接收", "network_receive_bps"), ("发送", "network_send_bps")], "bps"),
        ("内存", [("已用", "memory_used_bytes"), ("可用", "memory_available_bytes")], "bytes"),
        ("显存", [("已用", "gpu_memory_used_bytes"), ("总量", "gpu_memory_total_bytes")], "bytes")
    ]):
        panel(title, fields, unit, i%2*12, 4+i//2*8, 12)
    return dict(uid="group-gaming-pcs", title="群友 · 游戏电脑", schemaVersion=39, editable=False,
                description="按显示名或设备代号选择。仅展示开启历史的设备。顶部性能为最近 30 秒的读数，缺测不代表关机。下方按时间区间取平均，保留策略为 90 天。",
                timezone="browser", refresh="10s", time={"from": "now-1h", "to": "now"}, graphTooltip=1,
                templating={"list": [device_variable(labels or {})]}, panels=PANELS)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--labels", type=Path, help="Private JSON mapping of device IDs to display names")
    args = parser.parse_args()
    print(json.dumps(build(json.loads(args.labels.read_text()) if args.labels else None), ensure_ascii=False, indent=2))
