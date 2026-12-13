"""Write latest.json, what the app's updater reads, for a release.

usage: updater-manifest.py <assets> <version> <notes.md> <tauri.conf.json> <owner/repo>

Each update package must have a signature that minisign verifies with the
app's public key, made for this very version: the app refuses one whose
signed version is not the one this file announces.
"""
import base64
import datetime
import json
import pathlib
import subprocess
import sys
import tempfile

assets, version, notes, config, repository = sys.argv[1:6]
assets = pathlib.Path(assets)
# The updater's platform keys and the package each one installs.
packages = {
    "darwin-aarch64": f"Vela_{version}_aarch64.app.tar.gz",
    "windows-x86_64": f"Vela_{version}_x64-setup.exe",
}


def signed_version(package: pathlib.Path, signature: str, public_key: pathlib.Path) -> str:
    """The version in the signature's trusted comment, once minisign has
    verified the package and the comment."""
    with tempfile.TemporaryDirectory() as scratch:
        decoded = pathlib.Path(scratch, "package.minisig")
        decoded.write_bytes(base64.b64decode(signature, validate=True))
        verified = subprocess.run(
            ["minisign", "-V", "-Q", "-p", str(public_key), "-x", str(decoded), "-m", str(package)],
            capture_output=True,
            text=True,
        )
    if verified.returncode != 0:
        reason = (verified.stderr or verified.stdout).strip() or f"minisign exited with {verified.returncode}"
        raise SystemExit(f"{package.name}: the signature does not verify: {reason}")
    comment = verified.stdout.strip()
    fields = dict(field.split(":", 1) for field in comment.split("\t") if ":" in field)
    if "version" not in fields:
        raise SystemExit(f"{package.name}: the signature names no version: {comment!r}")
    return fields["version"]


key = json.loads(pathlib.Path(config).read_text())["plugins"]["updater"]["pubkey"]
platforms = {}
with tempfile.TemporaryDirectory() as scratch:
    public_key = pathlib.Path(scratch, "updater.pub")
    public_key.write_bytes(base64.b64decode(key, validate=True))
    for platform, name in packages.items():
        package = assets / name
        signature_file = assets / f"{name}.sig"
        for required in (package, signature_file):
            if not required.is_file():
                raise SystemExit(f"{platform}: {required.name} is missing")
        signature = signature_file.read_text().strip()
        signed = signed_version(package, signature, public_key)
        if signed != version:
            raise SystemExit(f"{name}: signed for version {signed}, not {version}")
        platforms[platform] = {
            "url": f"https://github.com/{repository}/releases/download/v{version}/{name}",
            "signature": signature,
        }
manifest = {
    "version": version,
    "notes": pathlib.Path(notes).read_text().strip(),
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "platforms": platforms,
}
(assets / "latest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
