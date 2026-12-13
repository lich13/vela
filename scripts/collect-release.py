"""Allow only the installers, the macOS update package, their update
signatures and the Linux server archive into a release, under the names it
publishes them by."""
import pathlib
import shutil
import sys
source, destination = map(pathlib.Path, sys.argv[1:3])
version = sys.argv[3]
# What the builds name each file, and the name the release gives it. The
# macOS update package is built without a version in its name.
names = {
    f"Vela_{version}_aarch64.dmg": f"Vela_{version}_aarch64.dmg",
    "Vela.app.tar.gz": f"Vela_{version}_aarch64.app.tar.gz",
    "Vela.app.tar.gz.sig": f"Vela_{version}_aarch64.app.tar.gz.sig",
    f"Vela_{version}_x64-setup.exe": f"Vela_{version}_x64-setup.exe",
    f"Vela_{version}_x64-setup.exe.sig": f"Vela_{version}_x64-setup.exe.sig",
    f"vela-server_{version}_x86_64-linux.tar.gz": f"vela-server_{version}_x86_64-linux.tar.gz",
}
found = {}
problems = []
for path in sorted(p for p in source.rglob("*") if p.is_file()):
    if path.name not in names:
        problems.append(f"unexpected {path.relative_to(source)}")
    elif path.name in found:
        problems.append(f"more than one {path.name}")
    else:
        found[path.name] = path
problems += [f"missing {name}" for name in names if name not in found]
if problems:
    raise SystemExit("Unexpected release assets: " + "; ".join(problems))
for name, path in found.items():
    shutil.copy2(path, destination / names[name])
