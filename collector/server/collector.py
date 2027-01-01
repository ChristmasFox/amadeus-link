"""M204 collector. Only the /v1 listener belongs behind the HTTPS relay."""
import hashlib
import hmac
import json
import os
import re
import secrets
import sqlite3
import threading
import time
from contextlib import closing
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PAIR_SECONDS = 600
SAMPLE_SECONDS = 600
MAX_BODY = 4096
PUBLIC = {"/v1/pair", "/v1/status", "/v1/confirm", "/v1/push", "/v1/reset"}
PRIVATE = {"/internal/control", "/internal/shutdown", "/internal/device", "/internal/claim", "/internal/query", "/internal/revoke"}
ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
CATALOG = Path(__file__).resolve().parent.parent.parent / "ibm5100" / "games.json"

CPU_STATUS = ("正常", "温度组件启动失败", "温度组件已退出", "温度组件超时",
              "未检测到 PawnIO", "无法读取 PawnIO 注册信息", "检测到 PawnIO 但无温度读数")
UPDATE_STATUS = ("等待检查", "检查中", "已是最新版", "检查失败", "签名或文件校验失败",
                 "下载中", "下载失败", "安装文件写入失败", "安装程序启动失败", "已取消",
                 "已运行目标版本", "安装中", "未确认安装成功", "已关闭自动更新")
STATUS_LIMITS = {"cpu_sensor_status": len(CPU_STATUS)-1, "update_status": len(UPDATE_STATUS)-1}
LIMITS = {
    **STATUS_LIMITS,
    "collector_cpu_percent": 100, "collector_working_set_bytes": 2**42,
    "collector_uptime_seconds": 2**40, "session_seconds": 2**40,
    "session_avg_fps": 100000, "session_avg_low_fps": 100000,
    "session_cpu_peak_celsius": 150, "session_gpu_peak_celsius": 150,
    "cpu_busy_percent": 100, "cpu_busiest_percent": 100,
    "cpu_temperature_celsius": 150, "cpu_power_watts": 3000,
    "gpu_busy_percent": 100, "gpu_temperature_celsius": 150,
    "gpu_power_watts": 3000, "gpu_fan_rpm": 30000,
    "gpu_memory_total_bytes": 2**42, "gpu_memory_used_bytes": 2**42,
    "memory_total_bytes": 2**46, "memory_available_bytes": 2**46, "memory_used_bytes": 2**46,
    "network_receive_bps": 10**13, "network_send_bps": 10**13,
    "network_errors_total": 2**65, "network_discards_total": 2**65,
    "present_frame_time_ms": 60000, "present_frame_p99_ms": 60000,
    "present_low_fps": 100000, "present_fps": 100000,
    "game_id": 2**31, "game_foreground": 1,
}


def steam_title(value, path):
    if not 1_000_000_000 < value < 1_010_000_000 or int(value) != value:
        return None
    try:
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
            row = db.execute("SELECT title FROM games WHERE id=?", (int(value) - 1_000_000_000,)).fetchone()
            return row[0] if row else None
    except sqlite3.Error:
        return None

class Failure(Exception):
    def __init__(self, status=400, error="invalid_request"):
        self.status, self.error = status, error


FPS_STATUS = {
    "idle": "未检测到游戏", "background": "未确认游戏在前台", "starting": "正在启动采集",
    "waiting_frames": "等待足够的帧样本", "ok": "帧率采集正常",
    "no_desktop": "无法获取桌面会话", "job_failed": "无法创建或关联进程作业",
    "executable_missing": "找不到 PresentMon 或启动目录", "launch_denied": "启动 PresentMon 被拒绝",
    "launch_failed": "无法启动 PresentMon", "initialization_failed": "PresentMon 初始化或参数检查失败",
    "window_setup_failed": "PresentMon 消息窗口或热键初始化失败",
    "etw_denied": "ETW 跟踪会话访问被拒绝", "etw_failed": "ETW 跟踪会话启动失败",
    "process_exited": "PresentMon 已退出", "poll_failed": "无法读取 PresentMon 进程状态",
    "stream_closed": "帧数据流已关闭", "csv_invalid": "帧数据格式不兼容",
    "reader_failed": "帧数据读取失败", "no_valid_frames": "启动后 10 秒未收到有效帧",
    "frames_stalled": "已连续 10 秒未收到有效帧",
}


def fps_diagnostic(value):
    if not isinstance(value, dict) or set(value) - {"status", "code"}:
        raise Failure()
    status = value.get("status")
    if not isinstance(status, str) or status not in FPS_STATUS:
        raise Failure()
    if "code" in value and (type(value["code"]) is not int or not 0 <= value["code"] <= 0xffffffff):
        raise Failure()
    return json.dumps(value, separators=(",", ":"))


def digest(value):
    return hashlib.sha256(value.encode()).hexdigest()


def person_key(body):
    person = body.get("personId")
    if (not isinstance(person, str) or not 1 <= len(person) <= 256
            or not person.isprintable() or person.strip() != person):
        raise Failure()
    return digest(person)


def metrics_json(metrics, games, steam=None):
    if not isinstance(metrics, dict) or not metrics:
        raise Failure()
    for key, value in metrics.items():
        if key not in LIMITS or type(value) not in (float, int) or not 0 <= value <= LIMITS[key]:
            raise Failure()
        if key in STATUS_LIMITS and int(value) != value:
            raise Failure()
        if key == "game_id" and value not in games and not (steam and steam(value)):
            raise Failure()
    return json.dumps(metrics, separators=(",", ":"), allow_nan=False)


def pairing(db, device, now, previous=None):
    for _ in range(8):
        raw = "".join(secrets.choice(ALPHABET) for _ in range(8))
        code = raw[:4] + "-" + raw[4:]
        if code == previous:
            continue
        if db.execute("INSERT OR IGNORE INTO devices(device, code, expires) VALUES(?,?,?)",
                      (device, code, now + PAIR_SECONDS)).rowcount:
            return {"state": "pending", "code": code}
    raise Failure(503, "busy")


def status(row):
    if row is None:
        return {"state": "unbound"}
    if row["code"] is None:
        return {"state": "bound"}
    if row["challenge"]:
        return {"state": "claimed", "challenge": row["challenge"]}
    return {"state": "pending", "code": row["code"]}


def hex64(value):
    return isinstance(value, str) and bool(re.fullmatch("[0-9a-f]{64}", value))


def power_policy(path):
    try:
        if path.stat().st_mode & 0o077:
            return None
        data = json.loads(path.read_bytes())
        if isinstance(data, dict) and all(hex64(data.get(k)) for k in ("key", "person", "device", "adapter")):
            return data
    except (OSError, ValueError):
        pass
    return None


def shutdown_request(db, policy, body, now):
    if not policy:
        raise Failure(403, "disabled")
    if (set(body) != {"op", "at", "id", "mac"} or body["op"] not in ("submit", "receipt")
            or type(body["at"]) is not int or abs(now*1000-body["at"]) > 8000
            or not hex64(body["id"]) or not hex64(body["mac"])):
        raise Failure()
    op, uid = body["op"], body["id"]
    prefix = f"collector-pc-v1:{op}:{uid}:{body['at']}"

    def sign(value):
        return hmac.new(policy["key"].encode(), value.encode(), hashlib.sha256).hexdigest()

    if not hmac.compare_digest(sign(prefix), body["mac"]):
        raise Failure(403, "denied")

    def reply(state):
        return {"status": state, "mac": sign(prefix + ":" + state)}

    device = policy["device"]
    job = db.execute("SELECT * FROM shutdown_jobs WHERE id=? AND device=?", (uid, device)).fetchone()
    if job:
        if job["state"] == "queued" and job["expires"] <= now:
            return reply("expired")
        return reply(job["state"])
    if op == "receipt":
        return reply("unknown")
    ready = db.execute("""SELECT 1 FROM devices JOIN shutdown_ready USING(device)
                          WHERE device=? AND person=? AND code IS NULL""",
                       (device, policy["person"])).fetchone()
    if not ready:
        return reply("no_shutdown")
    if control_busy(db, device, now):
        return reply("busy")
    db.execute("INSERT INTO shutdown_jobs VALUES(?,?,?,?)", (uid, device, now+15, "queued"))
    return reply("queued")


def power_push(db, policy, row, nonce, now):
    result = {"state": "bound"}
    device = row["device"]
    if nonce is not None and not hex64(nonce):
        raise Failure()
    if not policy or device != policy["device"] or policy["person"] != row["person"] or not nonce:
        db.execute("DELETE FROM shutdown_ready WHERE device=?", (device,))
        db.execute("DELETE FROM shutdown_jobs WHERE device=? AND state='queued'", (device,))
        return result
    db.execute("INSERT OR REPLACE INTO shutdown_ready VALUES(?,?)", (device, now))
    pending = db.execute("SELECT * FROM shutdown_jobs WHERE device=? AND state='queued' AND expires>?",
                         (device, now)).fetchone()
    if pending:
        db.execute("UPDATE shutdown_jobs SET state='delivered' WHERE id=?", (pending["id"],))
        result["shutdown"] = dict(id=pending["id"], nonce=nonce, adapter=policy["adapter"],
                                  expires=pending["expires"])
    return result


ACTIONS = ("shutdown", "library", "steam_status", "launch", "close", "update", "boost_open",
           "boost_start", "boost_pause", "boost_exit", "boost_status")
RESERVED = ("queued", "delivered", "busy", "unbound", "unavailable", "unknown", "expired", "rejected",
            "upgrade_required")


def control_request(db, row, body, now):
    if (set(body) != {"op", "personId", "action", "id", "appId"}
            or body["op"] not in ("submit", "receipt") or not hex64(body["id"])):
        raise Failure()
    uid, action, app = body["id"], body["action"], body["appId"]
    if (action not in ACTIONS or type(app) is not int or not 0 <= app < 10_000_000
            or (action in ("launch", "close", "update", "boost_start") and not app)
            or (action in ("shutdown", "steam_status") and app)):
        raise Failure()
    if not row or row["code"] is not None:
        return {"status": "unbound"}
    device = row["device"]
    job = db.execute("""SELECT * FROM control_jobs WHERE id=? AND device=? AND action=? AND app=?""",
                     (uid, device, action, app)).fetchone()
    if job:
        state = job["state"]
        if state == "queued" and job["expires"] <= now:
            state = "expired"
        if state in ("delivered", "received") and job["expires"] + 45 <= now:
            state = "delivery_unconfirmed" if state == "delivered" else "result_unconfirmed"
        reply = {"status": state}
        if job["detail"]:
            reply["detail"] = job["detail"]
        return reply
    if body["op"] == "receipt":
        return {"status": "unknown"}
    if db.execute("SELECT 1 FROM control_ids WHERE id=?", (uid,)).fetchone():
        return {"status": "rejected"}
    if not db.execute("SELECT 1 FROM control_ready WHERE device=?", (device,)).fetchone():
        return {"status": "unavailable"}
    if not supports_action(db, device, action, app):
        return {"status": "upgrade_required"}
    if control_busy(db, device, now):
        return {"status": "busy"}
    # Keep a short-lived opaque ID tombstone even across unbind + rebind.
    db.execute("INSERT INTO control_ids VALUES(?,?)", (uid, now+86400))
    db.execute("INSERT INTO control_jobs VALUES(?,?,?,?,?,'queued','')", (uid, device, action, app, now+15))
    return {"status": "queued"}


def supports_action(db, device, action, app):
    targeted = action == "library" and app
    if not targeted and action not in ("boost_exit", "steam_status"):
        return True
    row = db.execute("SELECT version FROM collector_versions WHERE device=?", (device,)).fetchone()
    return bool(row and tuple(map(int, row[0].split("."))) >= (0, 5, 3 if targeted else 0))


def control_busy(db, device, now):
    # Only outstanding deliveries and receipts occupy the device.
    return db.execute("""SELECT 1 FROM control_jobs WHERE device=? AND (
                (state='queued' AND expires>?) OR (state IN ('delivered','received') AND expires>?))
            UNION ALL SELECT 1 FROM shutdown_jobs WHERE device=? AND (
                (state='queued' AND expires>?) OR (state='delivered' AND expires>=?)) LIMIT 1""",
            (device, now, now-45, device, now, now-10)).fetchone()


def control_push(db, device, nonce, now, result):
    if nonce is None:
        db.execute("DELETE FROM control_ready WHERE device=?", (device,))
        db.execute("UPDATE control_jobs SET state='rejected' WHERE device=? AND state='queued'", (device,))
        return result
    if not hex64(nonce):
        raise Failure()
    db.execute("INSERT OR REPLACE INTO control_ready VALUES(?,?)", (device, now))
    job = db.execute("SELECT * FROM control_jobs WHERE device=? AND state='queued' AND expires>?",
                     (device, now)).fetchone()
    if job and "shutdown" not in result:
        if not supports_action(db, device, job["action"], job["app"]):
            db.execute("UPDATE control_jobs SET state='upgrade_required' WHERE id=?", (job["id"],))
            return result
        db.execute("UPDATE control_jobs SET state='delivered' WHERE id=?", (job["id"],))
        result["control"] = dict(id=job["id"], nonce=nonce, expires=job["expires"],
                                 action=job["action"], appId=job["app"])
    return result


def control_result(db, device, body, now):
    result, detail = body.get("result"), body.get("detail")
    if (set(body) != {"controlId", "result", "detail"} or not hex64(body["controlId"])
            or not isinstance(result, str) or not re.fullmatch("[a-z][a-z0-9_]{0,39}", result)
            or result in RESERVED or not isinstance(detail, str)
            or not detail.replace("\n", "").isprintable() or len(detail.encode()) > 3000):
        raise Failure()
    if not db.execute("""UPDATE control_jobs SET state=?,detail=? WHERE device=? AND id=?
                          AND state IN ('delivered','received') AND expires>?""",
                      (result, detail, device, body["controlId"], now-45)).rowcount:
        if db.execute("SELECT 1 FROM control_jobs WHERE device=? AND id=? AND state=? AND detail=?",
                      (device, body["controlId"], result, detail)).fetchone():
            return {"state": "bound"}
        raise Failure(409, "stale")
    return {"state": "bound"}


class Store:
    def __init__(self, path, catalog=CATALOG, clock=time.time):
        self.path, self.clock = path, clock
        self.policy = Path(path).with_name("shutdown.json")
        queue = Path(path).parent / "history"
        queue.mkdir(mode=0o700, exist_ok=True)
        self.outbox = queue / "queue.sqlite3"
        with closing(sqlite3.connect(self.outbox)) as queue_db:
            queue_db.execute("""CREATE TABLE IF NOT EXISTS samples (
                seq INTEGER PRIMARY KEY AUTOINCREMENT, alias TEXT NOT NULL,
                reported INTEGER NOT NULL, metrics TEXT NOT NULL)""")
        entries = json.loads(Path(catalog).read_text(encoding="utf-8"))
        self.titles = {int(key): entry["title"] for key, entry in entries.items()}
        self.games = {0, *self.titles}
        with closing(sqlite3.connect(path)) as db:
            db.execute("""CREATE TABLE IF NOT EXISTS devices (
                device TEXT PRIMARY KEY, person TEXT UNIQUE, code TEXT UNIQUE,
                expires INTEGER, challenge TEXT, metrics TEXT, reported INTEGER,
                CHECK ((code IS NULL) = (expires IS NULL)),
                CHECK (code IS NOT NULL OR person IS NOT NULL)
            )""")

            db.execute("""CREATE TABLE IF NOT EXISTS control_ready (
                device TEXT PRIMARY KEY REFERENCES devices(device) ON DELETE CASCADE, last_seen INTEGER NOT NULL)""")
            db.execute("""CREATE TABLE IF NOT EXISTS control_ids (
                id TEXT PRIMARY KEY, expires INTEGER NOT NULL)""")
            db.execute("""CREATE TABLE IF NOT EXISTS control_jobs (
                id TEXT PRIMARY KEY, device TEXT NOT NULL REFERENCES devices(device) ON DELETE CASCADE,
                action TEXT NOT NULL, app INTEGER NOT NULL, expires INTEGER NOT NULL,
                state TEXT NOT NULL, detail TEXT NOT NULL)""")
            db.execute("""CREATE TABLE IF NOT EXISTS shutdown_ready (
                device TEXT PRIMARY KEY REFERENCES devices(device) ON DELETE CASCADE, last_seen INTEGER NOT NULL)""")
            db.execute("""CREATE TABLE IF NOT EXISTS shutdown_jobs (
                id TEXT PRIMARY KEY, device TEXT NOT NULL REFERENCES devices(device) ON DELETE CASCADE,
                expires INTEGER NOT NULL, state TEXT NOT NULL)""")
            db.execute("""CREATE TABLE IF NOT EXISTS aliases (
                device TEXT PRIMARY KEY REFERENCES devices(device) ON DELETE CASCADE,
                alias TEXT UNIQUE NOT NULL)""")

            db.execute("""CREATE TABLE IF NOT EXISTS collector_versions (
                device TEXT PRIMARY KEY REFERENCES devices(device) ON DELETE CASCADE,
                version TEXT NOT NULL, reported INTEGER NOT NULL)""")

            db.execute("""CREATE TABLE IF NOT EXISTS fps_diagnostics (
                device TEXT PRIMARY KEY REFERENCES devices(device) ON DELETE CASCADE,
                diagnostic TEXT NOT NULL)""")

    def steam(self, value):
        return steam_title(value, Path(self.path).resolve().with_name("steam.sqlite"))

    def run(self, path, body, device=None):
        if not isinstance(body, dict):
            raise Failure()
        with closing(sqlite3.connect(self.path, timeout=2)) as db, db:
            db.row_factory = sqlite3.Row
            db.execute("PRAGMA foreign_keys=ON")
            history = path == "/v1/push" and body.get("history") is True
            if history:
                db.execute("ATTACH DATABASE ? AS outbox", (str(self.outbox),))
            db.execute("BEGIN IMMEDIATE")
            now = int(self.clock())
            db.execute("DELETE FROM devices WHERE expires <= ?", (now,))
            db.execute("UPDATE devices SET metrics=NULL, reported=NULL WHERE reported < ?",
                       (now - SAMPLE_SECONDS,))
            db.execute("DELETE FROM fps_diagnostics WHERE device IN (SELECT device FROM devices WHERE reported IS NULL)")
            if path is None:
                db.execute("DELETE FROM control_jobs WHERE expires < ?", (now-300,))
                db.execute("DELETE FROM control_ids WHERE expires < ?", (now,))
                db.execute("DELETE FROM shutdown_jobs WHERE expires < ?", (now-86400,))
                return
            if path == "/internal/shutdown":
                return shutdown_request(db, power_policy(self.policy), body, now)
            if path in PRIVATE:
                return self.private(db, path, body, now)
            return self.public(db, path, body, device, now)

    def public(self, db, path, body, device, now):
        row = db.execute("SELECT * FROM devices WHERE device=?", (device,)).fetchone()
        if path == "/v1/push":
            if not row or row["code"] is not None:
                raise Failure(409, "not_bound")
            if "collectorVersion" in body:
                version = body["collectorVersion"]
                if not isinstance(version, str) or not re.fullmatch(
                        r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}", version):
                    raise Failure()
                db.execute("""INSERT INTO collector_versions VALUES(?,?,?)
                              ON CONFLICT(device) DO UPDATE SET version=excluded.version, reported=excluded.reported""",
                           (device, version, now))
            else:
                db.execute("DELETE FROM collector_versions WHERE device=?", (device,))
            if set(body) == {"collectorVersion", "controlNonce"}:
                nonce = body["controlNonce"]
                result = power_push(db, power_policy(self.policy), row, nonce, now)
                return control_push(db, device, nonce, now, result)
            if (set(body) - {"metrics", "history", "collectorVersion", "fpsDiagnostic", "shutdownNonce", "controlNonce", "telemetryOnly"}
                    or "metrics" not in body or type(body.get("history", False)) is not bool):
                raise Failure()
            if row["reported"] == now:
                raise Failure(429, "rate_limit")
            metrics = metrics_json(body["metrics"], self.games, self.steam)
            if "fpsDiagnostic" in body:
                db.execute("""INSERT INTO fps_diagnostics VALUES(?,?)
                              ON CONFLICT(device) DO UPDATE SET diagnostic=excluded.diagnostic""",
                           (device, fps_diagnostic(body["fpsDiagnostic"])))
            else:
                db.execute("DELETE FROM fps_diagnostics WHERE device=?", (device,))
            db.execute("UPDATE devices SET metrics=?, reported=? WHERE device=?", (metrics, now, device))
            if body.get("history") is True:
                db.execute("INSERT INTO aliases VALUES(?,?) ON CONFLICT(device) DO NOTHING",
                           (device, secrets.token_hex(6)))
                alias = db.execute("SELECT alias FROM aliases WHERE device=?", (device,)).fetchone()[0]
                history_values = dict(body["metrics"])
                if "collectorVersion" in body:
                    history_values["_version"] = body["collectorVersion"]
                if "fpsDiagnostic" in body:
                    history_values["_fps"] = body["fpsDiagnostic"]["status"]
                db.execute("INSERT INTO outbox.samples(alias,reported,metrics) VALUES(?,?,?)",
                           (alias, now, json.dumps(history_values)))
                # Bound disk usage during an extended database outage.
                db.execute("DELETE FROM outbox.samples WHERE seq <= last_insert_rowid() - 50000")
            if body.get("telemetryOnly") is True:
                return {"state": "bound"}
            result = power_push(db, power_policy(self.policy), row, body.get("shutdownNonce"), now)
            return control_push(db, device, body.get("controlNonce"), now, result)
        if path == "/v1/status" and "controlId" in body:
            return control_result(db, device, body, now)
        if path == "/v1/status" and "shutdownId" in body:
            if (set(body) != {"shutdownId", "result"} or not hex64(body["shutdownId"])
                    or body["result"] not in ("shutdown_requested", "declined")):
                raise Failure()
            if not db.execute("""UPDATE shutdown_jobs SET state=? WHERE device=? AND id=?
                              AND state='delivered' AND expires>=?""",
                              (body["result"], device, body["shutdownId"], now-10)).rowcount:
                raise Failure(409, "stale")
            return {"state": "bound"}
        if path == "/v1/confirm":
            if (set(body) != {"challenge", "accept"} or type(body["accept"]) is not bool
                    or not isinstance(body["challenge"], str)
                    or not re.fullmatch("[0-9]{6}", body["challenge"])):
                raise Failure()
            if not row or row["challenge"] != body["challenge"]:
                raise Failure(409, "claim_changed")
            if body["accept"]:
                db.execute("UPDATE devices SET code=NULL, expires=NULL, challenge=NULL WHERE device=?",
                           (device,))
                return {"state": "bound"}
            db.execute("DELETE FROM devices WHERE device=?", (device,))
            return pairing(db, device, now, row["code"])
        if body:
            raise Failure()
        if path == "/v1/reset":
            db.execute("DELETE FROM devices WHERE device=?", (device,))
            return {"state": "unbound"}
        if path == "/v1/pair" and not row:
            if db.execute("SELECT count(*) FROM devices WHERE code IS NOT NULL").fetchone()[0] >= 64:
                raise Failure(429, "rate_limit")
            return pairing(db, device, now)
        return status(row)

    def private(self, db, path, body, now):
        person = person_key(body)
        row = db.execute("SELECT * FROM devices WHERE person=?", (person,)).fetchone()
        if path == "/internal/control":
            return control_request(db, row, body, now)
        if path == "/internal/claim":
            code = body.get("code")
            if (set(body) != {"personId", "code"} or not isinstance(code, str)
                    or not re.fullmatch("[A-Z0-9]{4}-[A-Z0-9]{4}", code)):
                raise Failure()
            if row:
                if row["code"] == code:
                    return status(row)
                raise Failure(409, "already_linked")
            challenge = f"{secrets.randbelow(1000000):06d}"
            if db.execute("UPDATE devices SET person=?, challenge=? WHERE code=? AND person IS NULL",
                          (person, challenge, code)).rowcount:
                return {"state": "claimed", "challenge": challenge}
            raise Failure(404, "code_unavailable")
        if set(body) != {"personId"}:
            raise Failure()
        metadata = {}
        if row and row["code"] is None and path in ("/internal/device", "/internal/query"):
            version = db.execute("SELECT version, reported FROM collector_versions WHERE device=?",
                                 (row["device"],)).fetchone()
            if version:
                metadata = {"collectorVersion": version[0], "versionAgeSeconds": max(0, now - version[1])}
            fps = db.execute("SELECT diagnostic FROM fps_diagnostics WHERE device=?", (row["device"],)).fetchone()
            if fps:
                diagnostic = json.loads(fps[0])
                metadata.update(fpsDiagnostic=diagnostic, fpsReason=FPS_STATUS[diagnostic["status"]],
                                fpsAgeSeconds=max(0, now - row["reported"]))
        if path == "/internal/device":
            if not row or row["code"] is not None:
                return {"state": "unbound"}
            alias = db.execute("SELECT alias FROM aliases WHERE device=?", (row["device"],)).fetchone()
            return {"state": "bound", "historyAlias": alias[0] if alias else None,
                    "metrics": sorted(LIMITS), **metadata}
        if path == "/internal/revoke":
            db.execute("DELETE FROM devices WHERE person=?", (person,))
            return {"state": "unbound"}
        result = status(row)
        result.update(metadata)
        if row:
            heartbeat = db.execute("SELECT last_seen FROM control_ready WHERE device=?", (row["device"],)).fetchone()
            if heartbeat:
                result["controlAgeSeconds"] = max(0, now - heartbeat[0])
        if row and row["metrics"]:
            result.update(metrics=json.loads(row["metrics"]), ageSeconds=max(0, now - row["reported"]))
            for field, key, labels in (("cpu_sensor_status", "cpuReason", CPU_STATUS),
                                       ("update_status", "updateReason", UPDATE_STATUS)):
                if field in result["metrics"]:
                    result[key] = labels[int(result["metrics"][field])]
            gid = result["metrics"].get("game_id", 0)
            game = self.titles.get(gid) or self.steam(gid)
            if game:
                if result["metrics"].get("game_foreground") == 0:
                    game = game[:100] + "（Steam 运行中，未确认在前台）"
                result["gameTitle"] = game
        return result


def unique_fields(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise Failure()
    return result


class Listener(ThreadingHTTPServer):
    def __init__(self, address, store, internal_token=None, monotonic=time.monotonic):
        self.monotonic = monotonic
        self.store, self.token = store, internal_token
        self.slots = threading.BoundedSemaphore(12)
        self.lock = threading.Lock()
        self.window, self.counts = None, {}
        super().__init__(address, Handler)

    def limit(self, key, maximum):
        with self.lock:
            minute = int(self.monotonic()) // 60
            if minute != self.window:
                self.window, self.counts = minute, {}
            self.counts[key] = self.counts.get(key, 0) + 1
            if self.counts[key] > maximum:
                raise Failure(429, "rate_limit")

    def process_request(self, request, client_address):
        if not self.slots.acquire(False):
            self.shutdown_request(request)
            return
        try:
            request.settimeout(5)
            super().process_request(request, client_address)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.slots.release()


class Handler(BaseHTTPRequestHandler):
    def handle(self):
        try:
            super().handle()
        except (ConnectionError, TimeoutError):
            pass

    def log_message(self, *args):
        pass

    def dispatch(self):
        server = self.server
        server.limit("all", 600)
        if self.path not in (PRIVATE if server.token else PUBLIC):
            raise Failure(404, "not_found")
        auth = self.headers.get_all("Authorization", [])
        if len(auth) != 1 or not auth[0].startswith("Bearer "):
            raise Failure(401, "unauthorized")
        token = auth[0][7:]
        device = None
        if server.token:
            if not token.isascii() or not hmac.compare_digest(token, server.token):
                raise Failure(401, "unauthorized")
        else:
            if not re.fullmatch("[0-9a-f]{64}", token):
                raise Failure(401, "unauthorized")
            device = digest(token)
            server.limit(device, 90)
        lengths = self.headers.get_all("Content-Length", [])
        if ("Transfer-Encoding" in self.headers or self.headers.get_content_type() != "application/json"
                or len(lengths) != 1 or not re.fullmatch("[0-9]{1,10}", lengths[0])):
            raise Failure()
        size = int(lengths[0])
        if size > MAX_BODY:
            raise Failure(413, "too_large")
        raw = self.rfile.read(size)
        if len(raw) != size:
            raise Failure()
        body = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_fields)
        if self.path == "/internal/claim" and isinstance(body, dict):
            server.limit(person_key(body), 8)
        return server.store.run(self.path, body, device)

    def do_POST(self):
        try:
            response = self.dispatch()
            code = 200
        except Failure as error:
            code, response = error.status, {"error": error.error}
        except (ValueError, RecursionError):
            code, response = 400, {"error": "invalid_request"}
        except (sqlite3.Error, OSError):
            code, response = 503, {"error": "busy"}
        data = json.dumps(response, separators=(",", ":")).encode()
        self.send_response(code)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def main():
    os.umask(0o077)
    token = os.getenv("AMADEUS_COLLECTOR_TOKEN", "")
    if not token:
        token = Path("/run/secrets/amadeus_collector_token").read_text(encoding="ascii").strip()
    if not re.fullmatch("[!-~]{32,256}", token):
        raise SystemExit("Set AMADEUS_COLLECTOR_TOKEN to a random private value")
    store = Store(os.getenv("AMADEUS_COLLECTOR_DB", "collector.sqlite3"),
                  os.getenv("COLLECTOR_CATALOG", CATALOG))

    def address(side, port):
        return (os.getenv(f"COLLECTOR_{side}_HOST", "127.0.0.1"),
                int(os.getenv(f"COLLECTOR_{side}_PORT", port)))

    with Listener(address("PUBLIC", 19283), store) as public, \
            Listener(address("PRIVATE", 19284), store, token) as private:
        for listener in (public, private):
            threading.Thread(target=listener.serve_forever, daemon=True).start()
        while True:
            time.sleep(60)
            store.run(None, {})


if __name__ == "__main__":
    main()
