"""Publish one verified group installer using the gateway's existing Caddy file root."""
import argparse
import hashlib
from pathlib import Path
import re
import shlex
import subprocess
import tempfile
import urllib.request
from urllib.parse import quote

NAME = "Amadeus Link.exe"
LEGACY_NAME = "AmadeusCollector.exe"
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
allowed={'Amadeus Link.exe','AmadeusCollector.exe','release.bin'}
assert sys.argv[3] in allowed
target=dest/sys.argv[3]
assert all(p.name in allowed and p.is_file() and not p.is_symlink() for p in dest.iterdir())
if target.name == 'AmadeusCollector.exe':
    # Copy only the primary installer already verified through HTTPS.
    with (dest / 'Amadeus Link.exe').open('rb') as source:
        data=source.read(10485761)
else:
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


def validate_manifest(manifest, version, installer):
    expected = f"AmadeusCollector/windows-x64/group/v1\n{version}\n{len(installer)}".encode()
    if (len(manifest) != 64 + len(expected) + 32 or manifest[64:-32] != expected
            or manifest[-32:] != hashlib.sha256(installer).digest()):
        raise ValueError("Signed update metadata does not match the installer")


def publish_files(channel, data, manifest):
    for name, body in [(NAME, data), (LEGACY_NAME, data), ("release.bin", manifest)]:
        digest = hashlib.sha256(body).hexdigest()
        command = shlex.join(["sudo", "-n", "python3", "-I", "-c", REMOTE, channel, digest, name])
        subprocess.run(["ssh", "amadeus-gateway", command], input=b"" if name == LEGACY_NAME else body, check=True)
        url = f"https://share.nyannyan.top/share/collector-{channel}/{quote(name)}"
        with urllib.request.urlopen(url, timeout=45) as response:
            if response.geturl() != url or response.read(len(body)+1) != body:
                raise SystemExit(f"Download did not match: {name}")
        print("Verified", name, digest, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("installer", type=Path)
    parser.add_argument("--channel-file", type=Path, required=True)
    parser.add_argument("--signing-key", type=Path, required=True)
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
    print("SHA256", hashlib.sha256(data).hexdigest(), flush=True)
    root = Path(__file__).resolve().parents[1] / "collector"
    subprocess.run(["bash", root.parent / "scripts/amadeus-version.sh", "check"], check=True)
    version = (root.parent / "VERSION").read_text().strip()
    if args.apply:
        def git(*parts):
            return subprocess.check_output(["git", *parts], cwd=root.parent, text=True).strip()
        source_sha = git("rev-parse", "HEAD")
        if (git("status", "--porcelain") or git("log", "-1", "--format=%s") != f"chore(collector): release v{version}"
                or len(git("rev-list", "--parents", "-1", "HEAD").split()) != 2
                or set(git("diff", "--name-only", "HEAD^", "HEAD").splitlines()) != {"VERSION", "RELEASE_NOTES.md"}
                or git("ls-remote", "origin", "refs/heads/main").split()[0] != source_sha):
            parser.error("Expected a clean formal release at origin/main")
    if channel.encode() not in worker or version.encode() not in worker:
        parser.error("Installer channel or version mismatch")
    message = (f"AmadeusCollector/windows-x64/group/v1\n{version}\n{len(data)}".encode()
               + hashlib.sha256(data).digest())
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "signed"
        path.write_bytes(message)
        public = subprocess.check_output(["openssl", "pkey", "-in", args.signing_key,
                                          "-pubout", "-outform", "DER"])[-32:]
        if public != (root / "src/release.pub").read_bytes() or public not in worker:
            parser.error("Signing key mismatch")
        sig = subprocess.check_output(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey",
                                       args.signing_key, "-in", path])
        if len(sig) != 64:
            parser.error("Expected Ed25519 signature")
    manifest = sig + message
    validate_manifest(manifest, version, data)
    args.installer.with_name("release.bin").write_bytes(manifest)
    if args.apply:
        import os
        with tempfile.TemporaryDirectory() as tmp:
            stage = Path(tmp)
            (stage / NAME).write_bytes(data)
            (stage / "release.bin").write_bytes(manifest)
            result = subprocess.check_output(["cargo", "test", "--locked", "--bin", "amadeus-collector",
                                              "update::tests::published_file", "--", "--exact", "--color=never"],
                                             cwd=root, env=dict(os.environ, AMADEUS_VERIFY_RELEASE=tmp))
            if b"test update::tests::published_file ... ok" not in result.splitlines():
                parser.error("The client did not verify the signed release")
        publish_files(channel, data, manifest)
        print(f"https://share.nyannyan.top/share/collector-{channel}/{quote(NAME)}")


if __name__ == "__main__":
    main()
