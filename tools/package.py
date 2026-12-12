"""Builds the release files into dist/:
  BTShareX-Setup.exe    installer (stub + XZ-compressed BTShareX.exe)
  BTShareX-Portable.zip portable build (settings stored next to the exe)
Run from the crate root:  python tools/package.py   (add --no-build to reuse existing binaries)
"""
import lzma
import os
import shutil
import struct
import subprocess
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DIST = os.path.join(ROOT, "dist")
CARGO = os.path.join(os.path.expanduser("~"), ".cargo", "bin", "cargo.exe")


def run(cmd, cwd):
    print(">", " ".join(cmd))
    subprocess.check_call(cmd, cwd=cwd)


def main():
    build = "--no-build" not in sys.argv
    app = os.path.join(ROOT, "target", "release", "BTShareX.exe")
    stub = os.path.join(ROOT, "setup-stub", "target", "release", "BTShareX-Setup.exe")
    if build:
        run([CARGO, "build", "--release"], ROOT)
        run([CARGO, "build", "--release"], os.path.join(ROOT, "setup-stub"))
    os.makedirs(DIST, exist_ok=True)

    exe = open(app, "rb").read()
    print(f"BTShareX.exe: {len(exe) / 1e6:.2f} MB, compressing (LZMA2, x86 BCJ not used for lzma-rs compatibility)...")
    payload = lzma.compress(exe, format=lzma.FORMAT_XZ, check=lzma.CHECK_CRC32, preset=9 | lzma.PRESET_EXTREME)
    print(f"payload: {len(payload) / 1e6:.2f} MB")
    setup_path = os.path.join(DIST, "BTShareX-Setup.exe")
    with open(setup_path, "wb") as f:
        f.write(open(stub, "rb").read())
        f.write(payload)
        f.write(struct.pack("<Q", len(payload)))
        f.write(b"BTSXPAY1")
    print(f"{setup_path}: {os.path.getsize(setup_path) / 1e6:.2f} MB")

    zip_path = os.path.join(DIST, "BTShareX-Portable.zip")
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.writestr("BTShareX/BTShareX.exe", exe)
        z.writestr("BTShareX/portable", "Settings, history and screenshots are stored in BTShareX-Data next to this file.\n")
        z.write(os.path.join(ROOT, "LICENSE"), "BTShareX/LICENSE.txt")
        z.write(os.path.join(ROOT, "README.md"), "BTShareX/README.md")
    print(f"{zip_path}: {os.path.getsize(zip_path) / 1e6:.2f} MB")
    shutil.copy(os.path.join(ROOT, "LICENSE"), os.path.join(DIST, "LICENSE.txt"))


if __name__ == "__main__":
    main()

# auto-update payload: the plain exe, gzip-compressed (read by src/update.rs)
import gzip as _gzip, os as _os, shutil as _shutil
_root = _os.path.dirname(_os.path.dirname(_os.path.abspath(__file__)))
with open(_os.path.join(_root, "target", "release", "BTShareX.exe"), "rb") as _src, _gzip.open(_os.path.join(_root, "dist", "BTShareX.exe.gz"), "wb", compresslevel=9) as _dst:
    _shutil.copyfileobj(_src, _dst)
print(_os.path.join(_root, "dist", "BTShareX.exe.gz") + ": %.2f MB" % (_os.path.getsize(_os.path.join(_root, "dist", "BTShareX.exe.gz")) / 1048576))
