#!/usr/bin/env bash
# Package an already installed yt-dlp without copying credentials, caches or config.
set -eu
: "${1:?Pass a Python site-packages directory containing yt_dlp}"
: "${2:?Pass a destination beside the native executable}"
python3 - "$1" "$2" <<'PY'
from pathlib import Path
import sys, zipfile
src = Path(sys.argv[1])
dst = Path(sys.argv[2])
assert (src / 'yt_dlp/__init__.py').is_file()
with zipfile.ZipFile(dst, 'w', zipfile.ZIP_DEFLATED) as z:
    for f in sorted((src / 'yt_dlp').rglob('*.py')):
        z.write(f, f.relative_to(src))
    z.write(next(src.glob('yt_dlp-*.dist-info/licenses/LICENSE')), 'LICENSE')
    z.writestr('__main__.py', 'from yt_dlp import main\nmain()\n')
PY
