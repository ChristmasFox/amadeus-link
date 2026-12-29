"""Publish one verified group installer using the gateway's existing Caddy file root."""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.request

NAME = "AmadeusCollector.exe"
REMOTE = """
import grp, hashlib, os, pathlib, sys, tempfile
root = pathlib.Path('/var/lib/caddy/file-share')
assert root.is_dir() and root.resolve()==root
dest = root / ('collector-'+sys.argv[1])
gid = grp.getgrnam('caddy').gr_gid
dest.mkdir(mode=0o750,exist_ok=True)
assert dest.resolve()==dest and dest.stat().st_uid==0
os.chown(dest,0,gid)
os.chmod(dest,0o750)
target=dest/'AmadeusCollector.exe'
assert all(p==target and p.is_file() and not p.is_symlink() for p in dest.iterdir())
data=sys.stdin.buffer.read(10485761)
assert len(data)<=10485760 and hashlib.sha256(data).hexdigest()==sys.argv[2]
with tempfile.NamedTemporaryFile(dir=root,delete=False) as f:
    temp=pathlib.Path(f.name)
    f.write(data)
    f.flush()
    os.fsync(f.fileno())
try:
    os.chown(temp,0,gid)
    os.chmod(temp,0o440)
    os.replace(temp,target)
finally:
    temp.unlink(missing_ok=True)
"""


def main():
    import shlex
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("installer", type=Path)
    parser.add_argument("--channel-file", type=Path, required=True)
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()
    channel = args.channel_file.read_text().strip()
    if not re.fullmatch("[a-f0-9]{32}", channel):
        parser.error("Expected a private 128-bit download channel")
    data = args.installer.read_bytes()
    if not data.startswith(b"MZ") or not 0 < len(data) <= 10 << 20:
        parser.error("Invalid installer")
    with tempfile.TemporaryDirectory() as temp:
        setup = Path(temp) / NAME
        setup.write_bytes(data)
        worker = subprocess.check_output(["7z", "x", "-so", setup, "$INSTDIR.next/amadeus-collector.exe"])
        if not worker.startswith(b"MZ") or b"share.nyannyan.top" not in worker:
            parser.error("Expected the group installer with production uploads")
    sha = hashlib.sha256(data).hexdigest()
    print("SHA256", sha, flush=True)
    if args.apply:
        command = shlex.join(["sudo", "-n", "python3", "-I", "-c", REMOTE, channel, sha])
        subprocess.run(["ssh", "amadeus-gateway", command], input=data, check=True)
        url = f"https://share.nyannyan.top/share/collector-{channel}/{NAME}"
        with urllib.request.urlopen(url, timeout=45) as response:
            if response.geturl() != url or response.read(len(data)+1) != data:
                raise SystemExit("Download did not match")
        print(url)


if __name__ == "__main__":
    main()
