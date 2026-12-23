"""Identify silent local music and pair only verified, same-track replacements."""
from pathlib import Path
import re
import subprocess

import imageio_ffmpeg


def is_silent(path: Path):
    """Return None for unreadable files. Do not downmix or guess from an intro."""
    if not path.is_file():
        return None
    cmd = [imageio_ffmpeg.get_ffmpeg_exe(), "-v", "error", "-nostdin", "-xerror",
           "-i", str(path), "-vn", "-f", "s16le", "pipe:1"]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as proc:
        seen = False
        while data := proc.stdout.read(65536):
            if data.count(0) != len(data):
                proc.terminate()
                return False
            seen = True
        return True if proc.wait() == 0 and seen else None


def silent_tracks(root, kate, vanilla):
    """Map silent URLs to an audible alternative, or None if none exists."""
    tracks = {}
    for key, src in kate.items():
        if src in tracks or not re.fullmatch(r"bgm/kate/[\w-]+\.mp3", src):
            continue
        if not key.startswith("bgm/") or not is_silent(root / src):
            continue
        alt = vanilla.get(key)
        tracks[src] = None
        if alt == src.replace("/kate/", "/vanilla/") and is_silent(root / alt) is False:
            tracks[src] = alt
    return tracks
