"""Forward only opted-in numeric samples. No access to identities or device credentials."""
import http.client
import json
import os
import re
import runpy
import sqlite3
import time
from pathlib import Path

LIMITS = runpy.run_path(str(Path(__file__).with_name("collector.py")))["LIMITS"]


def encode(rows):
    lines = []
    for _, alias, stamp, raw in rows:
        if not re.fullmatch("[0-9a-f]{12}", alias) or type(stamp) is not int or stamp <= 0:
            raise ValueError("invalid sample")
        values = json.loads(raw)
        if not isinstance(values, dict) or not values:
            raise ValueError("invalid metrics")
        for name, n in values.items():
            if name not in LIMITS or type(n) not in (int, float) or not 0 <= n <= LIMITS[name]:
                raise ValueError("invalid metric")
        values["reported_seconds"] = stamp
        for name, n in values.items():
            lines.append(f'gamepc_{name}{{job="group_pc",instance="PC-{alias}"}} {n} {stamp*1000}\n')
    return "".join(lines).encode("ascii")


def send(payload):
    conn = http.client.HTTPConnection("victoriametrics", 8428, timeout=5)
    try:
        conn.request("POST", "/api/v1/import/prometheus", payload, {"Content-Type": "text/plain"})
        response = conn.getresponse()
        response.read()
        if response.status != 204:
            raise OSError("ingestion failed")
    finally:
        conn.close()


def drain(db, deliver=send):
    rows = db.execute("SELECT seq,alias,reported,metrics FROM samples ORDER BY seq LIMIT 128").fetchall()
    if rows:
        deliver(encode(rows))
        with db:
            db.execute("DELETE FROM samples WHERE seq<=?", (rows[-1][0],))
    return len(rows)


if __name__ == "__main__":
    os.umask(0o077)
    db = sqlite3.connect("file:/history/queue.sqlite3?mode=rw", uri=True, timeout=2)
    delay = 1
    while True:
        try:
            count = drain(db)
            Path("/history/healthy").touch()
            delay = 1
            time.sleep(0.1 if count == 128 else 2)
        except (OSError, sqlite3.Error, http.client.HTTPException, ValueError) as error:
            print("history retry", type(error).__name__, flush=True)
            time.sleep(delay)
            delay = min(30, delay * 2)
