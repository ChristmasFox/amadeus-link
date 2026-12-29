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
    report = f'last_over_time(gamepc_reported_seconds{SELECTOR}[30s])'
    info["targets"][0]["expr"] = (
        f'(topk(1, last_over_time(gamepc_game_info{SELECTOR}[30s])) '
        f'== on(instance) group_left() {report}) '
        f'or on() label_set({report}, "title", "未检测到游戏") '
        'or on() label_set(vector(0), "title", "暂无上报")'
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
                templating={"list": [device_variable(labels or {})]}, panels=list(PANELS))



def mapping(values):
    return [{"type": "value", "options": {str(i): {"text": name} for i, name in values.items()}}]


def admin(labels):
    import runpy
    schema = runpy.run_path(str(ROOT / "collector/server/collector.py"))
    board = build(labels)
    board.update(uid="labmen-collector-health", title="Labmen · 采集器诊断")
    for i, (title, key) in enumerate([("运行版本", "version_info"), ("FPS 采集", "fps_info")]):
        panel(title, [("{{title}}", key)], "none", 6*i, 36, 6, True)
        item = PANELS[-1]
        item["options"]["textMode"] = "name"
        item["targets"][0]["expr"] = (
            f'(topk(1,last_over_time(gamepc_{key}{SELECTOR}[30s])) == on(instance) group_left() '
            f'last_over_time(gamepc_reported_seconds{SELECTOR}[30s])) or on() label_set(vector(0),"title","暂无上报")')
    for i, (title, key, states) in enumerate([
            ("CPU 温度采集", "cpu_sensor_status", schema["CPU_STATUS"]),
            ("更新结果", "update_status", schema["UPDATE_STATUS"])]):
        panel(title, [(title, key)], "none", 12+6*i, 36, 6, True, mapping(dict(enumerate(states))))
    for i, (title, key, unit) in enumerate([
        ("本次游戏时长", "session_seconds", "s"), ("平均 FPS", "session_avg_fps", "fps"),
        ("1% Low 采样均值", "session_avg_low_fps", "fps"), ("CPU 峰值温度", "session_cpu_peak_celsius", "celsius"),
        ("GPU 峰值温度", "session_gpu_peak_celsius", "celsius"), ("主进程 CPU", "collector_cpu_percent", "percent"),
        ("主进程内存", "collector_working_set_bytes", "bytes"), ("运行时长", "collector_uptime_seconds", "s")]):
        panel(title, [(title, key)], unit, 6*(i%4), 40+4*(i//4), 6, True)
    for i, (title, key, unit) in enumerate([
        ("历史 · 游戏时长", "session_seconds", "s"), ("历史 · 本次平均 FPS", "session_avg_fps", "fps"),
        ("历史 · 主进程 CPU", "collector_cpu_percent", "percent"), ("历史 · 主进程内存", "collector_working_set_bytes", "bytes")]):
        panel(title, [(title, key)], unit, 12*(i%2), 48+8*(i//2), 12)
    board["panels"] = [*PANELS[:6], *PANELS[14:26], *PANELS[6:14], *PANELS[26:]]
    for item in board["panels"][6:18]:
        item["gridPos"]["y"] -= 32
    for item in board["panels"][18:26]:
        item["gridPos"]["y"] += 12
    return board


def comparison(labels, owner):
    if not labels or not owner or len({owner, *labels.values()}) != len(labels)+1:
        raise ValueError("Explicit, distinct display names required")
    board = build(labels)
    game_expr = PANELS[1]["targets"][0]["expr"]
    PANELS.clear()
    board.update(title="Labmen 成员设备状态对比", templating={"list": []},
                 description="最近 30 秒的游戏与性能，暂无上报不代表关机。曲线按成员对比，缺测留空。")
    members = [(None, owner), *labels.items()]
    palette = ["#78A9FF", "#56D9B2", "#FFB868", "#BF93FF"]
    ibm = '{job="ibm5100",instance="IBM-5100"}'
    active = f'last_over_time(ibm5100_reachable{ibm}[30s]) == 1'
    games = json.loads((ROOT / "ibm5100/games.json").read_text())
    titles = {k: v["title"] for k, v in games.items()}

    def metric(device, field, instant):
        if device is None:
            if field == "cpu_temperature_celsius":
                field = "thermal_cpu_temperature_celsius"
            source = "ibm5100_" + field + ibm
        else:
            source = "gamepc_" + field + SELECTOR.replace("$device", device)
        if instant:
            value = f'last_over_time({source}[30s])'
            if device is None:
                value = f'({value} and on() ({active}))'
        else:
            value = f'avg_over_time({source}[20s])'
        return f'max({value})'

    fields = [("CPU 负载", "cpu_busy_percent", "percent"), ("GPU 负载", "gpu_busy_percent", "percent"),
              ("CPU 温度", "cpu_temperature_celsius", "celsius"), ("GPU 温度", "gpu_temperature_celsius", "celsius"),
              ("FPS", "present_fps", "fps"), ("1% Low", "present_low_fps", "fps")]
    columns = ["成员", "当前游戏", "状态", *[title for title, _, _ in fields]]
    height = 3 + len(members)
    rows = []
    for device, name in members:
        if device:
            latest = game_expr.replace("$device", device)
            state = f'max by(title) ({latest}) >bool 0'
        else:
            # Resolve only known catalog entries. Never publish a raw process or app ID.
            game = f'max(last_over_time(ibm5100_game_id{ibm}[30s]) and on() ({active}))'
            known = [f'label_set((g == {int(k)}) * 0 + 1, "title", {json.dumps(v, ensure_ascii=False)})'
                     for k, v in titles.items() if int(k) > 0]
            state = (f'WITH (g = {game}) (' + ' or on() '.join(known) +
                     f' or on() label_set(max({active}),"title","未检测到游戏")'
                     ' or on() label_set(vector(0),"title","暂无上报"))')
        readings = [f'label_set(({metric(device, key, True)} or on() vector(-1)), "metric", "{title}")'
                    for title, key, _ in fields]
        readings.append('label_set(max(s), "metric", "状态")')
        rows.append(f'(WITH (s = ({state})) label_set(((' + ' or '.join(readings) +
                    ') * on() group_left(title) (s * 0 + 1)), "member", ' +
                    json.dumps(name, ensure_ascii=False) + '))')

    def style(column, **props):
        return {"matcher": {"id": "byName", "options": column},
                "properties": [{"id": key, "value": value} for key, value in props.items()]}

    def colored(values):
        return [{"type": "value", "options": {
            key: {"text": text, "color": color} for key, (text, color) in values.items()}}]

    muted = "#8893A3"
    text_cell = {"custom.cellOptions": {"type": "color-text"}}
    overrides = [
        style("成员", mappings=colored({name: (name, palette[i % len(palette)])
                                        for i, (_, name) in enumerate(members)}),
              **text_cell, **{"custom.width": 118, "custom.align": "left"}),
        style("当前游戏", mappings=colored({"暂无上报": ("—", muted), "未检测到游戏": ("未检测到游戏", muted)}),
              **text_cell, **{"custom.align": "left", "custom.width": 230}),
        style("状态", mappings=colored({"0": ("●  暂无上报", muted), "1": ("●  在线", "#56D9B2")}),
              **text_cell, **{"custom.width": 116}),
    ]
    for title, _, unit in fields:
        overrides.append(style(title, unit=unit if unit != "fps" else "none",
                               decimals=0 if unit == "fps" else 1,
                               mappings=colored({"-1": ("—", muted)}), **text_cell))
    PANELS.append(dict(
        id=1, title="实时概览", type="table", datasource=DS,
        gridPos=dict(x=0, y=0, w=24, h=height),
        targets=[dict(refId="A", expr=" or ".join(rows), instant=True, range=False,
                      format="time_series", datasource=DS, legendFormat="{{metric}}")],
        transformations=[
            {"id": "labelsToFields", "options": {"mode": "columns", "valueLabel": "metric"}},
            {"id": "merge", "options": {}},
            {"id": "sortBy", "options": {"sort": [{"field": "member", "desc": False}]}},
            {"id": "organize", "options": {"excludeByName": {"Time": True},
             "renameByName": {"member": "成员", "title": "当前游戏"},
             "indexByName": {v: i for i, v in enumerate(["member", "title", *columns[2:]])}}}],
        options={"showHeader": True, "cellHeight": "md", "footer": {"show": False}},
        fieldConfig={"defaults": {"noValue": "—", "custom": {"align": "center"},
                                  "color": {"mode": "fixed", "fixedColor": "#DCE3EB"}},
                     "overrides": overrides}))
    charts = [*fields[:2], ("内存占用", "memory_used_bytes", "percent"),
              ("温度 · GPU 实线 / CPU 虚线", "gpu_temperature_celsius", "celsius"), *fields[4:]]
    for j, (title, key, unit) in enumerate(charts):
        series = [(name, key) for _, name in members]
        if unit == "celsius":
            series = [(f"{name} · {chip}", f"{chip.lower()}_temperature_celsius")
                      for chip in ("GPU", "CPU") for _, name in members]
        panel(title, series, unit, 12*(j%2), height+8*(j//2), 12)
        item = PANELS[-1]
        defaults = item["fieldConfig"]["defaults"]
        defaults["noValue"] = "—"
        defaults["custom"].update(lineWidth=2, fillOpacity=12, gradientMode="opacity")
        for i, (label, field) in enumerate(series):
            member = i % len(members)
            device = members[member][0]
            expr = metric(device, field, False)
            if field == "memory_used_bytes":
                expr = f'100 * {expr} / ({metric(device, "memory_total_bytes", False)} > 0)'
            item["targets"][i]["expr"] = expr
            line = {"custom.lineStyle": {"fill": "dash", "dash": [5, 4]}} if i >= len(members) else {}
            item["fieldConfig"]["overrides"].append(style(
                label, color={"mode": "fixed", "fixedColor": palette[member % len(palette)]}, **line))
    board["panels"] = sorted(PANELS, key=lambda a: (a["gridPos"]["y"], a["gridPos"]["x"]))
    return board


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--labels", type=Path, help="Private JSON device-to-name mapping")
    parser.add_argument("--public-owner", help="Generate a public comparison for only the supplied members and this owner")
    args = parser.parse_args()
    labels = json.loads(args.labels.read_text()) if args.labels else {}
    result = comparison(labels, args.public_owner) if args.public_owner else admin(labels)
    print(json.dumps(result, ensure_ascii=False, indent=2))
