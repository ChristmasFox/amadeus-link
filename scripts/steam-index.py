"""Convert the official games-only Steam list into a client bitset and server lookup."""
import json
from pathlib import Path
import sqlite3
import sys


def build(games, dest):
    bits = bytearray(10_000_000 // 8)
    with sqlite3.connect(dest / 'steam.sqlite') as db:
        db.execute("CREATE TABLE games(id INTEGER PRIMARY KEY, title TEXT NOT NULL)")
        for key, title in games.items():
            app = int(key)
            if not (0 < app < len(bits)*8 and title.isprintable() and len(title) <= 128):
                continue
            bits[app // 8] |= 1 << (app % 8)
            db.execute("INSERT INTO games VALUES(?,?)", (app, title))
    (dest / 'steam.bin').write_bytes(bits)


if __name__ == '__main__':
    catalog = json.loads(Path(sys.argv[1]).read_text())
    if len(catalog) < 100000:
        raise SystemExit("Incomplete Steam game catalog")
    build(catalog, Path(sys.argv[2]))
