import concurrent.futures
import http.client
import json
import secrets
import tempfile
import threading
import unittest
from pathlib import Path

from collector import Failure, Listener, Store, MAX_BODY, PAIR_SECONDS, SAMPLE_SECONDS


class TestCollector(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.db = Path(tmp.name) / "data.sqlite3"
        self.now = 1000
        self.store = Store(self.db, clock=lambda: self.now)
        self.key = secrets.token_hex(32)
        self.admin = secrets.token_hex(32)
        self.me = {"personId": "person:test-one"}
        self.other = {"personId": "person:test-two"}
        self.public = self.listen(None)
        self.private = self.listen(self.admin)

    def listen(self, token):
        server = Listener(("127.0.0.1", 0), self.store, token, monotonic=lambda: self.now)
        worker = threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True)
        worker.start()
        self.addCleanup(server.server_close)
        self.addCleanup(worker.join)
        self.addCleanup(server.shutdown)
        return server

    def post(self, path, body=None, expected=200, *, key=None, server=None):
        private = path.startswith("/internal/")
        server = server or (self.private if private else self.public)
        if key is None:
            key = self.admin if private else self.key
        if body is None:
            body = {}
        raw = body if isinstance(body, bytes) else json.dumps(body).encode()
        client = http.client.HTTPConnection(*server.server_address, timeout=4)
        try:
            client.request("POST", path, raw,
                           {"Authorization": f"Bearer {key}", "Content-Type": "application/json"})
            response = client.getresponse()
            data = json.loads(response.read())
            self.assertEqual(response.getheader("Cache-Control"), "no-store")
            self.assertEqual(response.status, expected, data)
            return data
        finally:
            client.close()

    def claim(self):
        code = self.post("/v1/pair")["code"]
        self.assertRegex(code, r"^[A-Z0-9]{4}-[A-Z0-9]{4}$")
        claim = self.post("/internal/claim", dict(self.me, code=code))
        self.assertRegex(claim["challenge"], "^[0-9]{6}$")
        return code, claim

    def bind(self):
        _, claim = self.claim()
        self.assertEqual(self.post("/v1/confirm", {"challenge": claim["challenge"], "accept": True}),
                         {"state": "bound"})

    def control_setup(self):
        self.bind()
        self.control = "/internal/control"
        self.cmd = dict(self.me, op="submit", id=secrets.token_hex(32), action="launch", appId=578080)
        self.sample = dict(metrics={"cpu_busy_percent": 1}, controlNonce=secrets.token_hex(32))

    def test_control_binding_isolation_and_one_shot(self):
        self.control_setup()
        other_key = secrets.token_hex(32)
        code = self.post("/v1/pair", key=other_key)["code"]
        challenge = self.post("/internal/claim", dict(self.other, code=code))["challenge"]
        other = dict(self.cmd, **self.other, action="shutdown", appId=0, id=secrets.token_hex(32))
        self.assertEqual(self.post(self.control, other)["status"], "unbound")
        self.post("/v1/confirm", dict(challenge=challenge, accept=True), key=other_key)
        self.assertEqual(self.post(self.control, self.cmd)["status"], "unavailable")
        for key in [self.key, other_key]:
            self.post("/v1/push", self.sample, key=key)
        self.assertEqual(self.post(self.control, self.cmd)["status"], "queued")
        self.assertEqual(self.post(self.control, dict(self.cmd, **self.other))["status"], "rejected")
        self.assertEqual(self.post(self.control, other)["status"], "queued")
        self.now += 4
        for key, body in [(other_key, other), (self.key, self.cmd)]:
            sample = dict(self.sample, controlNonce=secrets.token_hex(32))
            job = self.post("/v1/push", sample, key=key)["control"]
            self.assertEqual(job, dict(id=body["id"], nonce=sample["controlNonce"], expires=self.now+11,
                                       action=body["action"], appId=body["appId"]))
            self.assertEqual(self.post(self.control, body)["status"], "delivered")
            self.assertEqual(self.post(self.control, dict(body, id=secrets.token_hex(32)))["status"], "busy")
        self.now += 4
        self.assertNotIn("control", self.post("/v1/push", self.sample))
        ack = dict(controlId=self.cmd["id"], result="launch_requested", detail="测试\n游戏")
        self.post("/v1/status", ack, 409, key=other_key)
        for changes in (dict(result="queued"), dict(result=[]), dict(detail="\x00"),
                        dict(detail="x"*3001), dict(detail={}), dict(result="a"*41)):
            self.post("/v1/status", dict(ack, **changes), 400)
        self.post("/v1/status", ack)
        self.post("/v1/status", ack, 409)
        receipt = dict(self.cmd, op="receipt")
        self.assertEqual(self.post(self.control, receipt), dict(status=ack["result"], detail=ack["detail"]))
        self.assertEqual(self.post(self.control, dict(receipt, **self.other)), dict(status="unknown"))
        self.post("/internal/revoke", self.me)
        self.bind()
        self.assertEqual(self.post(self.control, receipt), dict(status="unknown"))
        self.assertEqual(self.post(self.control, self.cmd), dict(status="rejected"))

    def test_exit_needs_a_capable_client_at_submission_and_delivery(self):
        self.control_setup()
        request = dict(self.cmd, action="boost_exit", appId=0)
        legacy = dict(self.sample, collectorVersion="0.4.9")
        current = dict(self.sample, collectorVersion="0.5.0")
        self.post("/v1/push", legacy)
        self.assertEqual(self.post(self.control, request)["status"], "upgrade_required")
        self.now += 4
        self.post("/v1/push", current)
        self.assertEqual(self.post(self.control, request)["status"], "queued")
        self.now += 4
        self.assertNotIn("control", self.post("/v1/push", legacy))
        self.assertEqual(self.post(self.control, dict(request, op="receipt"))["status"], "upgrade_required")
        self.now += 4
        self.post("/v1/push", dict(current, collectorVersion="0.10.0"))
        named = dict(request, id=secrets.token_hex(32), appId=578080)
        self.assertEqual(self.post(self.control, named)["status"], "queued")
        self.now += 4
        job = self.post("/v1/push", current)["control"]
        self.assertEqual((job["action"], job["appId"]), ("boost_exit", 578080))
        self.post("/v1/status", dict(controlId=job["id"], result="booster_exited", detail=""))
        self.assertEqual(self.post(self.control, dict(named, op="receipt"))["status"], "booster_exited")

    def test_steam_status_is_read_only_and_versioned(self):
        self.control_setup()
        request = dict(self.cmd, action="steam_status", appId=0)
        self.post(self.control, dict(request, appId=1), 400)
        self.post("/v1/push", self.sample)
        self.assertEqual(self.post(self.control, request)["status"], "upgrade_required")
        self.now += 4
        sample = dict(self.sample, collectorVersion="0.5.0")
        self.post("/v1/push", sample)
        self.assertEqual(self.post(self.control, request)["status"], "queued")
        self.now += 4
        job = self.post("/v1/push", sample)["control"]
        self.assertEqual((job["action"], job["appId"]), ("steam_status", 0))
        self.post("/v1/status", dict(controlId=job["id"], result="upgrade_required", detail=""), 400)
        self.post("/v1/status", dict(controlId=job["id"], result="ready", detail=""))
        self.assertEqual(self.post(self.control, dict(request, op="receipt")), {"status": "ready"})

    def test_followup_after_long_acceleration(self):
        self.control_setup()
        self.post("/v1/push", self.sample)
        boost = dict(self.cmd, action="boost_start")
        self.assertEqual(self.post(self.control, boost)["status"], "queued")
        self.now += 6
        self.assertIn("control", self.post("/v1/push", self.sample))
        self.now += 30
        self.post("/v1/status", dict(controlId=boost["id"], result="accelerated", detail=""))
        launch = dict(self.cmd, id=secrets.token_hex(32))
        self.assertEqual(self.post(self.control, launch)["status"], "queued")

    def test_control_protocol_and_expiry(self):
        self.control_setup()
        self.post(self.control, self.cmd, 401, key=self.key)
        self.post(self.control, self.cmd, 404, server=self.public)
        self.post("/v1/push", dict(self.sample, controlNonce="123"), 400)
        for changes in (dict(action="shutdown"), dict(action="shell"), dict(id="x"), dict(appId=True),
                        dict(action="boost_start", appId=0), dict(action="library"), dict(appId=-1),
                        dict(appId=10000000), dict(target="not-me"), dict(action=[]), dict(op="queue")):
            self.post(self.control, dict(self.cmd, **changes), 400)
        self.post("/v1/push", self.sample)
        self.assertEqual(self.post(self.control, self.cmd)["status"], "queued")
        self.now += 16
        self.assertEqual(self.post(self.control, self.cmd)["status"], "expired")
        self.assertEqual(self.post(self.control, dict(self.cmd, id=secrets.token_hex(32)))["status"], "unavailable")
        self.assertNotIn("control", self.post("/v1/push", self.sample))
        next_cmd = dict(self.cmd, id=secrets.token_hex(32))
        self.assertEqual(self.post(self.control, next_cmd)["status"], "queued")
        self.now += 4
        self.post("/v1/push", dict(metrics=self.sample["metrics"]))
        self.assertEqual(self.post(self.control, next_cmd)["status"], "rejected")
        self.now += 2
        self.assertNotIn("control", self.post("/v1/push", self.sample))
        cmd = dict(self.cmd, id=secrets.token_hex(32))
        self.assertEqual(self.post(self.control, cmd)["status"], "queued")
        self.now += 1
        self.assertIn("control", self.post("/v1/push", self.sample))
        self.now += 76
        self.post("/v1/status", dict(controlId=cmd["id"], result="ok", detail=""), 409)
        self.assertEqual(self.post(self.control, cmd)["status"], "unknown")
        self.now += 310
        self.store.run(None, {})
        self.assertEqual(self.post(self.control, cmd)["status"], "rejected")

    def test_control_exclusive_with_legacy_shutdown(self):
        self.power_setup()
        sample = dict(self.push, controlNonce=self.push["shutdownNonce"])
        self.post("/v1/push", sample)
        request = dict(self.me, op="submit", id=secrets.token_hex(32), action="shutdown", appId=0)
        path = "/internal/control"
        self.assertEqual(self.power(), "queued")
        self.assertEqual(self.post(path, request)["status"], "busy")
        self.now += 5
        reply = self.post("/v1/push", sample)
        self.assertIn("shutdown", reply)
        self.assertNotIn("control", reply)
        self.now += 91
        self.post("/v1/push", sample)
        self.assertEqual(self.post(path, request)["status"], "queued")
        self.assertEqual(self.power(uid=secrets.token_hex(32)), "busy")
        self.now += 5
        reply = self.post("/v1/push", sample)
        self.assertIn("control", reply)
        self.assertNotIn("shutdown", reply)
        self.post("/v1/status", dict(controlId=request["id"], result="shutdown_requested", detail=""))
        self.assertEqual(self.post(path, request)["status"], "shutdown_requested")
        self.assertEqual(self.post(path, dict(request, id=secrets.token_hex(32)))["status"], "queued")

    def power_setup(self):
        import hashlib
        self.bind()
        self.policy = dict(person=hashlib.sha256(self.me['personId'].encode()).hexdigest(),
                           device=hashlib.sha256(self.key.encode()).hexdigest(),
                           adapter=secrets.token_hex(32), key=secrets.token_hex(32))
        self.store.policy.write_text(json.dumps(self.policy))
        self.store.policy.chmod(0o600)
        self.push = dict(metrics={"cpu_busy_percent":1}, shutdownNonce=secrets.token_hex(32))
        self.uid = secrets.token_hex(32)

    def power(self, op="submit", uid=None, invalid=False):
        import hashlib, hmac
        uid = uid or self.uid
        at = self.now*1000
        prefix = f"collector-pc-v1:{op}:{uid}:{at}"
        def sign(message):
            return hmac.new(self.policy['key'].encode(),message.encode(),hashlib.sha256).hexdigest()
        body = dict(id=uid,op=op,at=at,mac=secrets.token_hex(32) if invalid else sign(prefix))
        reply = self.post('/internal/shutdown', body, 403 if invalid else 200)
        if not invalid:
            self.assertEqual(reply["mac"],sign(prefix+":"+reply["status"]))
            return reply["status"]

    def test_one_shot_shutdown(self):
        self.power_setup()
        self.assertEqual(self.power(), "no_shutdown")
        self.post("/v1/push", self.push)
        self.power(invalid=True)
        self.assertEqual(self.power(), "queued")
        self.assertEqual(self.power(uid=secrets.token_hex(32)), "busy")
        self.now += 5
        data=self.post("/v1/push",self.push)
        self.assertEqual(data["shutdown"],dict(id=self.uid, adapter=self.policy["adapter"],
                         nonce=self.push["shutdownNonce"],expires=self.now+10))
        self.assertEqual(self.power(), "delivered")
        self.now += 5
        self.assertNotIn("shutdown", self.post("/v1/push",self.push))
        ack=dict(shutdownId=self.uid,result="shutdown_requested")
        self.post("/v1/status",ack,409,key=secrets.token_hex(32))
        self.post("/v1/status",ack)
        self.post("/v1/status",ack,409)
        self.assertEqual(self.power("receipt"),"shutdown_requested")
        self.post("/internal/revoke", self.me)
        self.assertEqual(self.power(), "no_shutdown")

    def test_power_expiry_and_old_client(self):
        self.power_setup()
        self.post("/v1/push", self.push)
        self.assertEqual(self.power(), "queued")
        self.now += 16
        self.assertNotIn("shutdown",self.post("/v1/push",self.push))
        self.assertEqual(self.power("receipt"), "expired")
        self.now += 100
        self.post("/v1/push",dict(metrics=self.push["metrics"]))
        self.assertEqual(self.power(), "no_shutdown")
        self.now += 1
        self.policy["device"]=secrets.token_hex(32)
        self.store.policy.write_text(json.dumps(self.policy))
        self.post("/v1/push",self.push)
        self.assertEqual(self.power(), "no_shutdown")

    def test_version_optional_expires_separately_and_unbind_clears_it(self):
        self.bind()
        data = {"metrics": {"cpu_busy_percent": 10}}
        for value in (None, 7, "1.0", "01.2.3", "1.2.3 extra", "1.2.3\n"):
            self.post("/v1/push", dict(data, collectorVersion=value), 400)
        self.post("/v1/push", dict(data, collectorVersion="0.1.7"))
        self.assertEqual(self.post("/v1/status"), {"state": "bound"})
        self.now += SAMPLE_SECONDS + 1
        for path in ("/internal/device", "/internal/query"):
            result = self.post(path, self.me)
            self.assertEqual(result["collectorVersion"], "0.1.7")
            self.assertEqual(result["versionAgeSeconds"], SAMPLE_SECONDS + 1)
        self.assertNotIn("metrics", result)
        self.post("/v1/push", data)
        self.assertNotIn("collectorVersion", self.post("/internal/query", self.me))
        self.now += 2
        self.post("/v1/push", dict(data, collectorVersion="1.2.3"))
        self.post("/v1/reset")
        self.bind()
        self.assertNotIn("collectorVersion", self.post("/internal/device", self.me))

    def test_fps_reason_is_private_bounded_and_tracks_only_current_sample(self):
        self.bind()
        data = {"metrics": {"cpu_busy_percent": 10}}
        denial = {"status": "etw_denied", "code": 6}
        for bad in (None, [], {}, {"status": []}, {"status": "arbitrary text"},
                    dict(denial, log="private"), dict(denial, code=True),
                    dict(denial, code=-1), dict(denial, code=2**32), dict(denial, code="6")):
            self.post("/v1/push", dict(data, fpsDiagnostic=bad), 400)
        self.post("/v1/push", dict(data, fpsDiagnostic=denial))
        self.assertEqual(self.post("/v1/status"), {"state": "bound"})
        self.now += 5
        for path in ("/internal/device", "/internal/query"):
            result = self.post(path, self.me)
            self.assertEqual(result["fpsDiagnostic"], denial)
            self.assertEqual(result["fpsAgeSeconds"], 5)
            self.assertIn("被拒绝", result["fpsReason"])
        self.post("/v1/push", dict(data, fpsDiagnostic={"status": "ok"}))
        self.assertEqual(self.post("/internal/query", self.me)["fpsDiagnostic"], {"status": "ok"})
        self.now += 2
        self.post("/v1/push", data)
        self.assertNotIn("fpsDiagnostic", self.post("/internal/query", self.me))
        self.now += 2
        self.post("/v1/push", dict(data, fpsDiagnostic=denial))
        self.now += SAMPLE_SECONDS + 1
        self.assertNotIn("fpsDiagnostic", self.post("/internal/device", self.me))
        self.post("/v1/push", dict(data, fpsDiagnostic=denial))
        self.post("/v1/reset")
        self.bind()
        self.assertNotIn("fpsDiagnostic", self.post("/internal/query", self.me))

    def test_health_and_session(self):
        import history
        import sqlite3
        from contextlib import closing
        self.bind()
        for invalid in (-1, 99, 2.5):
            self.post("/v1/push", {"metrics": {"cpu_sensor_status": invalid}}, 400)
        self.post("/v1/push", {"history": True, "collectorVersion": "0.1.9",
            "fpsDiagnostic": {"status": "etw_denied", "code": 6},
            "metrics": {"cpu_sensor_status": 4., "update_status": 2., "collector_cpu_percent": 0.2,
                        "session_seconds": 70, "session_avg_fps": 100}})
        current = self.post("/internal/query", self.me)
        self.assertIn("PawnIO", current["cpuReason"])
        self.assertEqual(current["updateReason"], "已是最新版")
        payload = []
        with closing(sqlite3.connect(self.store.outbox)) as db:
            history.drain(db, payload.append)
        self.assertIn('title="0.1.9"', payload[0].decode())
        self.assertIn("ETW 跟踪会话访问被拒绝", payload[0].decode())
        for field in ("_version", "_fps"):
            with self.assertRaises(ValueError):
                history.encode([(1, "f"*12, 1, json.dumps({field: "private text"}))])

    def test_steam_catalog(self):
        import sqlite3
        self.bind()
        db = sqlite3.connect(self.db.with_name("steam.sqlite"))
        db.execute("CREATE TABLE games(id INTEGER PRIMARY KEY, title TEXT)")
        db.execute("INSERT INTO games VALUES(123, 'Test Game')")
        db.commit()
        db.close()
        for bad in (1000000124, 1000000123.5):
            self.post("/v1/push", {"metrics": {"game_id": bad}}, 400)
        self.post("/v1/push", {"metrics": {"game_id": 1000000123, "present_fps": 97}})
        self.assertEqual(self.post("/internal/query", self.me)["gameTitle"], "Test Game")

        self.now += 2
        self.post("/v1/push", {"metrics": {"game_id": 1000000123, "game_foreground": 0}})
        result = self.post("/internal/query", self.me)
        self.assertIn("未确认在前台", result["gameTitle"])
        self.assertNotIn("present_fps", result["metrics"])

    def test_device_directory_is_private_and_hides_claims(self):
        _, claim = self.claim()
        self.post("/internal/device", self.me, 404, server=self.public)
        self.assertEqual(self.post("/internal/device", self.me), {"state": "unbound"})
        self.post("/v1/confirm", {"challenge": claim["challenge"], "accept": True})
        device = self.post("/internal/device", self.me)
        self.assertEqual(set(device), {"state", "metrics", "historyAlias"})
        self.assertIsNone(device["historyAlias"])
        self.assertIn("present_fps", device["metrics"])
        self.post("/v1/push", {"metrics": {"present_fps": 85}, "history": True})
        self.assertRegex(self.post("/internal/device", self.me)["historyAlias"], "^[a-f0-9]{12}$")
        self.assertEqual(self.post("/internal/device", self.other), {"state": "unbound"})
        self.post("/internal/revoke", self.me)
        self.assertEqual(self.post("/internal/device", self.me), {"state": "unbound"})

    def test_steam_label_is_generated_locally(self):
        import history
        from unittest.mock import patch
        with patch.object(history, "STEAM", self.db.with_name("steam.sqlite")):
            history.title.cache_clear()
            import sqlite3
            db = sqlite3.connect(history.STEAM)
            db.execute("CREATE TABLE games(id INTEGER PRIMARY KEY, title TEXT)")
            db.execute("INSERT INTO games VALUES(858, ?)", ('Test "星"',))
            db.commit()
            db.close()
            raw = json.dumps({"game_id": 1000000858, "game_foreground": 0})
            result = history.encode([(1, "a"*12, 123, raw)]).decode()
            self.assertIn('title=' + json.dumps('Test "星" · Steam 运行中', ensure_ascii=False), result)
            self.assertIn('gamepc_game_id', result)
            history.title.cache_clear()

    def test_history_is_explicit_per_sample_and_isolated(self):
        import sqlite3
        from contextlib import closing
        from history import drain, encode
        self.bind()
        metrics = {"metrics": {"present_fps": 140, "game_id": 1}}
        self.post("/v1/push", metrics)
        self.now += 6
        self.post("/v1/push", dict(metrics, history=False))
        self.now += 6
        self.post("/v1/push", dict(metrics, history=1), 400)
        with closing(sqlite3.connect(self.store.outbox)) as db:
            self.assertEqual(drain(db, self.fail), 0)
            for _ in range(2):
                self.post("/v1/push", dict(metrics, history=True))
                self.now += 6
            with self.assertRaises(OSError):
                drain(db, lambda _: (_ for _ in ()).throw(OSError()))
            batches = []
            self.assertEqual(drain(db, batches.append), 2)
            self.assertEqual(drain(db, self.fail), 0)
            text = batches[0].decode()
            self.assertEqual(len(set(line.split('instance="')[1][:15] for line in text.splitlines())), 1)
            self.assertIn("gamepc_present_fps", text)
            self.assertNotIn(self.key, text)
            self.assertNotIn(self.me["personId"], text)
            self.post("/v1/reset")
            self.bind()
            self.post("/v1/push", dict(metrics, history=True))
            self.assertEqual(drain(db, batches.append), 1)
            self.assertNotEqual(batches[0].split(b"}")[0], batches[1].split(b"}")[0])
            with self.assertRaises(ValueError):
                encode([(1, "a"*12, 123, '{"label":"private"}')])

    def test_consent_and_revocation(self):
        data = {"metrics": {"cpu_busy_percent": 55.4, "game_id": 1.0, "gpu_power_watts": 100}}
        self.assertEqual(self.post("/v1/status"), {"state": "unbound"})
        code, claim = self.claim()
        self.assertEqual(self.post("/v1/pair"), claim)
        self.assertEqual(self.post("/v1/status"), claim)
        self.assertEqual(self.post("/internal/claim", dict(self.me, code=code)), claim)
        self.post("/v1/push", data, 409)
        self.post("/internal/claim", dict(self.other, code=code), 404)
        confirm = {"challenge": claim["challenge"], "accept": True}
        self.post("/v1/confirm", confirm, 409, key=secrets.token_hex(32))
        self.post("/v1/confirm", confirm)
        self.post("/v1/confirm", confirm, 409)
        self.assertEqual(self.post("/internal/query", self.me), {"state": "bound"})
        self.assertEqual(self.post("/v1/pair"), {"state": "bound"})
        self.post("/v1/push", data)
        self.post("/v1/push", data, 429)
        self.now += 5
        self.assertEqual(self.post("/internal/query", self.me), dict(data, ageSeconds=5, state="bound", gameTitle="PUBG · 绝地求生"))
        self.assertEqual(self.post("/internal/query", self.other), {"state": "unbound"})
        self.post("/internal/revoke", self.other)
        self.assertEqual(self.post("/v1/status"), {"state": "bound"})
        self.post("/internal/revoke", self.me)
        self.post("/v1/push", data, 409)
        self.assertEqual(self.post("/v1/status"), {"state": "unbound"})

    def test_expiry_rejection_and_wrong_challenge(self):
        code, claim = self.claim()
        wrong = f"{(int(claim['challenge']) + 1) % 1000000:06d}"
        self.post("/v1/confirm", {"challenge": wrong, "accept": True}, 409)
        rejected = self.post("/v1/confirm", {"challenge": claim["challenge"], "accept": False})
        self.assertEqual(rejected["state"], "pending")
        self.assertNotEqual(code, rejected["code"])
        self.post("/internal/claim", dict(self.me, code=code), 404)
        self.assertEqual(self.post("/internal/query", self.me), {"state": "unbound"})
        code, claim = self.claim()
        self.now += PAIR_SECONDS
        self.post("/v1/confirm", {"challenge": claim["challenge"], "accept": True}, 409)
        self.post("/internal/claim", dict(self.me, code=code), 404)
        self.assertEqual(self.post("/v1/status"), {"state": "unbound"})

    def test_one_device_and_reset(self):
        self.bind()
        second = secrets.token_hex(32)
        code = self.post("/v1/pair", key=second)["code"]
        self.post("/internal/claim", dict(self.me, code=code), 409)
        self.post("/v1/reset", key=second)
        self.assertEqual(self.post("/internal/query", self.me), {"state": "bound"})
        self.post("/v1/reset")
        self.assertEqual(self.post("/internal/query", self.me), {"state": "unbound"})

    def test_restart_retains_identity_and_expires_data(self):
        self.bind()
        self.post("/v1/push", {"metrics": {"present_fps": 144}})
        raw = self.db.read_bytes()
        for field in (self.key, self.admin, self.me["personId"]):
            self.assertNotIn(field.encode(), raw)
        self.now += SAMPLE_SECONDS + 1
        restored = Store(self.db, clock=lambda: self.now)
        self.assertEqual(restored.run("/internal/query", self.me), {"state": "bound"})

    def test_validation(self):
        self.bind()
        for value in ({"cpu_busy_percent": True}, {}, {"cpu_busy_percent": 101},
                      {"cpu_busy_percent": float("nan")}, {"game_id": 999},
                      {"cpu_busy_percent": -1.0}, {"gpu_busy_percent": float("inf")},
                      {"process": "secret"}, {"gpu_fan_rpm": [0]}, {"game_id": 1.5}):
            self.post("/v1/push", {"metrics": value}, 400)
        self.post("/v1/push", b'{"metrics":{},"metrics":{"cpu_busy_percent":5}}', 400)
        self.post("/v1/push", b"x" * (MAX_BODY + 1), 413)
        self.post("/v1/status", self.me, 400)
        self.post("/internal/query", dict(self.me, target="someone"), 400)
        self.post("/internal/query", {"personId": " "}, 400)
        self.post("/internal/query", {"personId": "bad\x00value"}, 400)
        self.post("/v1/push", {"metrics": {"present_fps": 60.5}})

    def test_isolation_and_limits(self):
        self.post("/v1/status", expected=404, server=self.private)
        self.post("/internal/query", self.me, 404, server=self.public)
        self.post("/v1/status", expected=401, key="not-a-device")
        self.post("/internal/query", self.me, 401, key=self.key)
        for _ in range(8):
            self.post("/internal/claim", dict(self.me, code="0000-0000"), 404)
        self.post("/internal/claim", dict(self.me, code="0000-0000"), 429)
        self.post("/internal/claim", dict(self.other, code="0000-0000"), 404)
        self.now += 60
        self.post("/internal/claim", dict(self.me, code="0000-0000"), 404)

    def test_concurrent_claim_has_one_winner(self):
        code = self.post("/v1/pair")["code"]
        def claim(person):
            try:
                self.store.run("/internal/claim", dict(person, code=code))
                return 200
            except Failure as error:
                return error.status
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            self.assertEqual(sorted(pool.map(claim, [self.me, self.other])), [200, 404])


if __name__ == "__main__":
    unittest.main()
